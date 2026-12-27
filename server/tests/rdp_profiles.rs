//! Real sync traffic between two isolated vaults and the test server.
//! Neither the RDP endpoint nor the SSH gateway is ever contacted.

mod support;

use serde_json::{Value, json};
use shellpp_core::service::dto::{RecordType, SettingsSetInput};
use shellpp_core::service::{ConflictChoice, SignInOutcome};
use support::*;
use uuid::Uuid;

fn desktop(id: Uuid, name: &str) -> Value {
    json!({
        "id": id, "name": name, "via": null,
        "details": {
            "host": "desktop.example.org", "port": 3389,
            "username": "alex", "domain": "LAB"
        },
        "tags": ["Office", "Favorite"]
    })
}

fn replace(client: &Client, list: Value) {
    let (previous, revisions) = client.core.rdp_profiles().unwrap();
    client
        .core
        .save_rdp_profiles_if_unchanged(&previous, &revisions, list, None)
        .unwrap();
}

fn hosts(client: &Client, enabled: bool) {
    client
        .core
        .settings_set(SettingsSetInput {
            values: std::collections::BTreeMap::from([(
                "sync.toggles".into(),
                json!({"hosts": enabled}),
            )]),
            reset: vec![],
        })
        .unwrap();
}

#[test]
fn desktops_follow_hosts_but_passwords_and_trust_stay_local() {
    let server = Server::start();
    let password = new_password();
    let email = email();
    let a = Client::local("A", &password);
    a.register(&server, &email, &password);
    let b = Client::empty("B");
    assert!(matches!(
        b.sign_in(&server, &email, &password),
        SignInOutcome::Done(_)
    ));
    hosts(&b, false);

    // Older desktop clients assigned UUIDv4 identifiers to saved profiles.
    let id = Uuid::parse_str("68ea295a-1e7a-42fa-8556-c81dea8e5ee7").unwrap();
    let row = desktop(id, "Work");
    let local = new_password();
    a.core
        .save_device_preference("rdp_certificates_v1", json!([{"test": "local"}]))
        .unwrap();
    a.core
        .save_rdp_profiles_if_unchanged(
            &json!([]),
            &Default::default(),
            json!([row]),
            Some((id, Some(local.clone()))),
        )
        .unwrap();
    a.sync();
    b.sync();
    assert_eq!(b.core.rdp_profiles().unwrap().0, json!([]));
    hosts(&b, true);
    b.sync();
    let (snapshot, revisions) = b.core.rdp_profiles().unwrap();
    assert_eq!(snapshot, json!([row]));
    assert!(revisions.is_empty());
    assert!(
        b.core
            .device_preference("rdp_certificates_v1")
            .unwrap()
            .is_none()
    );
    let version = a.core.rdp_profiles().unwrap().1[&id];
    assert!(b.core.rdp_password(&row, version).is_err());

    let renamed = desktop(id, "After rename");
    replace(&b, json!([renamed]));
    b.sync();
    a.sync();
    let (rows, versions) = a.core.rdp_profiles().unwrap();
    assert_eq!(rows, json!([renamed]));
    assert_eq!(versions[&id], version);
    assert!(expose(&a.core.rdp_password(&renamed, version).unwrap()) == expose(&local));
    assert!(
        a.core
            .save_rdp_profiles_if_unchanged(&snapshot, &versions, json!([]), None,)
            .is_err(),
        "a stale editor must not erase a change from the other device"
    );

    let mut moved = renamed.clone();
    moved["details"]["host"] = json!("second.example.org");
    replace(&b, json!([moved]));
    b.sync();
    a.sync();
    assert_eq!(a.core.rdp_profiles().unwrap().0, json!([moved]));
    assert!(a.core.rdp_profiles().unwrap().1.is_empty());
    assert!(a.core.rdp_password(&moved, version).is_err());
    replace(&a, json!([]));
    a.sync();
    b.sync();
    assert_eq!(b.core.rdp_profiles().unwrap().0, json!([]));
    assert!(
        a.core
            .device_preference("rdp_certificates_v1")
            .unwrap()
            .is_some()
    );
}

