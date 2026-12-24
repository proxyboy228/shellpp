//! Recovery on disposable profiles only. The parent owns the temporary
//! directory even when the writer exits without running Rust destructors.

mod common;

use std::io::{Read, Write};
use std::process::{self, Command, Stdio};

use common::{APP_VERSION, Env as TestProfile, new_password};
use rusqlite::{Connection, OpenFlags};
use secrecy::{ExposeSecret, SecretString};
use serde_json::json;
use shellpp_core::lock::FirstRunOptions;
use shellpp_core::model::types::RecordKind;
use shellpp_core::platform::OsKind;
use shellpp_core::platform::memory::MemoryPlatform;
use shellpp_core::service::dto::SettingsSetInput;
use shellpp_core::service::last_session::{
    SavedPane, SavedSession, SavedTab, SavedWindow, TabStyle,
};
use shellpp_core::store::{Store, StoreError, fail_open};
use shellpp_core::{Core, CoreConfig, CoreError};

fn layout(title: &str) -> Vec<SavedWindow> {
    vec![SavedWindow {
        tabs: vec![SavedTab {
            title: Some(title.into()),
            root: SavedPane::Leaf {
                session: SavedSession::Local { shell: None },
            },
        }],
        styles: vec![TabStyle {
            pinned: true,
            selected: true,
            color: None,
            dormant: true,
        }],
    }]
}

fn save(core: &Core) {
    core.save_device_preference("sftp_bookmarks", json!(["/example"]))
        .unwrap();
    core.last_session_save_with_window_state(layout("saved"), json!({"windows": [{"width": 960}]}))
        .unwrap();
}

fn check_saved(core: &Core) {
    assert_eq!(
        core.last_session().unwrap().unwrap().windows,
        layout("saved")
    );
    assert_eq!(
        core.device_preference("window_state").unwrap(),
        Some(json!({"windows": [{"width": 960}]}))
    );
    assert_eq!(
        core.device_preference("sftp_bookmarks").unwrap(),
        Some(json!(["/example"]))
    );
}

const CHILD_MODE: &str = "SHELLPP_TEST_RECOVERY_WRITER";

fn run_writer(mode: &str) -> ! {
    let config = CoreConfig {
        data_dir: std::env::current_dir().unwrap().join("data"),
        app_version: APP_VERSION.into(),
    };
    // Never open an existing profile, even if invoked by mistake.
    std::fs::create_dir(&config.data_dir).unwrap();
    let mut password = String::new();
    std::io::stdin().read_to_string(&mut password).unwrap();
    let platform = MemoryPlatform::new().platform(OsKind::Windows, "WRITER");
    let core = Core::open(config.clone(), platform).unwrap();
    core.first_run_setup_with(
        SecretString::from(password),
        FirstRunOptions {
            remember_device: false,
        },
    )
    .unwrap();
    core.last_session_save(layout("old")).unwrap();
    save(&core);
    if mode == "committed" {
        process::exit(73);
    }

    // Interrupt a subsequent clear inside the real Store::write transaction.
    // This profile has a last_session and no workspaces in the same class.
    assert_eq!(mode, "uncommitted");
    let vault = core.vaults().unwrap()[0].vault_id;
    drop(core);
    let (mut store, _) = Store::open(&config.data_dir, APP_VERSION).unwrap();
    let rows = store
        .records(&vault, Some(&[RecordKind::LastSession.class()]))
        .unwrap();
    assert_eq!(rows.len(), 1);
    let id = rows[0].record_id;
    store
        .write::<()>(|tx| {
            tx.record_delete(&vault, &id)?;
            assert!(tx.record(&vault, &id)?.is_none());
            process::exit(74);
        })
        .unwrap();
    unreachable!()
}

#[test]
fn abrupt_exit_keeps_the_last_commit() {
    if let Ok(mode) = std::env::var(CHILD_MODE) {
        run_writer(&mode);
    }
    for (mode, code) in [("committed", 73), ("uncommitted", 74)] {
        let profile = TestProfile::new();
        let password = new_password();
        let mut writer = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "abrupt_exit_keeps_the_last_commit"])
            .current_dir(profile.dir.path())
            .env(CHILD_MODE, mode)
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        // The generated test password goes through an anonymous pipe only.
        writer
            .stdin
            .take()
            .unwrap()
            .write_all(password.expose_secret().as_bytes())
            .unwrap();
        assert_eq!(writer.wait().unwrap().code(), Some(code), "{mode}");
        let core = profile.open();
        core.unlock(password).unwrap();
        check_saved(&core);
        core.last_session_save(layout("next")).unwrap();
        assert_eq!(
            core.last_session().unwrap().unwrap().windows,
            layout("next")
        );
    }
}

fn remembered_profile() -> (TestProfile, SecretString) {
    let profile = TestProfile::new();
    let password = new_password();
    let core = profile.open();
    core.first_run_setup_with(password.clone(), FirstRunOptions::default())
        .unwrap();
    save(&core);
    (profile, password)
}

#[test]
fn bad_settings_and_rejected_layout_do_not_replace_good_data() {
    let (profile, _) = remembered_profile();
    {
        // The normal setter rejects malformed JSON. Seed only this closed
        // fixture's local_settings, including a valid non-default neighbor.
        let path = profile
            .config()
            .data_dir
            .join(shellpp_core::ids::DB_FILE_NAME);
        let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE).unwrap();
        db.execute_batch(
            r#"INSERT OR REPLACE INTO local_settings (key, value) VALUES
                ('appearance.ui_theme', '{'),
                ('appearance.ui_zoom', '-1'),
                ('view.hosts.layout', '"list"');"#,
        )
        .unwrap();
    }
    let core = profile.open();
    assert!(core.try_device_unlock().unwrap());
    let settings = core.settings_get().unwrap();
    assert_eq!(settings["appearance.ui_theme"], json!("auto"));
    assert_eq!(settings["appearance.ui_zoom"], json!(1.0));
    assert_eq!(settings["view.hosts.layout"], json!("list"));
    assert!(matches!(
        core.last_session_save_with_window_state(layout("bad"), json!({"windows": []})),
        Err(CoreError::Validation(_))
    ));
    check_saved(&core);
    core.settings_set(SettingsSetInput {
        values: [("appearance.ui_theme".into(), json!("dark"))].into(),
        reset: Vec::new(),
    })
    .unwrap();
    drop(core);
    let core = profile.open();
    assert!(core.try_device_unlock().unwrap());
    assert_eq!(
        core.settings_get().unwrap()["appearance.ui_theme"],
        json!("dark")
    );
    check_saved(&core);
}

#[test]
fn unavailable_keychain_allows_password_then_device_unlock_again() {
    let (profile, password) = remembered_profile();
    profile.mem.secret_store.set_available(false);
    let core = profile.open();
    assert!(!core.try_device_unlock().unwrap());
    assert!(matches!(core.last_session(), Err(CoreError::Locked)));
    core.unlock(password).unwrap();
    check_saved(&core);
    drop(core);
    profile.mem.secret_store.set_available(true);
    let core = profile.open();
    assert!(core.try_device_unlock().unwrap());
    check_saved(&core);
}

#[test]
fn transient_open_error_leaves_the_profile_reusable() {
    let (profile, _) = remembered_profile();
    fail_open::next(1);
    let result = Core::open(
        profile.config(),
        profile.mem.platform(OsKind::Windows, "TEST-PC"),
    );
    assert!(matches!(result, Err(CoreError::Store(StoreError::Io(_)))));
    let core = profile.open();
    assert!(core.try_device_unlock().unwrap());
    check_saved(&core);
}
