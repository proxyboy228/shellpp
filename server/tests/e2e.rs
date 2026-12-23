//! Sync end to end: two (or three) devices of the real client against the
//! real server in this process (docs/sync-protocol.md, section 12, "Sync
//! E2E"; plan run 7, section 4). On SQLite by default, on PostgreSQL with
//! `SHELLPP_TEST_POSTGRES=docker`.

mod support;

use std::sync::{Barrier, mpsc};

use secrecy::SecretString;
use serde_json::{Value, json};
use shellpp_core::CoreError;
use shellpp_core::service::dto::RecordType;
use shellpp_core::service::{ConflictChoice, SignInInput, SignInOutcome};
use shellpp_server::db::{DbError, TxKind, Ty, Val};
use shellpp_sync_api::api::Registration;
use support::*;
use uuid::Uuid;

fn done(outcome: SignInOutcome) {
    assert!(
        matches!(outcome, SignInOutcome::Done(_)),
        "sign-in finished"
    );
}

/// Device A registers with local data; device B restores from sync; edits
/// travel both ways; B's copy opens with the account password.
#[test]
fn register_restore_and_sync_both_ways() {
    let server = Server::start();
    let password = new_password();
    let email = email();
    let a = Client::local("A", &password);
    a.host("a.example.com");
    let status = a.register(&server, &email, &password);
    assert!(status.bound && status.signed_in);
    assert_eq!(status.pending, 0, "the first push sent everything");

    let b = Client::empty("B");
    done(b.sign_in(&server, &email, &password));
    assert_eq!(b.addresses(), vec!["a.example.com"]);
    assert!(
        !b.status().recovery_mismatch,
        "the server's recovery wrap holds the key"
    );

    b.host("b.example.com");
    b.sync();
    a.sync();
    assert_eq!(a.addresses(), vec!["a.example.com", "b.example.com"]);

    // B's local copy opens with the account password after a restart.
    let b = b.reopen("B");
    b.core
        .unlock(password.clone())
        .expect("unlocks with the account password");
    assert_eq!(b.addresses(), vec!["a.example.com", "b.example.com"]);
    // A's copy still opens with the same password too.
    let a = a.reopen("A");
    a.core
        .unlock(password)
        .expect("registration kept the password");
}

/// Registration on an invite-only server needs a code; a wrong password
/// for the local copy is refused before anything is sent.
#[test]
fn invite_only_registration_and_password_check() {
    let server = Server::with(Options {
        registration: Registration::Invite,
        ..Options::default()
    });
    let password = new_password();
    let a = Client::local("A", &password);
    let wrong = a.core.sync_register(SignInInput {
        origin: server.origin.clone(),
        email: email(),
        password: new_password(),
        registration_code: None,
    });
    assert!(matches!(wrong, Err(CoreError::InvalidPassword)));
    let closed = a.core.sync_register(SignInInput {
        origin: server.origin.clone(),
        email: email(),
        password: password.clone(),
        registration_code: None,
    });
    match closed {
        Err(CoreError::Sync(error)) => assert_eq!(error.code(), "registration_closed"),
        other => panic!("expected registration_closed, got {other:?}"),
    }
    let code = shellpp_server::admin::invite(&server.db, 1, 7, None).expect("invite");
    let status = a
        .core
        .sync_register(SignInInput {
            origin: server.origin.clone(),
            email: email(),
            password,
            registration_code: Some(SecretString::from(code)),
        })
        .expect("registered with the code");
    assert!(status.bound);
}

/// Concurrent edits of one host produce one conflict copy, the same on
/// both devices; resolving it on one device clears it on both.
#[test]
fn concurrent_edits_make_one_conflict_copy_on_both_devices() {
    let server = Server::start();
    let password = new_password();
    let email = email();
    let a = Client::local("A", &password);
    let host = a.host("db.example.com");
    a.register(&server, &email, &password);
    let b = Client::empty("B");
    done(b.sign_in(&server, &email, &password));

    a.save(
        Some(host),
        RecordType::Host,
        json!({"address": "db.example.com", "label": "from A"}),
    );
    b.save(
        Some(host),
        RecordType::Host,
        json!({"address": "db.example.com", "label": "from B"}),
    );
    a.sync();
    let report = b.sync();
    assert_eq!(report.conflicts, 1, "B's push meets A's version");
    a.sync();
    b.sync();
    let a_conflicts = a.core.sync_conflicts().expect("conflicts");
    let b_conflicts = b.core.sync_conflicts().expect("conflicts");
    assert_eq!(a_conflicts.len(), 1);
    assert_eq!(b_conflicts.len(), 1);
    assert_eq!(a_conflicts[0].conflict_id, b_conflicts[0].conflict_id);
    // The comparison names the field that differs (UI 13.6).
    assert!(b_conflicts[0].differences.iter().any(|d| d.path == "label"));
    assert_eq!(
        a.data(host)["label"],
        b.data(host)["label"],
        "both show the winner"
    );

    // Keep the copy's version on B: A gets it, and the copy is gone on both.
    let losing = b_conflicts[0].losing_data.clone().expect("losing data");
    b.core
        .sync_conflict_resolve(b_conflicts[0].conflict_id, ConflictChoice::Copy)
        .expect("resolved");
    b.sync();
    a.sync();
    assert!(a.core.sync_conflicts().expect("conflicts").is_empty());
    assert!(b.core.sync_conflicts().expect("conflicts").is_empty());
    assert_eq!(a.data(host)["label"], losing["label"]);
}

