//! Options for a single queue item. Reuse its random scratch name on
//! Resume, but never borrow another item's partial file.
use super::{PART_SUFFIX, Sftp, SftpError, local_io};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::time::{Duration, Instant};

#[derive(Default, Debug)]
struct Counts {
    files: AtomicU64,
    completed: AtomicU64,
    bytes: AtomicU64,
}

// Both bits are sticky for one attempt, including any children of a
// folder. The first atomic operation determines whether Stop can still
// promise that no destination was published.
const STOPPED: u8 = 1;
const PUBLISHING: u8 = 2;

#[derive(Clone, Debug)]
pub struct CopyOptions {
    nonce: Option<u128>,
    tree_nonce: Option<u128>,
    replace: bool,
    duplicate: bool,
    resume_tree: bool,
    pub(super) identity: Option<[u8; 32]>,
    expected: Option<(u64, Option<u64>)>,
    limit: Arc<AtomicU64>,
    counts: Arc<Counts>,
    publication: Arc<AtomicU8>,
}

impl CopyOptions {
    /// Bytes per second per active item. Zero means no limit. The limit
    /// may change while this item is running.
    pub fn queued(limit: Arc<AtomicU64>) -> Self {
        Self {
            nonce: Some(rand::random()),
            tree_nonce: None,
            replace: false,
            duplicate: false,
            expected: None,
            resume_tree: false,
            identity: None,
            limit,
            counts: Arc::default(),
            publication: Arc::default(),
        }
    }

    /// The original non-queue APIs keep their documented .part names
    /// and replace policy, including when a process resumes after restart.
    pub(crate) fn legacy() -> Self {
        Self {
            nonce: None,
            tree_nonce: None,
            replace: true,
            duplicate: false,
            expected: None,
            resume_tree: false,
            identity: None,
            limit: Arc::default(),
            counts: Arc::default(),
            publication: Arc::default(),
        }
    }
    /// Persist only the random identifier, never replacement permission.
    pub fn scratch_id(&self) -> Option<u128> {
        self.nonce
    }

    /// A retry uses the same scratch names, never the cancellation
    /// state of a previous task which could still be completing a rename.
    pub fn new_attempt(&self) -> Self {
        Self {
            publication: Arc::default(),
            ..self.clone()
        }
    }

    /// True only when publication has definitely not begun. A false
    /// result means at least one rename may complete despite cancellation.
    pub fn stop_before_publication(&self) -> bool {
        self.publication.fetch_or(STOPPED, Ordering::AcqRel) & PUBLISHING == 0
    }

    pub(super) fn begin_publication(&self) -> Result<(), SftpError> {
        if self.publication.fetch_or(PUBLISHING, Ordering::AcqRel) & STOPPED != 0 {
            return Err(SftpError::Changed);
        }
        Ok(())
    }

    pub fn recover(limit: Arc<AtomicU64>, id: u128) -> Self {
        Self {
            nonce: Some(id),
            ..Self::queued(limit)
        }
    }

    /// Reuse existing directories, verifying each completed file and
    /// refusing to replace any different destination.
    pub fn resume_tree(mut self) -> Self {
        self.resume_tree = true;
        self.replace = false;
        self
    }

    pub(crate) fn continuing_tree(&self) -> bool {
        self.resume_tree
    }

    /// A stable scratch name per source in this tree, independent of
    /// enumeration order or changes in adjacent files.
    pub(crate) fn tree_child(&self, source: &[u8]) -> Self {
        use sha2::{Digest, Sha256};
        let nonce = self.nonce.map(|id| {
            let hash = Sha256::new()
                .chain_update(id.to_be_bytes())
                .chain_update(source)
                .finalize();
            let mut bytes = [0; 16];
            bytes.copy_from_slice(&hash[..16]);
            u128::from_be_bytes(bytes)
        });
        Self {
            nonce,
            tree_nonce: self.nonce,
            ..self.clone()
        }
    }

    /// Verify the actual stream against the preflight identity, including
    /// any existing partial prefix, before publishing a queued file.
    pub fn source_identity(mut self, identity: [u8; 32]) -> Self {
        self.identity = Some(identity);
        self
    }

