//! Only the writer below chooses output paths. tar reads an archive in a
//! private directory and writes a requested member to stdout. It never
//! creates links or restores permissions, owners or paths from the archive.
use std::fs::{self, File};
use std::io::{self, Read as _, Seek as _};
use std::path::Path;
use std::process::Stdio;

use super::{EXE, invalid, platform};

const ARCHIVE: &str = "payload";
const MAX_EXE: u64 = 512 * 1024 * 1024;
const MAX_LIST: u64 = 32 * 1024;

fn tar(dir: &Path, args: &[&str], mut output: impl io::Write, max: u64) -> io::Result<u64> {
    let mut child = platform::tar()?
        .current_dir(dir)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let copied = io::copy(
        &mut child.stdout.take().expect("piped tar output").take(max + 1),
        &mut output,
    );
    if !matches!(copied, Ok(n) if n <= max) {
        let _ = child.kill();
    }
    let status = child.wait()?;
    let count = copied?;
    if !status.success() || count == 0 || count > max {
        return Err(invalid());
    }
    Ok(count)
}

#[cfg(target_os = "macos")]
pub(super) const CONTENTS: &[&str] = &[
    "Contents/Info.plist",
    super::BUNDLE_EXE,
    "Contents/Resources/icon.icns",
    "Contents/Resources/LICENSE",
    "Contents/Resources/THIRD_PARTY_NOTICES.md",
    "Contents/_CodeSignature/CodeResources",
];

fn members(version: &str) -> (String, &'static [&'static str]) {
    #[cfg(target_os = "linux")]
    {
        (
            format!("shellpp-{version}-linux-x64/"),
            &[
                EXE,
                "LICENSE",
                "THIRD_PARTY_NOTICES.md",
                "README-linux.txt",
                "shellpp.desktop",
                "shellpp.png",
            ],
        )
    }
    #[cfg(not(target_os = "linux"))]
    let _ = version;
    #[cfg(windows)]
    {
        (
            String::new(),
            &[
                EXE,
                "LICENSE",
                "THIRD_PARTY_NOTICES.md",
                "README-portable.txt",
            ],
        )
    }
    #[cfg(target_os = "macos")]
    {
        (format!("{}/", super::BUNDLE), CONTENTS)
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        (String::new(), &[])
    }
}

pub(super) fn extract(dir: &Path, bytes: &[u8], version: &str) -> io::Result<()> {
    let source = dir.join(ARCHIVE);
    shellpp_private_file::write(&source, bytes, shellpp_private_file::Existing::Refuse)?;
    let (prefix, allowed) = members(version);
    let mut names = Vec::new();
    tar(dir, &["-tf", ARCHIVE], &mut names, MAX_LIST)?;
    let mut entries = std::collections::BTreeSet::new();
    for path in std::str::from_utf8(&names).map_err(|_| invalid())?.lines() {
        let name = path.strip_prefix(&prefix).ok_or_else(invalid)?;
        let directory = path.ends_with('/') && allowed.iter().any(|entry| entry.starts_with(name));
        if !(directory || allowed.contains(&name)) || !entries.insert(name) {
            return Err(invalid());
        }
    }
    // Both GNU tar and bsdtar use a leading '-' for regular files and
    // 'd' for directories. Hard links, devices and symbolic links fail.
    let mut listing = Vec::new();
    tar(dir, &["-tvf", ARCHIVE], &mut listing, MAX_LIST)?;
    let detail = String::from_utf8_lossy(&listing);
    if detail.lines().count() != entries.len()
        || detail.lines().any(|line| !line.starts_with(['-', 'd']))
    {
        return Err(invalid());
    }
    #[cfg(target_os = "macos")]
    let files = CONTENTS;
    #[cfg(not(target_os = "macos"))]
    let files = &[EXE];
    for &file in files {
        if !entries.contains(file) {
            return Err(invalid());
        }
        let member = format!("{prefix}{file}");
        #[cfg(target_os = "macos")]
        let output = dir.join(&member);
        #[cfg(not(target_os = "macos"))]
        let output = dir.join(EXE);
        #[cfg(target_os = "macos")]
        fs::create_dir_all(super::parent(&output)?)?;
        let executable = output.ends_with(EXE);
        let limit = if executable {
            MAX_EXE
        } else {
            16 * 1024 * 1024
        };
        let mut writer = File::options()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&output)?;
        tar(dir, &["-xOf", ARCHIVE, "--", &member], &mut writer, limit)?;
        if executable {
            check_executable(&mut writer)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                writer.set_permissions(fs::Permissions::from_mode(0o755))?;
            }
        }
        writer.sync_all()?;
    }
    fs::remove_file(source)?;
    #[cfg(target_os = "macos")]
    platform::verify_bundle(dir)?;
    Ok(())
}

// Defense against a validly signed archive for another architecture or a
// packaging mistake. The release signature is checked by the caller.
fn check_executable(file: &mut File) -> io::Result<()> {
    file.rewind()?;
    let mut header = [0; 64];
    file.read_exact(&mut header)?;
    #[cfg(windows)]
    if header.starts_with(b"MZ") {
        let pe = u32::from_le_bytes(header[60..64].try_into().unwrap());
        file.seek(io::SeekFrom::Start(u64::from(pe)))?;
        file.read_exact(&mut header)?;
        if header.starts_with(b"PE\0\0\x64\x86") && header[24..26] == [0x0b, 0x02] {
            return Ok(());
        }
    }
    #[cfg(target_os = "linux")]
    if header.starts_with(b"\x7fELF\x02\x01") && header[18..20] == [0x3e, 0] {
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    if header.starts_with(b"\xcf\xfa\xed\xfe\x0c\0\0\x01") && header[12..16] == [2, 0, 0, 0] {
        return Ok(());
    }
    Err(invalid())
}