/// Edit versus delete: the edit wins as a conflict copy only when it is
/// the newer stamp; a delete from the other device goes to Recently
/// deleted, and Restore brings the host back under its id on both.
#[test]
fn deletes_go_to_recently_deleted_and_restore_under_the_same_id() {
    let server = Server::start();
    let password = new_password();
    let email = email();
    let a = Client::local("A", &password);
    let host = a.host("web.example.com");
    a.register(&server, &email, &password);
    let b = Client::empty("B");
    done(b.sign_in(&server, &email, &password));

    a.delete(host);
    a.sync();
    b.sync();
    assert!(b.addresses().is_empty(), "the tombstone reached B");
    let deleted = b.core.recently_deleted_list().expect("list");
    assert_eq!(deleted.len(), 1);
    assert_eq!(deleted[0].record_id, host);
    assert!(deleted[0].from_sync);
    assert_eq!(deleted[0].title, "web.example.com");
    // A keeps its own entry for its local deletion.
    assert_eq!(a.core.recently_deleted_list().expect("list").len(), 1);

    let restored = b.core.recently_deleted_restore(&[host]).expect("restored");
    assert_eq!(restored, vec![host]);
    b.sync();
    a.sync();
    assert_eq!(a.addresses(), vec!["web.example.com"]);
    assert_eq!(b.addresses(), vec!["web.example.com"]);
    assert!(b.core.recently_deleted_list().expect("list").is_empty());
    // A's entry went away when the record came back.
    assert!(a.core.recently_deleted_list().expect("list").is_empty());

    // Edit on B while A deletes: one of them wins, nothing is lost.
    a.delete(host);
    b.save(
        Some(host),
        RecordType::Host,
        json!({"address": "web.example.com", "label": "edited"}),
    );
    a.sync();
    b.sync();
    a.sync();
    let live_a = a.addresses();
    let live_b = b.addresses();
    assert_eq!(live_a, live_b, "both devices agree");
    let conflicts = b.core.sync_conflicts().expect("conflicts").len()
        + b.core.recently_deleted_list().expect("list").len();
    assert!(
        conflicts >= 1,
        "the losing side is kept as a copy or in Recently deleted"
    );
}

/// Sign-in on a device with its own data merges it (data-model 18.5):
/// new record ids, a host with an account host's natural key is dropped and
/// references move to the account's record; nothing local is lost.
#[test]
fn sign_in_with_local_data_merges_without_losing_anything() {
    let server = Server::start();
    let password = new_password();
    let email = email();
    let a = Client::local("A", &password);
    a.host("shared.example.com");
    a.register(&server, &email, &password);

    let b_password = new_password();
    let b = Client::local("B", &b_password);
    let group = b.save(None, RecordType::Group, json!({"name": "Lab"}));
    let local_host = b.save(
        None,
        RecordType::Host,
        json!({"address": "lab.example.com", "group_id": group.to_string()}),
    );
    b.host("shared.example.com");
    let old_vault = b.vault_id();
    done(b.sign_in(&server, &email, &password));
    assert_ne!(
        b.vault_id(),
        old_vault,
        "the account's vault replaced the local one"
    );
    assert_eq!(b.addresses(), vec!["lab.example.com", "shared.example.com"]);
    // New ids, and the group reference follows the group's new id.
    let views = b.views(&[RecordType::Group]);
    assert_eq!(views.len(), 1);
    let new_group = views[0].record_id();
    assert_ne!(new_group, group);
    let lab = b
        .views(&[RecordType::Host])
        .into_iter()
        .find(|view| matches!(view, shellpp_core::service::dto::RecordView::Host(h) if h.data["address"] == "lab.example.com"))
        .expect("lab host");
    assert_ne!(lab.record_id(), local_host);
    match lab {
        shellpp_core::service::dto::RecordView::Host(host) => {
            assert_eq!(host.data["group_id"], Value::String(new_group.to_string()));
        }
        _ => unreachable!(),
    }
    b.sync();
    a.sync();
    assert_eq!(a.addresses(), vec!["lab.example.com", "shared.example.com"]);
    // B's local copy now opens with the account password.
    let b = b.reopen("B");
    b.core.unlock(password).expect("account password");
    assert_eq!(b.addresses(), vec!["lab.example.com", "shared.example.com"]);
    // The pre-merge backup exists.
    let backups = std::fs::read_dir(b.dir.path().join("data").join("backups"))
        .map(|dir| dir.count())
        .unwrap_or(0);
    assert!(backups >= 1, "a backup was written before the merge");
}

/// Log out keeping the local copy, change things offline, sign in again:
/// a rebind with a full resync; the server gets the offline changes.
#[test]
fn sign_out_keep_local_then_rebind() {
    let server = Server::start();
    let password = new_password();
    let email = email();
    let a = Client::local("A", &password);
    a.host("one.example.com");
    a.register(&server, &email, &password);
    let vault = a.vault_id();
    a.core.sync_sign_out(false).expect("signed out");
    assert!(!a.status().bound);
    assert_eq!(
        a.addresses(),
        vec!["one.example.com"],
        "the local copy stays"
    );
    a.host("offline.example.com");
    done(a.sign_in(&server, &email, &password));
    assert_eq!(a.vault_id(), vault, "rebind keeps the vault");
    a.sync();
    let b = Client::empty("B");
    done(b.sign_in(&server, &email, &password));
    assert_eq!(
        b.addresses(),
        vec!["offline.example.com", "one.example.com"]
    );
}

/// A password change on A signs B out; B signs in again with the new
/// password (a rebind) and both keep syncing.
#[test]
fn password_change_signs_the_other_device_out() {
    let server = Server::start();
    let password = new_password();
    let email = email();
    let a = Client::local("A", &password);
    a.host("p.example.com");
    a.register(&server, &email, &password);
    let b = Client::empty("B");
    done(b.sign_in(&server, &email, &password));

    let new = new_password();
    a.core
        .password_change(password.clone(), new.clone())
        .expect("changed");
    a.host("after.example.com");
    a.sync();
    let result = b.core.sync_now();
    assert!(result.is_err(), "B's refresh token was revoked");
    assert!(!b.status().signed_in);
    assert!(b.status().bound, "still bound, signed out");

    done(b.sign_in_after_change(&server, &email, &new));
    assert_eq!(b.addresses(), vec!["after.example.com", "p.example.com"]);
    // A opens with the new password.
    let a = a.reopen("A");
    a.core.unlock(new).expect("new password");
}

