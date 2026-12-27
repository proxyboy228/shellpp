use std::fs;
use std::io;
use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
use std::path::Path;
use std::process::Command;

use rustix::process::{getegid, geteuid, getgid, getuid};

use super::{Staged, parent, refused};

pub(super) fn check_privileges() -> io::Result<()> {
    if geteuid().is_root() || geteuid() != getuid() || getegid() != getgid() {
        return Err(refused());
    }
    Ok(())
}

pub(super) fn private_dir(parent: &Path) -> io::Result<tempfile::TempDir> {
    tempfile::Builder::new()
        .prefix(".shellpp-update-")
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(parent)
}

pub(super) fn tar() -> io::Result<Command> {
    let mut command = Command::new("/usr/bin/tar");
    // GNU tar spawns gzip for the Linux archive. Do not inherit a search
    // path, TAR_OPTIONS, GZIP, loader overrides or other user settings.
    command
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("LC_ALL", "C");
    Ok(command)
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Identity(Vec<Entry>);

#[derive(Debug, PartialEq, Eq)]
struct Entry {
    device: u64,
    inode: u64,
    change_time: (i64, i64),
    modified: (i64, i64),
    length: u64,
}

fn inspect(path: &Path, directory: bool, executable: bool) -> io::Result<Entry> {
    let meta = fs::symlink_metadata(path)?;
    if meta.uid() != geteuid().as_raw()
        || meta.mode() & 0o6022 != 0
        || (directory && !meta.is_dir())
        || (!directory && (!meta.is_file() || meta.nlink() != 1))
        || (executable && meta.mode() & 0o100 == 0)
    {
        return Err(refused());
    }
    Ok(Entry {
        device: meta.dev(),
        inode: meta.ino(),
        change_time: (meta.ctime(), meta.ctime_nsec()),
        modified: (meta.mtime(), meta.mtime_nsec()),
        length: meta.len(),
    })
}

pub(super) fn identity(path: &Path) -> io::Result<Identity> {
    for ancestor in parent(path)?.ancestors() {
        let meta = fs::symlink_metadata(ancestor)?;
        let trusted = meta.uid() == geteuid().as_raw() || meta.uid() == 0;
        // A sticky system temp directory is safe above a private directory.
        // Never install straight into a shared writable directory.
        let sticky = meta.mode() & 0o1000 != 0 && ancestor != parent(path)?;
        let applications = cfg!(target_os = "macos")
            && ancestor == Path::new("/Applications")
            && meta.uid() == 0
            && meta.gid() == 80
            && meta.mode() & 2 == 0;
        if !meta.is_dir() || !trusted || (meta.mode() & 0o022 != 0 && !sticky && !applications) {
            return Err(refused());
        }
    }
    #[cfg(target_os = "macos")]
    {
        // A bundle is replaced as a unit. Refuse an existing one containing
        // links or any additional user files, even if its executable matches.
        let mut entries = Vec::new();
        inspect_bundle(path, path, &mut entries)?;
        if !super::archive::CONTENTS
            .iter()
            .all(|file| path.join(file).is_file())
        {
            return Err(refused());
        }
        Ok(Identity(entries))
    }
    #[cfg(not(target_os = "macos"))]
    Ok(Identity(vec![inspect(path, false, true)?]))
}

#[cfg(target_os = "macos")]
fn inspect_bundle(root: &Path, dir: &Path, entries: &mut Vec<Entry>) -> io::Result<()> {
    entries.push(inspect(dir, true, true)?);
    let mut children = fs::read_dir(dir)?.collect::<Result<Vec<_>, _>>()?;
    children.sort_by_key(|child| child.file_name());
    for child in children {
        let path = child.path();
        let relative = path.strip_prefix(root).map_err(|_| refused())?;
        if child.file_type()?.is_dir() {
            if !super::archive::CONTENTS
                .iter()
                .any(|file| Path::new(file).starts_with(relative))
            {
                return Err(refused());
            }
            inspect_bundle(root, &path, entries)?;
        } else {
            if !super::archive::CONTENTS
                .iter()
                .any(|file| Path::new(file) == relative)
            {
                return Err(refused());
            }
            entries.push(inspect(
                &path,
                false,
                relative == Path::new(super::BUNDLE_EXE),
            )?);
        }
    }
    Ok(())
}

#[cfg(target_os = "macos")]
pub(super) fn verify_bundle(dir: &Path) -> io::Result<()> {
    use std::process::Stdio;
    let status = Command::new("/usr/bin/codesign")
        .current_dir(dir)
        .env_clear()
        .args(["--verify", "--strict", super::BUNDLE])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    if !status.success() {
        return Err(super::invalid());
    }
    Ok(())
}

fn exchange(next: &Path, destination: &Path) -> io::Result<()> {
    // A single same-volume operation. On failure the original remains at
    // its launch path. macOS can atomically exchange non-empty bundles.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        use rustix::fs::{CWD, RenameFlags, renameat_with};
        renameat_with(CWD, next, CWD, destination, RenameFlags::EXCHANGE)?;
        Ok(())
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    Err(refused())
}

fn moved(path: &Path, before: &Identity) -> io::Result<Identity> {
    let after = identity(path)?;
    // An exchange can change ctime of the two names being swapped.
    // All other metadata and all bundle children must still match.
    let (root, expected) = before.0.split_first().ok_or_else(refused)?;
    let (current, actual) = after.0.split_first().ok_or_else(refused)?;
    if root.device != current.device
        || root.inode != current.inode
        || root.length != current.length
        || root.modified != current.modified
        || expected != actual
    {
        return Err(refused());
    }
    Ok(after)
}

pub(super) fn replace(
    mut staged: Staged,
    next: &Path,
    launch: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    let target = &staged.destination;
    exchange(next, target)?;
    staged.dir.disable_cleanup(true);
    let backup = moved(next, &staged.original)?;
    let installed = moved(target, &staged.replacement)?;
    if let Err(error) = launch() {
        if identity(next)? != backup || identity(target)? != installed {
            return Err(refused());
        }
        exchange(next, target)?;
        staged.dir.disable_cleanup(false);
        return Err(error);
    }
    if identity(next).as_ref().ok() == Some(&backup) {
        staged.dir.disable_cleanup(false);
    }
    Ok(())
}
