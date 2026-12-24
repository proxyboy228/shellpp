//! Folder transfers over [`crate::Sftp`] (night plan, stage 4, items 3 and
//! 4; night decision D47).
//!
//! - [`download_tree`] and [`upload_tree`] copy a folder with everything in
//!   it: the folders are created first, then each file goes through the
//!   engine (its `.part`, its modification time).
//! - A symbolic link inside the tree (D50, amending D47): a link to a file
//!   is copied as the content of its target; a link to a folder is never
//!   followed, so a link can neither pull in a folder outside the tree nor
//!   loop. What is left out (links to folders, links whose target cannot
//!   be read, devices and sockets, names that are not UTF-8 on the server)
//!   is listed by its path in the tree ([`TreeSummary::skipped`]) for the
//!   end of the transfer.
//! - [`copy_between`] copies one file from one server to another (remote ↔
//!   remote panels): the bytes pass through this machine without a local
//!   file.

use std::path::{Path, PathBuf};

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

use crate::sftp::options::CopyOptions;
use crate::sftp::{EntryKind, Sftp, SftpError, join};

/// What a folder transfer did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TreeSummary {
    /// Files copied, the targets of links to files included.
    pub files: usize,
    pub folders: usize,
    pub bytes: u64,
    /// Links to files, copied as the content of their target.
    pub links: usize,
    /// What was left out, in the order it was met.
    pub skipped: Vec<Skipped>,
}

/// An entry a folder transfer left out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Skipped {
    /// Its path inside the copied folder, `/`-separated (`logs/current`).
    pub path: String,
    pub reason: SkipReason,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkipReason {
    /// A symbolic link to a folder (never followed).
    LinkToFolder,
    /// A symbolic link whose target is missing or cannot be read.
    BrokenLink,
    /// Neither a file, a folder nor a link (a device, a socket, a pipe).
    Special,
    /// A name that is not UTF-8 on the server: the listing shows it with
    /// U+FFFD, and that name does not reach the entry (D45).
    NameNotUtf8,
}

impl TreeSummary {
    fn skip(&mut self, path: String, reason: SkipReason) {
        self.skipped.push(Skipped { path, reason });
    }
}

fn local_io(error: std::io::Error) -> SftpError {
    SftpError::Local(error.kind().to_string())
}

/// `name` under the tree path `parent` (empty at the top).
fn tree_path(parent: &str, name: &str) -> String {
    if parent.is_empty() {
        name.to_owned()
    } else {
        format!("{parent}/{name}")
    }
}

/// Bind a queue entry to the whole source before its first write. This
/// also detects same-size changes outside the partly transferred region.
async fn digest(
    file: &mut (impl tokio::io::AsyncRead + Unpin),
    size: u64,
    options: &CopyOptions,
    error: impl Fn(std::io::Error) -> SftpError,
) -> Result<[u8; 32], SftpError> {
    use sha2::{Digest, Sha256};
    let mut sha = Sha256::new();
    let mut buffer = vec![0; 256 * 1024];
    let mut remaining = size;
    loop {
        let start = std::time::Instant::now();
        let limit = options.block_size(buffer.len());
        let n = file.read(&mut buffer[..limit]).await.map_err(&error)?;
        if n == 0 {
            return if remaining == 0 {
                Ok(sha.finalize().into())
            } else {
                Err(SftpError::Changed)
            };
        }
        remaining = remaining.checked_sub(n as u64).ok_or(SftpError::Changed)?;
        sha.update(&buffer[..n]);
        options.throttle(n, start).await;
    }
}

pub async fn local_identity(
    path: &Path,
    size: u64,
    options: &CopyOptions,
) -> Result<[u8; 32], SftpError> {
    let mut file = tokio::fs::File::open(path).await.map_err(local_io)?;
    if !file.metadata().await.map_err(local_io)?.is_file() {
        return Err(SftpError::NotAFile);
    }
    digest(&mut file, size, options, local_io).await
}

