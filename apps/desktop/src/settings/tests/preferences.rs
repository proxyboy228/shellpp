use super::{TestProfile, Ui, click, stored};
use crate::settings::{Section, open_target, terminal::TerminalPrefs};
use crate::state::hosts_view::{HostsLayout, HostsSort};
use crate::theme::{self, interface, zoom};
use gpui::{AppContext as _, TestAppContext, px};
use serde_json::{Value, json};
use shellpp_core::service::dto::SettingsSetInput;
use std::path::Path;

fn open(cx: &mut TestAppContext) -> Ui {
    let ui = Ui::open(cx, TestProfile::new().into_unlocked());
    cx.update_window(ui.handle, |_, window, cx| {
        open_target(
            ui.state.clone(),
            Section::Appearance,
            Some("pref-transfer"),
            window,
            cx,
        )
    })
    .unwrap();
    ui.settle(cx);
    ui
}

fn export(ui: &Ui, path: &Path, cx: &mut TestAppContext) -> Value {
    click(ui, "preferences-export", cx);
    cx.simulate_new_path_selection(|_| Some(path.to_owned()));
    ui.settle(cx);
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

fn import(ui: &Ui, path: &Path, document: &Value, cx: &mut TestAppContext) {
    std::fs::write(path, serde_json::to_vec(document).unwrap()).unwrap();
    click(ui, "preferences-import", cx);
    cx.simulate_path_prompt_response(|options| {
        assert!(options.files && !options.multiple && !options.directories);
        Some(vec![path.to_owned()])
    });
    ui.settle(cx);
}

#[gpui::test]
fn confirmed_preferences_apply_only_the_previewed_changes_at_maximum_zoom(cx: &mut TestAppContext) {
    let ui = open(cx);
    let core = ui.core(cx);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("preferences.json");
    let protected = [
        ("security.auto_lock_minutes", json!(15)),
        ("terminal.local_shell", json!("local-only")),
        ("terminal.autoreconnect", json!(false)),
        ("workspace.restore", json!("never")),
        (zoom::SETTING, json!(2.0)),
    ];
    core.settings_set(SettingsSetInput {
        values: protected
            .iter()
            .map(|(key, value)| ((*key).to_owned(), value.clone()))
            .collect(),
        reset: Vec::new(),
    })
    .unwrap();
    cx.update(|cx| zoom::apply_stored(&core, cx));
    ui.settle(cx);
    let mut document = export(&ui, &path, cx);
    for (key, _) in &protected {
        assert!(document["settings"].get(*key).is_none());
    }
    let colors = interface::CustomColors::from_preset("gruvbox");
    let settings = &mut document["settings"];
    settings["appearance.ui_theme"] = json!("dark");
    settings[interface::PALETTE] = json!("custom");
    settings[interface::CUSTOM_COLORS] = json!(colors);
    settings["terminal.font_size"] = json!(21);
    settings["terminal.default_theme"] = json!({"builtin":"paper"});
    settings["sftp.show_hidden"] = json!(true);
    settings["view.hosts.layout"] = json!("list");
    settings["view.hosts.sort"] = json!("name");
    let before = core.settings_get().unwrap();
    import(&ui, &path, &document, cx);
    assert!(ui.visible("preferences-preview", cx));
    for id in ["preferences-cancel", "preferences-apply"] {
        let bounds = ui.bounds(id, cx).unwrap();
        assert!(
            bounds.top() >= px(0.) && bounds.bottom() <= px(600.),
            "{id}"
        );
        assert!(
            bounds.left() >= px(0.) && bounds.right() <= px(960.),
            "{id}"
        );
    }
    ui.press("escape", cx);
    assert!(!ui.visible("preferences-preview", cx));
    assert_eq!(core.settings_get().unwrap(), before);
    import(&ui, &path, &document, cx);
    std::fs::write(&path, b"{}").unwrap();
    ui.click("preferences-apply", cx);
    let after = core.settings_get().unwrap();
    for (key, expected) in &protected {
        assert_eq!(&after[*key], expected);
    }
    assert_eq!(after["sftp.show_hidden"], json!(true));
    assert_eq!(after[interface::CUSTOM_COLORS], json!(colors));
    cx.update(|cx| {
        assert_eq!(zoom::current(cx), 2.);
        assert_eq!(*theme::tokens(cx), colors.resolve(true).unwrap());
        assert_eq!(TerminalPrefs::current(cx).font_size, 21);
        assert_eq!(TerminalPrefs::current(cx).default_theme.slug(), "paper");
        let shell = ui._root.read(cx).shell().unwrap().read(cx);
        let hosts = shell.hosts_screen().read(cx);
        assert_eq!(hosts.layout(), HostsLayout::List);
        assert_eq!(hosts.sort(), HostsSort::Name);
    });
    ui.finish(cx);
}

#[gpui::test]
fn preferences_restore_auto_but_an_omitted_theme_keeps_the_current_choice(cx: &mut TestAppContext) {
    let ui = open(cx);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("preferences.json");
    let key = "terminal.default_theme";
    let automatic = export(&ui, &path, cx);
    assert_eq!(automatic["settings"].get(key), Some(&Value::Null));
    let mut fixed = automatic.clone();
    fixed["settings"][key] = json!({"builtin": "graphite"});
    import(&ui, &path, &fixed, cx);
    ui.click("preferences-apply", cx);
    assert_eq!(stored(&ui, key, cx), fixed["settings"][key]);
    assert_eq!(
        export(&ui, &path, cx)["settings"][key],
        fixed["settings"][key]
    );
    let mut omitted = automatic.clone();
    omitted["settings"].as_object_mut().unwrap().remove(key);
    import(&ui, &path, &omitted, cx);
    assert!(!ui.visible("preferences-preview", cx));
    assert_eq!(stored(&ui, key, cx), fixed["settings"][key]);
    import(&ui, &path, &automatic, cx);
    ui.click("preferences-apply", cx);
    assert_eq!(stored(&ui, key, cx), Value::Null);
    assert_eq!(
        cx.update(|cx| TerminalPrefs::current(cx).default_theme.slug()),
        "auto"
    );
    ui.finish(cx);
}

#[gpui::test]
fn invalid_canceled_and_stale_imports_leave_all_preferences_untouched(cx: &mut TestAppContext) {
    let ui = open(cx);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("preferences.json");
    let mut document = export(&ui, &path, cx);
    let before = ui.core(cx).settings_get().unwrap();
    import(&ui, &path, &document, cx);
    assert!(!ui.visible("preferences-preview", cx));
    document["settings"]["appearance.ui_palette"] = json!("nord");
    document["settings"]["terminal.font_size"] = json!(22);
    let mut bad = document.clone();
    bad["settings"]["terminal.os_detection_script"] = json!("rejected");
    import(&ui, &path, &bad, cx);
    assert!(!ui.visible("preferences-preview", cx));
    assert!(ui.visible("preferences-notice", cx));
    assert_eq!(ui.core(cx).settings_get().unwrap(), before);
    import(&ui, &path, &document, cx);
    ui.click("preferences-cancel", cx);
    assert_eq!(ui.core(cx).settings_get().unwrap(), before);
    import(&ui, &path, &document, cx);
    let newer = ui
        .core(cx)
        .settings_set(SettingsSetInput {
            values: [(interface::PALETTE.to_owned(), json!("solarized"))].into(),
            reset: Vec::new(),
        })
        .unwrap();
    ui.click("preferences-apply", cx);
    assert_eq!(ui.core(cx).settings_get().unwrap(), newer);
    let custom = json!(interface::CustomColors::from_preset("catppuccin"));
    ui.core(cx)
        .settings_set(SettingsSetInput {
            values: [(interface::CUSTOM_COLORS.to_owned(), custom.clone())].into(),
            reset: Vec::new(),
        })
        .unwrap();
    import(&ui, &path, &document, cx);
    ui.click("preferences-apply", cx);
    assert_eq!(stored(&ui, interface::CUSTOM_COLORS, cx), custom);
    assert_eq!(stored(&ui, "terminal.font_size", cx), json!(22));
    ui.finish(cx);
}
