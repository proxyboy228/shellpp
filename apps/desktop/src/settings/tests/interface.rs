use super::{TestProfile, Ui, click, stored, type_into};
use crate::theme::{self, interface, palette::Token};
use gpui::TestAppContext;
use serde_json::json;

fn open(cx: &mut TestAppContext) -> Ui {
    let ui = Ui::open(cx, TestProfile::new().into_unlocked());
    ui.press("secondary-,", cx);
    ui.click("settings-nav-appearance", cx);
    ui.click("theme-dark", cx);
    ui
}

#[gpui::test]
fn editor_only_commits_valid_colors_on_save(cx: &mut TestAppContext) {
    let ui = open(cx);
    let terminal = stored(&ui, "terminal.default_theme", cx);
    click(&ui, "palette-nord", cx);
    let original = cx.update(|cx| *theme::tokens(cx));
    assert_eq!(stored(&ui, interface::PALETTE, cx), json!("nord"));
    click(&ui, "palette-edit", cx);
    type_into(&ui, "palette-hex", "oops", cx);
    assert!(ui.visible("palette-error", cx));
    click(&ui, "palette-save", cx);
    assert!(ui.visible("palette-editor", cx));
    assert!(stored(&ui, interface::CUSTOM_COLORS, cx).is_null());
    type_into(&ui, "palette-hex", "FFBB55", cx);
    assert!(!ui.visible("palette-error", cx));
    assert_eq!(cx.update(|cx| *theme::tokens(cx)), original);
    click(&ui, "palette-role-text", cx);
    type_into(&ui, "palette-hex", &original.bg_surface.hex(), cx);
    assert!(ui.visible("palette-error", cx));
    click(&ui, "palette-revert", cx);
    assert!(!ui.visible("palette-error", cx));
    click(&ui, "palette-save", cx);
    assert_eq!(stored(&ui, interface::PALETTE, cx), json!("custom"));
    let chosen = Token::parse_hex("ffbb55").unwrap();
    assert_eq!(cx.update(|cx| theme::tokens(cx).accent), chosen);
    assert_eq!(
        stored(&ui, interface::CUSTOM_COLORS, cx)["dark"][4],
        json!(chosen.rgb)
    );
    assert_eq!(stored(&ui, "terminal.default_theme", cx), terminal);
    click(&ui, "theme-light", cx);
    let light = cx.update(|cx| *theme::tokens(cx));
    assert_ne!(light.accent, chosen);
    click(&ui, "palette-edit", cx);
    click(&ui, "palette-sample-catppuccin", cx);
    click(&ui, "palette-save", cx);
    assert_ne!(cx.update(|cx| theme::tokens(cx).accent), light.accent);
    click(&ui, "theme-dark", cx);
    assert_eq!(cx.update(|cx| theme::tokens(cx).accent), chosen);
    click(&ui, "palette-graphite", cx);
    assert_eq!(cx.update(|cx| *theme::tokens(cx)), theme::palette::DARK);
    click(&ui, "palette-custom", cx);
    assert_eq!(cx.update(|cx| theme::tokens(cx).accent), chosen);
    let values = ui.core(cx).settings_get().unwrap();
    cx.update(|cx| {
        theme::install(theme::Appearance::Dark, cx);
        interface::apply_stored(&values, cx);
        assert_eq!(theme::tokens(cx).accent, chosen);
    });
    ui.finish(cx);
}

#[gpui::test]
fn slider_changes_only_one_rgb_channel(cx: &mut TestAppContext) {
    let ui = open(cx);
    click(&ui, "palette-edit", cx);
    click(&ui, "palette-slider-R", cx);
    click(&ui, "palette-save", cx);
    let rgb = cx.update(|cx| theme::tokens(cx).accent.channels());
    assert!((120..=135).contains(&rgb[0]), "{rgb:?}");
    assert_eq!(&rgb[1..], &theme::palette::DARK.accent.channels()[1..]);
    ui.finish(cx);
}

#[gpui::test]
fn escape_and_cancel_discard_preview_before_closing_settings(cx: &mut TestAppContext) {
    let ui = open(cx);
    for action in ["escape", "nav-escape", "cancel"] {
        click(&ui, "palette-edit", cx);
        type_into(&ui, "palette-hex", "728edf", cx);
        ui.press("enter", cx);
        assert!(ui.visible("palette-editor", cx));
        if action != "cancel" {
            if action == "nav-escape" {
                for _ in 0..6 {
                    ui.press("shift-tab", cx);
                }
            }
            ui.press("escape", cx);
        } else {
            click(&ui, "palette-cancel", cx);
        }
        assert!(!ui.visible("palette-editor", cx));
        assert!(ui.visible("palette-edit", cx));
        assert!(stored(&ui, interface::CUSTOM_COLORS, cx).is_null());
        assert_eq!(cx.update(|cx| *theme::tokens(cx)), theme::palette::DARK);
    }
    ui.press("escape", cx);
    assert!(!ui.visible("settings", cx));
    ui.finish(cx);
}

