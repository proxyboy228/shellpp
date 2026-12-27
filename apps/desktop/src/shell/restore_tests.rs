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

fn restore_one(ui: &Ui, w: usize, i: usize, cx: &mut TestAppContext) {
    let shell = ui.shell(cx);
    cx.update_window(ui.handle, |_, window, cx| {
        shell.update(cx, |view, cx| restore::restore_one(view, w, i, window, cx));
    })
    .unwrap();
}

fn desktop(id: Uuid, name: &str, host: &str) -> serde_json::Value {
    json!({
        "id": id, "name": name, "via": null,
        "details": { "host": host, "port": 3389, "domain": "", "username": "alex" }
    })
}

fn open_desktop_form(ui: &Ui, index: usize, cx: &mut TestAppContext) -> SessionId {
    let shell = ui.shell(cx);
    cx.update_window(ui.handle, |_, window, cx| {
        let profile = ui.state.read(cx).rdp_profiles()[index].clone();
        shell.update(cx, |shell, cx| {
            shell.open_rdp_profile(profile, false, window, cx).unwrap()
        })
    })
    .unwrap()
}

#[gpui_kit::test]
fn desktop_only_auto_restore_never_uses_saved_credentials_and_never_clears_the_profile(
    cx: &mut TestAppContext,
) {
    let id = Uuid::now_v7();
    let mut profile = TestProfile::new();
    {
        let opened = profile.open_unlocked();
        mode(&opened.core, "auto");
        opened
            .core
            .save_rdp_profiles_with_password(
                json!([desktop(id, "Office", "desktop.example")]),
                id,
                Some("temporary".into()),
            )
            .unwrap();
        let nav = json!(["nav-hosts", true, 320.0, false]);
        opened
            .core
            .last_session_save_with_window_state(
                vec![],
                json!({
                    "main": nav, "windows": [],
                    "rdp_windows": [{
                        "index":0, "placement":{"navigation":nav, "geometry":null},
                        "tabs":[[0,id,true,null,true]]
                    }]
                }),
            )
            .unwrap();
    }
    let ui = Ui::open_with_profile(cx, profile);
    let shell = ui.shell(cx);
    let core = cx.update(|cx| ui.state.read(cx).core().cloned().unwrap());
    ui.frame(cx);
    assert_eq!(ui.tabs(cx).len(), 1);
    assert!(ui.visible("rdp-connect", cx));
    cx.update(|cx| {
        let view = shell.read(cx);
        let tab = view.rdp_tabs().next().unwrap().read(cx);
        assert!(tab.password_is_empty(cx));
        assert!(!tab.is_connected());
        assert_eq!(tab.restore_profile_id(cx), Some(id));
        assert!(view.pinned.contains(&view.sessions.tabs()[0].id()));
        assert!(view.snapshot(cx).is_empty());
        assert!(ui.state.read(cx).rdp_profiles()[0].saved_password());
    });
    next_checkpoint(cx);
    assert!(core.last_session().unwrap().is_none());
    let placement = core.device_preference("window_state").unwrap().unwrap();
    assert_eq!(placement["rdp_windows"][0]["tabs"][0][1], json!(id));
    let encoded = placement.to_string();
    for private in ["desktop.example", "Office", "temporary", "alex"] {
        assert!(!encoded.contains(private));
    }
    // The Settings action immediately clears even a desktop-only offer.
    mode(&core, "never");
    cx.update(restore::forget);
    core.last_session_save(vec![]).unwrap();
    assert!(
        core.device_preference("window_state")
            .unwrap()
            .unwrap()
            .get("rdp_windows")
            .is_none()
    );
    next_checkpoint(cx);
    assert!(
        core.device_preference("window_state")
            .unwrap()
            .unwrap()
            .get("rdp_windows")
            .is_none()
    );
    mode(&core, "offer");
    cx.update(|cx| {
        restore::forget_previous_launch(cx);
        assert!(restore::load_previous_launch(&ui.state, cx));
        assert!(!restore::can_restore(cx));
        assert!(ui.state.read(cx).rdp_profiles()[0].saved_password());
    });
    drop(core);
    ui.finish(cx);
}