/// TOTP: enabling it makes the next sign-in ask for a code; a wrong code
/// keeps the ticket, the right one finishes.
#[test]
fn totp_sign_in() {
    let server = Server::start();
    let password = new_password();
    let email = email();
    let a = Client::local("A", &password);
    a.register(&server, &email, &password);
    let setup = a.core.sync_totp_setup(password.clone()).expect("setup");
    let secret = secrecy::ExposeSecret::expose_secret(&setup.secret).to_owned();
    let key = totp_key(&secret);
    a.core
        .sync_totp_enable(&shellpp_server::secrets::totp_code(&key, totp_now()))
        .expect("enabled");

    let b = Client::empty("B");
    let outcome = b.sign_in(&server, &email, &password);
    assert_eq!(outcome, SignInOutcome::TotpRequired);
    // A wrong code keeps the ticket; the right one (the next step: the
    // current one was used by the enable) finishes.
    let right = shellpp_server::secrets::totp_code(&key, totp_now() + 30);
    let wrong = if right == "000000" {
        "111111"
    } else {
        "000000"
    };
    assert!(b.core.sync_sign_in_totp(wrong).is_err());
    done(b.core.sync_sign_in_totp(&right).expect("the right code"));
    assert!(b.status().signed_in);
    // The device id is the one the login was made with: the server's row
    // of B's tokens is B's own (review of run 13: a first run made a
    // second id at the TOTP step).
    let local = b.core.device_id_for_test().expect("meta").expect("an id");
    let devices = b.core.sync_devices().expect("devices");
    let current: Vec<_> = devices.iter().filter(|device| device.current).collect();
    assert_eq!(current.len(), 1, "{:?}", devices.len());
    assert_eq!(current[0].device_id, local);
}

/// Review of run 13: a TOTP step left waiting on an empty device ends when
/// the user makes a local vault instead: its tokens bind nothing.
#[test]
fn a_new_local_vault_ends_a_waiting_totp_step() {
    let server = Server::start();
    let password = new_password();
    let email = email();
    let a = Client::local("A", &password);
    a.register(&server, &email, &password);
    let setup = a.core.sync_totp_setup(password.clone()).expect("setup");
    let secret = secrecy::ExposeSecret::expose_secret(&setup.secret).to_owned();
    let key = totp_key(&secret);
    a.core
        .sync_totp_enable(&shellpp_server::secrets::totp_code(&key, totp_now()))
        .expect("enabled");

    let b = Client::empty("B");
    assert_eq!(
        b.sign_in(&server, &email, &password),
        SignInOutcome::TotpRequired
    );
    b.core
        .first_run_setup(new_password())
        .expect("a local vault");
    let right = shellpp_server::secrets::totp_code(&key, totp_now() + 30);
    assert!(matches!(
        b.core.sync_sign_in_totp(&right),
        Err(CoreError::WrongState)
    ));
    assert!(!b.status().signed_in);
}

/// D175 from the client's side: a code answered with a delay (`429`) keeps
/// the login ticket, and the right code after `Retry-After` finishes the
/// same sign-in without the password again (SP 8: wait and retry).
#[test]
fn a_delayed_totp_code_keeps_the_ticket() {
    let server = Server::start();
    let password = new_password();
    let email = email();
    let a = Client::local("A", &password);
    a.register(&server, &email, &password);
    let setup = a.core.sync_totp_setup(password.clone()).expect("setup");
    let secret = secrecy::ExposeSecret::expose_secret(&setup.secret).to_owned();
    let key = totp_key(&secret);
    a.core
        .sync_totp_enable(&shellpp_server::secrets::totp_code(&key, totp_now()))
        .expect("enabled");

    let b = Client::empty("B");
    assert_eq!(
        b.sign_in(&server, &email, &password),
        SignInOutcome::TotpRequired
    );
    let right = shellpp_server::secrets::totp_code(&key, totp_now() + 30);
    let wrong = if right == "000000" {
        "111111"
    } else {
        "000000"
    };
    // The free failures of this address (D175: three).
    for _ in 0..3 {
        let error = b.core.sync_sign_in_totp(wrong).expect_err("a wrong code");
        assert_eq!(api_code(&error), "invalid_totp");
    }
    // Now even the right code waits.
    let error = b.core.sync_sign_in_totp(&right).expect_err("a delay");
    assert_eq!(api_code(&error), "rate_limited");
    let CoreError::Sync(shellpp_core::sync::HttpError::Api {
        retry_after: Some(seconds),
        ..
    }) = error
    else {
        panic!("a Retry-After: {error:?}");
    };
    std::thread::sleep(std::time::Duration::from_millis(seconds * 1_000 + 500));
    done(
        b.core
            .sync_sign_in_totp(&right)
            .expect("the kept ticket after the wait"),
    );
    assert!(b.status().signed_in);
}

fn api_code(error: &CoreError) -> String {
    match error {
        CoreError::Sync(error) => error.code(),
        other => format!("{other:?}"),
    }
}

fn totp_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("time")
        .as_secs()
}

fn totp_key(secret: &str) -> [u8; 20] {
    let bytes = data_encoding::BASE32_NOPAD
        .decode(secret.trim_end_matches('=').as_bytes())
        .expect("base32 secret");
    bytes.try_into().expect("20 bytes")
}

