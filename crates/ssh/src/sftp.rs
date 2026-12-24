//! SFTP over an open connection (night plan, stage 4, item 1; UI 5; night
//! decision D45).
//!
//! [`crate::Connection::open_sftp`] starts the `sftp` subsystem on a new
//! channel of a connection that a terminal tab may already use, so a second
//! login is never needed; the session keeps that connection alive while it
//! is open. About 2 MiB are in flight per file each way (russh-sftp's
//! pipelining: 8 reads of up to 255 KiB, 64 writes of 32 KiB): without that
//! SFTP is slow on a high ping, with more a slow link times out.
//!
//! - [`Sftp::list`]: the entries of a folder, `.` and `..` left out; a
//!   symbolic link is reported as a link with its target and whether that
//!   is a folder, never as what it points to.
//! - [`Sftp::download`] and [`Sftp::upload`]: into `<name>.part` first,
//!   renamed when complete; with `resume`, a `.part` left by an interrupted
//!   transfer is continued from its length once every byte matches the
//!   source (else the transfer starts over). The modification time is kept
//!   where the server allows; a new upload's permissions follow the server's
//!   umask, a replaced file keeps its own.
//! - [`Sftp::remove_tree`]: a recursive delete that removes a symbolic link
//!   itself and never what it points to.
//! - A name that is not UTF-8 on the server is shown with U+FFFD (russh-sftp
//!   decodes names lossily); such a file is listed but cannot be opened.
//! - [`Sftp::is_closed`]: the connection is gone, or the session's channel
//!   ended alone (the server's SFTP process exited); requests then fail
//!   with [`SftpError::ConnectionLost`].
//!
//! Nothing here logs paths or file content.

pub mod editor;
pub mod options;
use options::CopyOptions;
use sha2::{Digest as _, Sha256};

use std::io::SeekFrom;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll};
use std::time::{Duration, UNIX_EPOCH};

use russh_sftp::client::SftpSession;
use russh_sftp::client::error::Error as LibError;
use russh_sftp::client::fs::File as RemoteFile;
use russh_sftp::protocol::{FileAttributes, OpenFlags, StatusCode};
use tokio::io::{
    AsyncRead, AsyncReadExt as _, AsyncSeekExt as _, AsyncWrite, AsyncWriteExt as _, ReadBuf,
};

use crate::client::ConnCore;

/// The buffer of one copy step (several SFTP requests: russh-sftp splits it
/// and keeps them in flight).
const COPY_BUFFER: usize = 256 * 1024;
/// Reads in flight per file. A read asks for as much as the server allows
/// (OpenSSH: 255 KiB), so 8 keep about 2 MiB on the way.
const READS_IN_FLIGHT: usize = 8;
/// Writes in flight per file, 32 KiB each: about 2 MiB, as OpenSSH's
/// `sftp -R 64` (russh-sftp's default of 16 halves an upload over a 50 ms
/// link).
const WRITES_IN_FLIGHT: usize = 64;
/// How long one request may wait for its answer. Requests are answered in
/// order, so a request waits behind the 2 MiB in flight: 60 s still lets a
/// 300 kbit/s link through, for one transfer per session (parallel
/// transfers each take their own session, D46). A dead link ends sooner
/// through the connection's keepalive.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
/// Links resolved at once while listing a folder.
const LINKS_AT_ONCE: usize = 16;

fn session_config() -> russh_sftp::client::Config {
    russh_sftp::client::Config {
        max_concurrent_reads: READS_IN_FLIGHT,
        max_concurrent_writes: WRITES_IN_FLIGHT,
        request_timeout_secs: REQUEST_TIMEOUT.as_secs(),
        ..russh_sftp::client::Config::default()
    }
}

/// The suffix of a file while it is transferred.
pub const PART_SUFFIX: &str = ".part";

/// Why an SFTP operation failed (UI 5: clear errors).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SftpError {
    #[error("no such file or folder")]
    NotFound,
    #[error("permission denied")]
    PermissionDenied,
    /// Any other refusal of the server (SFTP v3 has no own code for a full
    /// disk: it is a failure with the server's message).
    #[error("the server refused: {0}")]
    Failure(String),
    #[error("the connection was lost")]
    ConnectionLost,
    #[error("the server did not answer in time")]
    Timeout,
    /// A local file could not be read or written.
    #[error("local file: {0}")]
    Local(String),
    /// The path is a folder where a file is needed, or the other way round.
    #[error("not a file")]
    NotAFile,
    /// The file changed size while it was copied.
    #[error("the file changed during the transfer")]
    Changed,
}

impl From<&LibError> for SftpError {
    fn from(error: &LibError) -> Self {
        match error {
            LibError::Status(status) => match status.status_code {
                StatusCode::NoSuchFile => SftpError::NotFound,
                StatusCode::PermissionDenied => SftpError::PermissionDenied,
                StatusCode::NoConnection | StatusCode::ConnectionLost => SftpError::ConnectionLost,
                _ => SftpError::Failure(status.error_message.clone()),
            },
            LibError::Timeout => SftpError::Timeout,
            LibError::IO(_) => SftpError::ConnectionLost,
            // The session's channel is gone (russh-sftp's words for it).
            LibError::UnexpectedBehavior(message)
                if ["closed", "dropped", "SendError"]
                    .iter()
                    .any(|word| message.contains(word)) =>
            {
                SftpError::ConnectionLost
            }
            other => SftpError::Failure(other.to_string()),
        }
    }
}

impl From<LibError> for SftpError {
    fn from(error: LibError) -> Self {
        Self::from(&error)
    }
}