#[gpui_kit::test]
fn selective_desktop_restore_skips_unsaved_edits_and_opens_the_saved_tab_once(
    cx: &mut TestAppContext,
) {
    let ui = Ui::open(cx);
    let shell = ui.shell(cx);
    let id = Uuid::now_v7();
    ui.state.update(cx, |state, cx| {
        state
            .core()
            .unwrap()
            .save_device_preference(
                "rdp_profiles_v1",
                json!([desktop(id, "Office", "office.example")]),
            )
            .unwrap();
        state.reload_rdp_profiles(cx);
    });
    open_desktop_form(&ui, 0, cx);
    open_desktop_form(&ui, 0, cx);
    ui.frame(cx);
    ui.click("rdp-host", cx);
    ui.input("x", cx);
    next_checkpoint(cx);
    cx.update(|cx| {
        restore::forget_previous_launch(cx);
        assert!(restore::load_previous_launch(&ui.state, cx));
        assert_eq!(restore::choices(ui.state.read(cx), cx).len(), 1);
    });
    for tab in ui.tabs(cx) {
        shell.update(cx, |view, cx| view.close_session(tab.id(), cx));
    }
    restore_one(&ui, 0, 0, cx);
    restore_one(&ui, 0, 0, cx);
    ui.frame(cx);
    assert_eq!(ui.tabs(cx).len(), 1);
    assert!(ui.visible("rdp-connect", cx));
    cx.update(|cx| {
        assert!(!restore::can_restore(cx));
        let tab = shell.read(cx).rdp_tabs().next().unwrap().read(cx);
        assert_eq!(tab.host_value(cx), "office.example");
        assert!(!tab.is_connected());
    });
    ui.finish(cx);
}

