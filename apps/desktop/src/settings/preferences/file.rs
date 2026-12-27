//! A complete, versioned set of portable display preferences. No free text
//! (including font names), host records, local paths or connection behavior.
use std::fs::File;
use std::io::Read as _;
use std::path::Path;

use serde::{Deserialize, Serialize};
use shellpp_core::Core;
use shellpp_core::service::dto::{SettingsSetInput, SettingsValues};
use shellpp_core::settings::Settings;

use crate::settings::terminal::{self, BuiltinTheme};
use crate::theme::interface::{CUSTOM, CUSTOM_COLORS, CustomColors, PALETTE};

const FORMAT: &str = "shellpp-preferences";
const VERSION: u32 = 1;
const MAX_BYTES: usize = 32 * 1024;

// Keep this list explicit in both directions. The normal vault import
// intentionally has different rules. Only the two theme entries may be
// absent, so a device without a custom palette cannot erase another's.
pub(super) const FIELDS: &[(&str, &str, &str)] = &[
    ("appearance.language", "Language", "Язык"),
    ("appearance.ui_theme", "Interface mode", "Режим оформления"),
    (PALETTE, "Interface palette", "Палитра интерфейса"),
    (CUSTOM_COLORS, "Custom theme", "Своя тема"),
    (
        "appearance.reduce_motion",
        "Reduce motion",
        "Уменьшить движение",
    ),
    (
        "appearance.compact_hosts",
        "Compact lists",
        "Компактные списки",
    ),
    (
        "appearance.comfortable",
        "Comfortable lists",
        "Просторные списки",
    ),
    (
        terminal::KEY_DEFAULT_THEME,
        "Terminal theme",
        "Тема терминала",
    ),
    (
        terminal::KEY_FONT_SIZE,
        "Terminal font size",
        "Размер шрифта терминала",
    ),
    (
        terminal::KEY_LINE_HEIGHT,
        "Line height",
        "Межстрочный интервал",
    ),
    (
        terminal::KEY_MIN_CONTRAST,
        "Adjust terminal contrast",
        "Коррекция контраста терминала",
    ),
    (
        terminal::KEY_BOLD_IS_BRIGHT,
        "Bright bold text",
        "Яркий жирный текст",
    ),
    (
        "terminal.cursor_style",
        "Terminal cursor",
        "Курсор терминала",
    ),
    (
        "terminal.cursor_blink",
        "Blinking cursor",
        "Мигающий курсор",
    ),
    (
        "sftp.show_hidden",
        "Show hidden files in SFTP",
        "Показывать скрытые файлы в SFTP",
    ),
    ("view.hosts.layout", "Hosts layout", "Вид хостов"),
    ("view.hosts.sort", "Host order", "Сортировка хостов"),
    (
        "view.hosts.column_width.name",
        "Name column width",
        "Ширина столбца «Имя»",
    ),
    (
        "view.hosts.column_width.address",
        "Address column width",
        "Ширина столбца «Адрес»",
    ),
    (
        "view.hosts.column_width.user",
        "User column width",
        "Ширина столбца «Пользователь»",
    ),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Error {
    Read,
    Size,
    Format,
    Version,
    Stale,
    Write,
    Settings,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    format: String,
    version: u32,
    #[serde(deserialize_with = "unique_settings")]
    settings: SettingsValues,
}

// A plain map silently keeps the last value of a repeated setting. Reject
// ambiguous files before building the preview, including escaped duplicates.
fn unique_settings<'de, D: serde::Deserializer<'de>>(input: D) -> Result<SettingsValues, D::Error> {
    struct Entries;
    impl<'de> serde::de::Visitor<'de> for Entries {
        type Value = SettingsValues;

        fn expecting(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            out.write_str("display settings")
        }

        fn visit_map<A: serde::de::MapAccess<'de>>(
            self,
            mut map: A,
        ) -> Result<Self::Value, A::Error> {
            let mut values = SettingsValues::new();
            while let Some((key, value)) = map.next_entry()? {
                if values.insert(key, value).is_some() {
                    return Err(serde::de::Error::custom("repeated preference"));
                }
            }
            Ok(values)
        }
    }
    input.deserialize_map(Entries)
}

