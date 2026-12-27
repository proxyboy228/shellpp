//! Device-only RDP secrets never travel in a profile, snapshot or export.
mod common;

use common::{first_run, new_password};
use secrecy::{ExposeSecret, SecretString};
use serde_json::{Value, json};
use shellpp_core::service::dto::{CoreEventKind, DataExportInput, RecordsRef};
use uuid::Uuid;

const PROFILES: &str = "rdp_profiles_v1";

fn profile(id: Uuid) -> Value {
    json!({"id":id,"name":"Desktop","details":{"host":"desktop.example","port":3389,"username":"alice","domain":"TEST"},"via":null})
}

#[test]
fn password_is_private_survives_restore_and_is_unavailable_when_locked() {
    let u = first_run();
    let core = &u.core;
    let id = Uuid::now_v7();
    let entry = profile(id);
    let pw = new_password();
    core.save_rdp_profiles_with_password(json!([entry]), id, Some(pw.clone()))
        .unwrap();
    let rev = core.rdp_password_revisions().unwrap()[&id];
    core.last_session_save(Vec::new()).unwrap();
    assert!(core.last_session().unwrap().is_none());
    assert_eq!(
        core.device_preference(PROFILES).unwrap(),
        Some(json!([entry]))
    );
    assert!(core.device_preference("rdp_credentials_v1").is_err());
    assert!(
        core.save_device_preference("rdp_credentials_v1", Value::Null)
            .is_err()
    );
    let export = core.data_export(DataExportInput::default()).unwrap();
    assert!(!export.text.expose_secret().contains(pw.expose_secret()));
    assert!(!export.text.expose_secret().contains("desktop.example"));
    core.lock().unwrap();
    assert!(core.rdp_password(&entry, rev).is_err());
    assert!(core.rdp_password_revisions().is_err());
    core.unlock(u.password.clone()).unwrap();
    assert!(core.rdp_password(&entry, rev).unwrap().expose_secret() == pw.expose_secret());
    core.save_rdp_profiles_with_password(json!([entry]), id, Some(new_password()))
        .unwrap();
    assert!(core.rdp_password(&entry, rev).is_err());
    let rev = core.rdp_password_revisions().unwrap()[&id];
    core.save_rdp_profiles_with_password(json!([entry]), id, None)
        .unwrap();
    assert!(core.rdp_password(&entry, rev).is_err());
    assert!(core.rdp_password_revisions().unwrap().is_empty());
}

#[test]
fn account_route_or_destination_changes_drop_only_the_affected_secret() {
    let u = first_run();
    let core = &u.core;
    let id = Uuid::now_v7();
    let second = Uuid::now_v7();
    let entry = profile(id);
    let other = profile(second);
    let list = json!([entry, other]);
    core.save_rdp_profiles_with_password(list.clone(), second, Some(new_password()))
        .unwrap();
    let rev2 = core.rdp_password_revisions().unwrap()[&second];
    for (path, changed) in [
        ("/details/host", json!("new.example")),
        ("/details/port", json!(3390)),
        ("/details/username", json!("bob")),
        ("/details/domain", json!("NEW")),
        (
            "/via",
            json!([{"vault_id":Uuid::now_v7(),"record_id":Uuid::now_v7()},"bastion.example",22]),
        ),
    ] {
        core.save_rdp_profiles_with_password(list.clone(), id, Some(new_password()))
            .unwrap();
        let rev = core.rdp_password_revisions().unwrap()[&id];
        let mut modified = entry.clone();
        *modified.pointer_mut(path).unwrap() = changed;
        assert!(core.rdp_password(&modified, rev).is_err());
        core.save_device_preference(PROFILES, json!([modified, other]))
            .unwrap();
        assert!(core.rdp_password(&entry, rev).is_err());
        core.save_device_preference(PROFILES, list.clone()).unwrap();
        assert!(core.rdp_password(&entry, rev).is_err());
        assert!(core.rdp_password(&other, rev2).is_ok());
    }
    assert!(
        core.save_rdp_profiles_with_password(
            list.clone(),
            second,
            Some(SecretString::from("a".repeat(4097)))
        )
        .is_err()
    );
    assert!(core.rdp_password(&other, rev2).is_ok());
    core.save_device_preference(PROFILES, Value::Null).unwrap();
    assert!(core.rdp_password_revisions().unwrap().is_empty());
    assert!(core.rdp_password(&other, rev2).is_err());
}

