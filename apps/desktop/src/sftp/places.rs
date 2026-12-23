//! Device-local panel preferences. No plaintext paths in settings or logs.
//! A vault and host record identify a remote, even when two hosts share a label.
//! Re-read before a write so two panels on the same host keep each other's pins.
use serde_json::{Value, json};
use shellpp_core::Core;
use std::collections::BTreeMap;

use super::listing::{Column, PathStyle, Sort};

const PINS: &str = "sftp_bookmarks";
const RECENT: &str = "sftp_history";
const PREFS: &str = "sftp_preferences";
const MAX_PINS: usize = 24;
const MAX_RECENT: usize = 12;

#[derive(Default)]
pub(super) struct Places {
    pub pins: Vec<String>,
    pub labels: BTreeMap<String, String>,
    pub restore: bool,
    pub recent: Vec<String>,
    pub remember: bool,
    pub sort: Sort,
}

pub(super) fn absolute(path: &str, style: PathStyle) -> bool {
    if path.is_empty() || path.len() > 4096 || super::display_name(path) != path {
        return false;
    }
    match style {
        PathStyle::Posix => path.starts_with('/'),
        PathStyle::Windows => {
            let p = path.as_bytes();
            (p.len() >= 3
                && p[0].is_ascii_alphabetic()
                && p[1] == b':'
                && matches!(p[2], b'/' | b'\\'))
                || (path.starts_with(r"\\")
                    && !path.starts_with(r"\\.\")
                    && !path.starts_with(r"\\?\")
                    && path[2..].split('\\').filter(|s| !s.is_empty()).count() >= 2)
        }
    }
}

fn section(core: &Core, key: &str, scope: &str) -> Option<Value> {
    core.device_preference(key).ok()??.get(scope).cloned()
}

fn paths(value: Option<Value>, style: PathStyle, max: usize) -> Vec<String> {
    value
        .as_ref()
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|s| absolute(s, style))
        .take(max)
        .map(str::to_owned)
        .collect()
}

fn update(core: &Core, key: &str, scope: &str, value: Value) -> bool {
    let Ok(data) = core.device_preference(key) else {
        return false;
    };
    let mut data = data.unwrap_or_else(|| json!({}));
    let Some(map) = data.as_object_mut() else {
        return false;
    };
    if value.as_array().is_some_and(Vec::is_empty) {
        map.remove(scope);
    } else {
        map.insert(scope.to_owned(), value);
    }
    core.save_device_preference(key, data).is_ok()
}

impl Places {
    pub fn load(core: &Core, scope: &str, style: PathStyle) -> Self {
        let prefs = section(core, PREFS, scope).unwrap_or_default();
        let remember = prefs["recent"].as_bool().unwrap_or(false);
        let column = match prefs["column"].as_str() {
            Some("date") => Column::Modified,
            Some("size") => Column::Size,
            Some("kind") => Column::Kind,
            _ => Column::Name,
        };
        let descending = prefs["desc"].as_bool().unwrap_or(false);
        let restore = remember && prefs["restore"].as_bool().unwrap_or(false);
        let saved = section(core, PINS, scope).unwrap_or_default();
        let pins = paths(saved.get("paths").cloned(), style, MAX_PINS);
        let labels = pins
            .iter()
            .filter_map(|path| {
                saved
                    .get("labels")?
                    .get(path)?
                    .as_str()
                    .map(|name| (path.clone(), name.to_owned()))
            })
            .collect();
        let recent = if remember {
            paths(section(core, RECENT, scope), style, MAX_RECENT)
        } else {
            Vec::new()
        };
        Self {
            pins,
            labels,
            restore,
            recent,
            remember,
            sort: Sort { column, descending },
        }
    }

    pub fn save_preferences(&self, core: &Core, scope: &str) -> bool {
        let column = match self.sort.column {
            Column::Name => "name",
            Column::Modified => "date",
            Column::Size => "size",
            Column::Kind => "kind",
        };
        update(
            core,
            PREFS,
            scope,
            json!({"column":column,"desc":self.sort.descending,"recent":self.remember,"restore":self.restore}),
        )
    }

    pub fn toggle(
        &mut self,
        core: &Core,
        scope: &str,
        path: &str,
        label: Option<&str>,
        style: PathStyle,
    ) -> bool {
        if let Some(label) = label {
            if label.is_empty() || label.len() > 128 || super::display_name(label) != label {
                return false;
            }
            self.labels.insert(path.to_owned(), label.to_owned());
        }
        if self.pins.iter().any(|pin| pin == path) {
            if label.is_none() {
                self.labels.remove(path);
                self.pins.retain(|pin| pin != path);
            }
        } else if self.pins.len() < MAX_PINS && absolute(path, style) {
            self.pins.insert(0, path.to_owned());
        } else {
            return false;
        }
        update(
            core,
            PINS,
            scope,
            json!({"paths":self.pins,"labels":self.labels}),
        )
    }

    pub fn visit(&mut self, core: &Core, scope: &str, path: &str, style: PathStyle) {
        if !self.remember
            || self.recent.first().is_some_and(|p| p == path)
            || !absolute(path, style)
        {
            return;
        }
        self.recent.retain(|p| p != path);
        self.recent.insert(0, path.to_owned());
        self.recent.truncate(MAX_RECENT);
        let _ = update(core, RECENT, scope, json!(self.recent));
    }

    pub fn clear(core: &Core, scope: &str) -> bool {
        update(core, RECENT, scope, json!([]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_displayable_absolute_folders_are_restored() {
        assert_eq!(
            paths(
                Some(json!([
                    "/ok",
                    "relative",
                    "/bad\n",
                    "/x\u{202e}a",
                    "/also-ok"
                ])),
                PathStyle::Posix,
                MAX_PINS
            ),
            ["/ok", "/also-ok"]
        );
        assert!(absolute(r"C:\two words", PathStyle::Windows));
        assert!(absolute(r"\\server\share", PathStyle::Windows));
        for path in [
            r"C:relative",
            r"\\.\pipe\bad",
            r"\\?\GLOBALROOT\Device\Harddisk0",
            r"\path",
        ] {
            assert!(!absolute(path, PathStyle::Windows));
        }
    }
}
