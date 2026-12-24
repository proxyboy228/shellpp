//! Session recovery with virtual time, a temporary profile and a fake launcher.
use std::time::Duration;

use super::*;

fn local(title: &str) -> (Layout<PaneTarget>, Option<String>, restore::TabStyle) {
    (
        Layout::leaf(PaneTarget::Local { shell_id: None }),
        Some(title.into()),
        Default::default(),
    )
}

fn mode(core: &shellpp_core::Core, value: &str) {
    core.settings_set(shellpp_core::service::dto::SettingsSetInput {
        values: [("workspace.restore".into(), json!(value))].into(),
        reset: vec![],
    })
    .unwrap();
}

fn profile_with_offer() -> TestProfile {
    let mut profile = TestProfile::new();
    let opened = profile.open_unlocked();
    opened
        .core
        .last_session_save(restore::saved_windows(vec![vec![
            local("old"),
            local("old 2"),
        ]]))
        .unwrap();
    profile
}

fn next_checkpoint(cx: &mut TestAppContext) {
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_secs(61));
    cx.run_until_parked();
}

#[gpui_kit::test]
fn an_unused_offer_does_not_disable_checkpoints_or_reappear_after_closing_tabs(
    cx: &mut TestAppContext,
) {
    let ui = Ui::open_with_profile(cx, profile_with_offer());
    let core = cx.update(|cx| ui.state.read(cx).core().cloned().unwrap());
    next_checkpoint(cx);
    assert_eq!(
        core.last_session().unwrap().unwrap().windows[0].tabs.len(),
        2
    );
    let id = ui.open_tab(SessionRequest::new(SessionKind::Local), cx);
    let owner = ui.shell(cx);
    owner.update(cx, |view, _| view.sessions.rename(id, Some("current")));
    next_checkpoint(cx);
    let saved = core.last_session().unwrap().unwrap();
    assert_eq!(saved.windows[0].tabs.len(), 1);
    assert_eq!(saved.windows[0].tabs[0].title.as_deref(), Some("current"));
    let choices = cx.update(|cx| restore::choices(ui.state.read(cx), cx));
    assert_eq!(choices.len(), 2);
    assert!(choices[0].2.ends_with("old"));
    owner.update(cx, |view, cx| view.close_session(id, cx));
    next_checkpoint(cx);
    assert!(core.last_session().unwrap().is_none());
    drop(core);
    ui.finish(cx);
}