/// Deleting the account on A: B learns `account_deleted` and keeps its
/// local copy, unbound.
#[test]
fn account_deletion_keeps_local_copies() {
    let server = Server::start();
    let password = new_password();
    let email = email();
    let a = Client::local("A", &password);
    a.host("keep.example.com");
    a.register(&server, &email, &password);
    let b = Client::empty("B");
    done(b.sign_in(&server, &email, &password));
    a.core
        .sync_account_delete(password.clone(), None)
        .expect("deleted");
    assert!(!a.status().bound);
    let _ = b.core.sync_now();
    assert!(!b.status().bound, "B dropped the account");
    assert_eq!(b.addresses(), vec!["keep.example.com"]);
    assert_eq!(a.addresses(), vec!["keep.example.com"]);
}

/// Revoking B from A's device list signs B out.
#[test]
fn device_revoke_signs_that_device_out() {
    let server = Server::start();
    let password = new_password();
    let email = email();
    let a = Client::local("A", &password);
    a.register(&server, &email, &password);
    let b = Client::empty("B");
    done(b.sign_in(&server, &email, &password));
    let devices = a.core.sync_devices().expect("devices");
    assert_eq!(devices.len(), 2);
    let other = devices.iter().find(|device| !device.current).expect("B");
    a.core.sync_device_revoke(other.device_id).expect("revoked");
    let _ = b.core.sync_now();
    assert!(!b.status().signed_in);
}

/// The same host created offline on both devices is a duplicate pair;
/// Merge moves references to the kept one and deletes the other.
#[test]
fn duplicates_from_two_devices_merge() {
    let server = Server::start();
    let password = new_password();
    let email = email();
    let a = Client::local("A", &password);
    a.register(&server, &email, &password);
    let b = Client::empty("B");
    done(b.sign_in(&server, &email, &password));
    // The same group and host made on both devices before they sync; A's
    // host is in A's group.
    let group_a = a.save(None, RecordType::Group, json!({"name": "G"}));
    let on_a = a.save(
        None,
        RecordType::Host,
        json!({"address": "dup.example.com", "group_id": group_a.to_string()}),
    );
    let group_b = b.save(None, RecordType::Group, json!({"name": "G"}));
    let on_b = b.host("dup.example.com");
    a.sync();
    b.sync();
    let pairs = b.core.sync_duplicates().expect("pairs");
    assert_eq!(
        pairs.len(),
        2,
        "B's index had its own host and group when A's arrived"
    );
    for (pair, ids) in [("host", [on_a, on_b]), ("group", [group_a, group_b])] {
        let found = pairs
            .iter()
            .find(|item| item.type_name == pair)
            .unwrap_or_else(|| panic!("a {pair} pair"));
        assert!(ids.contains(&found.record_id) && ids.contains(&found.other_record_id));
        // Each side names the device of its last change (UI 13.6, 13.7).
        for side in [&found.left, &found.right] {
            let from_a = ids[0] == side.record_id;
            assert_eq!(side.this_device, !from_a);
            if from_a {
                assert_eq!(side.device_name.as_deref(), Some("A"));
            }
        }
    }
    // Made on B after the pull: a host in A's group that jumps through A's
    // host.
    let web = b.save(
        None,
        RecordType::Host,
        json!({"address": "web.example.com", "group_id": group_a.to_string(),
            "ssh": {"jump_chain": [on_a.to_string()]}}),
    );
    b.core
        .sync_duplicates_merge(group_b, group_a)
        .expect("groups merged");
    b.core
        .sync_duplicates_merge(on_b, on_a)
        .expect("hosts merged");
    b.sync();
    a.sync();
    assert_eq!(a.addresses(), vec!["dup.example.com", "web.example.com"]);
    assert_eq!(b.addresses(), vec!["dup.example.com", "web.example.com"]);
    assert!(b.core.sync_duplicates().expect("pairs").is_empty());
    // The links moved to the kept records, on both devices.
    for client in [&a, &b] {
        let data = client.data(web);
        assert_eq!(
            data["group_id"],
            json!(group_b.to_string()),
            "the group's hosts"
        );
        assert_eq!(
            data["ssh"]["jump_chain"],
            json!([on_b.to_string()]),
            "the jump host"
        );
        let groups: Vec<Uuid> = client
            .views(&[RecordType::Group])
            .iter()
            .map(|view| view.record_id())
            .collect();
        assert_eq!(groups, vec![group_b], "the other group is gone");
    }
}

/// A server quota: the push past it leaves the records pending, counted
/// as refused.
#[test]
fn quota_exceeded_keeps_records_pending() {
    let server = Server::with(Options {
        quota_max_records: Some(5),
        ..Options::default()
    });
    let password = new_password();
    let email = email();
    let a = Client::local("A", &password);
    a.register(&server, &email, &password);
    for i in 0..6 {
        a.host(&format!("q{i}.example.com"));
    }
    let report = a.sync();
    assert!(report.failed > 0, "some items were refused");
    let status = a.status();
    assert!(status.pending > 0, "refused records stay pending");
    assert!(status.failed > 0);
}