pub async fn remote_identity(
    sftp: &Sftp,
    path: &str,
    size: u64,
    options: &CopyOptions,
) -> Result<[u8; 32], SftpError> {
    let mut file = sftp.open_read(path).await?;
    let result = digest(&mut file, size, options, |e| sftp.file_error(e)).await;
    let _ = file.shutdown().await;
    result
}

/// An existing destination is skipped only after a full content check.
/// A different file blocks the resume. Never merge by replacing files.
async fn completed(
    sftp: &Sftp,
    remote: &str,
    local: &Path,
    upload: bool,
    options: &CopyOptions,
) -> Result<Option<u64>, SftpError> {
    if !options.continuing_tree() {
        return Ok(None);
    }
    let file = if upload {
        tokio::fs::metadata(local).await
    } else {
        tokio::fs::symlink_metadata(local).await
    };
    let file = match file {
        Ok(meta) if meta.is_file() => meta,
        Ok(_) => return Err(SftpError::NotAFile),
        Err(e) if !upload && e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(local_io(e)),
    };
    let entry = if upload {
        sftp.stat(remote).await
    } else {
        sftp.stat_target(remote).await
    };
    let size = match entry {
        Ok(entry) if entry.kind == EntryKind::File => entry.size,
        Ok(_) => return Err(SftpError::NotAFile),
        Err(SftpError::NotFound) if upload => return Ok(None),
        Err(e) => return Err(e),
    };
    if file.len() != size
        || local_identity(local, size, options).await?
            != remote_identity(sftp, remote, size, options).await?
    {
        return Err(SftpError::Changed);
    }
    Ok(Some(size))
}

/// Downloads the remote folder `remote` into the local folder `local`
/// (created if needed). `progress` gets the bytes done in all.
pub async fn download_tree(
    sftp: &Sftp,
    remote: &str,
    local: &Path,
    progress: &mut (dyn FnMut(u64) + Send),
) -> Result<TreeSummary, SftpError> {
    download_tree_with(sftp, remote, local, &CopyOptions::legacy(), progress).await
}

pub async fn download_tree_with(
    sftp: &Sftp,
    remote: &str,
    local: &Path,
    options: &CopyOptions,
    progress: &mut (dyn FnMut(u64) + Send),
) -> Result<TreeSummary, SftpError> {
    let mut summary = TreeSummary::default();
    let mut folders: Vec<(String, PathBuf, String)> =
        vec![(remote.to_owned(), local.to_path_buf(), String::new())];
    let mut files: Vec<(String, PathBuf)> = Vec::new();
    while let Some((dir, target, at)) = folders.pop() {
        if options.continuing_tree() {
            if sftp.stat(&dir).await?.kind != EntryKind::Dir {
                return Err(SftpError::NotAFile);
            }
            if let Err(e) = tokio::fs::create_dir(&target).await
                && e.kind() != std::io::ErrorKind::AlreadyExists
            {
                return Err(local_io(e));
            }
        } else if options.may_replace() {
            tokio::fs::create_dir_all(&target).await.map_err(local_io)?;
        } else {
            tokio::fs::create_dir(&target).await.map_err(local_io)?;
        }
        let info = tokio::fs::symlink_metadata(&target)
            .await
            .map_err(local_io)?;
        if !info.is_dir() {
            return Err(SftpError::NotAFile);
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt as _;
            if info.file_attributes() & 0x400 != 0 {
                return Err(SftpError::NotAFile);
            }
        }
        summary.folders += 1;
        for entry in sftp.list(&dir).await? {
            if entry.name.is_empty()
                || matches!(entry.name.as_str(), "." | "..")
                || entry.name.contains(['/', '\0'])
            {
                return Err(SftpError::NotAFile);
            }
            let source = join(&dir, &entry.name);
            let inside = tree_path(&at, &entry.name);
            if entry.name.contains(char::REPLACEMENT_CHARACTER)
                && matches!(sftp.stat(&source).await, Err(SftpError::NotFound))
            {
                summary.skip(inside, SkipReason::NameNotUtf8);
                continue;
            }
            // A name Windows cannot hold gets the suggested one (D46).
            let name = if cfg!(windows) {
                crate::local_names::windows_safe_name(&entry.name)
                    .unwrap_or_else(|| entry.name.clone())
            } else {
                entry.name.clone()
            };
            let path = target.join(name);
            match entry.kind {
                EntryKind::Dir => folders.push((source, path, inside)),
                EntryKind::File => {
                    options.add_file(entry.size);
                    files.push((source, path));
                }
                EntryKind::Symlink { to_dir: true, .. } => {
                    summary.skip(inside, SkipReason::LinkToFolder);
                }
                // The download follows the link to its target's content.
                EntryKind::Symlink { .. } => match sftp.stat_target(&source).await {
                    Ok(target) if target.kind == EntryKind::File => {
                        summary.links += 1;
                        options.add_file(target.size);
                        files.push((source, path));
                    }
                    Ok(target) if target.kind == EntryKind::Dir => {
                        summary.skip(inside, SkipReason::LinkToFolder);
                    }
                    Ok(_) => summary.skip(inside, SkipReason::Special),
                    // The link is fine; the session is not.
                    Err(error @ (SftpError::ConnectionLost | SftpError::Timeout)) => {
                        return Err(error);
                    }
                    Err(_) => summary.skip(inside, SkipReason::BrokenLink),
                },
                EntryKind::Other => summary.skip(inside, SkipReason::Special),
            }
        }
    }
    let mut base = 0u64;
    for (source, path) in files {
        let path = crate::local_names::long_path(&path);
        let size = match completed(sftp, &source, &path, false, options).await? {
            Some(size) => {
                progress(base + size);
                size
            }
            None => {
                sftp.download_with(
                    &source,
                    &path,
                    options.continuing_tree(),
                    &options.tree_child(source.as_bytes()),
                    &mut |done| progress(base + done),
                )
                .await?
            }
        };
        base += size;
        summary.files += 1;
        options.completed_file();
    }
    summary.bytes = base;
    Ok(summary)
}