#[gpui_kit::test]
fn mixed_restore_preserves_tab_positions_and_uses_live_profiles(cx: &mut TestAppContext) {
    use shellpp_core::service::dto::TagColor;
    let ui = Ui::open(cx);
    let shell = ui.shell(cx);
    let core = cx.update(|cx| ui.state.read(cx).core().cloned().unwrap());
    mode(&core, "layout");
    let first = Uuid::now_v7();
    let removed = Uuid::now_v7();
    core.save_device_preference(
        "rdp_profiles_v1",
        json!([
            desktop(first, "Before", "before.example"),
            desktop(removed, "Old", "old.example")
        ]),
    )
    .unwrap();
    ui.state
        .update(cx, |state, cx| state.reload_rdp_profiles(cx));
    let left = ui.open_tab(SessionRequest::new(SessionKind::Local), cx);
    let middle = open_desktop_form(&ui, 0, cx);
    let right = ui.open_tab(SessionRequest::new(SessionKind::Local), cx);
    open_desktop_form(&ui, 1, cx);
    shell.update(cx, |view, cx| {
        view.sessions.rename(left, Some("Left"));
        view.sessions.rename(middle, Some("Private title"));
        view.sessions.rename(right, Some("Right"));
        view.marked.insert(middle, TagColor::Ocean);
        view.set_top_tab(TopTab::Session(middle), cx);
    });
    next_checkpoint(cx);
    assert_eq!(
        core.last_session().unwrap().unwrap().windows[0].tabs.len(),
        2
    );
    assert!(
        !core
            .device_preference("window_state")
            .unwrap()
            .unwrap()
            .to_string()
            .contains("Private title")
    );
    cx.update(|cx| {
        restore::forget_previous_launch(cx);
        assert!(restore::load_previous_launch(&ui.state, cx));
    });
    for tab in ui.tabs(cx) {
        shell.update(cx, |view, cx| view.close_session(tab.id(), cx));
    }
    core.save_device_preference(
        "rdp_profiles_v1",
        json!([desktop(first, "After", "after.example")]),
    )
    .unwrap();
    ui.state
        .update(cx, |state, cx| state.reload_rdp_profiles(cx));
    let choices = cx.update(|cx| restore::choices(ui.state.read(cx), cx));
    assert_eq!(choices.len(), 4);
    assert!(choices[1].2.ends_with("After"));
    assert!(!choices[3].3);
    restore_one(&ui, 0, 3, cx);
    assert!(ui.tabs(cx).is_empty());
    cx.update_window(ui.handle, |_, window, cx| {
        let count = shell.update(cx, |view, cx| {
            restore::restore_previous_launch(view, window, cx)
        });
        assert_eq!(count, 3);
    })
    .unwrap();
    ui.frame(cx);
    let tabs = ui.tabs(cx);
    assert_eq!(
        tabs.iter()
            .map(|tab| tab.title().to_string())
            .collect::<Vec<_>>(),
        ["Left", "After", "Right"]
    );
    assert_eq!(ui.top_tab(cx), TopTab::Session(tabs[1].id()));
    cx.update(|cx| {
        let view = shell.read(cx);
        let tab = view.rdp_tabs().next().unwrap().read(cx);
        assert_eq!(tab.host_value(cx), "after.example");
        assert_eq!(view.marked.get(&tabs[1].id()), Some(&TagColor::Ocean));
        assert!(!tab.is_connected());
    });
    assert!(ui.visible("rdp-connect", cx));
    drop(core);
    ui.finish(cx);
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
    restore_one(&ui, 0, 0, cx);
    restore_one(&ui, 0, 0, cx);
    ui.frame(cx);
    assert_eq!(ui.tabs(cx).len(), 1);
    assert!(ui.launches().is_empty());
    assert_eq!(cx.update(|cx| shell.read(cx).active_sessions(cx)), 0);
    restore_one(&ui, 0, 1, cx);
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
fn automatic_restore_rejoins_each_tmux_pane_on_the_same_host(cx: &mut TestAppContext) {
    use shellpp_core::service::dto::{
        RecordRef, RecordSaveInput, RecordType, RecordView, VaultKind,
    };
    use shellpp_ssh::TmuxSession;

    let mut profile = TestProfile::new();
    let host = {
        let opened = profile.open_unlocked();
        mode(&opened.core, "auto");
        let vault_id = opened
            .core
            .vaults()
            .unwrap()
            .into_iter()
            .find(|v| v.kind == VaultKind::Personal)
            .unwrap()
            .vault_id;
        let RecordView::Host(saved) = opened
            .core
            .record_save(RecordSaveInput {
                base: None,
                vault_id,
                record_id: None,
                record_type: RecordType::Host,
                data: web().as_object().cloned().unwrap(),
                secrets: Default::default(),
            })
            .unwrap()
        else {
            unreachable!()
        };
        let host = RecordRef {
            vault_id,
            record_id: saved.record_id,
        };
        let target = |name| PaneTarget::Tmux {
            host,
            session: TmuxSession::new(name).unwrap(),
        };
        let left = target("logs");
        let mut layout = Layout::leaf(left.clone());
        assert!(layout.split(&left, Direction::Row, target("build-1")));
        let windows = restore::saved_windows(vec![vec![
            (layout, Some("Work".into()), Default::default()),
            (
                Layout::leaf(target("idle")),
                None,
                restore::TabStyle {
                    dormant: true,
                    selected: true,
                    ..Default::default()
                },
            ),
        ]]);
        opened.core.last_session_save(windows).unwrap();
        host
    };
    let ui = Ui::open_with_profile(cx, profile);
    ui.frame(cx);
    let attach = |name| OpenRequest::Tmux {
        host,
        session: TmuxSession::new(name).unwrap().reattach(),
    };
    assert_eq!(ui.launches(), [attach("logs"), attach("build-1")]);
    assert_eq!(ui.tabs(cx)[0].title().as_ref(), "Work");
    assert!(ui.tabs(cx)[1].title().contains("tmux idle"));
    assert!(ui.visible("wake-tab", cx));
    ui.click("wake-tab", cx);
    assert_eq!(
        ui.launches(),
        [attach("logs"), attach("build-1"), attach("idle")]
    );
    next_checkpoint(cx);
    let saved = cx.update(|cx| {
        ui.state
            .read(cx)
            .core()
            .unwrap()
            .last_session()
            .unwrap()
            .unwrap()
    });
    let requests: Vec<_> = saved.windows[0]
        .tabs
        .iter()
        .flat_map(|tab| tab.root.sessions())
        .map(|session| {
            PaneTarget::try_from(session.clone())
                .unwrap()
                .open_request()
        })
        .collect();
    assert_eq!(requests, ui.launches());
    ui.finish(cx);
}

#[gpui_kit::test]
fn named_workspace_preserves_tmux_and_rechecks_the_host(cx: &mut TestAppContext) {
    use shellpp_core::service::dto::RecordRef;
    use shellpp_ssh::TmuxSession;

    let ui = Ui::open(cx);
    let record_id = ui.save_host(web(), cx);
    let vault_id = cx.update(|cx| ui.state.read(cx).vault_id().unwrap());
    let host = RecordRef {
        vault_id,
        record_id,
    };
    let session = TmuxSession::new("build-2").unwrap();
    let shell = ui.shell(cx);
    let id = shell.update(cx, |shell, cx| {
        shell.open_target(
            PaneTarget::Tmux {
                host,
                session: session.clone(),
            },
            None,
            cx,
        )
    });
    ui.frame(cx);
    assert_eq!(
        ui.launches(),
        [OpenRequest::Tmux {
            host,
            session: session.clone()
        }]
    );
    let saved = cx.update(|cx| restore::workspace_tabs(shell.read(cx).snapshot(cx)));
    let core = cx.update(|cx| ui.state.read(cx).core().cloned().unwrap());
    let workspace = core
        .workspace_save(shellpp_core::service::snippets::RecordInput {
            vault_id,
            record_id: None,
            data: json!({"name":"Build", "tabs":saved.tabs})
                .as_object()
                .cloned()
                .unwrap(),
        })
        .unwrap();
    assert_eq!(workspace.host_names.len(), 1);
    assert_eq!(workspace.host_names[0].0, host);
    let review = cx.update(|cx| restore::Review::capture(&workspace.tabs, ui.state.read(cx)));
    let request = OpenRequest::Tmux {
        host,
        session: session.reattach(),
    };
    shell.update(cx, |shell, cx| shell.close_session(id, cx));
    ui.state.update(cx, |state, cx| state.reload_records(cx));
    ui.click("tab-new", cx);
    ui.click(
        format!("new-tab-workspace-{}", workspace.record.record_id),
        cx,
    );
    ui.click("workspace-connect", cx);
    assert_eq!(ui.launches().len(), 2);
    assert_eq!(ui.launches().last(), Some(&request));
    ui.state.update(cx, |state, cx| {
        state
            .save_host(
                Some(record_id),
                json!({"address":"changed.example.org"})
                    .as_object()
                    .cloned()
                    .unwrap(),
                cx,
            )
            .unwrap();
    });
    shell.update(cx, |shell, cx| {
        let stale = restore::ReviewedWorkspace {
            window: saved,
            review,
        };
        assert_eq!(restore::open_workspace(shell, stale, false, cx), 1);
    });
    ui.frame(cx);
    assert_eq!(ui.launches().len(), 2);
    let paused = ui.pane(ui.tabs(cx).last().unwrap().id(), cx);
    assert!(cx.update(|cx| restore::review_required(paused.entity_id(), cx)));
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
        let review = restore::Review::capture(&workspace.tabs, view.state.read(cx));
        assert_eq!(
            restore::open_workspace(
                view,
                restore::ReviewedWorkspace {
                    window: workspace,
                    review
                },
                true,
                cx
            ),
            1
        );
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
    restore_one(&ui, 0, 0, cx);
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
    let checkpoint = cx.update(|cx| shell.read(cx).snapshot(cx));
    assert!(!checkpoint[0].2.dormant, "active sessions remain live");
    assert!(
        checkpoint[1].2.dormant,
        "cancelled connections stay dormant after restart"
    );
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
    assert!(!cx.update(|cx| shell.read(cx).snapshot(cx)[1].2.dormant));
    // A normal new tab does not wait behind cancelled restores.
    ui.open_tab(SessionRequest::new(SessionKind::Local), cx);
    assert_eq!(ui.launches().len(), 6);
    ui.finish(cx);
}

#[gpui_kit::test]
fn queued_workspace_rechecks_host_route_and_startup_script_before_launch(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    let core = cx.update(|cx| ui.state.read(cx).core().cloned().unwrap());
    let vault_id = cx.update(|cx| ui.state.read(cx).vault_id().unwrap());
    let script = |record_id, text| {
        core.snippet_save(shellpp_core::service::snippets::RecordInput {
            vault_id,
            record_id,
            data: json!({"script": text}).as_object().cloned().unwrap(),
        })
        .unwrap()
        .record
        .record_id
    };
    let snippet = script(None, "echo original");
    let group = |id, port, cx: &mut TestAppContext| {
        ui.state.update(cx, |state, cx| {
            state
                .save_group(
                    id,
                    json!({"name":"Team", "ssh":{"port":port}})
                        .as_object()
                        .cloned()
                        .unwrap(),
                    cx,
                )
                .unwrap()
                .record_id
        })
    };
    let team = group(None, 2200, cx);
    let changed = ui.save_host(web(), cx);
    let inherited = ui.save_host(json!({"address":"server.example.org","group_id":team}), cx);
    let startup = ui.save_host(
        json!({"address":"script.example.org","ssh":{"startup_snippet_id":snippet}}),
        cx,
    );
    let unchanged = ui.save_host(json!({"address":"unchanged.example.org"}), cx);
    let mut tabs = vec![local("one"), local("two"), local("three")];
    tabs.extend(
        [changed, inherited, startup, unchanged]
            .into_iter()
            .map(|record_id| {
                (
                    Layout::leaf(PaneTarget::Host {
                        vault_id,
                        record_id,
                    }),
                    None,
                    Default::default(),
                )
            }),
    );
    let window = restore::workspace_tabs(tabs);
    let shell = ui.shell(cx);
    shell.update(cx, |shell, cx| {
        let review = restore::Review::capture(&window.tabs, shell.state.read(cx));
        let workspace = restore::ReviewedWorkspace { window, review };
        assert_eq!(restore::open_workspace(shell, workspace, false, cx), 7);
    });
    ui.frame(cx);
    assert_eq!(ui.launches().len(), 3);
    let tabs = ui.tabs(cx);
    ui.state.update(cx, |state, cx| {
        state
            .save_host(
                Some(changed),
                json!({"address":"changed.example.org"})
                    .as_object()
                    .cloned()
                    .unwrap(),
                cx,
            )
            .unwrap();
    });
    group(Some(team), 2222, cx);
    script(Some(snippet), "echo replacement");
    let first = ui.pane(tabs[0].id(), cx);
    ui.set_phase(&first, Phase::Running, cx);
    let launches = ui.launches();
    assert_eq!(launches.len(), 4);
    assert!(
        matches!(launches.last(), Some(OpenRequest::Ssh(SessionTarget::Host {record_id, ..})) if *record_id == unchanged)
    );
    for tab in &tabs[3..6] {
        let pane = ui.pane(tab.id(), cx);
        assert!(cx.update(|cx| restore::review_required(pane.entity_id(), cx)));
        cx.update(|cx| restore::resume(pane.entity_id(), cx));
        assert!(cx.update(|cx| restore::paused(pane.entity_id(), cx)));
    }
    ui.frame(cx);
    assert_eq!(ui.launches().len(), 4);
    drop(core);
    ui.finish(cx);
}

#[gpui_kit::test]
fn workspace_selection_cancel_and_local_styles_round_trip(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    let core = cx.update(|cx| ui.state.read(cx).core().cloned().unwrap());
    let vault_id = cx.update(|cx| ui.state.read(cx).vault_id().unwrap());
    let saved = core
        .workspace_save(shellpp_core::service::snippets::RecordInput {
            vault_id,
            record_id: None,
            data: json!({"name":"Local lab","tabs":[
                {"title":"First station","root":{"session":{"kind":"local"}}},
                {"title":"Second station","root":{"session":{"kind":"local"}}},
                {"title":"Third station","root":{"session":{"kind":"local"}}}
            ]})
            .as_object()
            .cloned()
            .unwrap(),
        })
        .unwrap();
    ui.state.update(cx, |state, cx| state.reload_records(cx));
    let id = saved.record.record_id;
    let open = format!("new-tab-workspace-{id}");
    let existing = ui.open_tab(SessionRequest::new(SessionKind::Local), cx);
    ui.click("tab-new", cx);
    assert!(
        core.device_preference("workspace_layouts")
            .unwrap()
            .is_none()
    );
    ui.click(open.clone(), cx);
    ui.click("workspace-select-all", cx);
    assert!(ui.visible("workspace-unavailable", cx));
    ui.click("workspace-cancel", cx);
    assert_eq!(ui.launches().len(), 1);
    assert_eq!(ui.tabs(cx)[0].id(), existing);

    ui.click(format!("new-tab-workspace-rename-{id}"), cx);
    ui.click("workspace-pin-1", cx);
    ui.click("workspace-active-1", cx);
    ui.click("workspace-tab-1-up", cx);
    ui.click("workspace-create", cx);
    let styles = core
        .device_preference("workspace_layouts")
        .unwrap()
        .unwrap();
    assert_eq!(styles[0]["styles"][0]["pinned"], true);
    assert!(!styles.to_string().contains("station"));
    ui.click(open, cx);
    ui.click("workspace-include-1", cx);
    ui.click("workspace-new-window", cx);
    ui.click("workspace-layout", cx);
    assert_eq!(ui.launches().len(), 1);
    let second = Ui::windows(cx)
        .into_iter()
        .find(|window| window.window_id() != ui.handle.window_id())
        .unwrap();
    let other = Ui::shell_of(second, cx);
    let tabs = cx.update(|cx| other.read(cx).snapshot(cx));
    assert_eq!(tabs.len(), 2);
    assert_eq!(tabs[0].1.as_deref(), Some("Second station"));
    assert_eq!(tabs[1].1.as_deref(), Some("Third station"));
    assert!(tabs[0].2.pinned && tabs[0].2.selected);
    assert!(tabs.iter().all(|tab| tab.2.dormant));
    assert_eq!(ui.tabs(cx)[0].id(), existing);
    drop(other);
    drop(core);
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
