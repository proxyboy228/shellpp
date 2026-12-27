//! Platform operations for per-user Windows installs and portable copies.
#![allow(unsafe_code)]

use std::ffi::OsString;
use std::fs::{self, File};
use std::io;
use std::os::windows::ffi::{OsStrExt as _, OsStringExt as _};
use std::os::windows::fs::{MetadataExt as _, OpenOptionsExt as _};
use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};
use std::os::windows::process::CommandExt as _;
use std::path::{Component, Path, PathBuf, Prefix};
use std::process::Command;
use std::ptr;

use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{
    DACL_SECURITY_INFORMATION, GetTokenInformation, PROTECTED_DACL_SECURITY_INFORMATION,
    SetFileSecurityW, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation,
};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_SHARE_DELETE, FILE_SHARE_READ, GetDriveTypeW, GetFileInformationByHandle,
    MOVEFILE_WRITE_THROUGH, MoveFileExW,
};
use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows_sys::Win32::System::Threading::{
    CREATE_NO_WINDOW, GetCurrentProcess, OpenProcessToken,
};

use super::{Staged, parent, refused};

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

pub(super) fn check_privileges() -> io::Result<()> {
    let mut raw = ptr::null_mut();
    let mut elevation = TOKEN_ELEVATION::default();
    let mut size = 0;
    // SAFETY: the process pseudo-handle is borrowed. On success raw receives
    // one owned token, closed once by OwnedHandle. Both output buffers live
    // until the synchronous token query returns.
    unsafe {
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut raw) == 0 {
            return Err(io::Error::last_os_error());
        }
        let token = OwnedHandle::from_raw_handle(raw);
        if GetTokenInformation(
            token.as_raw_handle(),
            TokenElevation,
            (&raw mut elevation).cast(),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut size,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    if size != size_of::<TOKEN_ELEVATION>() as u32 || elevation.TokenIsElevated != 0 {
        return Err(refused());
    }
    Ok(())
}

fn local_drive(path: &Path, drive_type: impl FnOnce(&[u16; 4]) -> u32) -> io::Result<()> {
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return Err(refused());
    };
    let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = prefix.kind() else {
        return Err(refused());
    };
    let root = [letter.into(), b':'.into(), b'\\'.into(), 0];
    // DRIVE_REMOVABLE and DRIVE_FIXED. A mapped network share also has a
    // drive letter, but returns DRIVE_REMOTE.
    if !path.is_absolute() || !matches!(drive_type(&root), 2 | 3) {
        return Err(refused());
    }
    Ok(())
}

pub(super) fn tar() -> io::Result<Command> {
    let mut buffer = [0; 1024];
    // SAFETY: buffer is writable for the supplied number of UTF-16 units.
    // GetSystemDirectoryW does not retain the pointer.
    let len = unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
    if len == 0 || len >= buffer.len() {
        return Err(refused());
    }
    let system = PathBuf::from(OsString::from_wide(&buffer[..len]));
    let mut command = Command::new(system.join("tar.exe"));
    command
        .creation_flags(CREATE_NO_WINDOW)
        .env_clear()
        .env("SystemRoot", parent(&system)?)
        .env("PATH", &system);
    Ok(command)
}

