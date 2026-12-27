//! Small, in-memory SFTP edits. The original is never opened with TRUNCATE.
//! SFTP v3 has no compare-and-swap. Recheck the bytes after renaming aside,
//! keep a recovery file on an ambiguous error, and never retry a lost rename.
use super::{FileAttributes, OpenFlags, RemoteFile, Sftp, SftpError};
use tokio::io::{AsyncReadExt as _, AsyncSeekExt as _, AsyncWriteExt as _};

pub const EDIT_LIMIT: usize = 1024 * 1024;
/// A whole binary preview stays in memory. Text editing keeps its own limit.
pub const BINARY_PREVIEW_LIMIT: usize = 8 * 1024 * 1024;
const PREVIEW_LIMIT: usize = 64 * 1024;

#[derive(Clone, PartialEq, Eq)]
pub struct Document {
    bytes: Vec<u8>,
    size: u64,
    mode: u32,
    uid: u32,
    gid: u32,
    modified: Option<u32>,
}

impl std::fmt::Debug for Document {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Document")
            .field("size", &self.size)
            .finish_non_exhaustive()
    }
}

impl Document {
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
    pub fn truncated(&self) -> bool {
        self.size > self.bytes.len() as u64
    }
    pub fn page_count(&self) -> u64 {
        if self.truncated() {
            self.size.div_ceil(PREVIEW_LIMIT as u64)
        } else {
            1
        }
    }
    pub fn writable(&self) -> bool {
        !self.truncated() && self.mode & 0o7000 == 0 && self.mode & 0o222 != 0
    }
}

#[derive(Debug, thiserror::Error)]
pub enum EditError {
    #[error(transparent)]
    Transport(#[from] SftpError),
    #[error("The server file changed. Your edits have not been applied.")]
    Conflict,
    #[error("Unsupported file attributes or permissions")]
    Attributes,
    #[error("The file is larger than 1 MiB")]
    TooLarge,
    #[error("The preview is larger than 8 MiB")]
    PreviewTooLarge,
    #[error(
        "Could not confirm the save. Check the original and the recovery file {0} in the same folder."
    )]
    Recovery(String),
    #[error("Saved. Remove the old version {0} in this folder when safe.")]
    Backup(String),
}

fn attrs_match(a: &FileAttributes, b: &FileAttributes) -> bool {
    a.size == b.size
        && a.uid == b.uid
        && a.gid == b.gid
        && a.permissions == b.permissions
        && a.mtime == b.mtime
}

impl Sftp {
    /// Exclusive creation even when another client creates the same name.
    pub(crate) async fn private_new(&self, path: &str) -> Result<RemoteFile, SftpError> {
        self.session
            .open_with_flags_and_attributes(
                path,
                OpenFlags::CREATE | OpenFlags::EXCLUDE | OpenFlags::WRITE,
                FileAttributes {
                    permissions: Some(0o600),
                    ..FileAttributes::empty()
                },
            )
            .await
            .map_err(|e| self.fail(e))
    }

    pub async fn create_empty(&self, path: &str) -> Result<(), SftpError> {
        self.private_new(path)
            .await?
            .shutdown()
            .await
            .map_err(|e| self.fail_io(e))
    }

    /// Larger files are previewed without downloading the full file.
    pub async fn read_document(&self, path: &str) -> Result<Document, EditError> {
        self.document_chunk(path, None, 0).await
    }

    /// Read one regular file for an in-memory preview. Check size before
    /// opening it, then check the handle and the actual bytes independently.
    pub async fn read_binary_preview(&self, path: &str) -> Result<Vec<u8>, EditError> {
        let attrs = self
            .session
            .symlink_metadata(path)
            .await
            .map_err(|e| self.fail(e))?;
        if !attrs.file_type().is_file() {
            return Err(SftpError::NotAFile.into());
        }
        let size = attrs.size.ok_or(EditError::Attributes)?;
        if size > BINARY_PREVIEW_LIMIT as u64 {
            return Err(EditError::PreviewTooLarge);
        }
        self.checked_read(path, &attrs, 0, size).await
    }

    /// Preview only. Return up to four bytes of context from the previous
    /// chunk so a UTF-8 scalar or surrogate pair can be reconstructed.
    pub async fn preview_page(
        &self,
        path: &str,
        original: &Document,
        page: u64,
    ) -> Result<Vec<u8>, EditError> {
        if !original.truncated() || page >= original.page_count() {
            return Err(EditError::Attributes);
        }
        Ok(self.document_chunk(path, Some(original), page).await?.bytes)
    }

