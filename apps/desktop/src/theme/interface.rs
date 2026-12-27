//! The interface palette and light/dark mode are independent. Keep both
//! variants ready so a system appearance change never needs to read the vault.
use std::rc::Rc;

use gpui::{App, Global};
use gpui_kit::component::{Theme, ThemeConfigColors};
use serde::{Deserialize, Serialize};
use shellpp_core::service::dto::SettingsValues;

use super::palette::{self, InterfaceTokens, Token};
use super::{THEME_COLOR_MAPPING, scheme};

pub(crate) const PALETTE: &str = "appearance.ui_palette";
pub(crate) const CUSTOM_COLORS: &str = "appearance.custom_colors";
pub(crate) const CUSTOM: &str = "custom";

#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
pub(crate) struct CustomColors {
    dark: [u32; 5],
    light: [u32; 5],
}

impl CustomColors {
    pub(crate) fn load(values: &SettingsValues) -> Option<Self> {
        values
            .get(CUSTOM_COLORS)
            .and_then(|v| serde_json::from_value::<Self>(v.clone()).ok())
    }

    pub(crate) fn from_preset(id: &str) -> Self {
        let variant = |dark| scheme::colors(&scheme::preset(id, dark));
        Self::from_colors(variant(true), variant(false))
    }

    pub(crate) fn from_colors(dark: [Token; 5], light: [Token; 5]) -> Self {
        Self {
            dark: dark.map(|color| color.rgb),
            light: light.map(|color| color.rgb),
        }
    }

    pub(crate) fn colors(self, dark: bool) -> [Token; 5] {
        (if dark { self.dark } else { self.light }).map(palette::opaque)
    }

    pub(crate) fn set(&mut self, dark: bool, role: usize, color: Token) {
        let variant = if dark {
            &mut self.dark
        } else {
            &mut self.light
        };
        variant[role] = color.rgb;
    }

    pub(crate) fn resolve(self, dark: bool) -> Option<InterfaceTokens> {
        scheme::custom(self.colors(dark), dark)
    }

    pub(crate) fn valid(&self) -> bool {
        self.resolve(true).is_some() && self.resolve(false).is_some()
    }