// Use the core's own types and ranges for all scalar values, plus stricter
// rules for nested values. Apply the same checks to both export and import.
fn validate(values: SettingsValues) -> Result<SettingsValues, Error> {
    if values
        .keys()
        .any(|key| !FIELDS.iter().any(|&(allowed, ..)| key == allowed))
        || FIELDS.iter().any(|&(key, ..)| {
            !matches!(key, CUSTOM_COLORS | terminal::KEY_DEFAULT_THEME) && !values.contains_key(key)
        })
    {
        return Err(Error::Format);
    }
    if values
        .get(terminal::KEY_DEFAULT_THEME)
        .is_some_and(|v| BuiltinTheme::from_ref(v).is_none())
        || (values.contains_key(CUSTOM_COLORS) || values[PALETTE] == CUSTOM)
            && !CustomColors::load(&values).is_some_and(|colors| colors.valid())
        || (values["appearance.compact_hosts"] == true && values["appearance.comfortable"] == true)
    {
        return Err(Error::Format);
    }
    let input = SettingsSetInput {
        values,
        reset: Vec::new(),
    };
    Settings::new(crate::platform::current_os(), &[])
        .prepare(&input)
        .map_err(|_| Error::Format)?;
    Ok(input.values)
}

pub(super) fn snapshot(current: &SettingsValues) -> SettingsValues {
    FIELDS
        .iter()
        .filter_map(|&(key, ..)| {
            let value = current.get(key)?;
            match key {
                CUSTOM_COLORS if value.is_null() => None,
                terminal::KEY_DEFAULT_THEME if BuiltinTheme::from_ref(value).is_none() => None,
                _ => Some((key.to_owned(), value.clone())),
            }
        })
        .collect()
}

fn encode(values: SettingsValues) -> Result<Vec<u8>, Error> {
    let document = Document {
        format: FORMAT.to_owned(),
        version: VERSION,
        settings: validate(values)?,
    };
    let mut bytes = serde_json::to_vec_pretty(&document).map_err(|_| Error::Write)?;
    bytes.push(b'\n');
    Ok(bytes)
}

fn decode(bytes: &[u8]) -> Result<SettingsValues, Error> {
    if bytes.len() > MAX_BYTES {
        return Err(Error::Size);
    }
    if !bytes.trim_ascii_start().starts_with(b"{") {
        return Err(Error::Format);
    }
    let document: Document = serde_json::from_slice(bytes).map_err(|_| Error::Format)?;
    if document.format != FORMAT {
        return Err(Error::Format);
    }
    if document.version != VERSION {
        return Err(Error::Version);
    }
    validate(document.settings)
}

pub(super) fn save(path: &Path, values: SettingsValues) -> Result<(), Error> {
    shellpp_private_file::write(
        path,
        &encode(values)?,
        shellpp_private_file::Existing::Replace,
    )
    .map_err(|_| Error::Write)
}

pub(super) fn load(path: &Path, core: &Core) -> Result<Preview, Error> {
    if !path.is_file() {
        return Err(Error::Read);
    }
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| file.take((MAX_BYTES + 1) as u64).read_to_end(&mut bytes))
        .map_err(|_| Error::Read)?;
    Preview::new(core, decode(&bytes)?)
}

pub(super) struct Preview {
    previous: SettingsValues,
    changes: SettingsValues,
}

impl Preview {
    fn new(core: &Core, mut settings: SettingsValues) -> Result<Self, Error> {
        let mut previous = core.settings_get().map_err(|_| Error::Settings)?;
        previous.retain(|key, _| settings.contains_key(key));
        settings.retain(|key, value| previous.get(key) != Some(&*value));
        Ok(Self {
            previous,
            changes: settings,
        })
    }

    pub(super) fn changes(&self) -> &SettingsValues {
        &self.changes
    }