#[test]
fn local_desktop_follows_its_group_and_gateway_into_the_account() {
    let server = Server::start();
    let password = new_password();
    let email = email();
    let a = Client::local("A", &password);
    a.register(&server, &email, &password);
    let b = Client::local("B", &new_password());
    let group = b.save(None, RecordType::Group, json!({"name":"Lab"}));
    let gateway = b.save(
        None,
        RecordType::Host,
        json!({"address":"jump.example.org"}),
    );
    let id = Uuid::now_v7();
    let mut row = desktop(id, "Work");
    row["group_id"] = json!(group);
    row["via"] = json!([{"vault_id":b.vault_id(),"record_id":gateway},"jump.example.org",22]);
    replace(&b, json!([row]));
    assert!(matches!(
        b.sign_in(&server, &email, &password),
        SignInOutcome::Done(_)
    ));
    b.sync();
    a.sync();
    let (rows, versions) = a.core.rdp_profiles().unwrap();
    assert_eq!(rows, b.core.rdp_profiles().unwrap().0);
    assert!(versions.is_empty());
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert_eq!(rows[0]["id"], json!(id));
    let group_after = a.views(&[RecordType::Group])[0].record_id();
    let gateway_after = a.views(&[RecordType::Host])[0].record_id();
    assert_ne!(group, group_after);
    assert_ne!(gateway, gateway_after);
    assert_eq!(rows[0]["group_id"], json!(group_after));
    assert_eq!(
        rows[0]["via"],
        json!([{
        "vault_id":a.vault_id(), "record_id":gateway_after
    },"jump.example.org",22])
    );
}

#[test]
fn offline_edits_to_one_desktop_keep_both_versions_and_do_not_erase_a_second_desktop() {
    let server = Server::start();
    let password = new_password();
    let email = email();
    let a = Client::local("A", &password);
    let id = Uuid::now_v7();
    replace(&a, json!([desktop(id, "Work")]));
    a.register(&server, &email, &password);
    let b = Client::empty("B");
    assert!(matches!(
        b.sign_in(&server, &email, &password),
        SignInOutcome::Done(_)
    ));
    let second = desktop(Uuid::now_v7(), "Other");
    replace(&a, json!([desktop(id, "Edited on A"), second]));
    replace(&b, json!([desktop(id, "Edited on B")]));
    a.sync();
    assert_eq!(b.sync().conflicts, 1);
    a.sync();
    b.sync();
    let conflicts = b.core.sync_conflicts().unwrap();
    assert_eq!(conflicts.len(), 1);
    let item = &conflicts[0];
    assert_eq!(item.original_type, "rdp_profile");
    assert!(item.keep_other.allowed());
    assert_eq!(item.current_data.as_ref().unwrap()["id"], json!(id));
    let other = &item.losing_data.as_ref().unwrap()["name"];
    b.core
        .sync_conflict_resolve(item.conflict_id, ConflictChoice::Copy)
        .unwrap();
    b.sync();
    a.sync();
    for client in [&a, &b] {
        assert!(client.core.sync_conflicts().unwrap().is_empty());
        let (rows, _) = client.core.rdp_profiles().unwrap();
        let rows = rows.as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert!(rows.contains(&second));
        assert!(
            rows.iter()
                .any(|r| r["id"] == json!(id) && &r["name"] == other)
        );
    }
}

#[test]
fn merging_two_old_vault_copies_does_not_hide_unrelated_desktops() {
    let server = Server::start();
    let password = new_password();
    let email = email();
    let a = Client::local("A", &password);
    let b = Client::local("B", &new_password());
    let shared = Uuid::parse_str("9c7d83bc-34ac-4200-a3c8-385823dddc67").unwrap();
    let extra = desktop(Uuid::now_v7(), "Lab");
    let mut moved = desktop(shared, "Second copy");
    moved["details"]["host"] = json!("other.example.org");
    a.core
        .save_rdp_profiles_if_unchanged(
            &json!([]),
            &Default::default(),
            json!([desktop(shared, "First copy")]),
            Some((shared, Some(new_password()))),
        )
        .unwrap();
    replace(&b, json!([moved, extra]));
    a.register(&server, &email, &password);
    assert!(matches!(
        b.sign_in(&server, &email, &password),
        SignInOutcome::Done(_)
    ));
    b.sync();
    a.sync();
    for client in [&a, &b] {
        assert_eq!(
            client
                .core
                .rdp_profiles()
                .unwrap()
                .0
                .as_array()
                .unwrap()
                .len(),
            3
        );
    }
    b.sync();
    a.sync();
    b.sync();
    a.sync();
    let mut seen = Vec::new();
    for client in [&a, &b] {
        assert!(client.core.sync_conflicts().unwrap().is_empty());
        let (rows, versions) = client.core.rdp_profiles().unwrap();
        let entries = rows.as_array().unwrap();
        assert_eq!(entries.len(), 3);
        assert!(entries.contains(&extra));
        let mut ids = std::collections::BTreeMap::new();
        for entry in entries {
            let id: Uuid = serde_json::from_value(entry["id"].clone()).unwrap();
            assert!(ids.insert(id, entry["name"].clone()).is_none());
            if entry["name"] == "Second copy" {
                assert!(!versions.contains_key(&id));
            }
        }
        seen.push(ids);
    }
    assert_eq!(seen[0], seen[1]);
}
