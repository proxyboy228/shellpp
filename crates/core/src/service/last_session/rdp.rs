//! Each destination is one encrypted hosts-class record. The stable desktop
//! ID (often UUIDv4) lives in the payload: all sync envelopes require UUIDv7.
//! Credentials remain in the device-only session. A fresh target ID on each
//! account or route change invalidates a local password even after A → B → A
//! on a different device. No password operation changes that public metadata.
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::time::SystemTime;

use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use uuid::Uuid;

use super::{Changes, Core, CoreError, Parts, RecordKind, ValidationReason, parts};
use crate::model::wipe::wipe_value;

pub(super) const PROFILES: &str = "rdp_profiles_v1";
pub(super) const CREDENTIALS: &str = "rdp_credentials_v1";
const KIND: RecordKind = RecordKind::RdpProfile;
type Versions = BTreeMap<Uuid, Uuid>;
type PasswordEdit = (Uuid, Option<SecretString>);

fn invalid() -> CoreError {
    CoreError::field("rdp_profile", ValidationReason::Invalid)
}

// The exact wire allowlist, including nested objects. New device preferences
// can never become syncable merely by being added to a desktop struct.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Gateway {
    vault_id: Uuid,
    record_id: Uuid,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Details {
    host: String,
    port: u16,
    username: String,
    domain: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Profile {
    id: Uuid,
    name: String,
    details: Details,
    via: Option<(Gateway, String, u16)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    group_id: Option<Uuid>,
}

impl Profile {
    fn checked(value: Value) -> Result<(Uuid, Value), CoreError> {
        let p: Self = serde_json::from_value(value).map_err(|_| invalid())?;
        let text = |s: &str, max| {
            !s.trim().is_empty() && s.chars().count() <= max && !s.contains(char::is_control)
        };
        if p.id.is_nil()
            || !text(&p.name, 128)
            || !text(&p.details.host, 255)
            || p.details.port == 0
            || !text(&p.details.username, 1025)
            || (!p.details.domain.is_empty() && !text(&p.details.domain, 512))
            || p.via
                .as_ref()
                .is_some_and(|(_, address, port)| !text(address, 1024) || *port == 0)
            || p.tags.iter().any(|tag| !text(tag, 64))
        {
            return Err(invalid());
        }
        let value = serde_json::to_value(&p).map_err(|_| invalid())?;
        if serde_json::to_vec(&value).map_or(true, |v| v.len() > 64 * 1024) {
            return Err(invalid());
        }
        Ok((p.id, value))
    }
}

fn same_account(a: &Value, b: &Value) -> bool {
    a["id"] == b["id"] && a["details"] == b["details"] && a["via"] == b["via"]
}

fn preferences<'a>(parts: &'a Parts<'_>) -> Option<&'a Value> {
    parts
        .session
        .index
        .of_kind(RecordKind::LastSession)
        .next()?
        .data()
        .get("device_preferences")
}

struct Row {
    record_id: Uuid,
    target_id: Uuid,
    index: usize,
}

#[derive(Default)]
struct Snapshot {
    list: Vec<Value>,
    rows: BTreeMap<Uuid, Row>,
    versions: Versions,
    // Both sides of an ambiguous ID change are ineligible for a saved
    // password. A refresh persists the new IDs in the original envelopes.
    reassigned: BTreeSet<Uuid>,
}

fn profile_id(profile: &Value) -> Result<Uuid, CoreError> {
    profile["id"]
        .as_str()
        .and_then(|id| id.parse().ok())
        .ok_or_else(invalid)
}

impl Snapshot {
    fn load(parts: &Parts<'_>) -> Result<Self, CoreError> {
        let mut records: Vec<_> = parts.session.index.of_kind(KIND).collect();
        // Creation order is stable across edits, including toggling Favorite.
        // Each envelope has a UUIDv7, independent of the desktop's public ID.
        records.sort_by_key(|r| Reverse(r.record_id));
        // Two independent upgrades of the same backing database can produce
        // distinct UUIDv7 envelopes with the same old desktop UUID. Count
        // first so we don't pick a winner by local arrival or edit order.
        let mut seen = BTreeSet::new();
        if let Some(legacy) = preferences(parts)
            .and_then(|p| p.get(PROFILES))
            .and_then(Value::as_array)
        {
            seen.extend(legacy.iter().filter_map(|entry| profile_id(entry).ok()));
        }
        let mut ambiguous = BTreeSet::new();
        for r in &records {
            let id = r
                .data()
                .get("id")
                .and_then(Value::as_str)
                .and_then(|s| s.parse().ok())
                .ok_or_else(invalid)?;
            if !seen.insert(id) {
                ambiguous.insert(id);
            }
        }
        let mut result = Self::default();
        for r in records {
            let mut data = r.data().clone();
            let target_id = data.remove("target_id").ok_or_else(invalid)?;
            let target_id = serde_json::from_value(target_id).map_err(|_| invalid())?;
            let (mut id, mut value) = Profile::checked(Value::Object(data))?;
            // The envelope ID belongs to this row alone. All replicas
            // choose the same alias, without creating any additional rows.
            if ambiguous.contains(&id)
                || (id != r.record_id && parts.session.index.get(&id).is_some())
            {
                result.reassigned.extend([id, r.record_id]);
                id = r.record_id;
                value["id"] = json!(id);
            }
            let row = Row {
                record_id: r.record_id,
                target_id,
                index: result.list.len(),
            };
            if result.rows.insert(id, row).is_some() {
                return Err(invalid());
            }
            result.list.push(value);
        }
        if let Some(credentials) = preferences(parts).and_then(|p| p.get(CREDENTIALS)) {
            for (id, entry) in credentials.as_object().ok_or_else(invalid)? {
                if let Ok(id) = id.parse()
                    && !result.reassigned.contains(&id)
                    && let Some(row) = result.rows.get(&id)
                    && entry["target_id"] == json!(row.target_id)
                    && same_account(&entry["profile"], &result.list[row.index])
                    && let Some(version) = entry["revision"].as_str().and_then(|s| s.parse().ok())
                {
                    result.versions.insert(id, version);
                }
            }
        }
        Ok(result)
    }

    fn stage(
        &self,
        parts: &mut Parts<'_>,
        now: SystemTime,
        entries: Vec<Value>,
        password: Option<PasswordEdit>,
        migrating: bool,
    ) -> Result<Changes, CoreError> {
        let mut changes = Changes::default();
        let mut targets = BTreeMap::new();
        // Newest first in the UI. Do not write an unchanged row just to
        // change its position, which would produce unrelated sync conflicts.
        for value in entries.into_iter().rev() {
            let (id, entry) = Profile::checked(value)?;
            let previous = self.rows.get(&id);
            if targets.contains_key(&id)
                || (previous.is_none_or(|r| r.record_id != id)
                    && parts.session.index.get(&id).is_some())
            {
                return Err(invalid());
            }
            let record_id = previous
                .map(|r| r.record_id)
                .unwrap_or_else(|| parts.ids.next(now));
            let target_id = previous
                .filter(|r| same_account(&self.list[r.index], &entry))
                .map(|r| r.target_id)
                .unwrap_or_else(|| parts.ids.next(now));
            if self.reassigned.contains(&id) || previous.is_none_or(|r| self.list[r.index] != entry)
            {
                let mut data = entry.as_object().ok_or_else(invalid)?.clone();
                data.insert("target_id".into(), json!(target_id));
                changes.writes.push(parts.session.prepare_write(
                    parts.store,
                    KIND,
                    record_id,
                    data,
                    now,
                )?);
            }
            targets.insert(id, (target_id, entry));
        }
        let vault_id = parts.session.ring.vault_id();
        for (id, row) in &self.rows {
            if targets.contains_key(id) {
                continue;
            }
            let previous = parts
                .store
                .record(&vault_id, &row.record_id)?
                .ok_or(CoreError::NotFound)?;
            if previous.synced_revision == 0
                && !parts.store.vault(&vault_id)?.is_some_and(|v| v.bound)
            {
                changes.deletions.push((row.record_id, KIND.class()));
            } else {
                changes
                    .tombstones
                    .push(parts.session.prepare_tombstone(KIND, &previous, now)?);
            }
        }
        changes.stage_device(parts, now, None, |prefs| {
            prefs.remove(PROFILES);
            if !self.reassigned.is_empty() {
                prune(prefs, |id, _| !self.reassigned.contains(&id))?;
            }
            update_credentials(prefs, &targets, password, migrating)?;
            Ok(true)
        })?;
        Ok(changes)
    }
}

/// Access for callers that still use the old preference key. Never expose
/// credential entries, their target IDs or any other private device values.
pub(super) fn compatibility_read(parts: &Parts<'_>) -> Result<Option<Value>, CoreError> {
    if let Some(list) = preferences(parts).and_then(|p| p.get(PROFILES)) {
        return Ok(Some(list.clone()));
    }
    let snapshot = Snapshot::load(parts)?;
    Ok((!snapshot.list.is_empty()).then_some(Value::Array(snapshot.list)))
}

impl Core {
    fn current_rdp(&self, parts: &mut Parts<'_>) -> Result<Snapshot, CoreError> {
        let mut snapshot = Snapshot::load(parts)?;
        let prefs = preferences(parts);
        let legacy = prefs.and_then(|p| p.get(PROFILES));
        let migrating = legacy.is_some();
        if migrating || !snapshot.reassigned.is_empty() {
            // Conversion and removal of the old key share the same commit.
            // A malformed list remains local and prevents ambiguous fallback.
            let now = self.now();
            let mut entries = match legacy {
                Some(legacy) => legacy.as_array().ok_or_else(invalid)?.clone(),
                None => Vec::new(),
            };
            let mut seen = BTreeSet::new();
            for entry in &mut entries {
                let id = profile_id(entry)?;
                if !seen.insert(id) {
                    return Err(invalid());
                }
                if snapshot.reassigned.contains(&id) || parts.session.index.get(&id).is_some() {
                    snapshot.reassigned.insert(id);
                    entry["id"] = json!(parts.ids.next(now));
                }
            }
            entries.extend(snapshot.list.iter().cloned());
            snapshot
                .stage(parts, now, entries, None, migrating)?
                .commit(self, parts)?;
            return Snapshot::load(parts);
        }
        if let Some(credentials) = prefs
            .and_then(|p| p.get(CREDENTIALS))
            .and_then(Value::as_object)
            && credentials.len() != snapshot.versions.len()
        {
            // A remote deletion or replacement no longer authorizes its
            // device secret. Erase it on the next unlocked refresh.
            let mut changes = Changes::default();
            changes.stage_device(parts, self.now(), None, |prefs| {
                prune(prefs, |id, _| snapshot.versions.contains_key(&id))?;
                Ok(true)
            })?;
            changes.commit(self, parts)?;
        }
        Ok(snapshot)
    }

    /// The public fields and device password revisions in one locked read.
    /// The first read migrates legacy per-device profiles transactionally.
    pub fn rdp_profiles(&self) -> Result<(Value, Versions), CoreError> {
        let mut guard = self.inner();
        let mut parts = parts(&mut guard)?;
        let snapshot = self.current_rdp(&mut parts)?;
        Ok((Value::Array(snapshot.list), snapshot.versions))
    }

    /// Compare both halves of the snapshot while holding the same mutex as
    /// sync. A concurrent edit or remote addition must not be overwritten by
    /// an older full-list save. Only the changed profiles produce sync rows.
    pub fn save_rdp_profiles_if_unchanged(
        &self,
        expected: &Value,
        expected_versions: &Versions,
        profiles: Value,
        password: Option<PasswordEdit>,
    ) -> Result<(), CoreError> {
        let mut guard = self.inner();
        let mut parts = parts(&mut guard)?;
        let snapshot = self.current_rdp(&mut parts)?;
        if expected.as_array() != Some(&snapshot.list) || expected_versions != &snapshot.versions {
            return Err(CoreError::NotFound);
        }
        let Value::Array(entries) = profiles else {
            return Err(invalid());
        };
        snapshot
            .stage(&mut parts, self.now(), entries, password, false)?
            .commit(self, &mut parts)
    }

    /// Compatibility with editors from before the snapshot API.
    pub(super) fn replace_rdp_profiles(
        &self,
        profiles: Value,
        password: Option<PasswordEdit>,
    ) -> Result<(), CoreError> {
        let mut guard = self.inner();
        let mut parts = parts(&mut guard)?;
        let snapshot = Snapshot::load(&parts)?;
        let entries = match profiles {
            Value::Null => Vec::new(),
            Value::Array(entries) if !entries.is_empty() || !snapshot.list.is_empty() => entries,
            legacy if password.is_none() => {
                // Older versions could write unreadable preference values.
                // Keep those local, never upload them or delete synced rows.
                let mut changes = Changes::default();
                changes.stage_device(&mut parts, self.now(), None, |prefs| {
                    prefs.insert(PROFILES.into(), legacy);
                    Ok(true)
                })?;
                return changes.commit(self, &mut parts);
            }
            _ => return Err(invalid()),
        };
        snapshot
            .stage(&mut parts, self.now(), entries, password, false)?
            .commit(self, &mut parts)
    }

    pub fn rdp_password_revisions(&self) -> Result<Versions, CoreError> {
        self.rdp_profiles().map(|(_, versions)| versions)
    }

    /// Obtain the password only for this exact, still-current profile on
    /// an unlocked device. No password is copied into the form or host list.
    pub fn rdp_password(&self, expected: &Value, version: Uuid) -> Result<SecretString, CoreError> {
        let mut guard = self.inner();
        let mut parts = parts(&mut guard)?;
        let snapshot = self.current_rdp(&mut parts)?;
        let id = profile_id(expected)?;
        let row = snapshot.rows.get(&id).ok_or_else(invalid)?;
        if snapshot.versions.get(&id) != Some(&version) || &snapshot.list[row.index] != expected {
            return Err(invalid());
        }
        let text = preferences(&parts).ok_or_else(invalid)?[CREDENTIALS][id.to_string()]["secret"]
            .as_str()
            .ok_or_else(invalid)?;
        Ok(SecretString::from(text.to_owned()))
    }

    /// Replace the profile list and set or explicitly forget one password.
    pub fn save_rdp_profiles_with_password(
        &self,
        profiles: Value,
        id: Uuid,
        password: Option<SecretString>,
    ) -> Result<(), CoreError> {
        self.replace_rdp_profiles(profiles, Some((id, password)))
    }
}

fn update_credentials(
    prefs: &mut Map<String, Value>,
    targets: &BTreeMap<Uuid, (Uuid, Value)>,
    change: Option<PasswordEdit>,
    migrating: bool,
) -> Result<(), CoreError> {
    prune(prefs, |id, saved| {
        if change.as_ref().is_some_and(|(edited, _)| id == *edited) {
            return false;
        }
        let Some((target, profile)) = targets.get(&id) else {
            return false;
        };
        if !same_account(&saved["profile"], profile) {
            return false;
        }
        if migrating && saved.get("target_id").is_none() {
            saved["target_id"] = json!(target);
        }
        saved["target_id"] == json!(target)
    })?;
    let Some((id, password)) = change else {
        return Ok(());
    };
    let (target, entry) = targets.get(&id).ok_or_else(invalid)?;
    let Some(password) = password else {
        return Ok(());
    };
    let text = password.expose_secret();
    if text.is_empty() || text.len() > 4096 || text.contains('\0') {
        return Err(invalid());
    }
    let credentials = prefs
        .entry(CREDENTIALS)
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
        .ok_or_else(invalid)?;
    let size: usize = credentials
        .values()
        .filter_map(|v| v["secret"].as_str())
        .map(str::len)
        .sum();
    if size + text.len() > 64 * 1024 {
        return Err(invalid());
    }
    let identity = json!({"id":id, "details":entry["details"], "via":entry["via"]});
    let mut value = json!({"profile": identity, "revision": Uuid::now_v7(), "target_id":target});
    value["secret"] = Value::String(text.to_owned());
    credentials.insert(id.to_string(), value);
    Ok(())
}

fn prune(
    prefs: &mut Map<String, Value>,
    mut authorized: impl FnMut(Uuid, &mut Value) -> bool,
) -> Result<(), CoreError> {
    let Some(value) = prefs.get_mut(CREDENTIALS) else {
        return Ok(());
    };
    let entries = value.as_object_mut().ok_or_else(invalid)?;
    entries.retain(|id, entry| {
        let keep = id.parse().is_ok_and(|id| authorized(id, entry));
        if !keep {
            wipe_value(entry);
        }
        keep
    });
    if entries.is_empty() {
        prefs.remove(CREDENTIALS);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::OsKind;
    use crate::platform::memory::MemoryPlatform;
    use crate::service::CoreConfig;

    fn legacy_snapshot() -> (tempfile::TempDir, Core, Value, Uuid, SecretString) {
        let dir = tempfile::tempdir().unwrap();
        let core = Core::open(
            CoreConfig {
                data_dir: dir.path().join("data"),
                app_version: "test".into(),
            },
            MemoryPlatform::new().platform(OsKind::Linux, "TEST"),
        )
        .unwrap();
        let secret = SecretString::from(format!("Pw-{}", Uuid::now_v7()));
        core.first_run_setup(secret.clone()).unwrap();
        let id = Uuid::parse_str("9c8c0cfa-dda2-42d2-b20b-b3b4127ae6fd").unwrap();
        let version = Uuid::now_v7();
        let legacy = json!({
            "id":id, "name":"Old profile",
            "details":{"host":"work.example","port":3389,"domain":"","username":"operator"}
        });
        {
            let mut guard = core.inner();
            let mut parts = parts(&mut guard).unwrap();
            let mut changes = Changes::default();
            changes
                .stage_device(&mut parts, core.now(), None, |prefs| {
                    prefs.insert(PROFILES.into(), json!([legacy]));
                    prefs.insert(
                        CREDENTIALS.into(),
                        json!({id.to_string():{
                            "profile":{"id":id,"details":legacy["details"]},
                            "revision":version, "secret":secret.expose_secret()
                        }}),
                    );
                    prefs.insert("rdp_certificates_v1".into(), json!([{"local":true}]));
                    Ok(true)
                })
                .unwrap();
            changes.commit(&core, &mut parts).unwrap();
        }
        (dir, core, legacy, version, secret)
    }

    #[test]
    fn legacy_profile_migration_is_once_only_and_keeps_old_credentials_local() {
        let (_dir, core, mut profile, version, secret) = legacy_snapshot();
        let id: Uuid = serde_json::from_value(profile["id"].clone()).unwrap();
        let (list, versions) = core.rdp_profiles().unwrap();
        profile["via"] = Value::Null;
        assert_eq!(list, json!([profile]));
        assert_eq!(versions[&id], version);
        assert!(
            core.rdp_password(&profile, version)
                .unwrap()
                .expose_secret()
                == secret.expose_secret()
        );
        {
            let mut guard = core.inner();
            let parts = parts(&mut guard).unwrap();
            assert!(preferences(&parts).unwrap().get(PROFILES).is_none());
            let rows = parts.session.index.of_kind(KIND).collect::<Vec<_>>();
            assert_eq!(rows.len(), 1);
            let row = rows[0];
            assert_eq!(row.record_id.get_version_num(), 7);
            assert_eq!(row.data()["id"], profile["id"]);
            let wire = serde_json::to_string(row.data()).unwrap();
            assert!(!wire.contains(secret.expose_secret()));
            assert!(!wire.contains("rdp_certificates"));
            assert!(!wire.contains(&version.to_string()));
        }
        core.lock().unwrap();
        core.unlock(secret.clone()).unwrap();
        assert_eq!(core.rdp_profiles().unwrap().0, list);
        core.save_rdp_profiles_if_unchanged(&list, &versions, json!([]), None)
            .unwrap();
        core.lock().unwrap();
        core.unlock(secret).unwrap();
        assert_eq!(core.rdp_profiles().unwrap(), (json!([]), BTreeMap::new()));
        assert!(core.rdp_password(&profile, version).is_err());
        assert_eq!(
            core.device_preference("rdp_certificates_v1").unwrap(),
            Some(json!([{"local":true}]))
        );
    }

    #[test]
    fn a_second_copy_rekeys_both_destinations_once_without_reusing_a_password() {
        for already_migrated in [false, true] {
            let (_dir, core, old, revision, master) = legacy_snapshot();
            let previous = already_migrated.then(|| core.rdp_profiles().unwrap());
            // A second device migrated a copy of the same local database
            // and then edited it independently before the first sync.
            let remote = {
                let mut guard = core.inner();
                let mut parts = parts(&mut guard).unwrap();
                let now = core.now();
                let record = parts.ids.next(now);
                let mut data = old.as_object().unwrap().clone();
                data["details"]["host"] = json!("other.example");
                data.insert("target_id".into(), json!(parts.ids.next(now)));
                let incoming = parts
                    .session
                    .prepare_write(parts.store, KIND, record, data, now)
                    .unwrap();
                core.commit_records(&mut parts, vec![incoming], vec![], vec![])
                    .unwrap();
                record
            };
            if let Some((before, revisions)) = previous {
                assert!(
                    core.save_rdp_profiles_if_unchanged(&before, &revisions, json!([]), None)
                        .is_err()
                );
            }
            let (mut list, versions) = core.rdp_profiles().unwrap();
            assert!(versions.is_empty());
            assert_eq!(list.as_array().unwrap().len(), 2);
            assert_ne!(list[0]["id"], list[1]["id"]);
            for entry in list.as_array().unwrap() {
                assert_ne!(entry["id"], old["id"]);
                assert!(core.rdp_password(entry, revision).is_err());
                if entry["details"]["host"] == "other.example" {
                    assert_eq!(entry["id"], json!(remote));
                }
            }
            // Editing one of the rekeyed rows must keep the same envelope
            // and association. Closing and re-opening cannot add a copy.
            let before = list.clone();
            list[0]["name"] = json!("New name");
            let edited = profile_id(&list[0]).unwrap();
            core.save_rdp_profiles_if_unchanged(
                &before,
                &versions,
                list.clone(),
                Some((edited, Some(Uuid::now_v7().to_string().into()))),
            )
            .unwrap();
            core.lock().unwrap();
            core.unlock(master).unwrap();
            let (after, versions) = core.rdp_profiles().unwrap();
            assert_eq!(after, list);
            assert_eq!(versions.len(), 1);
            assert!(core.rdp_password(&list[0], versions[&edited]).is_ok());
            assert!(core.rdp_password(&list[1], versions[&edited]).is_err());
            let remaining = json!([list[1]]);
            core.save_rdp_profiles_if_unchanged(&list, &versions, remaining.clone(), None)
                .unwrap();
            assert_eq!(core.rdp_profiles().unwrap(), (remaining, BTreeMap::new()));
        }
    }

    #[test]
    fn malformed_legacy_values_do_not_migrate_or_cause_partial_writes() {
        let (_dir, core, profile, _, _) = legacy_snapshot();
        let invalid = json!([profile, profile]);
        core.update_device_record(None, Some((PROFILES, invalid.clone())))
            .unwrap();
        assert!(core.rdp_profiles().is_err());
        assert_eq!(core.device_preference(PROFILES).unwrap(), Some(invalid));
        let mut guard = core.inner();
        let parts = parts(&mut guard).unwrap();
        assert_eq!(parts.session.index.of_kind(KIND).count(), 0);
        assert!(preferences(&parts).unwrap().get(CREDENTIALS).is_some());
    }
}