/// Uploads the local folder `local` into the remote folder `remote`
/// (created if needed). `progress` gets the bytes done in all.
pub async fn upload_tree(
    sftp: &Sftp,
    local: &Path,
    remote: &str,
    progress: &mut (dyn FnMut(u64) + Send),
) -> Result<TreeSummary, SftpError> {
    upload_tree_with(sftp, local, remote, &CopyOptions::legacy(), progress).await
}

pub async fn upload_tree_with(
    sftp: &Sftp,
    local: &Path,
    remote: &str,
    options: &CopyOptions,
    progress: &mut (dyn FnMut(u64) + Send),
) -> Result<TreeSummary, SftpError> {
    let mut summary = TreeSummary::default();
    let mut folders: Vec<(PathBuf, String, String)> =
        vec![(local.to_path_buf(), remote.to_owned(), String::new())];
    let mut files: Vec<(PathBuf, String)> = Vec::new();
    while let Some((dir, target, at)) = folders.pop() {
        if options.continuing_tree()
            && !tokio::fs::symlink_metadata(&dir)
                .await
                .map_err(local_io)?
                .is_dir()
        {
            return Err(SftpError::NotAFile);
        }
        match sftp.stat(&target).await {
            Ok(entry)
                if entry.kind == EntryKind::Dir
                    && (options.may_replace() || options.continuing_tree()) => {}
            Ok(_) => return Err(SftpError::NotAFile),
            Err(SftpError::NotFound) => sftp.create_dir(&target).await?,
            Err(error) => return Err(error),
        }
        summary.folders += 1;
        let mut entries = tokio::fs::read_dir(&dir).await.map_err(local_io)?;
        while let Some(entry) = entries.next_entry().await.map_err(local_io)? {
            // The entry itself first: a link is decided by what it points to.
            let kind = entry.file_type().await.map_err(local_io)?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let inside = tree_path(&at, &name);
            let path = entry.path();
            let destination = join(&target, &name);
            if kind.is_symlink() {
                // The upload opens the link, so it sends the target's
                // content.
                match tokio::fs::metadata(&path).await {
                    Ok(target) if target.is_file() => {
                        summary.links += 1;
                        options.add_file(target.len());
                        files.push((path, destination));
                    }
                    Ok(target) if target.is_dir() => {
                        summary.skip(inside, SkipReason::LinkToFolder);
                    }
                    Ok(_) => summary.skip(inside, SkipReason::Special),
                    Err(_) => summary.skip(inside, SkipReason::BrokenLink),
                }
            } else if kind.is_dir() {
                folders.push((path, destination, inside));
            } else if kind.is_file() {
                options.add_file(entry.metadata().await.map_err(local_io)?.len());
                files.push((path, destination));
            } else {
                summary.skip(inside, SkipReason::Special);
            }
        }
    }
    let mut base = 0u64;
    for (path, destination) in files {
        let child = options.tree_child(path.as_os_str().as_encoded_bytes());
        let size = match completed(sftp, &destination, &path, true, options).await? {
            Some(size) => {
                // A previous connection may have died after publishing
                // the new file but before acknowledging removal of the old.
                sftp.check_backup(&child.remote_backup(&destination))
                    .await?;
                progress(base + size);
                size
            }
            None => {
                sftp.upload_with(
                    &path,
                    &destination,
                    options.continuing_tree(),
                    &child,
                    &mut |done| progress(base + done),
                )
                .await?
            }
        };
        base += size;
        summary.files += 1;
        options.completed_file();
    }
    summary.bytes = base;
    Ok(summary)
}

