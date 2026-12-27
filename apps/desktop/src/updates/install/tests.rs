use super::*;
use std::fs;

#[test]
#[ignore = "set SHELLPP_TEST_UPDATE_DIR to the local signed dist/v1.0.0-rc.6 directory"]
fn signed_rc6_package_switches_only_in_a_tempdir() {
    use crate::updates::signature::PublicKey;
    use sha2::{Digest as _, Sha256};
    use std::fmt::Write as _;

    let source = PathBuf::from(std::env::var_os("SHELLPP_TEST_UPDATE_DIR").unwrap());
    assert!(source.is_absolute());
    let key = PublicKey::release().unwrap();
    let verified = |name: &str| {
        let bytes = fs::read(source.join(name)).unwrap();
        let signature = fs::read_to_string(source.join(format!("{name}.minisig"))).unwrap();
        assert_eq!(
            key.verify(&bytes, &signature).unwrap(),
            format!("shellpp 1.0.0-rc.6 {name}")
        );
        bytes
    };
    let manifest: serde_json::Value = serde_json::from_slice(&verified("latest.json")).unwrap();
    let version = "1.0.0-rc.6";
    assert_eq!(manifest["version"], version);
    let suffix = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => "windows-x64.zip",
        ("linux", "x86_64") => "linux-x64.tar.gz",
        ("macos", "aarch64") => "macos-arm64.zip",
        _ => panic!("no RC6 desktop package for this platform"),
    };
    let name = format!("shellpp-{version}-{suffix}");
    let bytes = verified(&name);
    let record = manifest["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["name"] == name)
        .unwrap();
    assert_eq!(record["size"], bytes.len() as u64);
    let mut digest = String::new();
    for byte in Sha256::digest(&bytes) {
        write!(&mut digest, "{byte:02x}").unwrap();
    }
    assert_eq!(record["sha256"], digest);

    let dir = platform::private_dir(&std::env::temp_dir().canonicalize().unwrap()).unwrap();
    // Both the starting and replacement images are copies. Never launch either.
    archive::extract(dir.path(), &bytes, version).unwrap();
    #[cfg(target_os = "macos")]
    let exe = dir.path().join(BUNDLE).join(BUNDLE_EXE);
    #[cfg(not(target_os = "macos"))]
    let exe = dir.path().join(EXE);
    let original = platform::identity(&target(&exe).unwrap()).unwrap();
    let staged = prepare(target(&exe).unwrap(), &bytes, version).unwrap();
    assert_eq!(staged.original, original);
    assert_ne!(staged.replacement, original);
    staged.commit(|| Ok(())).unwrap();
    assert_ne!(
        platform::identity(&target(&exe).unwrap()).unwrap(),
        original
    );
    assert!(fs::metadata(&exe).unwrap().len() > 1024 * 1024);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn target_is_restricted_to_the_distributed_program() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(target(Path::new(EXE)).is_err());
    assert!(target(&tmp.path().join("unrelated")).is_err());
    assert!(target(&tmp.path().join("target/dist").join(EXE)).is_err());
    assert!(target(&tmp.path().join("target/arch/debug").join(EXE)).is_err());
    #[cfg(target_os = "macos")]
    {
        assert!(target(&tmp.path().join(EXE)).is_err());
        let bundle = tmp.path().join(BUNDLE);
        assert_eq!(target(&bundle.join(BUNDLE_EXE)).unwrap(), bundle);
    }
    #[cfg(not(target_os = "macos"))]
    assert_eq!(target(&tmp.path().join(EXE)).unwrap(), tmp.path().join(EXE));
}

#[cfg(any(windows, target_os = "linux"))]
mod binary {
    use super::*;

    const VERSION: &str = "9.0.0-rc.2";

    // Synthetic headers used by the extraction and rollback tests.
    fn image() -> Vec<u8> {
        let mut bytes = vec![0; 128];
        #[cfg(windows)]
        {
            bytes[..2].copy_from_slice(b"MZ");
            bytes[60] = 64;
            bytes[64..70].copy_from_slice(b"PE\0\0\x64\x86");
            bytes[88..90].copy_from_slice(&[0x0b, 0x02]);
        }
        #[cfg(target_os = "linux")]
        {
            bytes[..6].copy_from_slice(b"\x7fELF\x02\x01");
            bytes[18] = 0x3e;
        }
        bytes
    }