    /// Keep a newer edit to the opposite mode from another Settings window.
    /// Do not silently overwrite edits to the same mode.
    pub(crate) fn merge(
        self,
        latest: Option<Self>,
        dark: bool,
        initial: [Token; 5],
    ) -> Option<Self> {
        let Some(mut merged) = latest else {
            return Some(self);
        };
        if merged.colors(dark) != initial && merged.colors(dark) != self.colors(dark) {
            return None;
        }
        if dark {
            merged.dark = self.dark;
        } else {
            merged.light = self.light;
        }
        Some(merged)
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Selection {
    id: &'static str,
    custom: Option<CustomColors>,
    dark: InterfaceTokens,
    light: InterfaceTokens,
}

impl Global for Selection {}

impl Default for Selection {
    fn default() -> Self {
        Self {
            id: "graphite",
            custom: None,
            dark: palette::DARK,
            light: palette::LIGHT,
        }
    }
}

impl Selection {
    pub(crate) fn current(cx: &App) -> &Self {
        cx.global::<Self>()
    }

    pub(crate) fn id(&self) -> &'static str {
        self.id
    }

    pub(crate) fn custom(&self) -> Option<CustomColors> {
        self.custom
    }

    pub(crate) fn variant(&self, dark: bool) -> &InterfaceTokens {
        if dark { &self.dark } else { &self.light }
    }

    fn from_settings(values: &SettingsValues) -> Self {
        let pair = CustomColors::load(values)
            .and_then(|colors| Some((colors, colors.resolve(true)?, colors.resolve(false)?)));
        let custom = pair.map(|(colors, ..)| colors);
        let requested = values.get(PALETTE).and_then(|v| v.as_str());
        if requested == Some(CUSTOM)
            && let Some((_, dark, light)) = pair
        {
            return Self {
                id: CUSTOM,
                custom,
                dark,
                light,
            };
        }
        let id = scheme::PRESETS
            .iter()
            .copied()
            .find(|&id| Some(id) == requested)
            .unwrap_or("graphite");
        Self {
            id,
            custom,
            dark: scheme::preset(id, true),
            light: scheme::preset(id, false),
        }
    }
}

// Use the same audited mapping as graphite.json, including secondary colors
// used by popovers, inputs, host cards, switches and native scrollbars.
fn config_colors(tokens: &InterfaceTokens) -> ThemeConfigColors {
    let colors = THEME_COLOR_MAPPING
        .iter()
        .map(|&(field, role)| {
            let token = palette::token_by_name(role, tokens).expect("known interface token");
            (field.to_owned(), serde_json::Value::String(token.hex()))
        })
        .collect();
    serde_json::from_value(serde_json::Value::Object(colors)).expect("static GPUI color mapping")
}

pub(crate) fn apply_stored(values: &SettingsValues, cx: &mut App) {
    let next = Selection::from_settings(values);
    if cx.try_global::<Selection>() == Some(&next) {
        return;
    }
    // Preserve zoom, platform fonts and radii on the existing configs.
    let theme = Theme::global_mut(cx);
    Rc::make_mut(&mut theme.dark_theme).colors = config_colors(&next.dark);
    Rc::make_mut(&mut theme.light_theme).colors = config_colors(&next.light);
    let mode = theme.mode;
    cx.set_global(next);
    Theme::change(mode, None, cx);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{self, Appearance};
    use gpui_kit::component::ActiveTheme as _;
    use serde_json::json;

    #[test]
    fn editing_one_mode_keeps_the_other_and_detects_conflicts() {
        let base = CustomColors::from_preset("graphite");
        let mut dark = base;
        dark.set(true, 4, scheme::preset("nord", true).accent);
        let mut light = base;
        light.set(false, 4, scheme::preset("solarized", false).accent);
        let merged = dark.merge(Some(light), true, base.colors(true)).unwrap();
        assert_eq!(merged.colors(false), light.colors(false));
        assert_eq!(merged.colors(true), dark.colors(true));
        assert!(
            base.merge(Some(merged), false, base.colors(false))
                .is_none()
        );
    }

    #[test]
    fn unreadable_custom_colors_do_not_hide_settings() {
        let mut values = SettingsValues::from([(PALETTE.into(), json!(CUSTOM))]);
        assert_eq!(Selection::from_settings(&values).id(), "graphite");
        let blank = [0; 5];
        values.insert(CUSTOM_COLORS.into(), json!({"dark":blank, "light":blank}));
        let restored = Selection::from_settings(&values);
        assert!(restored.custom().is_none());
        assert_eq!(restored.id(), "graphite");
    }

    #[gpui_kit::test]
    fn recolors_both_modes_and_keeps_zoom(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            theme::install(Appearance::Dark, cx);
            theme::zoom::set(1.25, cx);
            for &id in scheme::PRESETS.iter().rev() {
                let values = SettingsValues::from([(PALETTE.into(), json!(id))]);
                apply_stored(&values, cx);
                for mode in [Appearance::Dark, Appearance::Light] {
                    theme::set_appearance(mode, None, cx);
                    let expected = scheme::preset(id, mode == Appearance::Dark);
                    assert_eq!(*theme::tokens(cx), expected);
                    assert_eq!(theme::zoom::current(cx), 1.25);
                    assert_eq!(cx.theme().background, expected.bg_base.hsla());
                    assert_eq!(cx.theme().primary, expected.accent.hsla());
                    assert_eq!(cx.theme().sidebar, expected.bg_sidebar.hsla());
                    assert_eq!(cx.theme().popover, expected.bg_overlay.hsla());
                }
            }
        });
    }
}