/// An I/O error of a remote file. russh-sftp wraps its own error (a lost
/// channel, a timeout) in the `io::Error`, and a status as
/// `io::Error::other` with the server's message.
fn remote_io(error: std::io::Error) -> SftpError {
    if let Some(inner) = error
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<LibError>())
    {
        return SftpError::from(inner);
    }
    match error.kind() {
        std::io::ErrorKind::NotFound => SftpError::NotFound,
        std::io::ErrorKind::PermissionDenied => SftpError::PermissionDenied,
        std::io::ErrorKind::TimedOut => SftpError::Timeout,
        std::io::ErrorKind::BrokenPipe
        | std::io::ErrorKind::ConnectionAborted
        | std::io::ErrorKind::ConnectionReset
        | std::io::ErrorKind::UnexpectedEof => SftpError::ConnectionLost,
        _ => SftpError::Failure(error.to_string()),
    }
}

fn local_io(error: std::io::Error) -> SftpError {
    SftpError::Local(error.kind().to_string())
}

/// What an entry is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EntryKind {
    File,
    Dir,
    /// A symbolic link: its target (when it can be read) and whether the
    /// target is a folder.
    Symlink {
        target: Option<String>,
        to_dir: bool,
    },
    Other,
}

/// One entry of a remote folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteEntry {
    pub name: String,
    pub kind: EntryKind,
    pub size: u64,
    /// Modification time, Unix seconds.
    pub modified: Option<u64>,
    /// Permission bits (`0o7777`).
    pub permissions: Option<u32>,
}

/// Recursive operations may only consume a real, immediate child.
fn checked_child(dir: &str, name: &str) -> Result<String, SftpError> {
    if name.is_empty() || matches!(name, "." | "..") || name.contains(['/', '\0']) {
        return Err(SftpError::NotAFile);
    }
    Ok(join(dir, name))
}

/// `dir` and `name` joined with `/` (remote paths are POSIX).
pub fn join(dir: &str, name: &str) -> String {
    match dir {
        "" => name.to_owned(),
        _ if dir.ends_with('/') => format!("{dir}{name}"),
        _ => format!("{dir}/{name}"),
    }
}

/// `path` without trailing slashes (`/` stays): `lstat("link/")` would
/// follow the link.
fn trimmed(path: &str) -> &str {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() && path.starts_with('/') {
        "/"
    } else {
        trimmed
    }
}

/// The local path of a file being downloaded to `path`.
pub fn local_part(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(PART_SUFFIX);
    path.with_file_name(name)
}

fn kind_of(attrs: &FileAttributes) -> EntryKind {
    let file_type = attrs.file_type();
    if file_type.is_symlink() {
        EntryKind::Symlink {
            target: None,
            to_dir: false,
        }
    } else if file_type.is_dir() {
        EntryKind::Dir
    } else if file_type.is_file() {
        EntryKind::File
    } else {
        EntryKind::Other
    }
}

fn entry(name: String, attrs: &FileAttributes) -> RemoteEntry {
    RemoteEntry {
        name,
        kind: kind_of(attrs),
        size: attrs.size.unwrap_or(0),
        modified: attrs.mtime.map(u64::from),
        permissions: attrs.permissions.map(|mode| mode & 0o7777),
    }
}

/// Copies `source` into `target` from `done` bytes on, reporting the bytes
/// done after each step.
async fn copy<R, W>(
    source: &mut R,
    target: &mut W,
    (mut done, mut sha): (u64, Option<Sha256>),
    options: &CopyOptions,
    progress: &mut (dyn FnMut(u64) + Send),
    read_error: &(dyn Fn(std::io::Error) -> SftpError + Sync),
    write_error: &(dyn Fn(std::io::Error) -> SftpError + Sync),
) -> Result<(u64, Option<[u8; 32]>), SftpError>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut buffer = vec![0u8; COPY_BUFFER];
    loop {
        let started = std::time::Instant::now();
        let size = options.block_size(buffer.len());
        let read = source.read(&mut buffer[..size]).await.map_err(read_error)?;
        if read == 0 {
            break;
        }
        if let Some(sha) = &mut sha {
            sha.update(&buffer[..read]);
        }
        target
            .write_all(&buffer[..read])
            .await
            .map_err(write_error)?;
        options.throttle(read, started).await;
        done += read as u64;
        progress(done);
    }
    target.flush().await.map_err(write_error)?;
    let digest = sha.map(|sha| sha.finalize().into());
    if options.identity.is_some() && options.identity != digest {
        return Err(SftpError::Changed);
    }
    Ok((done, digest))
}

/// Compare every byte, using bounded memory and tolerating short reads.
async fn same_prefix(
    local: &mut (impl AsyncRead + Unpin),
    remote: &mut (impl AsyncRead + Unpin),
    mut remaining: u64,
    sha: &mut Option<Sha256>,
    options: &CopyOptions,
) -> Result<bool, SftpError> {
    let mut a = vec![0; COPY_BUFFER];
    let mut b = vec![0; COPY_BUFFER];
    while remaining > 0 {
        let started = std::time::Instant::now();
        let n = options.block_size(remaining.min(COPY_BUFFER as u64) as usize);
        local.read_exact(&mut a[..n]).await.map_err(local_io)?;
        remote.read_exact(&mut b[..n]).await.map_err(remote_io)?;
        options.throttle(n, started).await;
        if a[..n] != b[..n] {
            return Ok(false);
        }
        if let Some(sha) = sha {
            sha.update(&a[..n]);
        }
        remaining -= n as u64;
    }
    Ok(true)
}

fn resume_offset(matches: bool, offset: u64, options: &CopyOptions) -> Result<u64, SftpError> {
    if matches {
        Ok(offset)
    } else if options.private_part() {
        // The user must decide what to do. Never truncate a queued partial.
        Err(SftpError::Changed)
    } else {
        Ok(0)
    }
}

/// The channel of a session, watched for its end: the server's side ends
/// (its `sftp-server` exited, the channel was closed) while the connection
/// stays, and russh-sftp then fails every request at once without saying
/// so anywhere else.
struct Watched<S> {
    inner: S,
    ended: Arc<AtomicBool>,
}