    pub fn replace(mut self, allowed: bool) -> Self {
        self.replace = allowed && !self.duplicate;
        self
    }
    /// Guard a user-confirmed replacement against a second writer.
    /// SFTP v3 metadata has second precision, so this is not a CAS.
    pub fn expected(mut self, stamp: (u64, Option<u64>)) -> Self {
        self.expected = Some(stamp);
        self
    }
    pub fn check_local(&self, path: &Path) -> Result<(), SftpError> {
        let Some(expected) = self.expected else {
            return Ok(());
        };
        let meta = std::fs::symlink_metadata(path).map_err(local_io)?;
        let modified = meta
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|duration| duration.as_secs());
        if !meta.is_file() || (meta.len(), modified) != expected {
            return Err(SftpError::Changed);
        }
        Ok(())
    }
    /// A user-requested duplicate of one regular file, never a tree.
    pub fn duplicate_file(mut self) -> Self {
        self.duplicate = true;
        self.replace = false;
        self
    }
    pub fn is_duplicate(&self) -> bool {
        self.duplicate
    }
    pub fn may_replace(&self) -> bool {
        self.replace
    }
    pub fn child(&self) -> Self {
        Self {
            nonce: self.nonce.map(|_| rand::random()),
            ..self.clone()
        }
    }
    pub(crate) fn private_part(&self) -> bool {
        self.nonce.is_some()
    }
    pub fn local_part(&self, path: &Path) -> PathBuf {
        match self.nonce {
            Some(n) => path.with_file_name(format!(".shellpp-{n:032x}{PART_SUFFIX}")),
            None => super::local_part(path),
        }
    }
    pub(crate) fn remote_part(&self, path: &str) -> String {
        match self.nonce {
            Some(n) => {
                let prefix = &path[..path.rfind('/').map_or(0, |i| i + 1)];
                format!("{prefix}.shellpp-{n:032x}{PART_SUFFIX}")
            }
            None => format!("{path}{PART_SUFFIX}"),
        }
    }

    /// Recoverable from the queue identifier alone for a single file.
    /// Tree children share a recognizable prefix but have distinct names.
    pub fn backup_pattern(id: u128, tree: bool) -> String {
        let suffix = if tree { "-*" } else { "" };
        format!(".shellpp-{id:032x}{suffix}.old")
    }

    pub(crate) fn remote_backup(&self, target: &str) -> String {
        let prefix = &target[..target.rfind('/').map_or(0, |i| i + 1)];
        let nonce = self.nonce.unwrap_or_else(rand::random);
        let name = match self.tree_nonce {
            Some(root) => format!(".shellpp-{root:032x}-{nonce:032x}.old"),
            None => Self::backup_pattern(nonce, false),
        };
        format!("{prefix}{name}")
    }
    pub fn reset(&self) {
        self.counts.files.store(0, Ordering::Relaxed);
        self.counts.completed.store(0, Ordering::Relaxed);
        self.counts.bytes.store(0, Ordering::Relaxed);
    }
    pub fn add_file(&self, size: u64) {
        self.counts.files.fetch_add(1, Ordering::Relaxed);
        // A queue item enumerates its own tree on a single worker. The
        // UI only reads these counters, and bytes saturate on bad metadata.
        let bytes = &self.counts.bytes;
        bytes.store(
            bytes.load(Ordering::Relaxed).saturating_add(size),
            Ordering::Relaxed,
        );
    }
    pub fn completed_file(&self) {
        self.counts.completed.fetch_add(1, Ordering::Relaxed);
    }
    pub fn totals(&self) -> (u64, u64, u64) {
        (
            self.counts.completed.load(Ordering::Relaxed),
            self.counts.files.load(Ordering::Relaxed),
            self.counts.bytes.load(Ordering::Relaxed),
        )
    }

    /// Keep a throttled chunk around 125 ms to make cancellation responsive.
    pub fn block_size(&self, max: usize) -> usize {
        let rate = self.limit.load(Ordering::Relaxed);
        if max == 0 || rate == 0 {
            max
        } else {
            max.min((rate / 8).clamp(1, max as u64) as usize)
        }
    }
    pub fn delay(&self, bytes: usize, start: Instant) -> Duration {
        let rate = self.limit.load(Ordering::Relaxed);
        if rate == 0 {
            return Duration::ZERO;
        }
        Duration::from_secs_f64(bytes as f64 / rate as f64).saturating_sub(start.elapsed())
    }
    pub(crate) async fn throttle(&self, bytes: usize, start: Instant) {
        let wait = self.delay(bytes, start);
        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
        }
    }

    pub(crate) async fn publish_remote(
        &self,
        sftp: &Sftp,
        part: &str,
        target: &str,
    ) -> Result<(), SftpError> {
        let channel = sftp.for_publication();
        let options = self.clone();
        let part = part.to_owned();
        let target = target.to_owned();
        sftp.publications
            .run(async move {
                // The previous writer may have moved the target aside or
                // replaced it while we waited. Recheck under the same gate
                // as both renames and any rollback.
                if options.replace {
                    channel.replace(&part, &target, &options).await
                } else {
                    options.begin_publication()?;
                    channel.rename(&part, &target).await
                }
            })
            .await
    }

    pub(super) async fn check_remote(&self, sftp: &Sftp, target: &str) -> Result<(), SftpError> {
        if let Some(expected) = self.expected {
            let current = sftp.stat(target).await?;
            if current.kind != super::EntryKind::File
                || (current.size, current.modified) != expected
            {
                return Err(SftpError::Changed);
            }
        }
        Ok(())
    }

    pub(crate) async fn publish_local(&self, part: &Path, target: &Path) -> Result<(), SftpError> {
        if self.replace {
            self.check_local(target)?;
            self.begin_publication()?;
            return tokio::fs::rename(part, target).await.map_err(local_io);
        }
        // Linking in the same directory fails atomically on collision.
        // On unsupported volumes keep the completed part for recovery.
        self.begin_publication()?;
        tokio::fs::hard_link(part, target).await.map_err(local_io)?;
        tokio::fs::remove_file(part).await.map_err(local_io)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stopping_and_starting_publication_are_mutually_ordered() {
        let job = CopyOptions::queued(Arc::default());
        let worker = job.new_attempt();
        let cancelled = worker.clone();
        assert!(cancelled.stop_before_publication());
        assert_eq!(worker.begin_publication(), Err(SftpError::Changed));

        let retry = worker.new_attempt();
        assert_eq!(retry.scratch_id(), worker.scratch_id());
        let publishing = retry.tree_child(b"first");
        publishing.begin_publication().unwrap();
        assert!(!retry.stop_before_publication());
        assert_eq!(
            retry.tree_child(b"next").begin_publication(),
            Err(SftpError::Changed)
        );
    }

    #[test]
    fn backup_names_survive_reconstruction_and_distinguish_tree_children() {
        let first = CopyOptions::queued(Arc::default());
        let id = first.scratch_id().unwrap();
        let next = CopyOptions::recover(Arc::default(), id);
        let path = "/home/a/target";
        assert_eq!(first.remote_backup(path), next.remote_backup(path));
        assert_eq!(
            first.remote_backup(path),
            format!("/home/a/{}", CopyOptions::backup_pattern(id, false))
        );
        let child = first.tree_child(b"a").remote_backup(path);
        assert_eq!(child, next.tree_child(b"a").remote_backup(path));
        assert_ne!(child, next.tree_child(b"b").remote_backup(path));
        assert!(child.starts_with(&format!("/home/a/.shellpp-{id:032x}-")));
    }

    #[test]
    fn one_scratch_per_transfer_and_bounded_chunks() {
        let limit = Arc::new(AtomicU64::new(0));
        let options = CopyOptions::queued(limit.clone());
        assert_eq!(options.block_size(65536), 65536);
        limit.store(32768, Ordering::Relaxed);
        assert_eq!(options.block_size(65536), 4096);
        assert!(options.delay(4096, Instant::now()) <= Duration::from_millis(125));
        let name = options.remote_part("/x/file.txt");
        assert!(name.starts_with("/x/.shellpp-") && name.ends_with(".part"));
        assert_ne!(name, options.child().remote_part("/x/file.txt"));
        assert_eq!(name, options.clone().remote_part("/x/file.txt"));
        assert!(!options.may_replace());
    }
    #[tokio::test]
    async fn publish_never_clobbers_a_late_destination() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("report");
        let options = CopyOptions::queued(Arc::default());
        let part = options.local_part(&target);
        std::fs::write(&part, b"new").unwrap();
        std::fs::write(&target, b"unrelated").unwrap();
        assert!(options.publish_local(&part, &target).await.is_err());
        let stale = options.clone().replace(true).expected((1, None));
        assert!(matches!(
            stale.publish_local(&part, &target).await,
            Err(SftpError::Changed)
        ));
        assert_eq!(std::fs::read(&target).unwrap(), b"unrelated");
        options
            .replace(true)
            .publish_local(&part, &target)
            .await
            .unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"new");
    }
}