/// A server restored from a backup (`admin restored`): the device pushes
/// back what the server lost; no conflict copies (SQLite file copy).
#[test]
fn server_restore_gets_lost_records_back() {
    if on_postgres() {
        return; // The backup here is a file copy of the SQLite database.
    }
    let mut server = Server::start();
    let password = new_password();
    let email = email();
    let a = Client::local("A", &password);
    a.host("before.example.com");
    a.register(&server, &email, &password);
    let db_path = server.dir.path().join("server.db");
    let backup = server.dir.path().join("backup.db");
    server
        .db
        .batch(&format!("VACUUM INTO '{}'", backup.display()))
        .expect("backup");
    a.host("after.example.com");
    a.sync();
    // The restore: the server stops and its file is replaced by the backup.
    server.stop();
    server.db = shellpp_server::db::Db::open(&format!("sqlite:{}", backup.display())).expect("db");
    for suffix in ["", "-wal", "-shm"] {
        let mut name = db_path.clone().into_os_string();
        name.push(suffix);
        let _ = std::fs::remove_file(std::path::PathBuf::from(name));
    }
    std::fs::copy(&backup, &db_path).expect("restore");
    server.resume();
    shellpp_server::admin::restored(&server.db).expect("restored");
    let report = a.sync();
    assert!(report.restored, "the new generation started the restore");
    assert_eq!(report.conflicts, 0);
    let b = Client::empty("B");
    done(b.sign_in(&server, &email, &password));
    assert_eq!(
        b.addresses(),
        vec!["after.example.com", "before.example.com"]
    );
}

/// Review finding (principle 3): a server restored while the device was
/// signed out. The rebind stores no generation to compare, but it starts a
/// full resync: what the backup lacks is pushed back, and a version older
/// than the one this device synced (an edit, a deletion) loses to it, so
/// nothing made before the sign-out is lost.
#[test]
fn server_restore_while_signed_out_is_caught_by_the_rebind() {
    if on_postgres() {
        return; // The backup here is a file copy of the SQLite database.
    }
    let mut server = Server::start();
    let password = new_password();
    let email = email();
    let a = Client::local("A", &password);
    a.host("before.example.com");
    let edited = a.host("edit.example.com");
    let deleted = a.host("deleted.example.com");
    a.register(&server, &email, &password);
    let db_path = server.dir.path().join("server.db");
    let backup = server.dir.path().join("backup.db");
    server
        .db
        .batch(&format!("VACUUM INTO '{}'", backup.display()))
        .expect("backup");
    a.host("after.example.com");
    a.save(
        Some(edited),
        RecordType::Host,
        json!({"address": "edit.example.com", "label": "edited after the backup"}),
    );
    a.delete(deleted);
    a.sync();
    a.core.sync_sign_out(false).expect("signed out");
    // The restore while A is out of the account.
    server.stop();
    server.db = shellpp_server::db::Db::open(&format!("sqlite:{}", backup.display())).expect("db");
    for suffix in ["", "-wal", "-shm"] {
        let mut name = db_path.clone().into_os_string();
        name.push(suffix);
        let _ = std::fs::remove_file(std::path::PathBuf::from(name));
    }
    std::fs::copy(&backup, &db_path).expect("restore");
    server.resume();
    shellpp_server::admin::restored(&server.db).expect("restored");
    done(a.sign_in(&server, &email, &password));
    a.sync();
    assert_eq!(
        a.addresses(),
        vec![
            "after.example.com",
            "before.example.com",
            "edit.example.com"
        ],
        "the device lost nothing"
    );
    assert_eq!(a.data(edited)["label"], "edited after the backup");
    let b = Client::empty("B");
    done(b.sign_in(&server, &email, &password));
    assert_eq!(
        b.addresses(),
        vec![
            "after.example.com",
            "before.example.com",
            "edit.example.com"
        ],
        "the server has everything again, and the deletion"
    );
    assert_eq!(b.data(edited)["label"], "edited after the backup");
}

/// "My old password may be compromised": the change rotates the personal
/// vault through the server; the other device signs in again, learns the
/// new epoch through the chain and reads everything.
#[test]
fn password_change_with_rotation_reaches_the_other_device() {
    let server = Server::start();
    let password = new_password();
    let email = email();
    let a = Client::local("A", &password);
    a.host("r1.example.com");
    a.register(&server, &email, &password);
    let b = Client::empty("B");
    done(b.sign_in(&server, &email, &password));

    let new = new_password();
    a.core
        .password_change_rotating(password.clone(), new.clone())
        .expect("rotated");
    a.host("r2.example.com");
    a.sync();
    assert!(b.core.sync_now().is_err(), "B was signed out");
    done(b.sign_in_after_change(&server, &email, &new));
    assert_eq!(b.addresses(), vec!["r1.example.com", "r2.example.com"]);
    b.host("r3.example.com");
    b.sync();
    a.sync();
    assert_eq!(
        a.addresses(),
        vec!["r1.example.com", "r2.example.com", "r3.example.com"]
    );
    // B's copy opens with the new password; the new epoch is its own.
    let b = b.reopen("B");
    b.core.unlock(new).expect("new password");
    assert_eq!(b.addresses().len(), 3);
}

/// A recovery key reissue on a bound device: a new epoch and record on
/// the server; the other device signs in again and rebuilds its recovery
/// row from the new record, so the new key opens its copy.
#[test]
fn recovery_key_reissue_through_the_server() {
    let server = Server::start();
    let password = new_password();
    let email = email();
    let a = Client::local("A", &password);
    a.host("k.example.com");
    a.register(&server, &email, &password);
    let b = Client::empty("B");
    done(b.sign_in(&server, &email, &password));

    let issued = a
        .core
        .recovery_key_reissue(password.clone())
        .expect("reissued");
    let new_key = secrecy::ExposeSecret::expose_secret(&issued.recovery_key).to_owned();
    assert!(b.core.sync_now().is_err(), "B was signed out");
    done(b.sign_in(&server, &email, &password));
    let shown = b.core.recovery_key_show(password.clone()).expect("shown");
    assert_eq!(
        secrecy::ExposeSecret::expose_secret(&shown.recovery_key),
        new_key
    );
    // The new key opens B's local copy (its recovery row was rebuilt).
    let b = b.reopen("B");
    let fresh = new_password();
    b.core
        .recovery_unlock(SecretString::from(new_key), fresh)
        .expect("the new recovery key opens the copy");
    assert_eq!(b.addresses(), vec!["k.example.com"]);
}