pub(super) fn private_dir(parent: &Path) -> io::Result<tempfile::TempDir> {
    let dir = tempfile::Builder::new()
        .prefix(".shellpp-update-")
        .tempdir_in(parent)?;
    let path = wide(dir.path());
    let mut descriptor = ptr::null_mut();
    // SAFETY: the static string is NUL-terminated. The API writes a pointer
    // to a LocalAlloc descriptor, freed below. Only the owner has access,
    // inherited by the staged files, with no grants from a shared parent.
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            windows_sys::w!("D:P(A;OICI;FA;;;OW)"),
            SDDL_REVISION_1,
            &mut descriptor,
            ptr::null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: both the NUL-terminated path and the descriptor remain valid
    // for the synchronous call. The descriptor is then freed exactly once.
    unsafe {
        let ok = SetFileSecurityW(
            path.as_ptr(),
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            descriptor,
        );
        let error = (ok == 0).then(io::Error::last_os_error);
        LocalFree(descriptor);
        if let Some(error) = error {
            return Err(error);
        }
    }
    Ok(dir)
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Identity {
    volume: u32,
    index: u64,
    modified: u64,
    length: u64,
}

pub(super) fn identity(path: &Path) -> io::Result<Identity> {
    protected(path).map(|(id, _)| id)
}

pub(super) fn protected(path: &Path) -> io::Result<(Identity, File)> {
    local_drive(path, |root| {
        // SAFETY: root holds a NUL-terminated drive root for this call.
        unsafe { GetDriveTypeW(root.as_ptr()) }
    })?;
    for ancestor in parent(path)?.ancestors() {
        let info = fs::symlink_metadata(ancestor)?;
        if !info.is_dir() || info.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(refused());
        }
    }
    let file = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(refused());
    }
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: file owns the live handle for this call and info is an
    // initialized, writable BY_HANDLE_FILE_INFORMATION.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    if info.nNumberOfLinks != 1 {
        return Err(refused());
    }
    Ok((
        Identity {
            volume: info.dwVolumeSerialNumber,
            index: u64::from(info.nFileIndexHigh) << 32 | u64::from(info.nFileIndexLow),
            modified: meta.last_write_time(),
            length: meta.file_size(),
        },
        file,
    ))
}

fn move_once(from: &Path, to: &Path) -> io::Result<()> {
    let (from, to) = (wide(from), wide(to));
    // SAFETY: these are live, NUL-terminated paths for a synchronous call.
    // No overwrite, copy across volumes or deferred operation is requested.
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), MOVEFILE_WRITE_THROUGH) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

const PREVIOUS: &str = "previous.exe";
const MARKER: &str = "shellpp-update.id";

fn marker(id: &Identity) -> String {
    format!(
        "Shell++\n{}:{}:{}:{}",
        id.volume, id.index, id.modified, id.length
    )
}

// A running image usually cannot be unlinked on Windows. Clean up just
// our previous backup, only when both its user-private marker and file ID
// match. Never recursively delete a pre-existing directory.
fn cleanup(dir: &Path) -> io::Result<()> {
    if !dir.try_exists()? {
        return Ok(());
    }
    let old = dir.join(PREVIOUS);
    let tag = dir.join(MARKER);
    let expected = marker(&identity(&old)?);
    if identity(&tag)?.length != expected.len() as u64
        || !shellpp_private_file::is_private(&tag)?
        || fs::read(&tag)? != expected.as_bytes()
        || fs::read_dir(dir)?.count() != 2
    {
        return Err(refused());
    }
    fs::remove_file(old)?;
    fs::remove_file(tag)?;
    fs::remove_dir(dir)
}