/// Copies the file `source` of `from` to `target` on `to` (through
/// `target.part`, renamed when complete). Returns the size.
pub async fn copy_between(
    from: &Sftp,
    source: &str,
    to: &Sftp,
    target: &str,
    progress: &mut (dyn FnMut(u64) + Send),
) -> Result<u64, SftpError> {
    copy_between_with(from, source, to, target, &CopyOptions::legacy(), progress).await
}

pub async fn copy_between_with(
    from: &Sftp,
    source: &str,
    to: &Sftp,
    target: &str,
    options: &CopyOptions,
    progress: &mut (dyn FnMut(u64) + Send),
) -> Result<u64, SftpError> {
    let entry = from.stat(source).await?;
    if entry.kind != EntryKind::File {
        return Err(SftpError::NotAFile);
    }
    let mut reader = from.open_read(source).await?;
    let part = options.remote_part(target);
    // A file that is replaced keeps its permissions.
    let mode = to.mode_of(target).await;
    let exclusive = match to.stat(&part).await {
        Err(SftpError::NotFound) => true,
        Ok(entry) if entry.kind == EntryKind::File && !options.private_part() => false,
        Ok(_) => return Err(SftpError::NotAFile),
        Err(error) => return Err(error),
    };
    let mut writer = if options.is_duplicate() {
        if !exclusive || options.may_replace() {
            return Err(SftpError::Changed);
        }
        let file = to.private_new(&part).await?;
        let attrs = file.metadata().await?;
        if !attrs.file_type().is_file() || attrs.permissions.is_none_or(|m| m & 0o7177 != 0) {
            return Err(SftpError::Changed);
        }
        file
    } else {
        to.open_write(&part, mode, exclusive).await?
    };
    let mut buffer = vec![0u8; 256 * 1024];
    let mut done = 0u64;
    loop {
        let started = std::time::Instant::now();
        let size = options.block_size(buffer.len());
        let read = reader
            .read(&mut buffer[..size])
            .await
            .map_err(|error| from.file_error(error))?;
        if read == 0 {
            break;
        }
        writer
            .write_all(&buffer[..read])
            .await
            .map_err(|error| to.file_error(error))?;
        options.throttle(read, started).await;
        done += read as u64;
        progress(done);
    }
    writer
        .shutdown()
        .await
        .map_err(|error| to.file_error(error))?;
    drop(writer);
    let _ = reader.shutdown().await;
    if done != entry.size {
        return Err(SftpError::Changed);
    }
    options.publish_remote(to, &part, target).await?;
    Ok(done)
}