/// A server restored from a backup made before a rotation: the device
/// stops with "rolled back", changes nothing, and after the user's re-post
/// the server has the epochs and every record again.
#[test]
fn rolled_back_server_epochs_are_reposted_on_request() {
    if on_postgres() {
        return; // The backup here is a file copy of the SQLite database.
    }
    let mut server = Server::start();
    let password = new_password();
    let email = email();
    let a = Client::local("A", &password);
    a.host("e1.example.com");
    a.register(&server, &email, &password);
    let db_path = server.dir.path().join("server.db");
    let backup = server.dir.path().join("backup.db");
    server
        .db
        .batch(&format!("VACUUM INTO '{}'", backup.display()))
        .expect("backup");
    a.core
        .recovery_key_reissue(password.clone())
        .expect("rotated");
    a.host("e2.example.com");
    a.sync();
    server.stop();
    server.db = shellpp_server::db::Db::open(&format!("sqlite:{}", backup.display())).expect("db");
    for suffix in ["", "-wal", "-shm"] {
        let mut name = db_path.clone().into_os_string();
        name.push(suffix);
        let _ = std::fs::remove_file(std::path::PathBuf::from(name));
    }
    std::fs::copy(&backup, &db_path).expect("restore");
    server.resume();
    shellpp_server::admin::restored(&server.db).expect("restored");

    // The restored server does not know A's newest refresh token: A is
    // signed out, and signing in again reports the rollback.
    assert!(a.core.sync_now().is_err());
    let again = a.core.sync_sign_in(SignInInput {
        origin: server.origin.clone(),
        email: email.clone(),
        password: password.clone(),
        registration_code: None,
    });
    match again {
        Err(CoreError::Sync(error)) => assert_eq!(error.code(), "rolled_back"),
        other => panic!("expected rolled_back, got {other:?}"),
    }
    match a.core.sync_now() {
        Err(CoreError::Sync(error)) => assert_eq!(error.code(), "rolled_back"),
        other => panic!("expected rolled_back, got {other:?}"),
    }
    assert_eq!(
        a.addresses(),
        vec!["e1.example.com", "e2.example.com"],
        "nothing changed"
    );
    a.core
        .sync_repost_epochs(password.clone())
        .expect("re-posted");
    a.sync();
    let b = Client::empty("B");
    done(b.sign_in(&server, &email, &password));
    assert_eq!(b.addresses(), vec!["e1.example.com", "e2.example.com"]);
}

/// Selective sync (section 6.10): a type turned off neither pulls nor
/// pushes; turned on again, a class-limited resync brings what the cursor
/// passed meanwhile.
#[test]
fn a_type_turned_on_again_gets_what_it_missed() {
    let server = Server::start();
    let password = new_password();
    let email = email();
    let a = Client::local("A", &password);
    a.register(&server, &email, &password);
    let b = Client::empty("B");
    done(b.sign_in(&server, &email, &password));
    let toggles = |client: &Client, on: bool| {
        client
            .core
            .settings_set(shellpp_core::service::dto::SettingsSetInput {
                values: std::collections::BTreeMap::from([(
                    "sync.toggles".to_owned(),
                    json!({"hosts": on}),
                )]),
                reset: Vec::new(),
            })
            .expect("toggles");
    };
    toggles(&b, false);
    a.host("while-off.example.com");
    a.sync();
    b.sync();
    assert!(b.addresses().is_empty(), "hosts are off on B");
    toggles(&b, true);
    b.sync();
    assert_eq!(
        b.addresses(),
        vec!["while-off.example.com"],
        "the resync brought it"
    );
}

/// Review finding (resync and section 6.10): a full resync of a class
/// while one of its types is off must leave that type's pending local edit
/// pending. The pulled version of the skipped type is received but not
/// applied; marking the synced revision from it would drop the local edit
/// from the push, and the devices would never meet again.
#[test]
fn a_resync_keeps_a_pending_edit_of_a_type_that_is_off() {
    use shellpp_core::service::snippets::RecordInput;
    let server = Server::start();
    let password = new_password();
    let email = email();
    let a = Client::local("A", &password);
    a.register(&server, &email, &password);
    let b = Client::empty("B");
    done(b.sign_in(&server, &email, &password));
    let rule = |client: &Client, record_id: Option<uuid::Uuid>, pattern: &str| {
        client
            .core
            .highlight_rule_save(RecordInput {
                vault_id: client.vault_id(),
                record_id,
                data: json!({"kind": "custom", "pattern": pattern, "color_dark": "#AA3311"})
                    .as_object()
                    .cloned()
                    .expect("object"),
            })
            .expect("rule saved")
            .record
            .record_id
    };
    let pattern = |client: &Client, id: uuid::Uuid| {
        client
            .core
            .highlight_rules_list(client.vault_id())
            .expect("rules")
            .into_iter()
            .find(|view| view.record.record_id == id)
            .and_then(|view| view.pattern)
    };
    let toggles = |client: &Client, value: Value| {
        client
            .core
            .settings_set(shellpp_core::service::dto::SettingsSetInput {
                values: std::collections::BTreeMap::from([("sync.toggles".to_owned(), value)]),
                reset: Vec::new(),
            })
            .expect("toggles");
    };
    let id = rule(&a, None, "first");
    a.sync();
    b.sync();
    assert_eq!(pattern(&b, id).as_deref(), Some("first"));
    // B stops syncing the appearance class, and both edit the rule.
    toggles(
        &b,
        json!({"highlight_rules": false, "terminal_themes": false}),
    );
    rule(&a, Some(id), "from-a");
    a.sync();
    rule(&b, Some(id), "from-b");
    // Themes back on, rules still off: a full resync of the class, which
    // receives A's version of the rule and must not apply or mark it.
    toggles(
        &b,
        json!({"highlight_rules": false, "terminal_themes": true}),
    );
    b.sync();
    // Rules back on: the two versions meet (a conflict, rule 5 of 6.7).
    toggles(
        &b,
        json!({"highlight_rules": true, "terminal_themes": true}),
    );
    b.sync();
    a.sync();
    b.sync();
    let on_a = pattern(&a, id);
    let on_b = pattern(&b, id);
    assert_eq!(on_a, on_b, "the devices meet again");
    let kept: Vec<String> = [on_a.clone()]
        .into_iter()
        .flatten()
        .chain(
            b.core
                .sync_conflicts()
                .expect("conflicts")
                .into_iter()
                .filter_map(|item| {
                    item.losing_data.and_then(|data| {
                        data.get("pattern")
                            .and_then(Value::as_str)
                            .map(str::to_owned)
                    })
                }),
        )
        .collect();
    assert!(
        kept.iter().any(|text| text == "from-b"),
        "B's edit is kept, as the winner or as the conflict copy: {kept:?}"
    );
    assert!(
        kept.iter().any(|text| text == "from-a"),
        "A's edit is kept too: {kept:?}"
    );
}