    pub(super) fn apply(&self, core: &Core) -> Result<SettingsValues, Error> {
        let latest = core.settings_get().map_err(|_| Error::Settings)?;
        if self
            .previous
            .iter()
            .any(|(key, value)| latest.get(key) != Some(value))
        {
            return Err(Error::Stale);
        }
        // Commit exactly what was shown, in one validated transaction. The
        // source path is never opened again after the user sees the preview.
        core.settings_set(SettingsSetInput {
            values: self.changes.clone(),
            reset: Vec::new(),
        })
        .map_err(|_| Error::Settings)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn defaults() -> SettingsValues {
        Settings::new(crate::platform::current_os(), &[]).values()
    }

    #[test]
    fn allowlist_is_exact_and_never_exports_vault_or_device_data() {
        let mut current = defaults();
        let id = "0199f6a1-0000-7000-8000-000000000001";
        current.insert(terminal::KEY_DEFAULT_THEME.into(), json!({"record_id": id}));
        current.insert(
            CUSTOM_COLORS.into(),
            json!(CustomColors::from_preset("nord")),
        );
        current.insert(PALETTE.into(), json!(CUSTOM));
        current.insert("appearance.unrecognized".into(), json!("local-only"));
        current.insert("terminal.font_family".into(), json!("local-only"));
        current.insert("sftp.open_program".into(), json!("local-only"));
        let saved = snapshot(&current);
        let bytes = encode(saved.clone()).unwrap();
        let text = std::str::from_utf8(&bytes).unwrap();
        assert!(!text.contains("local-only") && !text.contains(id));
        assert_eq!(decode(&bytes).unwrap(), saved);
        assert_eq!(saved[CUSTOM_COLORS], current[CUSTOM_COLORS]);
        let mut keys = std::collections::BTreeSet::new();
        for &(key, en, ru) in FIELDS {
            assert!(keys.insert(key) && current.contains_key(key));
            assert!(!en.is_empty() && !ru.is_empty());
        }
        for key in current.keys().filter(|key| !keys.contains(key.as_str())) {
            assert!(!saved.contains_key(key));
            let mut bad = saved.clone();
            bad.insert(key.clone(), current[key].clone());
            assert_eq!(validate(bad), Err(Error::Format), "{key}");
        }
    }

    #[test]
    fn rejects_unknown_nested_data_invalid_palette_and_incomplete_files() {
        let bytes = encode(snapshot(&defaults())).unwrap();
        let repeated = std::str::from_utf8(&bytes).unwrap().replace(
            r#""settings": {"#,
            r#""settings": {"terminal.font_size": 24,"#,
        );
        assert_eq!(decode(repeated.as_bytes()), Err(Error::Format));
        let mut document: Value = serde_json::from_slice(&bytes).unwrap();
        let parse = |value: &Value| decode(&serde_json::to_vec(value).unwrap());
        let colors = json!(CustomColors::from_preset("nord"));
        let mut with_extra = colors.clone();
        with_extra["other"] = json!(true);
        let mut bad_contrast = colors;
        bad_contrast["light"][3] = bad_contrast["light"][0].clone();
        for (key, value) in [
            (CUSTOM_COLORS, with_extra),
            (CUSTOM_COLORS, bad_contrast),
            (PALETTE, json!(CUSTOM)),
            ("appearance.ui_zoom", json!(1.0)),
            ("terminal.font_size", json!(500)),
            (
                "terminal.default_theme",
                json!({"builtin":"paper","extra":1}),
            ),
            (
                "terminal.default_theme",
                json!({"record_id":"0199f6a1-0000-7000-8000-000000000001"}),
            ),
            ("view.hosts.sort", json!("unknown")),
            ("view.hosts.column_width.user", json!("/path")),
            ("sftp.show_hidden", json!(1)),
        ] {
            let mut bad = document.clone();
            bad["settings"][key] = value;
            assert_eq!(parse(&bad), Err(Error::Format), "{key}");
        }
        let mut bad = document.clone();
        bad["settings"]
            .as_object_mut()
            .unwrap()
            .remove("appearance.ui_theme");
        assert_eq!(parse(&bad), Err(Error::Format));
        document["version"] = json!(2);
        assert_eq!(parse(&document), Err(Error::Version));
        document["extra"] = json!(true);
        assert_eq!(parse(&document), Err(Error::Format));
        assert_eq!(decode(&vec![b' '; MAX_BYTES + 1]), Err(Error::Size));
        assert_eq!(decode(&bytes[..bytes.len() / 2]), Err(Error::Format));
    }
}
