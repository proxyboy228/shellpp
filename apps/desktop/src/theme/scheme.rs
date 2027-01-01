//! Interface schemes use the same five editable colors as the preset previews.
//! Derive the remaining roles together, including the contrast pairs in
//! design-system 7.3. Auto terminal themes reuse the same contrast functions.

use super::palette::{
    DARK, InterfaceTokens, LIGHT, Token, opaque, relative_luminance, translucent,
};

pub(crate) const PRESETS: &[&str] = &["graphite", "nord", "catppuccin", "gruvbox", "solarized"];

pub(crate) fn colors(t: &InterfaceTokens) -> [Token; 5] {
    [
        t.bg_base,
        t.bg_sidebar,
        t.bg_surface,
        t.text_primary,
        t.accent,
    ]
}

pub(crate) fn preset(id: &str, dark: bool) -> InterfaceTokens {
    // The gallery and RGB samples paint on every drag. Solve contrast only
    // once per built-in palette, leaving just the user's draft to calculate.
    static BUILTINS: std::sync::LazyLock<[[InterfaceTokens; 2]; PRESETS.len()]> =
        std::sync::LazyLock::new(|| {
            std::array::from_fn(|i| [derive(PRESETS[i], false), derive(PRESETS[i], true)])
        });
    let index = PRESETS.iter().position(|&name| name == id).unwrap_or(0);
    BUILTINS[index][usize::from(dark)]
}

fn derive(id: &str, dark: bool) -> InterfaceTokens {
    // Adapt the families of the bundled terminal themes for interface text,
    // which must also work on elevated, hovered and selected rows.
    let rgb = match (id, dark) {
        ("nord", true) => [0x242933, 0x292E39, 0x2E3440, 0xECEFF4, 0x88C0D0],
        ("nord", false) => [0xE5E9F0, 0xD8DEE9, 0xECEFF4, 0x2E3440, 0x456D96],
        ("catppuccin", true) => [0x11111B, 0x181825, 0x1E1E2E, 0xCDD6F4, 0xCBA6F7],
        ("catppuccin", false) => [0xE6E9EF, 0xDCE0E8, 0xEFF1F5, 0x4C4F69, 0x8839EF],
        ("gruvbox", true) => [0x1D2021, 0x242424, 0x282828, 0xEBDBB2, 0xFABD2F],
        ("gruvbox", false) => [0xF2E5BC, 0xEBDDB6, 0xFBF1C7, 0x3C3836, 0xAF3A03],
        ("solarized", true) => [0x00232C, 0x002B36, 0x073642, 0xC5D6D4, 0x3EBBAD],
        ("solarized", false) => [0xF4EEDB, 0xEEE8D5, 0xFDF6E3, 0x3D5961, 0x196CA6],
        _ => return if dark { DARK } else { LIGHT },
    };
    custom(rgb.map(opaque), dark)
        .expect("built-in interface scheme must meet contrast requirements")
}

const BLACK: Token = opaque(0x000000);
const WHITE: Token = opaque(0xFFFFFF);

pub(crate) fn on_swatch(background: Token) -> Token {
    if super::palette::is_light_background(background) {
        BLACK
    } else {
        WHITE
    }
}

/// Blend in sRGB, using the same alpha bytes as the theme file.
fn blend(base: Token, top: Token, alpha: u8, bias: u32) -> Token {
    let alpha = u32::from(alpha);
    let channel = |shift: u32| {
        let a = (base.rgb >> shift) & 255;
        let b = (top.rgb >> shift) & 255;
        (a * (255 - alpha) + b * alpha + bias) / 255
    };
    opaque((channel(16) << 16) | (channel(8) << 8) | channel(0))
}

pub(super) fn mix(base: Token, top: Token, alpha: u8) -> Token {
    blend(base, top, alpha, 127)
}

/// WCAG contrast against black in dark mode, white in light mode. This
/// makes the contrast of foreground on background `level(fg) / level(bg)`
/// in both modes. The highest background level is the hardest to read on.
pub(super) fn level(color: Token, dark: bool) -> f64 {
    let l = relative_luminance(color.rgb) + 0.05;
    if dark { l / 0.05 } else { 1.05 / l }
}