/// "Forgot password? → Restore from sync" (UI 13.2; section 5.2): the
/// recovery key resets the account password through the server with a new
/// personal epoch; the device unlocks, the other one is signed out and
/// signs in with the new password.
#[test]
fn recovery_through_the_server_resets_the_account_password() {
    let server = Server::start();
    let password = new_password();
    let email = email();
    let a = Client::empty("A");
    let key = a
        .core
        .first_run_setup(password.clone())
        .expect("first run")
        .recovery_key;
    a.host("rec.example.com");
    a.register(&server, &email, &password);
    let b = Client::empty("B");
    done(b.sign_in(&server, &email, &password));

    a.core.lock().expect("locked");
    let new = new_password();
    let status = a
        .core
        .recovery_unlock_server(key, new.clone(), &email, None)
        .expect("recovered through the server");
    assert_eq!(
        status.state,
        shellpp_core::service::dto::LockState::Unlocked
    );
    a.host("after-recovery.example.com");
    a.sync();
    assert!(b.core.sync_now().is_err(), "B was signed out");
    done(b.sign_in_after_change(&server, &email, &new));
    assert_eq!(
        b.addresses(),
        vec!["after-recovery.example.com", "rec.example.com"]
    );
    let a = a.reopen("A");
    assert!(a.core.unlock(password).is_err(), "the old password is gone");
    a.core
        .unlock(new)
        .expect("the new one opens the local copy");
}

// ---------------------------------------------------------------------------
// Token refresh (docs/sync-protocol.md, section 4.6; D93)
// ---------------------------------------------------------------------------

/// Every access token of the server expires now: the client's next call
/// gets `401 unauthenticated` and refreshes.
fn expire_access_tokens(server: &Server) {
    let past = Val::Time(shellpp_server::model::now() - time::Duration::seconds(1));
    server
        .db
        .tx(TxKind::Write, |tx| -> Result<(), DbError> {
            tx.exec("UPDATE access_tokens SET expires_at = ?", &[past])?;
            Ok(())
        })
        .expect("access tokens expired");
}

/// How many refresh tokens the server holds as used.
fn used_refresh_tokens(server: &Server) -> usize {
    server
        .db
        .tx(TxKind::Read, |tx| -> Result<usize, DbError> {
            let rows = tx.query(
                "SELECT token_hash FROM refresh_tokens WHERE used_at IS NOT NULL",
                &[],
                &[Ty::Bytes],
            )?;
            Ok(rows.len())
        })
        .expect("refresh tokens read")
}

/// The server's 60 s retry window passes (the server reads the wall clock,
/// so its uses move back) and the client's clock moves with it.
fn retry_window_passes(server: &Server, client: &Client) {
    let by = time::Duration::seconds(61);
    server
        .db
        .tx(TxKind::Write, |tx| -> Result<(), DbError> {
            let rows = tx.query(
                "SELECT token_hash, used_at FROM refresh_tokens WHERE used_at IS NOT NULL",
                &[],
                &[Ty::Bytes, Ty::Time],
            )?;
            for row in rows {
                let (Some(hash), Some(used_at)) = (row[0].bytes(), row[1].time()) else {
                    continue;
                };
                tx.exec(
                    "UPDATE refresh_tokens SET used_at = ? WHERE token_hash = ?",
                    &[Val::Time(used_at - by), Val::Bytes(hash.to_vec())],
                )?;
            }
            Ok(())
        })
        .expect("uses moved back");
    client.mem.clock.advance(std::time::Duration::from_secs(61));
}

/// Single flight (section 4.6): calls on several threads with an expired
/// access token refresh once. Overlapping refreshes with one token spend
/// the server's one retry (the first successor is marked used) or are a
/// reuse, and the device is signed out once the 60 s pass.
#[test]
fn parallel_calls_with_an_expired_access_token_refresh_once() {
    let server = Server::start();
    let password = new_password();
    let email = email();
    let a = Client::local("A", &password);
    a.host("a.example.com");
    a.register(&server, &email, &password);
    a.sync();
    expire_access_tokens(&server);
    let used_before = used_refresh_tokens(&server);

    const THREADS: usize = 8;
    let barrier = Barrier::new(THREADS);
    let results: Vec<Result<(), CoreError>> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..THREADS)
            .map(|index| {
                let (barrier, core) = (&barrier, &a.core);
                scope.spawn(move || {
                    barrier.wait();
                    if index % 4 == 3 {
                        core.sync_now().map(drop)
                    } else {
                        core.sync_devices().map(drop)
                    }
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().expect("thread"))
            .collect()
    });
    for result in &results {
        if let Err(error) = result {
            panic!("a parallel call failed: {error}");
        }
    }
    assert_eq!(
        used_refresh_tokens(&server),
        used_before + 1,
        "one refresh for all the calls"
    );

    // Past the retry window, with the access token expired again: the
    // stored refresh token is the live successor, not a spent one.
    retry_window_passes(&server, &a);
    expire_access_tokens(&server);
    let devices = a
        .core
        .sync_devices()
        .unwrap_or_else(|error| panic!("refresh after 60 s: {error}"));
    assert_eq!(devices.len(), 1);
    a.host("after.example.com");
    a.sync();
    assert!(a.status().signed_in, "the device is still signed in");
}

