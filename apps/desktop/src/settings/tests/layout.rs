use super::{TestProfile, Ui, stored};
use crate::settings::{Section, open_target};
use crate::theme::zoom;
use gpui::{AppContext as _, TestAppContext, px};
use gpui_kit::test::TestWindowExt as _;

#[gpui::test]
fn largest_zoom_keeps_settings_actions_reachable_in_the_smallest_window(cx: &mut TestAppContext) {
    let ui = Ui::open(cx, TestProfile::new().into_unlocked());
    ui.press("secondary-,", cx);
    ui.click("settings-nav-appearance", cx);
    for level in [1.1, 1.25, 1.5, 1.75, 2.] {
        ui.click("zoom-more", cx);
        assert_eq!(cx.update(|cx| zoom::nearest(zoom::current(cx))), level);
        let viewport = ui.bounds("settings-section", cx).unwrap();
        for id in ["zoom-less", "zoom-current", "zoom-more", "zoom-normal"] {
            let bounds = ui.bounds(id, cx).unwrap();
            assert!(
                bounds.top() >= viewport.top() && bounds.bottom() <= viewport.bottom(),
                "{id} at {level}"
            );
            assert!(
                bounds.left() >= viewport.left() && bounds.right() <= viewport.right(),
                "{id} at {level}"
            );
        }
    }
    assert!(!ui.visible("settings-nav", cx));
    ui.click("settings-menu", cx);
    assert!(ui.visible("settings-nav", cx));
    ui.press("escape", cx);
    assert!(ui.visible("zoom-normal", cx));
    ui.click("settings-menu", cx);
    ui.click("settings-nav-security", cx);
    let section = ui.bounds("settings-section", cx).unwrap();
    assert!(ui.bounds("settings-auto-lock", cx).unwrap().bottom() <= section.bottom());
    ui.click("settings-menu", cx);
    ui.click("settings-nav-appearance", cx);
    super::click(&ui, "palette-edit", cx);
    ui.click("palette-choose-role", cx);
    ui.press("escape", cx);
    assert!(ui.visible("palette-hex", cx));
    ui.click("palette-choose-role", cx);
    super::click(&ui, "palette-role-text", cx);
    super::click(&ui, "palette-hex", cx);
    for id in ["palette-slider-G", "palette-save", "palette-cancel"] {
        assert!(super::reveal(&ui, id, cx), "{id}");
        assert!(
            ui.bounds(id, cx).unwrap().right() <= section.right(),
            "{id}"
        );
    }
    ui.click("palette-cancel", cx);
    ui.click("zoom-normal", cx);
    assert!(ui.visible("settings-nav", cx));
    assert!(!ui.visible("settings-menu", cx));
    assert_eq!(stored(&ui, zoom::SETTING, cx), serde_json::json!(1.0));
    ui.finish(cx);
}

#[gpui::test]
fn settings_stays_centered_and_scrolls_only_the_section(cx: &mut TestAppContext) {
    let ui = Ui::open(cx, TestProfile::new().into_unlocked());
    ui.press("secondary-,", cx);
    let assert_aligned = |a, b, cx: &mut TestAppContext| {
        let a = ui.bounds(a, cx).unwrap().center();
        let b = ui.bounds(b, cx).unwrap().center();
        assert!((a.y - b.y).abs() <= px(1.), "{a:?} vs {b:?}");
    };
    assert_aligned("settings-title", "settings-close", cx);
    assert_aligned("settings-nav-account", "settings-heading", cx);
    ui.click("settings-nav-appearance", cx);
    assert_aligned("settings-nav-account", "settings-heading", cx);
    let nav = ui.bounds("settings-nav", cx).unwrap();
    let title = ui.bounds("settings-title", cx).unwrap();
    let body = ui.bounds("settings", cx).unwrap();
    cx.update_window(ui.handle, |_, window, _| {
        let viewport = window.viewport_size();
        // The title and body start one 16px inset from the modal edges.
        assert!((body.size.width + px(32.) - viewport.width * 0.68).abs() <= px(2.));
        assert!((body.bottom() - title.top() + px(32.) - viewport.height * 0.76).abs() <= px(2.));
        assert!((body.left() - (viewport.width - body.right())).abs() <= px(2.));
        assert!((title.top() - (viewport.height - body.bottom())).abs() <= px(2.));
    })
    .unwrap();
    assert!(super::reveal(&ui, "motion-off", cx));
    assert_eq!(ui.bounds("settings-title", cx), Some(title));
    assert_eq!(ui.bounds("settings-nav", cx), Some(nav));
    ui.click("settings-close", cx);
    assert!(!ui.visible("settings", cx));
    ui.finish(cx);
}

#[gpui::test]
fn zoom_shows_each_step_and_resets_to_actual_size(cx: &mut TestAppContext) {
    let ui = Ui::open(cx, TestProfile::new().into_unlocked());
    cx.update_window(ui.handle, |_, window, cx| {
        open_target(
            ui.state.clone(),
            Section::Appearance,
            Some("pref-zoom"),
            window,
            cx,
        )
    })
    .unwrap();
    ui.settle(cx);
    let check = |expected: &str, cx: &mut TestAppContext| {
        cx.update_window(ui.handle, |_, window, cx| {
            window.render_frame(cx);
            let current = window.find("zoom-current");
            let less = window.find("zoom-less").bounds();
            let more = window.find("zoom-more").bounds();
            let reset = window.find("zoom-normal").bounds();
            let section = window.find("settings-section").bounds();
            assert_eq!(current.label(), Some(expected));
            assert!(less.right() <= current.bounds().left());
            assert!(current.bounds().right() <= more.left());
            assert!(more.right() <= reset.left() || more.bottom() <= reset.top());
            assert!(reset.right() <= section.right() && reset.bottom() <= section.bottom());
        })
        .unwrap();
    };
    check("100%", cx);
    for (id, percent) in [
        ("zoom-less", "90%"),
        ("zoom-less", "80%"),
        ("zoom-less", "80%"),
        ("zoom-normal", "100%"),
        ("zoom-more", "110%"),
        ("zoom-more", "125%"),
        ("zoom-more", "150%"),
        ("zoom-more", "175%"),
        ("zoom-more", "200%"),
        ("zoom-more", "200%"),
        ("zoom-normal", "100%"),
    ] {
        ui.click(id, cx);
        check(percent, cx);
    }
    assert_eq!(stored(&ui, zoom::SETTING, cx), serde_json::json!(1.0));
    ui.finish(cx);
}
