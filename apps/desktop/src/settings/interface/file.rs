//! Portable interface colors. The file format is independent of the settings
//! database and intentionally excludes terminal preferences and other data.
use std::fs::File;
use std::io::{self, Read as _};
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::{CustomColors, Token};

const VERSION: u32 = 1;
const MAX_BYTES: usize = 16 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Error {
    Read,
    TooLarge,
    Format,
    Version,
    Contrast,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ThemeFile {
    version: u32,
    dark: Palette,
    light: Palette,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Palette {
    background: String,
    sidebar: String,
    surface: String,
    text: String,
    accent: String,
}

impl Palette {
    fn new(colors: [Token; 5]) -> Self {
        let [background, sidebar, surface, text, accent] = colors.map(|color| color.hex());
        Self {
            background,
            sidebar,
            surface,
            text,
            accent,
        }
    }

    fn parse(&self) -> Result<[Token; 5], Error> {
        let parse = |value: &str| {
            if value.len() != 7 || !value.starts_with('#') {
                return Err(Error::Format);
            }
            Token::parse_hex(value).ok_or(Error::Format)
        };
        Ok([
            parse(&self.background)?,
            parse(&self.sidebar)?,
            parse(&self.surface)?,
            parse(&self.text)?,
            parse(&self.accent)?,
        ])
    }
}

fn encode(colors: CustomColors) -> io::Result<Vec<u8>> {
    let file = ThemeFile {
        version: VERSION,
        dark: Palette::new(colors.colors(true)),
        light: Palette::new(colors.colors(false)),
    };
    let mut bytes = serde_json::to_vec_pretty(&file)?;
    bytes.push(b'\n');
    Ok(bytes)
}

fn decode(bytes: &[u8]) -> Result<CustomColors, Error> {
    if bytes.len() > MAX_BYTES {
        return Err(Error::TooLarge);
    }
    let file: ThemeFile = serde_json::from_slice(bytes).map_err(|_| Error::Format)?;
    if file.version != VERSION {
        return Err(Error::Version);
    }
    let colors = CustomColors::from_colors(file.dark.parse()?, file.light.parse()?);
    if !colors.valid() {
        return Err(Error::Contrast);
    }
    Ok(colors)
}

pub(super) fn read(path: &Path) -> Result<CustomColors, Error> {
    if !path.is_file() {
        return Err(Error::Read);
    }
    // Bound the read itself even if the file grows after it was selected.
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| file.take((MAX_BYTES + 1) as u64).read_to_end(&mut bytes))
        .map_err(|_| Error::Read)?;
    decode(&bytes)
}

pub(super) fn write(path: &Path, colors: CustomColors) -> io::Result<()> {
    shellpp_private_file::write(
        path,
        &encode(colors)?,
        shellpp_private_file::Existing::Replace,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn round_trip_keeps_each_original_color_even_when_the_accent_is_adjusted() {
        for &id in crate::theme::scheme::PRESETS {
            let mut colors = CustomColors::from_preset(id);
            colors.set(true, 4, colors.colors(true)[0]);
            let bytes = encode(colors).unwrap();
            let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(value["version"], 1);
            assert_eq!(value["dark"]["accent"], colors.colors(true)[4].hex());
            assert!(decode(&bytes).unwrap() == colors);
        }
    }

    #[test]
    fn both_modes_must_be_complete_and_readable() {
        let bytes = encode(CustomColors::from_preset("graphite")).unwrap();
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let error = |v: &serde_json::Value| decode(&serde_json::to_vec(v).unwrap()).err();
        for mode in ["light", "dark"] {
            let mut bad = value.clone();
            bad[mode]["text"] = bad[mode]["surface"].clone();
            assert_eq!(error(&bad), Some(Error::Contrast));
            for color in [
                json!(crate::theme::palette::DARK.warning_subtle.hex()),
                json!("ff00ff"),
                json!("#12345g"),
                json!(0),
            ] {
                let mut bad = value.clone();
                bad[mode]["accent"] = color;
                assert_eq!(error(&bad), Some(Error::Format));
            }
            let mut bad = value.clone();
            bad[mode]["unexpected"] = json!(true);
            assert_eq!(error(&bad), Some(Error::Format));
            bad.as_object_mut().unwrap().remove(mode);
            assert_eq!(error(&bad), Some(Error::Format));
        }
        let mut bad = value;
        bad["version"] = json!(2);
        assert_eq!(error(&bad), Some(Error::Version));
        bad["extra"] = json!("ignored?");
        assert_eq!(error(&bad), Some(Error::Format));
        assert_eq!(decode(&bytes[..bytes.len() / 2]).err(), Some(Error::Format));
    }

    #[test]
    fn file_limit_includes_whitespace() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("theme.json");
        let mut bytes = encode(CustomColors::from_preset("solarized")).unwrap();
        bytes.resize(MAX_BYTES, b' ');
        std::fs::write(&path, &bytes).unwrap();
        assert!(read(&path).is_ok());
        bytes.push(b' ');
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(read(&path).err(), Some(Error::TooLarge));
        assert_eq!(read(dir.path()).err(), Some(Error::Read));
    }
}