/// A refresh answered after the app locked keeps the rotated token (D93):
/// the device unlocks after the 60 s retry window and the next call
/// refreshes with the successor instead of reusing the spent token.
///
/// The race is made deterministic on the server: a transaction of the test
/// holds what the refresh locks (the database on SQLite, the user row on
/// PostgreSQL), so its answer cannot arrive before the app locks.
#[test]
fn a_refresh_answered_after_a_lock_keeps_the_rotated_token() {
    let server = Server::start();
    let password = new_password();
    let email = email();
    let a = Client::local("A", &password);
    a.register(&server, &email, &password);

    let mut raced = false;
    for attempt in 1..=3u64 {
        // A fresh unlock holds no access token: the next call refreshes.
        a.core.lock().expect("locked");
        a.core.unlock(password.clone()).expect("unlocked");
        let used_before = used_refresh_tokens(&server);
        let result = std::thread::scope(|scope| {
            let (held_tx, held_rx) = mpsc::channel::<()>();
            let (release_tx, release_rx) = mpsc::channel::<()>();
            let db = &server.db;
            let hold = scope.spawn(move || {
                db.tx(TxKind::Write, |tx| -> Result<(), DbError> {
                    let sql = format!("SELECT user_id FROM users{}", tx.for_update());
                    tx.query(&sql, &[], &[Ty::Uuid])?;
                    held_tx.send(()).expect("held");
                    let _ = release_rx.recv();
                    Ok(())
                })
            });
            held_rx.recv().expect("the server's rows are held");
            let call = scope.spawn(|| a.core.sync_devices().map(drop));
            // The refresh request is sent and waits on the held rows.
            std::thread::sleep(std::time::Duration::from_millis(400 * attempt));
            a.core.lock().expect("locked during the refresh");
            release_tx.send(()).expect("released");
            hold.join().expect("hold thread").expect("hold transaction");
            call.join().expect("call thread")
        });
        assert!(
            matches!(result, Err(CoreError::Locked)),
            "the call ends locked"
        );
        // The server rotated the token only if the request was in flight
        // when the app locked; otherwise the call stopped before sending.
        if used_refresh_tokens(&server) > used_before {
            raced = true;
            break;
        }
    }
    assert!(raced, "a refresh was answered after the lock");

    retry_window_passes(&server, &a);
    a.core.unlock(password).expect("unlocked");
    a.core
        .sync_devices()
        .unwrap_or_else(|error| panic!("refresh after the lock: {error}"));
    assert!(a.status().signed_in, "the device is still signed in");
}

#[test]
fn vault_filters_obey_hosts_switch_and_never_copy_device_history() {
    use shellpp_core::service::{
        dto::{RecordsRef, SettingsSetInput},
        snippets::RecordInput,
    };
    let server = Server::start();
    let password = new_password();
    let email = email();
    let a = Client::local("A", &password);
    a.register(&server, &email, &password);
    let b = Client::empty("B");
    done(b.sign_in(&server, &email, &password));
    let toggle = |enabled| {
        b.core
            .settings_set(SettingsSetInput {
                values: std::collections::BTreeMap::from([(
                    "sync.toggles".into(),
                    json!({"hosts": enabled}),
                )]),
                reset: vec![],
            })
            .unwrap();
    };
    let list = |c: &Client| c.core.host_filters(c.vault_id()).unwrap();
    toggle(false);
    for key in [
        "host_history",
        "host_view",
        "sftp_recovery_v1",
        "host_searches",
    ] {
        a.core
            .save_device_preference(key, json!(["private"]))
            .unwrap();
    }
    let save = |c: &Client, record_id, text: &str| {
        c.core
            .host_filter_save(RecordInput {
                vault_id: c.vault_id(),
                record_id,
                data: json!({"name":"prod","text":text,"tags":["web"]})
                    .as_object()
                    .unwrap()
                    .clone(),
            })
            .unwrap()
    };
    let id = save(&a, None, "is:favorite");
    a.sync();
    b.sync();
    assert!(list(&b).is_empty());
    toggle(true);
    b.sync();
    assert_eq!(list(&b), list(&a));
    assert_eq!(list(&b).len(), 1);
    for key in [
        "host_history",
        "host_view",
        "sftp_recovery_v1",
        "host_searches",
    ] {
        assert!(b.core.device_preference(key).unwrap().is_none());
    }
    save(&b, Some(id), "is:recent");
    save(&a, None, "is:all");
    b.sync();
    a.sync();
    b.sync();
    assert_eq!(list(&a), list(&b));
    assert_eq!(list(&a).len(), 2);
    a.core
        .record_delete(RecordsRef {
            vault_id: a.vault_id(),
            record_ids: vec![id],
        })
        .unwrap();
    a.sync();
    b.sync();
    assert_eq!(list(&b).len(), 1);
    assert_eq!(list(&b)[0].1.text, "is:all");
}