/// Move toward white or black only as far as required, keeping the hue.
pub(super) fn readable(color: Token, minimum: f64, dark: bool) -> Token {
    if level(color, dark) >= minimum {
        return color;
    }
    let ink = if dark { WHITE } else { BLACK };
    let (mut low, mut high) = (0u8, 255u8);
    while high - low > 1 {
        let mid = low.midpoint(high);
        if level(mix(color, ink, mid), dark) >= minimum {
            high = mid;
        } else {
            low = mid;
        }
    }
    mix(color, ink, high)
}

/// Keep the entered surfaces and text. Accept any opaque accent and adapt
/// its rendered brightness for the button label, focus, progress and icons.
pub(crate) fn custom(input: [Token; 5], dark: bool) -> Option<InterfaceTokens> {
    if input.iter().any(|c| c.alpha != 255 || c.rgb > WHITE.rgb) {
        return None;
    }
    let mut t = if dark { DARK } else { LIGHT };
    let graphite = colors(&t);
    if input == graphite {
        return Some(t);
    }

    let [base, sidebar, surface, primary, accent] = input;
    let (ink, paper) = if dark { (WHITE, BLACK) } else { (BLACK, WHITE) };
    let shade = |amount| mix(surface, ink, amount);
    let changed = input[..4] != graphite[..4];
    if changed {
        t.bg_base = base;
        t.bg_sidebar = sidebar;
        t.bg_surface = surface;
        t.bg_raised = if dark {
            shade(9)
        } else {
            mix(surface, WHITE, 170)
        };
        t.bg_raised_hover = shade(if dark { 18 } else { 10 });
        t.bg_pressed = shade(if dark { 27 } else { 16 });
        t.bg_input = mix(surface, BLACK, if dark { 22 } else { 3 });
        t.bg_overlay = if dark {
            shade(12)
        } else {
            mix(surface, WHITE, 180)
        };
        t.bg_overlay_hover = if dark { shade(26) } else { t.bg_raised_hover };
        t.border_subtle = shade(26);
        t.border_strong = shade(54);
        t.text_primary = primary;
        t.text_secondary = mix(primary, surface, 68);
        t.text_muted = mix(primary, surface, if dark { 102 } else { 125 });
        t.text_disabled = mix(primary, surface, 165);
    }

    let bases = [
        base,
        sidebar,
        surface,
        t.bg_raised,
        t.bg_raised_hover,
        t.bg_input,
        t.bg_overlay,
    ];
    let score = |c| level(c, dark);
    let worst = bases
        .into_iter()
        .chain([t.bg_pressed, t.bg_overlay_hover])
        .map(score)
        .fold(0., f64::max);
    let text = 4.5 * worst;
    let tinted = |color, alpha| {
        // Round the composite toward the foreground, so the true (fractional)
        // color cannot have less contrast than this conservative bound.
        bases
            .map(|bg| score(blend(bg, color, alpha, if dark { 254 } else { 0 })))
            .into_iter()
            .fold(0., f64::max)
    };
    // Leave at least 6:1 against pure white/black for distinct status hues
    // and room for a selection tint even with the most extreme accent.
    if worst > 21. / 6. || score(primary) < text.max(4.5 * tinted(ink, 10)) {
        return None;
    }

    if changed {
        t.text_muted = readable(t.text_muted, 3. * worst, dark);
        t.danger = readable(t.danger, text, dark);
        t.danger_hover = mix(t.danger, ink, 36);
        t.danger_pressed = mix(t.danger, BLACK, if dark { 27 } else { 70 });
        t.text_on_danger = paper;
        t.warning = readable(t.warning, text, dark);
        t.success = readable(t.success, text, dark);
        t.info = readable(t.info, text, dark);
    }

    // The kit shares the primary label with warning, success and info fills.
    t.text_on_accent = paper;
    let minimum = (3.75 * worst).max(3. * score(t.border_subtle)).max(4.5);
    t.accent = readable(accent, minimum, dark);
    t.focus_ring = t.accent;
    t.accent_text = readable(mix(t.accent, ink, 36), text, dark);
    // Reverse the ramp for near-white and near-black buttons so that hover
    // and press still visibly differ when the chosen color is at the limit.
    let toward = if score(t.accent) > 14. { paper } else { ink };
    t.accent_hover = mix(t.accent, toward, 36);
    t.accent_pressed = if dark && toward == ink && score(t.accent) > 6. {
        mix(t.accent, paper, 27)
    } else {
        mix(t.accent, toward, 64)
    };

    let tint = |color, mut alpha| {
        let limit = (score(primary) / 4.5).min(score(color) / 3.);
        while alpha > 0 && tinted(color, alpha) > limit {
            alpha -= 1;
        }
        translucent(color.rgb, alpha)
    };
    let alpha = t.accent_subtle.alpha;
    t.accent_subtle = tint(t.accent, alpha);
    t.danger_subtle = tint(t.danger, alpha);
    t.warning_subtle = tint(t.warning, alpha);
    t.success_subtle = tint(t.success, alpha);
    t.info_subtle = tint(t.info, alpha);
    let selected = tinted(t.accent, t.accent_subtle.alpha);
    t.text_secondary = readable(t.text_secondary, text.max(4.5 * selected), dark);
    t.selection = tint(t.accent, t.selection.alpha);
    t.thumb = translucent(t.text_secondary.rgb, t.thumb.alpha);
    t.thumb_hover = translucent(t.text_secondary.rgb, t.thumb_hover.alpha);
    Some(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_round_trip_through_the_editor() {
        for dark in [false, true] {
            let graphite = if dark { DARK } else { LIGHT };
            assert_eq!(preset("graphite", dark), graphite);
            assert_eq!(preset("unknown", dark), graphite);
            for &id in PRESETS {
                let t = preset(id, dark);
                assert_eq!(custom(colors(&t), dark), Some(t), "{id}");
                assert!(custom(colors(&t), !dark).is_none());
                assert_eq!(t == graphite, id == "graphite");
            }
        }
    }

    #[test]
    fn hex_input_round_trips_rgb_without_alpha_or_signs() {
        let token = Token::from_channels([12, 144, 255]);
        for text in ["  #0c90FF ", "0c90ff", &token.hex()] {
            assert_eq!(Token::parse_hex(text), Some(token));
        }
        for text in ["", "#123", "++1234", "+12345", "#ff000055", "☃☃", "1234xx"] {
            assert_eq!(Token::parse_hex(text), None);
        }
    }

    #[test]
    fn rejects_invalid_colors_and_unreadable_surfaces() {
        let mut input = colors(&DARK);
        input[4].alpha = 128;
        assert!(custom(input, true).is_none());
        input[4] = opaque(0x1000000);
        assert!(custom(input, true).is_none());
        for dark in [false, true] {
            for index in 0..3 {
                let mut input = colors(&preset("nord", dark));
                input[index] = input[3];
                assert!(custom(input, dark).is_none());
            }
            let mut input = colors(&preset("solarized", dark));
            input[3] = input[2];
            assert!(custom(input, dark).is_none());
        }
    }

    #[test]
    fn arbitrary_accents_keep_buttons_and_statuses_readable() {
        for dark in [false, true] {
            for &id in PRESETS {
                let mut input = colors(&preset(id, dark));
                for accent in [BLACK, WHITE, opaque(0xFFFF00), opaque(0x0000FF), input[2]] {
                    input[4] = accent;
                    let t = custom(input, dark).unwrap();
                    assert_eq!(&colors(&t)[..4], &input[..4]);
                    assert_ne!(t.accent, t.accent_hover);
                    assert_ne!(t.accent, t.accent_pressed);
                    assert_ne!(t.accent_hover, t.accent_pressed);
                    assert_ne!(t.danger, t.warning);
                    let check =
                        |fill, label| assert!(level(fill, dark) / level(label, dark) >= 4.5);
                    for fill in [
                        t.accent,
                        t.accent_hover,
                        t.accent_pressed,
                        t.warning,
                        t.success,
                        t.info,
                    ] {
                        check(fill, t.text_on_accent);
                    }
                    for fill in [t.danger, t.danger_hover, t.danger_pressed] {
                        check(fill, t.text_on_danger);
                    }
                    for bg in [
                        t.bg_base,
                        t.bg_sidebar,
                        t.bg_surface,
                        t.bg_raised,
                        t.bg_raised_hover,
                        t.bg_input,
                        t.bg_overlay,
                    ] {
                        for fg in [
                            t.text_primary,
                            t.text_secondary,
                            t.accent_text,
                            t.warning,
                            t.danger,
                            t.success,
                            t.info,
                        ] {
                            check(fg, bg);
                        }
                    }
                }
            }
        }
    }
}