#[test]
fn desktop_changes_only_rewrite_the_affected_row_and_keep_passwords_separate() {
    let u = first_run();
    let id = Uuid::parse_str("9c8c0cfa-dda2-42d2-b20b-b3b4127ae6fd").unwrap();
    let other = Uuid::now_v7();
    let row = profile(id);
    let second = profile(other);
    let (empty, none) = u.core.rdp_profiles().unwrap();
    let write = |expected: &Value, versions: &_, list: Value, password| {
        u.core
            .save_rdp_profiles_if_unchanged(expected, versions, list, password)
    };
    write(&empty, &none, json!([row, second]), None).unwrap();
    let (list, versions) = u.core.rdp_profiles().unwrap();
    assert_eq!(list, json!([row, second]));
    let changes = || {
        u.env
            .take_events()
            .into_iter()
            .filter_map(|event| match event.kind {
                CoreEventKind::RecordsChanged {
                    record_ids,
                    classes,
                    ..
                } => Some((record_ids, classes)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let initial = changes();
    assert_eq!(initial.len(), 1);
    assert_eq!(initial[0].0.len(), 2);
    assert!(initial[0].0.iter().all(|v| v.get_version_num() == 7));
    assert_eq!(initial[0].1, vec![shellpp_sync_api::classes::HOSTS]);
    assert!(write(&empty, &none, json!([]), None).is_err());
    write(
        &list,
        &versions,
        list.clone(),
        Some((id, Some(new_password()))),
    )
    .unwrap();
    let local = changes();
    assert_eq!(local.len(), 1);
    assert_eq!(local[0].1, vec![shellpp_sync_api::classes::WORKSPACES]);
    assert!(write(&list, &versions, json!([second]), None).is_err());
    let (_, current) = u.core.rdp_profiles().unwrap();
    let mut renamed = row.clone();
    renamed["name"] = json!("Renamed");
    write(&list, &current, json!([renamed, second]), None).unwrap();
    let edits = changes();
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0].0.len(), 1);
    assert!(initial[0].0.contains(&edits[0].0[0]));
    assert_eq!(edits[0].1, vec![shellpp_sync_api::classes::HOSTS]);
    assert!(u.core.rdp_password(&row, current[&id]).is_err());
    assert!(u.core.rdp_password(&renamed, current[&id]).is_ok());
    let (latest, _) = u.core.rdp_profiles().unwrap();
    write(&latest, &current, latest.clone(), None).unwrap();
    assert!(changes().is_empty());
}

#[test]
fn editing_an_older_desktop_preserves_card_order_and_new_desktops_go_first() {
    let u = first_run();
    let first = profile(Uuid::now_v7());
    let mut second = profile(Uuid::now_v7());
    let third = profile(Uuid::now_v7());
    let save = |list: Value| {
        let (before, revisions) = u.core.rdp_profiles().unwrap();
        u.core
            .save_rdp_profiles_if_unchanged(&before, &revisions, list, None)
            .unwrap();
        u.core.rdp_profiles().unwrap().0
    };
    assert_eq!(save(json!([first, second])), json!([first, second]));
    second["tags"] = json!(["Favorite"]);
    assert_eq!(save(json!([first, second])), json!([first, second]));
    second["name"] = json!("Renamed");
    assert_eq!(save(json!([second, first])), json!([first, second]));
    assert_eq!(
        save(json!([third, first, second])),
        json!([third, first, second])
    );
}

#[test]
fn unknown_fields_and_duplicate_ids_never_enter_a_desktop_record() {
    let u = first_run();
    let id = Uuid::now_v7();
    let host = u.host(json!({"address":"example.org"}));
    let row = profile(id);
    let (empty, none) = u.core.rdp_profiles().unwrap();
    let rejected = |list| {
        assert!(
            u.core
                .save_rdp_profiles_if_unchanged(&empty, &none, list, None)
                .is_err()
        );
        assert_eq!(u.core.rdp_profiles().unwrap().0, empty);
    };
    rejected(json!([row, row]));
    rejected(json!([profile(host.record_id)]));
    for key in [
        "password",
        "clipboard",
        "certificate",
        "allow_tls_only",
        "target_id",
    ] {
        let mut invalid = row.clone();
        invalid[key] = json!(true);
        rejected(json!([invalid]));
    }
    let mut invalid = row.clone();
    invalid["details"]["password"] = json!("not-a-profile-field");
    rejected(json!([invalid]));
    let mut invalid = row.clone();
    invalid["via"] = json!([{
        "vault_id":u.vault_id, "record_id":host.record_id, "password":"not-a-link-field"
    },"example.org",22]);
    rejected(json!([invalid]));
    let mut bad = row.clone();
    bad["details"]["port"] = json!(0);
    rejected(json!([bad]));
}

#[test]
fn deleting_a_group_moves_its_desktop_to_the_nearest_parent_without_changing_the_account() {
    let u = first_run();
    let parent = u.group(json!({"name":"Parent"}));
    let child = u.group(json!({"name":"Child","parent_id":parent.record_id}));
    let id = Uuid::now_v7();
    let mut row = profile(id);
    row["group_id"] = json!(child.record_id);
    u.core
        .save_rdp_profiles_with_password(json!([row]), id, Some(new_password()))
        .unwrap();
    let rev = u.core.rdp_password_revisions().unwrap()[&id];
    for (group, destination) in [
        (child.record_id, Some(parent.record_id)),
        (parent.record_id, None),
    ] {
        u.core
            .record_delete(RecordsRef {
                vault_id: u.vault_id,
                record_ids: vec![group],
            })
            .unwrap();
        let (list, versions) = u.core.rdp_profiles().unwrap();
        assert_eq!(list[0]["group_id"], json!(destination));
        assert_eq!(versions[&id], rev);
        assert!(u.core.rdp_password(&list[0], rev).is_ok());
    }
}