    fn package(bytes: &[u8], extra: bool) -> Vec<u8> {
        let root = tempfile::tempdir().unwrap();
        let mut tar = platform::tar().unwrap();
        tar.current_dir(root.path());
        #[cfg(windows)]
        let member = {
            tar.args(["-acf", "fixture.zip"]);
            EXE
        };
        #[cfg(target_os = "linux")]
        let member = {
            tar.args(["-czf", "fixture.zip"]);
            "shellpp-9.0.0-rc.2-linux-x64/shellpp"
        };
        let path = root.path().join(member);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
        tar.arg(member);
        if extra {
            fs::write(root.path().join("profile.db"), b"unrelated").unwrap();
            tar.arg("profile.db");
        }
        assert!(tar.status().unwrap().success());
        fs::read(root.path().join("fixture.zip")).unwrap()
    }

    fn fixture() -> (tempfile::TempDir, PathBuf) {
        let dir = platform::private_dir(&std::env::temp_dir().canonicalize().unwrap()).unwrap();
        let file = dir.path().join(EXE);
        fs::write(&file, b"current").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
        }
        (dir, file)
    }

    // Exercise OS sharing rules with two disposable copies of the system
    // archive tool. The first is blocked reading stdin until we close it.
    // No application profile or executable from the network is involved.
    #[test]
    #[cfg(target_arch = "x86_64")]
    fn switch_while_the_old_executable_is_running() {
        use std::process::{Command, Stdio};

        let (_dir, exe) = fixture();
        let tar = platform::tar().unwrap();
        let tool = fs::read(tar.get_program()).unwrap();
        fs::write(&exe, &tool).unwrap();
        let archive = package(&tool, false);
        let mut old = Command::new(&exe)
            .args(["-tf", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let result = prepare(exe.clone(), &archive, VERSION).and_then(|staged| {
            staged.commit(|| {
                assert!(old.try_wait()?.is_none());
                let new = Command::new(&exe).arg("--version").output()?;
                assert!(new.status.success());
                assert!(old.try_wait()?.is_none());
                Ok(())
            })
        });
        drop(old.stdin.take());
        old.wait().unwrap();
        result.unwrap();
    }

    #[test]
    fn staging_cancel_and_commit_change_only_the_launch_file() {
        let (dir, exe) = fixture();
        let unrelated = dir.path().join("LICENSE");
        fs::write(&unrelated, b"other project").unwrap();
        let archive = package(&image(), false);
        let staged = prepare(exe.clone(), &archive, VERSION).unwrap();
        let private = staged.dir.path().to_owned();
        assert_eq!(fs::read(&exe).unwrap(), b"current");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            assert_eq!(
                fs::metadata(&private).unwrap().permissions().mode() & 0o077,
                0
            );
        }
        drop(staged);
        assert!(!private.exists());
        assert_eq!(fs::read(&exe).unwrap(), b"current");
        let staged = prepare(exe.clone(), &archive, VERSION).unwrap();
        staged.commit(|| Ok(())).unwrap();
        assert_eq!(fs::read(exe).unwrap(), image());
        assert_eq!(fs::read(unrelated).unwrap(), b"other project");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[test]
    fn malformed_package_and_obsolete_confirmation_preserve_the_original() {
        let (dir, exe) = fixture();
        for bytes in [
            vec![0; 12],
            package(b"bad executable", false),
            package(&image(), true),
        ] {
            assert!(prepare(exe.clone(), &bytes, VERSION).is_err());
            assert_eq!(fs::read(&exe).unwrap(), b"current");
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        }
        let archive = package(&image(), false);
        assert!(prepare(exe.clone(), &archive, "../escape").is_err());
        let staged = prepare(exe.clone(), &archive, VERSION).unwrap();
        #[cfg(windows)]
        {
            let next = staged.dir.path().join(EXE);
            assert!(fs::write(&next, [0; 128]).is_err());
            fs::rename(&next, staged.dir.path().join("moved")).unwrap();
        }
        fs::write(staged.dir.path().join(EXE), b"changed").unwrap();
        assert!(staged.commit(|| panic!("stale replacement")).is_err());
        assert_eq!(fs::read(&exe).unwrap(), b"current");
        let staged = prepare(exe.clone(), &archive, VERSION).unwrap();
        fs::write(&exe, b"another installation").unwrap();
        assert!(staged.commit(|| panic!("stale original")).is_err());
        assert_eq!(fs::read(&exe).unwrap(), b"another installation");
        fs::hard_link(&exe, dir.path().join("other")).unwrap();
        assert!(platform::identity(&exe).is_err());
    }

    #[test]
    fn failed_launch_restores_the_original() {
        let (dir, exe) = fixture();
        let staged = prepare(exe.clone(), &package(&image(), false), VERSION).unwrap();
        let mut called = false;
        let result = staged.commit(|| {
            called = true;
            assert_eq!(fs::read(&exe)?, image());
            Err(io::ErrorKind::PermissionDenied.into())
        });
        assert!(called);
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(fs::read(&exe).unwrap(), b"current");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn rollback_keeps_the_backup_if_the_launch_path_changed() {
        let (dir, exe) = fixture();
        let staged = prepare(exe.clone(), &package(&image(), false), VERSION).unwrap();
        #[cfg(windows)]
        let backup = staged.dir.path().join("previous.exe");
        #[cfg(unix)]
        let backup = staged.dir.path().join(EXE);
        let result = staged.commit(|| {
            fs::rename(&exe, dir.path().join("changed"))?;
            fs::write(&exe, b"other")?;
            Err(io::ErrorKind::PermissionDenied.into())
        });
        assert!(result.is_err());
        assert_eq!(fs::read(&exe).unwrap(), b"other");
        assert_eq!(fs::read(backup).unwrap(), b"current");
    }

    #[cfg(windows)]
    #[test]
    fn unreadable_backup_restores_the_original() {
        use std::os::windows::fs::OpenOptionsExt as _;
        use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_DELETE;

        let (dir, exe) = fixture();
        let staged = prepare(exe.clone(), &package(&image(), false), VERSION).unwrap();
        let next = staged.dir.path().join(EXE);
        // Simulate a reader arriving just after the preflight checks.
        // Windows permits a rename but refuses to open the backup for reading.
        let lock = fs::File::options()
            .read(true)
            .share_mode(FILE_SHARE_DELETE)
            .open(&exe)
            .unwrap();
        let result = platform::replace(staged, &next, || panic!("unreadable backup"));
        drop(lock);
        assert!(result.is_err());
        assert_eq!(fs::read(&exe).unwrap(), b"current");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[cfg(windows)]
    #[test]
    fn failed_second_move_restores_the_original() {
        let (dir, exe) = fixture();
        let staged = prepare(exe.clone(), &package(&image(), false), VERSION).unwrap();
        assert!(
            platform::replace(staged, &dir.path().join("missing"), || panic!(
                "missing replacement"
            ))
            .is_err()
        );
        assert_eq!(fs::read(&exe).unwrap(), b"current");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn refuses_symlinks_and_elevated_execution() {
        let (dir, exe) = fixture();
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&exe, &link).unwrap();
        assert!(platform::identity(&link).is_err());
        if rustix::process::geteuid().is_root() {
            assert!(platform::check_privileges().is_err());
        }
    }
}

#[cfg(target_os = "macos")]
#[test]
fn replace_complete_bundles_but_preserve_user_directories() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let old = base.join(BUNDLE);
    let private = platform::private_dir(&base).unwrap();
    let next = private.path().join(BUNDLE);
    for (app, label) in [(&old, "old"), (&next, "new")] {
        for file in archive::CONTENTS {
            let path = app.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, label).unwrap();
        }
        fs::set_permissions(app.join(BUNDLE_EXE), fs::Permissions::from_mode(0o755)).unwrap();
        assert!(platform::identity(app).is_ok());
    }
    let staged = Staged {
        dir: private,
        original: platform::identity(&old).unwrap(),
        replacement: platform::identity(&next).unwrap(),
        destination: old.clone(),
    };
    let result = staged.commit(|| {
        assert_eq!(fs::read(old.join(BUNDLE_EXE))?, b"new");
        assert_eq!(fs::read(next.join(BUNDLE_EXE))?, b"old");
        Err(io::ErrorKind::PermissionDenied.into())
    });
    assert!(result.is_err());
    assert_eq!(fs::read(old.join(BUNDLE_EXE)).unwrap(), b"old");
    fs::create_dir(old.join("data")).unwrap();
    assert!(platform::identity(&old).is_err());
}