#[gpui_kit::test]
fn periodic_save_tracks_a_second_window_and_its_close(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    let core = cx.update(|cx| ui.state.read(cx).core().cloned().unwrap());
    ui.open_tab(SessionRequest::new(SessionKind::Local), cx);
    cx.update_window(ui.handle, |_, window, cx| {
        windows::open_in_new_window(ui.state.clone(), window, cx, |view, _, cx| {
            view.open_session(SessionRequest::new(SessionKind::Local), cx);
            view.sidebar_visible = false;
            view.section = Section::Logs;
        });
    })
    .unwrap();
    ui.frame(cx);
    next_checkpoint(cx);
    assert_eq!(core.last_session().unwrap().unwrap().windows.len(), 2);
    let placement = core.device_preference("window_state").unwrap().unwrap();
    assert_eq!(placement["windows"][1]["navigation"][0], "nav-logs");
    assert_eq!(placement["windows"][1]["navigation"][1], false);
    let second = Ui::windows(cx)
        .into_iter()
        .find(|w| w.window_id() != ui.handle.window_id())
        .unwrap();
    let other = Ui::shell_of(second, cx);
    cx.update_window(second, |_, window, cx| {
        windows::before_close(&other, cx);
        window.remove_window();
    })
    .unwrap();
    assert_eq!(core.last_session().unwrap().unwrap().windows.len(), 1);
    next_checkpoint(cx);
    assert_eq!(core.last_session().unwrap().unwrap().windows.len(), 1);
    assert_eq!(
        core.device_preference("window_state").unwrap().unwrap()["windows"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    drop(other);
    drop(core);
    ui.finish(cx);
}

#[gpui_kit::test]
fn a_failed_checkpoint_does_not_mark_the_snapshot_as_saved(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    let core = cx.update(|cx| ui.state.read(cx).core().cloned().unwrap());
    let id = ui.open_tab(SessionRequest::new(SessionKind::Local), cx);
    next_checkpoint(cx);
    let original = core.last_session().unwrap().unwrap();
    let placement = core.device_preference("window_state").unwrap().unwrap();
    let shell = ui.shell(cx);
    shell.update(cx, |shell, _| shell.sessions.rename(id, Some("changed")));
    // Invalid state must not partially commit its paired tabs.
    let tabs = cx.update(|cx| restore::saved_windows(vec![shell.read(cx).snapshot(cx)]));
    assert!(
        core.last_session_save_with_window_state(tabs, json!({"windows":["x".repeat(65536)]}))
            .is_err()
    );
    assert_eq!(core.last_session().unwrap().unwrap(), original);
    assert_eq!(
        core.device_preference("window_state").unwrap().unwrap(),
        placement
    );
    // Simulate unavailable storage while the UI still holds its snapshot.
    core.lock().unwrap();
    assert!(!cx.update(|cx| restore::save_last_session(&ui.state, None, cx)));
    core.unlock(ui.password.clone()).unwrap();
    next_checkpoint(cx);
    assert_eq!(
        core.last_session().unwrap().unwrap().windows[0].tabs[0]
            .title
            .as_deref(),
        Some("changed")
    );
    drop(core);
    ui.finish(cx);
}

#[gpui_kit::test]
fn selective_restore_in_layout_mode_is_idle_and_uses_stable_indices(cx: &mut TestAppContext) {
    let ui = Ui::open_with_profile(cx, profile_with_offer());
    let core = cx.update(|cx| ui.state.read(cx).core().cloned().unwrap());
    mode(&core, "layout");
    let shell = ui.shell(cx);
    shell.update(cx, |view, cx| {
        restore::restore_one(view, 0, 0, cx);
        restore::restore_one(view, 0, 0, cx);
    });
    ui.frame(cx);
    assert_eq!(ui.tabs(cx).len(), 1);
    assert!(ui.launches().is_empty());
    assert_eq!(cx.update(|cx| shell.read(cx).active_sessions(cx)), 0);
    shell.update(cx, |view, cx| restore::restore_one(view, 0, 1, cx));
    ui.frame(cx);
    assert_eq!(ui.tabs(cx).len(), 2);
    assert!(!cx.update(|cx| restore::can_restore(cx)));
    assert!(ui.launches().is_empty());
    ui.click("wake-tab", cx);
    assert_eq!(ui.launches().len(), 1);
    mode(&core, "never");
    next_checkpoint(cx);
    assert!(core.last_session().unwrap().is_none());
    drop(core);
    ui.finish(cx);
}

#[gpui_kit::test]
fn automatic_restore_only_starts_the_awake_tabs(cx: &mut TestAppContext) {
    let mut profile = TestProfile::new();
    {
        let opened = profile.open_unlocked();
        mode(&opened.core, "auto");
        let mut idle = local("idle");
        idle.2.dormant = true;
        idle.2.selected = true;
        opened
            .core
            .last_session_save(restore::saved_windows(vec![vec![local("active"), idle]]))
            .unwrap();
    }
    let ui = Ui::open_with_profile(cx, profile);
    ui.frame(cx);
    assert_eq!(ui.tabs(cx).len(), 2);
    assert_eq!(ui.launches().len(), 1);
    assert!(ui.visible("wake-tab", cx));
    assert!(!cx.update(|cx| restore::has_pending(cx)));
    ui.click("wake-tab", cx);
    assert_eq!(ui.launches().len(), 2);
    ui.finish(cx);
}

#[gpui_kit::test]
fn layout_only_workspace_waits_for_explicit_start_after_checkpoint(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    let host = ui.save_host(web(), cx);
    let core = cx.update(|cx| ui.state.read(cx).core().cloned().unwrap());
    mode(&core, "auto");
    let shell = ui.shell(cx);
    let workspace = restore::workspace_tabs(vec![(
        Layout::leaf(PaneTarget::Host {
            vault_id: cx.update(|cx| ui.state.read(cx).vault_id().unwrap()),
            record_id: host,
        }),
        Some("layout only".to_owned()),
        restore::TabStyle::default(),
    )]);
    shell.update(cx, |view, cx| {
        assert_eq!(restore::open_workspace(view, workspace, true, cx), 1);
    });
    next_checkpoint(cx);
    let dormant = || core.last_session().unwrap().unwrap().windows[0].styles[0].dormant;
    assert!(dormant());
    assert!(ui.launches().is_empty());

    let id = ui.tabs(cx)[0].id();
    shell.update(cx, |view, cx| view.close_session(id, cx));
    cx.update(|cx| {
        restore::forget_previous_launch(cx);
        assert!(restore::load_previous_launch(&ui.state, cx));
    });
    shell.update(cx, |view, cx| restore::restore_one(view, 0, 0, cx));
    ui.frame(cx);
    assert_eq!(ui.tabs(cx)[0].host(), Some(host));
    assert!(ui.launches().is_empty());
    assert!(!cx.update(|cx| restore::has_pending(cx)));
    ui.click("wake-tab", cx);
    next_checkpoint(cx);
    assert_eq!(ui.launches().len(), 1);
    assert!(!dormant());
    drop(core);
    ui.finish(cx);
}

#[gpui_kit::test]
fn split_restore_uses_one_slot_per_pane_and_cancellation_keeps_the_layout(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    let mut split = local("split");
    let target = PaneTarget::Local { shell_id: None };
    for _ in 0..3 {
        assert!(split.0.split(&target, Direction::Row, target.clone()));
    }
    let shell = ui.shell(cx);
    shell.update(cx, |view, cx| {
        view.restore_tabs(vec![split, local("paused")], false, cx)
    });
    ui.frame(cx);
    assert_eq!(ui.launches().len(), 3);
    assert!(cx.update(|cx| restore::has_pending(cx)));
    let group = ui.group(ui.tabs(cx)[0].id(), cx);
    let first = cx.update(|cx| group.read(cx).sessions()[0].clone());
    ui.set_phase(&first, Phase::Failed(Failure::Other), cx);
    assert_eq!(ui.launches().len(), 4);
    cx.update(restore::cancel_pending);
    let second = cx.update(|cx| group.read(cx).sessions()[1].clone());
    ui.set_phase(&second, Phase::Running, cx);
    assert_eq!(ui.launches().len(), 4);
    assert_eq!(ui.tabs(cx).len(), 2);
    let paused = ui.pane(ui.tabs(cx)[1].id(), cx);
    assert!(cx.update(|cx| restore::paused(paused.entity_id(), cx)));
    let active = ui.group(ui.tabs(cx)[1].id(), cx);
    let pane = cx.update(|cx| active.read(cx).active_pane());
    ui.click(format!("resume-session-{pane}"), cx);
    assert_eq!(ui.launches().len(), 5);
    assert!(!cx.update(|cx| restore::paused(paused.entity_id(), cx)));
    // A normal new tab does not wait behind cancelled restores.
    ui.open_tab(SessionRequest::new(SessionKind::Local), cx);
    assert_eq!(ui.launches().len(), 6);
    ui.finish(cx);
}

#[gpui_kit::test]
fn geometry_tracks_the_display_and_refits_missing_monitor_coordinates(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    let core = cx.update(|cx| ui.state.read(cx).core().cloned().unwrap());
    let screen = cx.update(|cx| cx.primary_display().unwrap().visible_bounds());
    let monitor = cx.update(|cx| cx.primary_display().unwrap().uuid().unwrap().to_string());
    let fit = |geometry: serde_json::Value, cx: &mut TestAppContext| {
        core.settings_set(shellpp_core::service::dto::SettingsSetInput {
            values: [("workspace.geometry".into(), json!(geometry.to_string()))].into(),
            reset: vec![],
        })
        .unwrap();
        cx.update(|cx| placement::bounds(&ui.state, cx))
    };
    let moved = fit(
        json!({"rect":[-1980,12,620,450,true],"monitor":[monitor,-2000,0]}),
        cx,
    )
    .unwrap();
    assert!(matches!(moved, WindowBounds::Maximized(_)));
    assert_eq!(
        moved.get_bounds().origin,
        screen.origin + gpui::point(px(20.), px(12.))
    );
    let unplugged = fit(json!([-20000, -10000, 30000, 20000, false]), cx).unwrap();
    assert_eq!(unplugged.get_bounds(), screen);
    assert!(fit(json!([0, 0, 20, 20, false]), cx).is_none());
    drop(core);
    ui.finish(cx);
}

#[gpui_kit::test]
fn switching_to_auto_does_not_connect_when_another_window_opens(cx: &mut TestAppContext) {
    let ui = Ui::open_with_profile(cx, profile_with_offer());
    let core = cx.update(|cx| ui.state.read(cx).core().cloned().unwrap());
    mode(&core, "auto");
    cx.update_window(ui.handle, |_, window, cx| {
        windows::open_in_new_window(ui.state.clone(), window, cx, |_, _, _| {});
    })
    .unwrap();
    ui.frame(cx);
    for handle in Ui::windows(cx) {
        Ui::frame_of(handle, cx);
    }
    assert!(ui.launches().is_empty());
    assert!(cx.update(|cx| restore::can_restore(cx)));
    drop(core);
    ui.finish(cx);
}