    async fn document_chunk(
        &self,
        path: &str,
        original: Option<&Document>,
        page: u64,
    ) -> Result<Document, EditError> {
        let attrs = self
            .session
            .symlink_metadata(path)
            .await
            .map_err(|e| self.fail(e))?;
        if !attrs.file_type().is_file() {
            return Err(SftpError::NotAFile.into());
        }
        let (Some(size), Some(uid), Some(gid), Some(mode)) =
            (attrs.size, attrs.uid, attrs.gid, attrs.permissions)
        else {
            return Err(EditError::Attributes);
        };
        if let Some(base) = original
            && (size, uid, gid, mode & 0o7777, attrs.mtime)
                != (base.size, base.uid, base.gid, base.mode, base.modified)
        {
            return Err(EditError::Conflict);
        }
        let offset = (page * PREVIEW_LIMIT as u64).saturating_sub(4);
        let remaining = size - offset;
        let limit = if size > EDIT_LIMIT as u64 {
            remaining.min(PREVIEW_LIMIT as u64 + if page > 0 { 4 } else { 0 })
        } else {
            size
        };
        let bytes = self.checked_read(path, &attrs, offset, limit).await?;
        Ok(Document {
            bytes,
            size,
            mode: mode & 0o7777,
            uid,
            gid,
            modified: attrs.mtime,
        })
    }

    async fn checked_read(
        &self,
        path: &str,
        attrs: &FileAttributes,
        offset: u64,
        limit: u64,
    ) -> Result<Vec<u8>, EditError> {
        let remaining = attrs
            .size
            .and_then(|size| size.checked_sub(offset))
            .ok_or(EditError::Attributes)?;
        let mut file = self.open_read(path).await?;
        let mut bytes = Vec::with_capacity(limit as usize + 1);
        let result = async {
            let opened = file.metadata().await.map_err(|e| self.fail(e))?;
            if !attrs_match(attrs, &opened) {
                return Err(EditError::Conflict);
            }
            if offset > 0 {
                file.seek(std::io::SeekFrom::Start(offset))
                    .await
                    .map_err(|e| self.fail_io(e))?;
            }
            (&mut file)
                .take(limit + 1)
                .read_to_end(&mut bytes)
                .await
                .map_err(|e| self.fail_io(e))?;
            let end = file.metadata().await.map_err(|e| self.fail(e))?;
            if !attrs_match(attrs, &end) || bytes.len() as u64 != remaining.min(limit + 1) {
                return Err(EditError::Conflict);
            }
            bytes.truncate(limit as usize);
            Ok(bytes)
        }
        .await;
        let _ = file.shutdown().await;
        result
    }

    async fn stage_edit(
        &self,
        file: &mut RemoteFile,
        base: &Document,
        bytes: &[u8],
    ) -> Result<(), EditError> {
        let attrs = file.metadata().await.map_err(|e| self.fail(e))?;
        if attrs.uid != Some(base.uid)
            || attrs.gid != Some(base.gid)
            || !matches!(attrs.permissions,Some(p) if p & 0o7077 == 0)
        {
            return Err(EditError::Attributes);
        }
        file.write_all(bytes).await.map_err(|e| self.fail_io(e))?;
        file.flush().await.map_err(|e| self.fail_io(e))?;
        file.set_metadata(FileAttributes {
            permissions: Some(base.mode),
            ..FileAttributes::empty()
        })
        .await
        .map_err(|e| self.fail(e))?;
        Ok(())
    }

    /// Replace a regular file owned by the session user, preserving its
    /// uid/gid and mode. Never replace a symlink, directory or privileged file.
    /// Extended attributes and hard links are outside SFTP v3's guarantees.
    pub async fn save_document(
        &self,
        path: &str,
        base: &Document,
        bytes: &[u8],
    ) -> Result<Document, EditError> {
        self.save_document_with_backup(path, base, bytes, false)
            .await
            .map(|(saved, _)| saved)
    }

