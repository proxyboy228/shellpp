//! Local presentation only. The synced workspace remains the sole source of
//! targets. Never store addresses, shell commands, titles or terminal output
//! here. A changed tab tree must never turn a manual start into Connect.
use std::hash::{DefaultHasher, Hash, Hasher};

use serde::{Deserialize, Serialize};
use shellpp_core::{
    Core, CoreError,
    service::{
        last_session::{SavedTab, SavedWindow, TabStyle},
        snippets::WorkspaceView,
    },
};
use uuid::Uuid;

const KEY: &str = "workspace_layouts";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Layout {
    id: Uuid,
    version: u64,
    styles: Vec<TabStyle>,
}

// Only a cache key. An incompatible version requires manual starts.
fn version(tabs: &[SavedTab]) -> u64 {
    let mut hash = DefaultHasher::new();
    serde_json::to_vec(tabs).unwrap_or_default().hash(&mut hash);
    hash.finish()
}

fn layouts(core: &Core) -> Result<Vec<Layout>, CoreError> {
    match core.device_preference(KEY)? {
        None => Ok(Vec::new()),
        Some(value) => serde_json::from_value(value).map_err(|_| CoreError::Damaged),
    }
}

fn manual(count: usize) -> Vec<TabStyle> {
    vec![
        TabStyle {
            dormant: true,
            ..Default::default()
        };
        count
    ]
}

pub(crate) fn read(core: &Core, view: &WorkspaceView) -> Vec<TabStyle> {
    let count = view.tabs.len();
    let Ok(entries) = layouts(core) else {
        return manual(count);
    };
    if let Some(entry) = entries
        .iter()
        .find(|entry| entry.id == view.record.record_id)
    {
        // Add to Workspace can commit before the preference write. Its
        // untouched prefix still has the original association on disk.
        let Some(prefix) = view.tabs.get(..entry.styles.len()) else {
            return manual(count);
        };
        if prefix.is_empty() || entry.version != version(prefix) {
            return manual(count);
        }
        let mut styles = entry.styles.clone();
        styles.resize(count, TabStyle::default());
        return styles;
    }
    if entries
        .iter()
        .any(|entry| entry.id.is_nil() && entry.version == version(&view.tabs))
    {
        return manual(count);
    }
    // Workspaces created before local tab settings have no entry.
    vec![TabStyle::default(); count]
}

fn persist(core: &Core, mut entries: Vec<Layout>) -> Result<(), CoreError> {
    // Never evict a manual-start policy to fit decorative settings.
    while serde_json::to_vec(&entries)
        .map_err(|_| CoreError::Damaged)?
        .len()
        > 64 * 1024
    {
        let removable = entries
            .iter()
            .take(entries.len().saturating_sub(1))
            .position(|entry| !entry.styles.iter().any(|style| style.dormant))
            .ok_or(CoreError::TooLarge)?;
        entries.remove(removable);
    }
    core.save_device_preference(KEY, serde_json::json!(entries))
}

/// A pending entry is matched only if there is no completed one for this
/// workspace ID. A crash between saves leaves a conservative manual start.
pub(super) fn reserve_manual(core: &Core, window: &SavedWindow) -> Result<(), CoreError> {
    if !window.styles.iter().any(|style| style.dormant) {
        return Ok(());
    }
    let mut entries = layouts(core)?;
    let key = version(&window.tabs);
    if !entries
        .iter()
        .any(|entry| entry.id.is_nil() && entry.version == key)
    {
        entries.push(Layout {
            id: Uuid::nil(),
            version: key,
            styles: manual(window.tabs.len()),
        });
        persist(core, entries)?;
    }
    Ok(())
}

pub(crate) fn write(
    core: &Core,
    view: &WorkspaceView,
    styles: Vec<TabStyle>,
) -> Result<(), CoreError> {
    let mut entries = layouts(core)?;
    let id = view.record.record_id;
    let previous = entries.len();
    entries.retain(|entry| entry.id != id);
    let key = version(&view.tabs);
    if styles.iter().any(|style| style.dormant) {
        entries.retain(|entry| !entry.id.is_nil() || entry.version != key);
    }
    if styles.iter().any(|style| *style != TabStyle::default()) {
        entries.push(Layout {
            id,
            version: key,
            styles,
        });
    } else if entries.len() == previous {
        return Ok(());
    }
    persist(core, entries)
}