fn import(ui: &Ui, path: &std::path::Path, cx: &mut TestAppContext) {
    click(ui, "palette-import", cx);
    cx.simulate_path_prompt_response(|options| {
        assert!(options.files && !options.directories && !options.multiple);
        Some(vec![path.to_owned()])
    });
    ui.settle(cx);
}

#[gpui::test]
fn export_draft_and_confirm_both_modes_without_changing_terminal_or_zoom(cx: &mut TestAppContext) {
    let ui = open(cx);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("draft.json");
    let terminal = stored(&ui, "terminal.default_theme", cx);
    let zoom = stored(&ui, "appearance.ui_zoom", cx);
    click(&ui, "palette-nord", cx);
    click(&ui, "palette-edit", cx);
    type_into(&ui, "palette-hex", "bad", cx);
    click(&ui, "palette-export", cx);
    assert!(!cx.did_prompt_for_new_path());
    let accent = theme::palette::DARK.warning;
    type_into(&ui, "palette-hex", accent.hex().trim_start_matches('#'), cx);
    click(&ui, "palette-export", cx);
    cx.simulate_new_path_selection(|_| None);
    ui.settle(cx);
    assert!(ui.visible("palette-editor", cx));
    click(&ui, "palette-export", cx);
    cx.simulate_new_path_selection(|_| Some(path.clone()));
    ui.settle(cx);
    assert!(ui.visible("palette-editor", cx));
    assert!(stored(&ui, interface::CUSTOM_COLORS, cx).is_null());
    let contents: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(contents["dark"]["accent"], accent.hex());
    click(&ui, "palette-cancel", cx);
    click(&ui, "palette-graphite", cx);
    import(&ui, &path, cx);
    assert!(ui.visible("palette-import-preview", cx));
    assert_eq!(stored(&ui, interface::PALETTE, cx), json!("graphite"));
    assert_eq!(cx.update(|cx| *theme::tokens(cx)), theme::palette::DARK);
    ui.click("palette-import-apply", cx);
    assert_eq!(stored(&ui, interface::PALETTE, cx), json!("custom"));
    let mut expected = interface::CustomColors::from_preset("nord");
    expected.set(true, 4, accent);
    assert_eq!(stored(&ui, interface::CUSTOM_COLORS, cx), json!(expected));
    assert_eq!(stored(&ui, "terminal.default_theme", cx), terminal);
    assert_eq!(stored(&ui, "appearance.ui_zoom", cx), zoom);
    assert_eq!(
        cx.update(|cx| *theme::tokens(cx)),
        expected.resolve(true).unwrap()
    );
    click(&ui, "theme-light", cx);
    assert_eq!(
        cx.update(|cx| *theme::tokens(cx)),
        expected.resolve(false).unwrap()
    );
    ui.finish(cx);
}

#[gpui::test]
fn canceled_invalid_and_stale_imports_cannot_replace_the_saved_theme(cx: &mut TestAppContext) {
    let ui = open(cx);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("theme.json");
    click(&ui, "palette-edit", cx);
    click(&ui, "palette-save", cx);
    click(&ui, "palette-export", cx);
    cx.simulate_new_path_selection(|_| Some(path.clone()));
    ui.settle(cx);
    click(&ui, "palette-edit", cx);
    type_into(&ui, "palette-hex", "FFBB55", cx);
    click(&ui, "palette-save", cx);
    let saved = stored(&ui, interface::CUSTOM_COLORS, cx);
    click(&ui, "palette-import", cx);
    cx.simulate_path_prompt_response(|_| None);
    ui.settle(cx);
    assert!(!ui.visible("palette-import-preview", cx));
    let bad = dir.path().join("bad.json");
    std::fs::write(&bad, b"{}").unwrap();
    import(&ui, &bad, cx);
    assert!(!ui.visible("palette-import-preview", cx));
    for escape in [true, false] {
        import(&ui, &path, cx);
        assert!(ui.visible("palette-import-preview", cx));
        if escape {
            ui.press("escape", cx);
        } else {
            ui.click("palette-import-cancel", cx);
        }
        assert!(!ui.visible("palette-import-preview", cx));
        assert!(ui.visible("settings", cx));
        assert_eq!(stored(&ui, interface::CUSTOM_COLORS, cx), saved);
    }

    import(&ui, &path, cx);
    let newer = json!(interface::CustomColors::from_preset("solarized"));
    ui.core(cx)
        .settings_set(shellpp_core::service::dto::SettingsSetInput {
            values: [(interface::CUSTOM_COLORS.to_owned(), newer.clone())].into(),
            reset: Vec::new(),
        })
        .unwrap();
    ui.click("palette-import-apply", cx);
    assert_eq!(stored(&ui, interface::CUSTOM_COLORS, cx), newer);
    ui.finish(cx);
}