pub(super) fn replace(
    mut staged: Staged,
    next: &Path,
    launch: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    let target = &staged.destination;
    let saved = parent(target)?.join(".shellpp-previous");
    let backup = staged.dir.path().join(PREVIOUS);
    cleanup(&saved)?;
    shellpp_private_file::write(
        &staged.dir.path().join(MARKER),
        marker(&staged.original).as_bytes(),
        shellpp_private_file::Existing::Refuse,
    )?;
    // The running image can be renamed, but cannot be overwritten in
    // place. After the first move never let TempDir erase our only copy.
    move_once(target, &backup)?;
    staged.dir.disable_cleanup(true);
    // Even if opening the renamed image fails (e.g. a sharing violation),
    // try to put it back before returning the error.
    let install = match identity(&backup) {
        Ok(id) if id == staged.original => move_once(next, target),
        Ok(_) => Err(refused()),
        Err(error) => Err(error),
    };
    if let Err(error) = install {
        if move_once(&backup, target).is_ok() {
            staged.dir.disable_cleanup(false);
        }
        return Err(error);
    }
    if identity(target)? != staged.replacement {
        return Err(refused());
    }
    if let Err(error) = launch() {
        if identity(target)? != staged.replacement || identity(&backup)? != staged.original {
            return Err(refused());
        }
        move_once(target, next)?;
        if let Err(restore_error) = move_once(&backup, target) {
            // Preserve the backup in its private directory. If possible
            // leave the verified new file available at the normal path.
            let _ = move_once(next, target);
            return Err(restore_error);
        }
        staged.dir.disable_cleanup(false);
        return Err(error);
    }
    if identity(&backup).as_ref().ok() != Some(&staged.original) {
        return Ok(());
    }
    if fs::remove_file(&backup).is_ok() {
        staged.dir.disable_cleanup(false);
    } else {
        let _ = move_once(staged.dir.path(), &saved);
    }
    update_registration(target, &staged.version);
    Ok(())
}

fn registered(target: &Path, location: &str, icon: &str) -> bool {
    let Some(path) = target.to_str() else {
        return false;
    };
    let path = path.strip_prefix(r"\\?\").unwrap_or(path);
    path.eq_ignore_ascii_case(icon)
        && Path::new(path)
            .parent()
            .and_then(Path::to_str)
            .is_some_and(|p| p.eq_ignore_ascii_case(location))
}

fn update_registration(target: &Path, version: &str) {
    const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\ShellPP";
    if let Ok(key) = windows_registry::CURRENT_USER
        .options()
        .read()
        .write()
        .open(KEY)
        && key
            .get_string("DisplayName")
            .is_ok_and(|name| name == "Shell++")
        && let Ok(location) = key.get_string("InstallLocation")
        && let Ok(icon) = key.get_string("DisplayIcon")
        && registered(target, &location, &icon)
    {
        // A metadata error cannot roll back a successful executable switch.
        let _ = key.set_string("DisplayVersion", version);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_process_and_reject_mapped_or_unc_paths_before_access() {
        if let Err(error) = check_privileges() {
            assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        }
        for path in [r"C:\app\shellpp.exe", r"\\?\C:\app\shellpp.exe"] {
            let path = Path::new(path);
            assert!(local_drive(path, |_| 2).is_ok());
            assert!(local_drive(path, |_| 3).is_ok());
            assert!(local_drive(path, |_| 4).is_err());
        }
        for path in [
            r"\\host\share\shellpp.exe",
            r"\\?\UNC\host\share\shellpp.exe",
            r"C:shellpp.exe",
        ] {
            assert!(local_drive(Path::new(path), |_| panic!("unexpected drive query")).is_err());
        }
    }

    #[test]
    fn portable_is_not_the_registered_install() {
        let location = r"C:\User\Programs\Shell++";
        let icon = r"C:\User\Programs\Shell++\shellpp.exe";
        assert!(registered(Path::new(icon), location, icon));
        assert!(!registered(
            Path::new(r"C:\portable\shellpp.exe"),
            location,
            icon
        ));
        assert!(!registered(Path::new(icon), r"C:\portable", icon));
    }

    #[test]
    fn a_backup_requires_a_matching_file_identity_and_private_marker() {
        let root = tempfile::tempdir().unwrap();
        let saved = root.path().join(".shellpp-previous");
        fs::create_dir(&saved).unwrap();
        let file = saved.join(PREVIOUS);
        fs::write(&file, b"previous").unwrap();
        assert!(cleanup(&saved).is_err());
        shellpp_private_file::write(
            &saved.join(MARKER),
            marker(&identity(&file).unwrap()).as_bytes(),
            shellpp_private_file::Existing::Refuse,
        )
        .unwrap();
        fs::write(&file, b"changed by another program").unwrap();
        assert!(cleanup(&saved).is_err());
        assert!(file.exists());
    }
}