// russh-sftp also ends a session on a protocol error (a packet over the
// length limit, one it cannot parse, an unexpected type): its loops stop
// and drop the stream without an end of stream or an I/O error being seen
// here. The stream is dropped only once both loops have ended, so its drop
// marks the end too (review finding; a server can cause it with one bad
// packet).
impl<S> Drop for Watched<S> {
    fn drop(&mut self) {
        self.ended.store(true, Ordering::SeqCst);
    }
}

impl<S> Watched<S> {
    fn mark<T>(&self, poll: &Poll<std::io::Result<T>>) {
        if matches!(poll, Poll::Ready(Err(_))) {
            self.ended.store(true, Ordering::SeqCst);
        }
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for Watched<S> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let this = self.get_mut();
        let before = buf.filled().len();
        let poll = Pin::new(&mut this.inner).poll_read(cx, buf);
        // Nothing read into room for something: the end of the stream.
        if matches!(poll, Poll::Ready(Ok(())))
            && buf.filled().len() == before
            && buf.remaining() > 0
        {
            this.ended.store(true, Ordering::SeqCst);
        }
        this.mark(&poll);
        poll
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Watched<S> {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        let this = self.get_mut();
        let poll = Pin::new(&mut this.inner).poll_write(cx, buf);
        this.mark(&poll);
        poll
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        let this = self.get_mut();
        let poll = Pin::new(&mut this.inner).poll_flush(cx);
        this.mark(&poll);
        poll
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        let this = self.get_mut();
        let poll = Pin::new(&mut this.inner).poll_shutdown(cx);
        this.mark(&poll);
        poll
    }
}

/// Once a two-rename replacement starts, a cancelled caller must not
/// interrupt its commit or rollback. Session close waits for the same
/// gate before sending EOF. The server may still disconnect at any time.
#[derive(Clone, Default)]
struct PublicationGate(Arc<tokio::sync::Mutex<()>>);

impl PublicationGate {
    async fn run<T, E>(
        &self,
        publish: impl Future<Output = Result<T, E>> + Send + 'static,
    ) -> Result<T, E>
    where
        T: Send + 'static,
        E: From<SftpError> + Send + 'static,
    {
        let guard = self.0.clone().lock_owned().await;
        // Dropping a Tokio JoinHandle detaches the task, including its
        // guard. There is no yield between taking the guard and spawning.
        tokio::spawn(async move {
            let _guard = guard;
            publish.await
        })
        .await
        .map_err(|_| SftpError::ConnectionLost)?
    }
}

/// An SFTP session on one channel of a [`crate::Connection`].
pub struct Sftp {
    session: Arc<SftpSession>,
    publications: PublicationGate,
    /// The connection: kept alive while the session is open, and asked
    /// whether it is gone when a request fails.
    link: Arc<ConnCore>,
    /// Set once the session's channel has ended ([`Watched`]).
    ended: Arc<AtomicBool>,
}

/// A separate channel for a cancellable directory walk. Dropping the
/// reader also releases any in-flight directory handle on the server.
pub struct DirectoryReader {
    session: russh_sftp::client::RawSftpSession,
    _link: Arc<ConnCore>,
}

impl std::fmt::Debug for DirectoryReader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DirectoryReader").finish_non_exhaustive()
    }
}

impl DirectoryReader {
    /// Stream one directory a packet at a time. Never resolve a link.
    /// Return false from the visitor to stop reading and close the handle.
    pub async fn visit(
        &mut self,
        path: &str,
        mut visitor: impl FnMut(RemoteEntry) -> bool + Send,
    ) -> Result<(), SftpError> {
        let path = trimmed(path);
        if !self.session.lstat(path).await?.attrs.file_type().is_dir() {
            return Err(SftpError::NotAFile);
        }
        let handle = self.session.opendir(path).await?.handle;
        let mut dots = 0;
        let result = 'pages: loop {
            let page = match self.session.readdir(handle.as_str()).await {
                Ok(page) if page.files.is_empty() => break Err(SftpError::NotAFile),
                Ok(page) => page,
                Err(LibError::Status(status)) if status.status_code == StatusCode::Eof => {
                    break Ok(());
                }
                Err(error) => break Err(error.into()),
            };
            for file in page.files {
                if matches!(file.filename.as_str(), "." | "..") {
                    dots += 1;
                    if dots > 2 {
                        break 'pages Err(SftpError::NotAFile);
                    }
                    continue;
                }
                if !visitor(entry(file.filename, &file.attrs)) {
                    break 'pages Ok(());
                }
            }
        };
        let closed = self.session.close(handle).await;
        result?;
        closed?;
        Ok(())
    }
}

impl std::fmt::Debug for Sftp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sftp").finish_non_exhaustive()
    }
}

impl Sftp {
    /// Use the authenticated connection of this panel without sharing the
    /// directory walk's cancellation or buffering with normal transfers.
    pub async fn directory_reader(&self) -> Result<DirectoryReader, SftpError> {
        // An aborted search must not drop a raw SSH channel before it
        // acquires ChannelStream's close-on-drop guard. Let the bounded
        // handshake finish independently, even when its waiter is gone.
        let link = self.link.clone();
        let stream =
            tokio::spawn(async move { link.open_sftp_channel().await.map(|c| c.into_stream()) })
                .await
                .map_err(|_| SftpError::ConnectionLost)?
                .map_err(|error| match error.kind {
                    crate::FailureKind::Timeout => SftpError::Timeout,
                    crate::FailureKind::Disconnected => SftpError::ConnectionLost,
                    _ => SftpError::Failure(error.to_string()),
                })?;
        let session = russh_sftp::client::RawSftpSession::new_with_config(stream, session_config());
        session.init().await?;
        Ok(DirectoryReader {
            session,
            _link: self.link.clone(),
        })
    }

