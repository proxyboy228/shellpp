//! Clipboard files are portable basenames. Read and publish through a
//! verified directory, never through a server-supplied path.
use shellpp_rdp::ClipboardFile;
use std::collections::HashSet;
use std::fs::File;
use std::io::{self, Read as _};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use zeroize::Zeroizing;

fn local_path(path: &Path) -> bool {
    if !path.is_absolute() || path.as_os_str().len() > 4096 {
        return false;
    }
    #[cfg(windows)]
    {
        use std::path::Prefix;
        // Reject UNC shares and device paths before any filesystem access.
        if !matches!(path.components().next(), Some(Component::Prefix(prefix))
            if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
        {
            return false;
        }
    }
    path.components().all(|component| match component {
        Component::ParentDir | Component::CurDir => false,
        Component::Normal(name) => name.to_str().is_some_and(|s| {
            !s.chars().any(char::is_control) && (!cfg!(windows) || ClipboardFile::valid_name(s))
        }),
        _ => true,
    })
}

pub(super) fn allowed_paths(paths: &[PathBuf]) -> bool {
    let mut names = HashSet::new();
    (1..=ClipboardFile::MAX_FILES).contains(&paths.len())
        && paths.iter().all(|path| {
            local_path(path)
                && path
                    .file_name()
                    .and_then(|v| v.to_str())
                    .is_some_and(|name| {
                        ClipboardFile::valid_name(name) && names.insert(name.to_uppercase())
                    })
        })
}

pub(super) fn read(paths: Vec<PathBuf>, stop: &AtomicBool) -> Option<Vec<ClipboardFile>> {
    if !allowed_paths(&paths) {
        return None;
    }
    let mut remaining = ClipboardFile::MAX_TOTAL_BYTES;
    let mut files = Vec::with_capacity(paths.len());
    for path in paths {
        if stop.load(Ordering::Acquire) {
            return None;
        }
        let name = path.file_name()?.to_str()?;
        let directory = Directory::open(path.parent()?).ok()?;
        let file = directory.source(name).ok()?;
        let before = file.metadata().ok()?;
        if !before.is_file() || before.len() > remaining as u64 {
            return None;
        }
        // EOF and handle metadata must agree even if the source grows.
        let mut bytes = Zeroizing::new(Vec::with_capacity(before.len() as usize + 1));
        (&file)
            .take(before.len() + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        let after = file.metadata().ok()?;
        if stop.load(Ordering::Acquire)
            || before.len() != after.len()
            || before.len() != bytes.len() as u64
            || before.modified().ok() != after.modified().ok()
        {
            return None;
        }
        remaining -= bytes.len();
        files.push(ClipboardFile::new(
            name.to_owned(),
            std::mem::take(&mut *bytes),
        )?);
    }
    Some(files)
}

/// Each completed file is durable on its own. Never remove a user file to
/// roll back a later failure. Return the number of completed files on error.
pub(super) fn save(
    folder: &Path,
    files: &[ClipboardFile],
    stop: &AtomicBool,
) -> Result<Vec<PathBuf>, usize> {
    if !local_path(folder) || !ClipboardFile::valid_batch(files) || stop.load(Ordering::Acquire) {
        return Err(0);
    }
    let directory = Directory::open(folder).map_err(|_| 0usize)?;
    let mut saved = Vec::new();
    for file in files {
        if stop.load(Ordering::Acquire) {
            return Err(saved.len());
        }
        let part = format!(".shellpp-{}.part", uuid::Uuid::new_v4());
        directory
            .publish(&part, file, stop)
            .map_err(|_| saved.len())?;
        saved.push(folder.join(file.name()));
    }
    Ok(saved)
}

#[cfg(unix)]
struct Directory(File);

#[cfg(unix)]
impl Directory {
    fn open(path: &Path) -> io::Result<Self> {
        use rustix::fs::{Mode, OFlags, openat};
        let mut dir = File::open("/")?;
        for component in path.components() {
            if let Component::Normal(name) = component {
                let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
                dir = openat(&dir, name, flags, Mode::empty())?.into();
            }
        }
        Ok(Self(dir))
    }

    fn source(&self, name: &str) -> io::Result<File> {
        use rustix::fs::{Mode, OFlags, openat};
        let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
        Ok(openat(&self.0, name, flags, Mode::empty())?.into())
    }

    fn publish(&self, part: &str, file: &ClipboardFile, stop: &AtomicBool) -> io::Result<()> {
        use rustix::fs::{AtFlags, Mode, OFlags, linkat, openat, unlinkat};
        use std::io::Write as _;
        let flags =
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let mut target: File = openat(&self.0, part, flags, Mode::RUSR | Mode::WUSR)?.into();
        let result = (|| {
            target.write_all(file.bytes())?;
            target.sync_all()?;
            if stop.load(Ordering::Acquire) {
                return Err(io::ErrorKind::Interrupted.into());
            }
            // linkat refuses even dangling destination symlinks atomically.
            linkat(&self.0, part, &self.0, file.name(), AtFlags::empty())?;
            Ok(())
        })();
        let _ = unlinkat(&self.0, part, AtFlags::empty());
        result
    }
}

#[cfg(windows)]
struct Directory {
    path: PathBuf,
    // Pin each directory without FILE_SHARE_DELETE until publication.
    _handles: Vec<File>,
}

#[cfg(windows)]
impl Directory {
    fn open(path: &Path) -> io::Result<Self> {
        use std::os::windows::fs::{MetadataExt as _, OpenOptionsExt as _};
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
            FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE,
        };
        let mut handles = Vec::new();
        for dir in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
            let handle = File::options()
                .access_mode(FILE_READ_ATTRIBUTES)
                .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
                .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
                .open(dir)?;
            let info = handle.metadata()?;
            if !info.is_dir() || info.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                return Err(io::ErrorKind::InvalidInput.into());
            }
            handles.push(handle);
        }
        Ok(Self {
            path: path.into(),
            _handles: handles,
        })
    }

    fn source(&self, name: &str) -> io::Result<File> {
        use std::os::windows::fs::{MetadataExt as _, OpenOptionsExt as _};
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
        };
        let file = File::options()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(self.path.join(name))?;
        if file.metadata()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        Ok(file)
    }

    fn publish(&self, part: &str, file: &ClipboardFile, stop: &AtomicBool) -> io::Result<()> {
        use shellpp_private_file::{Existing, write};
        let temp = self.path.join(part);
        write(&temp, file.bytes(), Existing::Refuse)?;
        let result = if stop.load(Ordering::Acquire) {
            Err(io::ErrorKind::Interrupted.into())
        } else {
            std::fs::hard_link(&temp, self.path.join(file.name()))
        };
        let _ = std::fs::remove_file(temp);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn batch(name: &str, data: &[u8]) -> [ClipboardFile; 1] {
        [ClipboardFile::new(name.into(), data.to_vec()).unwrap()]
    }

    #[test]
    fn bounded_round_trip_with_empty_and_unicode_files() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().canonicalize().unwrap();
        let files = [
            ClipboardFile::new("Запись.txt".into(), b"hello".to_vec()).unwrap(),
            ClipboardFile::new("empty".into(), vec![]).unwrap(),
        ];
        let stop = AtomicBool::new(false);
        let paths = save(&dir, &files, &stop).unwrap();
        assert_eq!(paths, [dir.join("Запись.txt"), dir.join("empty")]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            assert_eq!(
                fs::metadata(&paths[0]).unwrap().permissions().mode() & 0o177,
                0
            );
        }
        let copy = read(paths, &stop).unwrap();
        assert_eq!(copy[0].name(), files[0].name());
        assert_eq!(copy[0].bytes(), b"hello");
        assert!(copy[1].bytes().is_empty());
        assert_eq!(fs::read_dir(dir).unwrap().count(), 2);
    }

    #[test]
    fn untrusted_sources_rejected_before_delivering_any_files() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().canonicalize().unwrap();
        let stop = AtomicBool::new(false);
        let normal = dir.join("note.txt");
        fs::write(&normal, b"ok").unwrap();
        assert!(!allowed_paths(&[]));
        assert!(!allowed_paths(&["relative.txt".into()]));
        // Joining onto a verbatim Windows path normalizes away the parent
        // component. Feed the original clipboard spelling to the validator.
        let sep = std::path::MAIN_SEPARATOR;
        let mut escape = dir.as_os_str().to_owned();
        escape.push(format!("{sep}..{sep}escape.txt"));
        assert!(!allowed_paths(&[escape.into()]));
        assert!(!allowed_paths(&[normal.clone(), dir.join("NOTE.txt")]));
        assert!(!allowed_paths(
            &(0..=ClipboardFile::MAX_FILES)
                .map(|n| dir.join(format!("{n}.txt")))
                .collect::<Vec<_>>()
        ));
        assert!(read(vec![normal.clone(), dir.clone()], &stop).is_none());
        let big = dir.join("large");
        File::create(&big)
            .unwrap()
            .set_len(ClipboardFile::MAX_TOTAL_BYTES as u64)
            .unwrap();
        assert!(read(vec![normal.clone(), big], &stop).is_none());
        assert!(read(vec![normal], &AtomicBool::new(true)).is_none());
    }

    #[test]
    fn cancelled_publication_and_conflicts_do_not_leave_partial_files() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().canonicalize().unwrap();
        let file = batch("example.exe", b"test");
        let target = Directory::open(&dir).unwrap();
        let cancel = AtomicBool::new(true);
        assert!(target.publish("pending.part", &file[0], &cancel).is_err());
        assert!(save(&dir, &file, &cancel).is_err());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        let existing = dir.join("example.exe");
        fs::write(&existing, b"keep").unwrap();
        let files = [
            ClipboardFile::new("first.txt".into(), b"first".to_vec()).unwrap(),
            ClipboardFile::new("example.exe".into(), b"second".to_vec()).unwrap(),
        ];
        assert_eq!(save(&dir, &files, &AtomicBool::new(false)), Err(1));
        assert_eq!(fs::read(existing).unwrap(), b"keep");
        assert_eq!(fs::read(dir.join("first.txt")).unwrap(), b"first");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
    }

    #[cfg(unix)]
    #[test]
    fn refuses_linked_ancestors_sources_and_dangling_destinations() {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().canonicalize().unwrap();
        let stop = AtomicBool::new(false);
        let source = dir.join("real.txt");
        fs::write(&source, b"private").unwrap();
        symlink(&source, dir.join("link.txt")).unwrap();
        symlink(&dir, dir.join("alias")).unwrap();
        symlink(dir.join("absent"), dir.join("dangling.txt")).unwrap();
        assert!(read(vec![dir.join("alias/real.txt")], &stop).is_none());
        assert!(read(vec![dir.join("link.txt")], &stop).is_none());
        assert!(save(&dir.join("alias"), &batch("new.txt", b"data"), &stop).is_err());
        assert!(save(&dir, &batch("dangling.txt", b"data"), &stop).is_err());
        assert!(!dir.join("absent").exists());
        assert!(!dir.join("new.txt").exists());
        assert!(dir.join("dangling.txt").is_symlink());
    }

    #[cfg(windows)]
    #[test]
    fn unc_devices_and_streams_are_never_probed() {
        for path in [
            r"\\example.invalid\files\x.txt",
            r"\\?\UNC\example.invalid\files\x.txt",
            r"\\.\C:\file.txt",
            r"C:\NUL\file.txt",
            r"C:\note:stream",
            r"C:\data\..\x.txt",
        ] {
            assert!(!allowed_paths(&[path.into()]));
        }
    }
}
