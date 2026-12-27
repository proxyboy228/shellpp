//! Stage an already signature-verified desktop package next to the running
//! program. Only apply() changes the installation. Dropping a pending update
//! discards it. Keep the old image until the caller confirms a successful
//! launch. A failed launch rolls back, unless another writer intervened.
use std::io;
use std::path::{Path, PathBuf};

mod archive;
#[cfg(unix)]
#[path = "install/unix.rs"]
mod platform;
#[cfg(windows)]
#[path = "install/windows.rs"]
mod platform;
#[cfg(test)]
mod tests;

#[cfg(windows)]
const EXE: &str = "shellpp.exe";
#[cfg(unix)]
const EXE: &str = "shellpp";
#[cfg(target_os = "macos")]
const BUNDLE: &str = "Shell++.app";
#[cfg(target_os = "macos")]
const BUNDLE_EXE: &str = "Contents/MacOS/shellpp";

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid Shell++ update package")
}

fn refused() -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, "unsafe update destination")
}

fn parent(path: &Path) -> io::Result<&Path> {
    path.parent().ok_or_else(refused)
}

fn target(exe: &Path) -> io::Result<PathBuf> {
    if !exe.is_absolute() || exe.file_name() != Some(std::ffi::OsStr::new(EXE)) {
        return Err(refused());
    }
    // Never replace a local Cargo build (including --target <triple>).
    let dir = parent(exe)?;
    if matches!(
        dir.file_name().and_then(|n| n.to_str()),
        Some("debug" | "release" | "dist")
    ) && dir
        .ancestors()
        .skip(1)
        .take(2)
        .any(|p| p.ends_with("target"))
    {
        return Err(refused());
    }
    #[cfg(target_os = "macos")]
    {
        let bundle = parent(parent(dir)?)?;
        if !bundle.ends_with(BUNDLE) || bundle.join(BUNDLE_EXE) != exe {
            return Err(refused());
        }
        Ok(bundle.to_owned())
    }
    #[cfg(not(target_os = "macos"))]
    Ok(exe.to_owned())
}

#[derive(Debug)]
pub(super) struct Staged {
    // Drop this before TempDir on cancel. Keep it through the rename on
    // commit so even writes preserving size and LastWriteTime are denied.
    #[cfg(windows)]
    _guard: std::fs::File,
    dir: tempfile::TempDir,
    destination: PathBuf,
    original: platform::Identity,
    replacement: platform::Identity,
    #[cfg(windows)]
    version: String,
}

pub(super) fn stage(bytes: &[u8], version: &str) -> io::Result<Staged> {
    if !cfg!(any(
        all(windows, target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "x86_64"),
        all(target_os = "macos", target_arch = "aarch64")
    )) || cfg!(feature = "dev-tools")
    {
        return Err(refused());
    }
    platform::check_privileges()?;
    let destination = target(&std::env::current_exe()?)?;
    prepare(destination, bytes, version)
}

fn prepare(destination: PathBuf, bytes: &[u8], version: &str) -> io::Result<Staged> {
    // The version also occurs in the GNU tar member name.
    semver::Version::parse(version).map_err(|_| invalid())?;
    let original = platform::identity(&destination)?;
    let dir = platform::private_dir(parent(&destination)?)?;
    let next = dir
        .path()
        .join(destination.file_name().ok_or_else(refused)?);
    archive::extract(dir.path(), bytes, version)?;
    #[cfg(windows)]
    let (replacement, guard) = platform::protected(&next)?;
    #[cfg(unix)]
    let replacement = platform::identity(&next)?;
    Ok(Staged {
        #[cfg(windows)]
        _guard: guard,
        dir,
        destination,
        original,
        replacement,
        #[cfg(windows)]
        version: version.into(),
    })
}

impl Staged {
    pub(super) fn apply(self, launch: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
        platform::check_privileges()?;
        self.commit(launch)
    }

    fn commit(self, launch: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
        let next = self
            .dir
            .path()
            .join(self.destination.file_name().ok_or_else(refused)?);
        // The confirmation prompt can remain open while another installation
        // or a second app instance changes one of the files.
        if platform::identity(&self.destination)? != self.original
            || platform::identity(&next)? != self.replacement
        {
            return Err(refused());
        }
        platform::replace(self, &next, launch)
    }
}