    /// Keep a verified previous version beside the destination on explicit
    /// request. Returns its basename only after both versions were verified.
    pub async fn save_document_with_backup(
        &self,
        path: &str,
        base: &Document,
        bytes: &[u8],
        keep_backup: bool,
    ) -> Result<(Document, Option<String>), EditError> {
        if bytes.len() > EDIT_LIMIT {
            return Err(EditError::TooLarge);
        }
        if !base.writable() {
            return Err(EditError::Attributes);
        }
        if &self.read_document(path).await? != base {
            return Err(EditError::Conflict);
        }
        // Check the server's actual write permission, not only the mode bits.
        self.session
            .open_with_flags(path, OpenFlags::WRITE)
            .await
            .map_err(|e| self.fail(e))?
            .shutdown()
            .await
            .map_err(|e| self.fail_io(e))?;
        let prefix = &path[..path.rfind('/').map_or(0, |i| i + 1)];
        let nonce = rand::random::<u128>();
        let stage = format!("{prefix}.shellpp-{nonce:032x}.new");
        let backup = format!(".shellpp-{nonce:032x}.old");
        let aside = format!("{prefix}{backup}");
        let mut file = self.private_new(&stage).await?;
        let prepared = async {
            let written = self.stage_edit(&mut file, base, bytes).await;
            let closed = file.shutdown().await.map_err(|e| self.fail_io(e));
            written?;
            closed?;
            let staged = self.read_document(&stage).await?;
            if staged.bytes != bytes
                || staged.mode != base.mode
                || staged.uid != base.uid
                || staged.gid != base.gid
            {
                return Err(EditError::Attributes);
            }
            if &self.read_document(path).await? != base {
                return Err(EditError::Conflict);
            }
            Ok(staged)
        }
        .await;
        let staged = match prepared {
            Ok(doc) => doc,
            Err(error) => {
                let _ = self.remove_file(&stage).await;
                return Err(error);
            }
        };
        // A close must wait until both renames (or rollback) have finished.
        // Never start a swap using a preflight result from before the wait.
        let channel = self.for_publication();
        let destination = path.to_owned();
        let original = base.clone();
        self.publications.run(async move {
            let path=destination.as_str();
            let base=&original;
            if !matches!(channel.read_document(path).await,Ok(ref current) if current==base)
                || !matches!(channel.read_document(&stage).await,Ok(ref current) if current==&staged) {
                let _ = channel.remove_file(&stage).await;
                return Err(EditError::Conflict);
            }
        if let Err(error) = channel.rename(path, &aside).await {
            let _ = channel.remove_file(&stage).await;
            return Err(match error {
                SftpError::ConnectionLost | SftpError::Timeout => EditError::Recovery(backup),
                other => other.into(),
            });
        }
        let publish = async {
            if &channel.read_document(&aside).await? != base {
                return Err(EditError::Conflict);
            }
            channel.rename(&stage, path).await?;
            Ok::<_, EditError>(())
        }
        .await;
        if let Err(error) = publish {
            if matches!(channel.stat(path).await, Err(SftpError::NotFound))
                && channel.rename(&aside, path).await.is_ok()
            {
                let _ = channel.remove_file(&stage).await;
                return Err(error);
            }
            return Err(EditError::Recovery(backup));
        }
        // The publish may have renamed an altered stage. A writer can
        // also still hold the old inode open after we moved it aside.
        // On any ambiguity retain the old version for manual recovery.
        if !confirmed(
            &staged,
            base,
            channel.read_document(path).await,
            channel.read_document(&aside).await,
        ) {
            return Err(EditError::Recovery(backup));
        }
        if keep_backup {
            return Ok((staged, Some(backup)));
        }
        if channel.remove_file(&aside).await.is_err() {
            return Err(EditError::Backup(backup));
        }
        Ok((staged, None))
        }).await
    }
}

fn confirmed(
    staged: &Document,
    base: &Document,
    published: Result<Document, EditError>,
    previous: Result<Document, EditError>,
) -> bool {
    published.as_ref().is_ok_and(|doc| doc == staged)
        && previous.as_ref().is_ok_and(|doc| doc == base)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retain_recovery_copy_when_either_name_changes_after_publication() {
        let base = Document {
            bytes: vec![0],
            size: 1,
            mode: 0o600,
            uid: 1,
            gid: 1,
            modified: Some(10),
        };
        let staged = Document {
            bytes: vec![1],
            ..base.clone()
        };
        let altered = Document {
            bytes: vec![2],
            ..base.clone()
        };
        assert!(confirmed(
            &staged,
            &base,
            Ok(staged.clone()),
            Ok(base.clone())
        ));
        assert!(!confirmed(
            &staged,
            &base,
            Ok(altered.clone()),
            Ok(base.clone())
        ));
        assert!(!confirmed(&staged, &base, Ok(staged.clone()), Ok(altered)));
        assert!(!confirmed(
            &staged,
            &base,
            Ok(staged.clone()),
            Err(EditError::Conflict)
        ));
    }
}