    /// Keep the exact session (including its serialization gate) alive
    /// for the whole commit, even if the UI drops its caller.
    fn for_publication(&self) -> Self {
        Self {
            session: self.session.clone(),
            publications: self.publications.clone(),
            link: self.link.clone(),
            ended: self.ended.clone(),
        }
    }

    pub(crate) async fn start<S>(stream: S, link: Arc<ConnCore>) -> Result<Self, SftpError>
    where
        S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let ended = Arc::new(AtomicBool::new(false));
        let stream = Watched {
            inner: stream,
            ended: Arc::clone(&ended),
        };
        let session = SftpSession::new_with_config(stream, session_config()).await?;
        Ok(Self {
            session: Arc::new(session),
            publications: PublicationGate::default(),
            link,
            ended,
        })
    }

    /// The error of a failed request: `ConnectionLost` once the connection
    /// or the session's channel is gone, whatever the library says.
    fn fail(&self, error: LibError) -> SftpError {
        if self.is_closed() {
            SftpError::ConnectionLost
        } else {
            error.into()
        }
    }

    fn fail_io(&self, error: std::io::Error) -> SftpError {
        if self.is_closed() {
            SftpError::ConnectionLost
        } else {
            remote_io(error)
        }
    }

    /// The absolute form of `path` on the server (`.` is the home folder).
    pub async fn canonicalize(&self, path: &str) -> Result<String, SftpError> {
        self.session
            .canonicalize(path)
            .await
            .map_err(|error| self.fail(error))
    }

    /// The entry at `path` (a symbolic link as a link).
    pub async fn stat(&self, path: &str) -> Result<RemoteEntry, SftpError> {
        let path = trimmed(path);
        let attrs = self
            .session
            .symlink_metadata(path)
            .await
            .map_err(|error| self.fail(error))?;
        let name = path.rsplit('/').next().unwrap_or(path).to_owned();
        let mut found = entry(name, &attrs);
        self.describe_link(path, &mut found).await;
        Ok(found)
    }

    /// The entry `path` points to (a symbolic link followed).
    pub async fn stat_target(&self, path: &str) -> Result<RemoteEntry, SftpError> {
        let path = trimmed(path);
        let attrs = self
            .session
            .metadata(path)
            .await
            .map_err(|error| self.fail(error))?;
        let name = path.rsplit('/').next().unwrap_or(path).to_owned();
        Ok(entry(name, &attrs))
    }

    async fn describe_link(&self, path: &str, found: &mut RemoteEntry) {
        if let EntryKind::Symlink { target, to_dir } = &mut found.kind {
            *target = self.session.read_link(path).await.ok();
            *to_dir = self
                .session
                .metadata(path)
                .await
                .is_ok_and(|attrs| attrs.file_type().is_dir());
        }
    }

    /// The entries of the folder `path`, `.` and `..` left out. The links
    /// among them are resolved [`LINKS_AT_ONCE`] at a time.
    pub async fn list(&self, path: &str) -> Result<Vec<RemoteEntry>, SftpError> {
        let path = trimmed(path);
        let mut out = Vec::new();
        for item in self
            .session
            .read_dir(path)
            .await
            .map_err(|error| self.fail(error))?
        {
            let name = item.file_name();
            if name == "." || name == ".." {
                continue;
            }
            out.push(entry(name, &item.metadata()));
        }
        let links: Vec<usize> = out
            .iter()
            .enumerate()
            .filter(|(_, found)| matches!(found.kind, EntryKind::Symlink { .. }))
            .map(|(at, _)| at)
            .collect();
        for batch in links.chunks(LINKS_AT_ONCE) {
            let resolved = futures::future::join_all(batch.iter().map(|at| {
                let mut found = out[*at].clone();
                async move {
                    self.describe_link(&join(path, &found.name), &mut found)
                        .await;
                    found.kind
                }
            }))
            .await;
            for (at, kind) in batch.iter().zip(resolved) {
                out[*at].kind = kind;
            }
        }
        Ok(out)
    }

    pub async fn create_dir(&self, path: &str) -> Result<(), SftpError> {
        self.session
            .create_dir(path)
            .await
            .map_err(|error| self.fail(error))
    }

    pub async fn remove_file(&self, path: &str) -> Result<(), SftpError> {
        self.session
            .remove_file(path)
            .await
            .map_err(|error| self.fail(error))
    }

    pub async fn remove_dir(&self, path: &str) -> Result<(), SftpError> {
        self.session
            .remove_dir(path)
            .await
            .map_err(|error| self.fail(error))
    }

    pub async fn rename(&self, from: &str, to: &str) -> Result<(), SftpError> {
        self.session
            .rename(from, to)
            .await
            .map_err(|error| self.fail(error))
    }

    /// Sets the permission bits of `path` (Edit Permissions, UI 5.4).
    pub async fn set_permissions(&self, path: &str, mode: u32) -> Result<(), SftpError> {
        let attrs = FileAttributes {
            permissions: Some(mode & 0o7777),
            ..FileAttributes::empty()
        };
        self.session
            .set_metadata(path, attrs)
            .await
            .map_err(|error| self.fail(error))
    }

    /// Edit only rwx. Special bits belong to this particular object,
    /// never to the first item in a multi-selection or its parent.
    pub async fn set_access_mode(&self, path: &str, mode: u32) -> Result<(), SftpError> {
        let path = trimmed(path);
        let attrs = self
            .session
            .symlink_metadata(path)
            .await
            .map_err(|e| self.fail(e))?;
        let kind = attrs.file_type();
        if !kind.is_file() && !kind.is_dir() {
            return Err(SftpError::NotAFile);
        }
        let current = attrs.permissions.ok_or(SftpError::PermissionDenied)?;
        self.set_permissions(path, (mode & 0o777) | (current & 0o7000))
            .await
    }

    /// Edit Permissions with "apply recursively" (UI 5.4). Apply the
    /// directory's rwx last, while its descendants are still accessible.
    /// Never traverse a symlink, including one selected as a root.
    pub async fn set_permissions_tree(&self, path: &str, mode: u32) -> Result<usize, SftpError> {
        let path = trimmed(path);
        if !self.is_real_dir(path).await? {
            self.set_access_mode(path, mode).await?;
            return Ok(1);
        }
        let mut changed = 0;
        let mut stack = vec![(path.to_owned(), false)];
        while let Some((dir, visited)) = stack.pop() {
            if visited {
                self.set_access_mode(&dir, mode).await?;
                changed += 1;
                continue;
            }
            if !self.is_real_dir(&dir).await? {
                return Err(SftpError::Changed);
            }
            stack.push((dir.clone(), true));
            let items = self
                .session
                .read_dir(dir.as_str())
                .await
                .map_err(|error| self.fail(error))?;
            for item in items {
                let name = item.file_name();
                if name == "." || name == ".." || item.file_type().is_symlink() {
                    continue;
                }
                let child = checked_child(&dir, &name)?;
                if item.file_type().is_dir() {
                    stack.push((child, false));
                } else if item.file_type().is_file() {
                    self.set_access_mode(&child, mode).await?;
                    changed += 1;
                }
            }
        }
        Ok(changed)
    }

    /// Whether `path` is a folder and not a link, by its own lstat.
    async fn is_real_dir(&self, path: &str) -> Result<bool, SftpError> {
        let attrs = self
            .session
            .symlink_metadata(path)
            .await
            .map_err(|error| self.fail(error))?;
        let file_type = attrs.file_type();
        Ok(file_type.is_dir() && !file_type.is_symlink())
    }

    /// Removes `path` and, for a folder, everything in it; returns how many
    /// entries were removed. A symbolic link is removed itself: what it
    /// points to is never entered or removed. Each folder is checked with
    /// its own lstat before it is entered, so a server whose listing
    /// reports what a link points to cannot lead the delete through it.
    pub async fn remove_tree(&self, path: &str) -> Result<usize, SftpError> {
        let path = trimmed(path);
        if !self.is_real_dir(path).await? {
            self.remove_file(path).await?;
            return Ok(1);
        }
        let mut removed = 0;
        // (folder, its entries removed already)
        let mut stack = vec![(path.to_owned(), false)];
        while let Some((dir, emptied)) = stack.pop() {
            if emptied {
                self.remove_dir(&dir).await?;
                removed += 1;
                continue;
            }
            stack.push((dir.clone(), true));
            let items = self
                .session
                .read_dir(dir.as_str())
                .await
                .map_err(|error| self.fail(error))?;
            for item in items {
                let name = item.file_name();
                if name == "." || name == ".." {
                    continue;
                }
                let child = checked_child(&dir, &name)?;
                if item.file_type().is_dir() && self.is_real_dir(&child).await? {
                    stack.push((child, false));
                } else {
                    self.remove_file(&child).await?;
                    removed += 1;
                }
            }
        }
        Ok(removed)
    }

    /// What a delete of `path` would remove, for the confirmation of UI
    /// 5.4 ("N files"): (files and links, folders), `path` included. Links
    /// are counted, never entered.
    pub async fn count_tree(&self, path: &str) -> Result<(usize, usize), SftpError> {
        let path = trimmed(path);
        if !self.is_real_dir(path).await? {
            return Ok((1, 0));
        }
        let (mut files, mut folders) = (0, 0);
        let mut stack = vec![path.to_owned()];
        while let Some(dir) = stack.pop() {
            folders += 1;
            let items = self
                .session
                .read_dir(dir.as_str())
                .await
                .map_err(|error| self.fail(error))?;
            for item in items {
                let name = item.file_name();
                if name == "." || name == ".." {
                    continue;
                }
                let child = checked_child(&dir, &name)?;
                if item.file_type().is_dir() && self.is_real_dir(&child).await? {
                    stack.push(child);
                } else {
                    files += 1;
                }
            }
        }
        Ok((files, folders))
    }

    /// Identity of this channel's authenticated server, independent of
    /// subsequent edits to known hosts.
    pub fn server_fingerprint(&self) -> Option<String> {
        self.link.accepted_fingerprint()
    }

    /// The permission bits of `path`, when it exists.
    pub(crate) async fn mode_of(&self, path: &str) -> Option<u32> {
        self.session
            .metadata(path)
            .await
            .ok()
            .and_then(|attrs| attrs.permissions)
            .map(|mode| mode & 0o7777)
    }

    /// Sets `mode` on an open file (fchmod: the server's umask and the
    /// mode of an older `.part` do not apply). Best effort.
    async fn set_mode(file: &RemoteFile, mode: Option<u32>) {
        if let Some(mode) = mode {
            let attrs = FileAttributes {
                permissions: Some(mode),
                ..FileAttributes::empty()
            };
            let _ = file.set_metadata(attrs).await;
        }
    }

    /// Downloads `remote` to `local` through `local.part`; with `resume` a
    /// `.part` that is there is continued when the entire prefix matches.
    /// Returns the size.
    pub async fn download(
        &self,
        remote: &str,
        local: &Path,
        resume: bool,
        progress: &mut (dyn FnMut(u64) + Send),
    ) -> Result<u64, SftpError> {
        self.download_with(remote, local, resume, &CopyOptions::legacy(), progress)
            .await
    }

    pub async fn download_with(
        &self,
        remote: &str,
        local: &Path,
        resume: bool,
        options: &CopyOptions,
        progress: &mut (dyn FnMut(u64) + Send),
    ) -> Result<u64, SftpError> {
        let attrs = self
            .session
            .metadata(remote)
            .await
            .map_err(|error| self.fail(error))?;
        if !attrs.file_type().is_file() {
            return Err(SftpError::NotAFile);
        }
        let size = attrs.size;
        let part = options.local_part(local);
        let previous = match tokio::fs::symlink_metadata(&part).await {
            Ok(meta) if meta.is_file() && (!options.private_part() || resume) => Some(meta.len()),
            Ok(_) => return Err(SftpError::NotAFile),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(local_io(error)),
        };
        let mut sha = options.private_part().then(Sha256::new);
        let mut offset = if resume { previous.unwrap_or(0) } else { 0 };
        let mut source = self.open_read(remote).await?;
        if size.is_some_and(|size| offset > size) {
            offset = resume_offset(false, offset, options)?;
        }
        if offset > 0 {
            let mut file = tokio::fs::File::open(&part).await.map_err(local_io)?;
            let matches = same_prefix(&mut file, &mut source, offset, &mut sha, options).await?;
            offset = resume_offset(matches, offset, options)?;
            if offset == 0 {
                source
                    .seek(SeekFrom::Start(0))
                    .await
                    .map_err(|error| self.fail_io(error))?;
            }
        }
        // Written at `offset`, not appended: whatever lies past it (a write
        // of the cut transfer that landed late) is cut off first.
        let mut target = tokio::fs::OpenOptions::new()
            .create_new(previous.is_none())
            .write(true)
            .truncate(false)
            .open(&part)
            .await
            .map_err(local_io)?;
        if options.private_part() {
            if target.metadata().await.map_err(local_io)?.len() != offset {
                return Err(SftpError::Changed);
            }
        } else {
            target.set_len(offset).await.map_err(local_io)?;
        }
        target
            .seek(SeekFrom::Start(offset))
            .await
            .map_err(local_io)?;
        progress(offset);
        let copied = copy(
            &mut source,
            &mut target,
            (offset, sha),
            options,
            progress,
            &|error| self.fail_io(error),
            &local_io,
        )
        .await;
        // What was copied is on disk before any error is reported, so a
        // resume measures the .part right.
        let _ = target.flush().await;
        let (done, digest) = copied?;
        target.sync_all().await.map_err(local_io)?;
        drop(target);
        let _ = source.shutdown().await;
        let written = tokio::fs::symlink_metadata(&part).await.map_err(local_io)?;
        if !written.is_file() || written.len() != done || size.is_some_and(|size| size != done) {
            return Err(SftpError::Changed);
        }
        if let Some(mtime) = attrs.mtime
            && let Ok(file) = std::fs::OpenOptions::new().write(true).open(&part)
        {
            // Best effort: the content is what counts.
            let _ = file.set_modified(UNIX_EPOCH + Duration::from_secs(u64::from(mtime)));
        }
        let current = self
            .session
            .metadata(remote)
            .await
            .map_err(|error| self.fail(error))?;
        if current.mtime != attrs.mtime || current.size != attrs.size {
            return Err(SftpError::Changed);
        }
        // The stream hash alone cannot detect another writer modifying
        // already verified bytes in the scratch file during this transfer.
        if let Some(digest) = digest
            && crate::transfer::local_identity(&part, done, options).await? != digest
        {
            return Err(SftpError::Changed);
        }
        options.publish_local(&part, local).await?;
        Ok(done)
    }

    /// Uploads `local` to `remote` through `remote.part`; with `resume` a
    /// `.part` that is there is continued when the entire prefix matches. An
    /// existing `remote` is replaced once the upload is complete and keeps
    /// its permissions. Returns the size.
    pub async fn upload(
        &self,
        local: &Path,
        remote: &str,
        resume: bool,
        progress: &mut (dyn FnMut(u64) + Send),
    ) -> Result<u64, SftpError> {
        self.upload_with(local, remote, resume, &CopyOptions::legacy(), progress)
            .await
    }

    pub async fn upload_with(
        &self,
        local: &Path,
        remote: &str,
        resume: bool,
        options: &CopyOptions,
        progress: &mut (dyn FnMut(u64) + Send),
    ) -> Result<u64, SftpError> {
        let mut source = tokio::fs::File::open(local).await.map_err(local_io)?;
        let meta = source.metadata().await.map_err(local_io)?;
        if !meta.is_file() {
            return Err(SftpError::NotAFile);
        }
        let size = meta.len();
        let part = options.remote_part(remote);
        if resume && options.private_part() {
            self.check_backup(&options.remote_backup(remote)).await?;
        }
        let previous = match self.session.symlink_metadata(part.as_str()).await {
            Ok(attrs) if attrs.file_type().is_file() && (!options.private_part() || resume) => {
                attrs.size
            }
            Ok(_) => return Err(SftpError::NotAFile),
            Err(error) if matches!(SftpError::from(&error), SftpError::NotFound) => None,
            Err(error) => return Err(self.fail(error)),
        };
        let mut sha = options.private_part().then(Sha256::new);
        let mut offset = if resume { previous.unwrap_or(0) } else { 0 };
        if offset > size {
            offset = resume_offset(false, offset, options)?;
        }
        if offset > 0 {
            let mut file = self.open_read(&part).await?;
            let matches = same_prefix(&mut source, &mut file, offset, &mut sha, options).await?;
            let _ = file.shutdown().await;
            offset = resume_offset(matches, offset, options)?;
        }
        // A file that is replaced keeps its permissions, from its .part on
        // (an edited 0600 file never sits there as 0644).
        let mode = self.mode_of(remote).await;
        let flags = if offset > 0 || (options.private_part() && previous.is_some()) {
            OpenFlags::WRITE
        } else if previous.is_none() {
            OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::EXCLUDE
        } else {
            OpenFlags::WRITE | OpenFlags::TRUNCATE
        };
        let attrs = FileAttributes {
            permissions: mode,
            ..FileAttributes::empty()
        };
        let mut target = self
            .session
            .open_with_flags_and_attributes(part.as_str(), flags, attrs)
            .await
            .map_err(|error| self.fail(error))?;
        // On the handle too: CREATE applies the umask, and an existing .part
        // keeps its own mode.
        Self::set_mode(&target, mode).await;
        if offset > 0 {
            target
                .seek(SeekFrom::Start(offset))
                .await
                .map_err(|error| self.fail_io(error))?;
        }
        source
            .seek(SeekFrom::Start(offset))
            .await
            .map_err(local_io)?;
        progress(offset);
        let (done, digest) = copy(
            &mut source,
            &mut target,
            (offset, sha),
            options,
            progress,
            &local_io,
            &|error| self.fail_io(error),
        )
        .await?;
        target
            .shutdown()
            .await
            .map_err(|error| self.fail_io(error))?;
        drop(target);
        if done != size {
            return Err(SftpError::Changed);
        }
        if options.private_part() {
            let written = self.stat(&part).await?;
            if written.kind != EntryKind::File || written.size != done {
                return Err(SftpError::Changed);
            }
        }
        if let Ok(modified) = meta.modified()
            && let Ok(since) = modified.duration_since(UNIX_EPOCH)
            && let Ok(seconds) = u32::try_from(since.as_secs())
        {
            let attrs = FileAttributes {
                atime: Some(seconds),
                mtime: Some(seconds),
                ..FileAttributes::empty()
            };
            // Best effort: a server may refuse SETSTAT (sftp-server -P).
            let _ = self.session.set_metadata(part.as_str(), attrs).await;
        }
        let current = source.metadata().await.map_err(local_io)?;
        if current.len() != meta.len() || current.modified().ok() != meta.modified().ok() {
            return Err(SftpError::Changed);
        }
        if let Some(digest) = digest
            && crate::transfer::remote_identity(self, &part, done, options).await? != digest
        {
            return Err(SftpError::Changed);
        }
        options.publish_remote(self, &part, remote).await?;
        Ok(done)
    }

    /// Renames the complete `part` to `target`. SFTP v3 does not rename
    /// over a file: when the server refuses and `target` is there, `target`
    /// is first renamed aside, then the part takes its name, then the old
    /// one is removed; if the part cannot take the name, the old one gets
    /// it back. Any other error (a timeout, a lost connection) is returned
    /// as it is: nothing is removed on a guess.
    async fn replace(
        &self,
        part: &str,
        target: &str,
        options: &CopyOptions,
    ) -> Result<(), SftpError> {
        let aside = options.remote_backup(target);
        self.check_backup(&aside).await?;
        options.check_remote(self, target).await?;
        options.begin_publication()?;
        let refused = match self.session.rename(part, target).await {
            Ok(()) => return Ok(()),
            Err(LibError::Status(status)) if status.status_code == StatusCode::Failure => status,
            Err(error) => return Err(self.fail(error)),
        };
        let part_there = self.session.symlink_metadata(part).await.is_ok();
        let target_type = self
            .session
            .symlink_metadata(target)
            .await
            .ok()
            .map(|attrs| attrs.file_type());
        match target_type {
            // A folder (or a device) of that name is never moved aside.
            Some(kind) if !kind.is_file() && !kind.is_symlink() => {
                return Err(SftpError::NotAFile);
            }
            Some(_) if part_there => {}
            _ => return Err(SftpError::Failure(refused.error_message)),
        }
        options.check_remote(self, target).await?;
        let recovery = || SftpError::Failure(format!("check the previous version at {aside}"));
        if let Err(error) = self.rename(target, &aside).await {
            return Err(match error {
                SftpError::ConnectionLost | SftpError::Timeout => recovery(),
                error => error,
            });
        }
        if let Err(error) = self.rename(part, target).await {
            // Never roll back over a new target or on an ambiguous error.
            if matches!(self.session.symlink_metadata(target).await,
                Err(ref e) if SftpError::from(e) == SftpError::NotFound)
                && self.rename(&aside, target).await.is_ok()
            {
                return Err(error);
            }
            return Err(recovery());
        }
        self.remove_file(&aside).await.map_err(|_| recovery())
    }

    pub(crate) async fn check_backup(&self, aside: &str) -> Result<(), SftpError> {
        match self.session.symlink_metadata(aside).await {
            Err(error) if SftpError::from(&error) == SftpError::NotFound => Ok(()),
            Err(error) => Err(self.fail(error)),
            Ok(_) => Err(SftpError::Failure(format!(
                "check the previous version at {aside}"
            ))),
        }
    }

    /// The file `path` open for reading (pipelined reads).
    pub(crate) async fn open_read(&self, path: &str) -> Result<RemoteFile, SftpError> {
        self.session
            .open(path)
            .await
            .map_err(|error| self.fail(error))
    }

    /// The file `path` created or emptied for writing (pipelined writes),
    /// with `mode` set on it when given.
    pub(crate) async fn open_write(
        &self,
        path: &str,
        mode: Option<u32>,
        exclusive: bool,
    ) -> Result<RemoteFile, SftpError> {
        let flags = OpenFlags::WRITE
            | OpenFlags::CREATE
            | if exclusive {
                OpenFlags::EXCLUDE
            } else {
                OpenFlags::TRUNCATE
            };
        let file = self
            .session
            .open_with_flags(path, flags)
            .await
            .map_err(|error| self.fail(error))?;
        Self::set_mode(&file, mode).await;
        Ok(file)
    }

    /// A remote file error as this session sees it.
    pub(crate) fn file_error(&self, error: std::io::Error) -> SftpError {
        self.fail_io(error)
    }

    /// Whether the connection under this session, or the session's own
    /// channel, is gone (a request would fail with `ConnectionLost`). The
    /// channel ends alone when the server's SFTP process exits.
    pub fn is_closed(&self) -> bool {
        self.ended.load(Ordering::SeqCst) || self.link.is_closed()
    }

    /// Ends the session (the channel closes; the connection stays).
    pub async fn close(&self) {
        let _guard = self.publications.0.lock().await;
        let _ = self.session.close().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn cancellation_after_moving_the_original_still_completes_publication_before_close() {
        use tokio::sync::oneshot;
        let gate = Arc::new(PublicationGate::default());
        let (moved, wait_moved) = oneshot::channel();
        let (resume, wait_resume) = oneshot::channel();
        let published = Arc::new(AtomicBool::new(false));
        let worker = tokio::spawn({
            let gate = gate.clone();
            let published = published.clone();
            async move {
                gate.run(async move {
                    moved.send(()).unwrap();
                    wait_resume.await.unwrap();
                    published.store(true, Ordering::SeqCst);
                    Ok::<(), SftpError>(())
                })
                .await
            }
        });
        wait_moved.await.unwrap();
        worker.abort();
        assert!(worker.await.unwrap_err().is_cancelled());
        assert!(gate.0.try_lock().is_err());
        resume.send(()).unwrap();
        let _closing = gate.0.lock().await;
        assert!(published.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn early_damage_refuses_a_queued_resume_even_with_a_matching_tail() {
        let data = vec![1u8; COPY_BUFFER * 2 + 17];
        let mut damaged = data.clone();
        damaged[0] = 9;
        let size = data.len() as u64;
        let options = CopyOptions::queued(Arc::default());
        let matches = same_prefix(
            &mut data.as_slice(),
            &mut damaged.as_slice(),
            size,
            &mut None,
            &options,
        )
        .await
        .unwrap();
        assert!(!matches);
        assert_eq!(
            resume_offset(matches, size, &options),
            Err(SftpError::Changed)
        );
        assert_eq!(resume_offset(matches, size, &CopyOptions::legacy()), Ok(0));
        assert!(
            same_prefix(
                &mut data.as_slice(),
                &mut data.as_slice(),
                size,
                &mut None,
                &options
            )
            .await
            .unwrap()
        );
    }

    #[tokio::test]
    async fn prefix_verification_respects_the_bandwidth_limit() {
        let options = CopyOptions::queued(Arc::new(std::sync::atomic::AtomicU64::new(1024)));
        let data = [1u8; 128];
        let start = std::time::Instant::now();
        assert!(
            same_prefix(
                &mut data.as_slice(),
                &mut data.as_slice(),
                128,
                &mut None,
                &options
            )
            .await
            .unwrap()
        );
        assert!(start.elapsed() >= Duration::from_millis(100));
    }

    #[test]
    fn remote_paths_join_with_one_slash() {
        assert_eq!(join("/home/u", "a"), "/home/u/a");
        assert_eq!(join("/", "a"), "/a");
        assert_eq!(join("", "a"), "a");
        assert_eq!(join("dir/", "a b"), "dir/a b");
        assert_eq!(trimmed("/home/u/link/"), "/home/u/link");
        assert_eq!(trimmed("link//"), "link");
        assert_eq!(trimmed("/"), "/");
        assert_eq!(trimmed("//"), "/");
    }

    /// The channel of a session ends alone (the server's SFTP process
    /// exited): the end of its stream, or an error, marks the session
    /// closed.
    #[tokio::test]
    async fn the_end_of_the_channel_is_seen() {
        let (near, mut far) = tokio::io::duplex(64);
        let ended = Arc::new(AtomicBool::new(false));
        let mut watched = Watched {
            inner: near,
            ended: Arc::clone(&ended),
        };
        far.write_all(b"abc").await.unwrap();
        let mut buf = [0u8; 3];
        watched.read_exact(&mut buf).await.unwrap();
        watched.write_all(b"xyz").await.unwrap();
        assert!(!ended.load(Ordering::SeqCst), "data is not an end");
        drop(far);
        assert_eq!(watched.read(&mut buf).await.unwrap(), 0);
        assert!(ended.load(Ordering::SeqCst), "the end of the stream");

        let (near, far) = tokio::io::duplex(64);
        let ended = Arc::new(AtomicBool::new(false));
        let mut watched = Watched {
            inner: near,
            ended: Arc::clone(&ended),
        };
        drop(far);
        assert!(watched.write_all(b"xyz").await.is_err());
        assert!(ended.load(Ordering::SeqCst), "a write error");

        // russh-sftp stopped on a protocol error: the stream is dropped
        // with no end of stream or error seen through it.
        let (near, _far) = tokio::io::duplex(64);
        let ended = Arc::new(AtomicBool::new(false));
        let watched = Watched {
            inner: near,
            ended: Arc::clone(&ended),
        };
        assert!(!ended.load(Ordering::SeqCst));
        drop(watched);
        assert!(ended.load(Ordering::SeqCst), "the session's loops ended");
    }

    #[test]
    fn a_download_goes_into_a_part_file() {
        let path = Path::new("dir").join("файл.txt");
        assert_eq!(local_part(&path), Path::new("dir").join("файл.txt.part"));
    }

    #[test]
    fn server_statuses_become_clear_errors() {
        let status = |code| {
            LibError::Status(russh_sftp::protocol::Status {
                id: 1,
                status_code: code,
                error_message: "disk full".to_owned(),
                language_tag: "en".to_owned(),
            })
        };
        assert_eq!(
            SftpError::from(status(StatusCode::NoSuchFile)),
            SftpError::NotFound
        );
        assert_eq!(
            SftpError::from(status(StatusCode::PermissionDenied)),
            SftpError::PermissionDenied
        );
        assert_eq!(
            SftpError::from(status(StatusCode::Failure)),
            SftpError::Failure("disk full".to_owned())
        );
        assert_eq!(
            SftpError::from(status(StatusCode::ConnectionLost)),
            SftpError::ConnectionLost
        );
        assert_eq!(SftpError::from(LibError::Timeout), SftpError::Timeout);
        assert_eq!(
            SftpError::from(LibError::UnexpectedBehavior("sender dropped".to_owned())),
            SftpError::ConnectionLost
        );
    }
}
