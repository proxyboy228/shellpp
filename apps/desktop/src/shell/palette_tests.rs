use super::*;
use crate::new_tab::model::Choice;
use shellpp_core::service::dto::TagColor;

fn search(ui: &Ui, query: &str, cx: &mut TestAppContext) -> Entity<SearchOverlay> {
    ui.press(app_key("ctrl-shift-k", "cmd-shift-k"), cx);
    ui.input(query, cx);
    let shell = ui.shell(cx);
    cx.update(|cx| shell.read(cx).search_overlay().unwrap().clone())
}

fn command(ui: &Ui, title: &str, expected: &'static str, cx: &mut TestAppContext) {
    let overlay = search(ui, &format!("> {title}"), cx);
    cx.update(|cx| {
        let overlay = overlay.read(cx);
        assert_eq!(
            overlay.selected_row().unwrap().choice,
            Choice::Command(expected)
        );
        assert!(
            overlay
                .rows()
                .iter()
                .all(|row| !matches!(row.choice, Choice::Quick(_)))
        );
    });
    ui.press("enter", cx);
    assert!(!ui.visible("search-overlay", cx));
}

#[gpui_kit::test]
fn palette_opens_a_blank_rdp_form_without_a_terminal(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    command(&ui, "new rdp connection", "new_rdp", cx);
    assert_eq!(ui.tabs(cx)[0].kind(), SessionKind::Rdp);
    assert!(ui.focused("rdp-host", cx));
    assert!(ui.launches().is_empty());
    ui.finish(cx);
}

#[gpui_kit::test]
fn palette_opens_host_history_and_linux_monitor(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    let host = ui.save_host(web(), cx);
    let id = ui.open_tab(SessionRequest::new(SessionKind::Ssh).host(host), cx);
    let pane = ui.pane(id, cx);
    ui.set_phase(&pane, Phase::Running, cx);
    command(&ui, "search host command history", "host_history", cx);
    assert!(ui.visible("history-search", cx));
    command(&ui, "open linux monitor", "linux_monitor", cx);
    assert!(cx.update(|cx| pane.read(cx).monitoring_linux()));
    command(&ui, "close linux monitor", "linux_monitor", cx);
    assert!(!cx.update(|cx| pane.read(cx).monitoring_linux()));
    ui.finish(cx);
}

#[gpui_kit::test]
fn input_lock_stops_broadcast_and_survives_reconnect(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    let host = ui.save_host(web(), cx);
    let other = ui.open_tab(SessionRequest::new(SessionKind::Ssh).host(host), cx);
    ui.set_phase(&ui.pane(other, cx), Phase::Running, cx);
    let id = ui.open_tab(SessionRequest::new(SessionKind::Ssh).host(host), cx);
    let pane = ui.pane(id, cx);
    ui.set_phase(&pane, Phase::Running, cx);
    let shell = ui.shell(cx);
    assert!(shell.update(cx, |s, cx| s.start_broadcast(vec![other, id], cx)));
    command(&ui, "lock terminal input", "lock_input", cx);
    assert!(ui.visible("input-locked", cx));
    let terminal = cx.update(|cx| pane.read(cx).terminal().cloned().unwrap());
    assert!(!shell.update(cx, |s, cx| s.start_broadcast(vec![other, id], cx)));
    let handle = cx.update(|cx| terminal.read(cx).handle());
    assert!(handle.is_input_locked());
    assert!(cx.update(|cx| shell.read(cx).broadcast_tabs.is_empty()));
    terminal.update(cx, |view, cx| {
        view.type_for_test("abc", cx);
        view.paste_text("paste\nrun", cx);
        view.insert_injected("history", cx);
        assert!(!view.insert_snippet("command", true, cx));
    });
    assert!(cx.update(|cx| pane.read(cx).pending_paste().is_none()));
    ui.set_phase(&pane, Phase::Dropped(Failure::Network), cx);
    ui.set_phase(&pane, Phase::Running, cx);
    assert!(handle.is_input_locked());
    command(&ui, "unlock terminal input", "unlock_input", cx);
    assert!(!handle.is_input_locked());
    assert!(!ui.visible("input-locked", cx));
    ui.finish(cx);
}

#[gpui_kit::test]
fn tmux_opens_a_dedicated_tab_with_the_requested_name(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    let host = ui.save_host(web(), cx);
    let id = ui.open_tab(SessionRequest::new(SessionKind::Ssh).host(host), cx);
    let pane = ui.pane(id, cx);
    ui.set_phase(&pane, Phase::Running, cx);
    command(&ui, "open tmux", "tmux", cx);
    ui.input("work-2", cx);
    ui.press("enter", cx);
    assert_eq!(ui.launches().len(), 2);
    assert!(
        matches!(ui.launches().last(), Some(OpenRequest::Tmux { host: target, session })
        if target.record_id == host && session.name() == "work-2")
    );
    assert_ne!(ui.top_tab(cx), TopTab::Session(id));
    ui.finish(cx);
}

#[gpui_kit::test]
fn terminal_folder_requires_a_live_saved_host_and_opens_its_sftp_tab(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    let host = ui.save_host(web(), cx);
    let id = ui.open_tab(SessionRequest::new(SessionKind::Ssh).host(host), cx);
    let pane = ui.pane(id, cx);
    ui.set_phase(&pane, Phase::Running, cx);
    let terminal = cx.update(|cx| pane.read(cx).terminal().cloned().unwrap());
    let shell = ui.shell(cx);
    let available = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            shell
                .read(cx)
                .terminal_actions(terminal.entity_id(), cx)
                .sftp_here
        })
    };
    assert!(!available(cx));
    command(&ui, "set up sftp folders", "sftp_setup", cx);
    ui.press("escape", cx);
    assert_eq!(ui.tabs(cx).len(), 1);
    let handle = cx.update(|cx| terminal.read(cx).handle());
    handle
        .feed_blocking(b"\x1b]7;file://other.example/var/log/web%20server\x07")
        .unwrap();
    handle.flush_blocking();
    assert!(available(cx));
    command(&ui, "open folder in sftp", "sftp_here", cx);
    let TopTab::Session(opened) = ui.top_tab(cx) else {
        panic!("no SFTP tab")
    };
    assert!(cx.update(|cx| matches!(shell.read(cx).content(opened),
        Some(TabContent::Sftp { host: target, .. }) if *target == host)));
    assert!(!available(cx));
    ui.finish(cx);
}

#[gpui_kit::test]
fn palette_groups_tabs_and_preserves_vertical_layout(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    let first = ui.open_tab(SessionRequest::new(SessionKind::Local), cx);
    let second = ui.open_tab(SessionRequest::new(SessionKind::Local), cx);
    let pinned = ui.open_tab(SessionRequest::new(SessionKind::Local), cx);
    let last = ui.open_tab(SessionRequest::new(SessionKind::Local), cx);
    let shell = ui.shell(cx);
    shell.update(cx, |shell, _| {
        shell.pinned.insert(pinned);
        shell.marked.insert(first, TagColor::Ocean);
        shell.marked.insert(second, TagColor::Amber);
        shell.marked.insert(last, TagColor::Ocean);
    });
    command(&ui, "group tabs by color", "group_tabs", cx);
    assert_eq!(
        ui.tabs(cx).iter().map(SessionTab::id).collect::<Vec<_>>(),
        [pinned, second, first, last]
    );
    assert_eq!(ui.top_tab(cx), TopTab::Session(last));
    command(&ui, "vertical session tabs", "vertical_tabs", cx);
    assert!(ui.visible("vertical-session-tabs", cx));
    let tabs = ui.tabs(cx);
    cx.update_window(ui.handle, |_, window, _| {
        let a = window.find(tabs[0].element_id()).bounds();
        let b = window.find(tabs[1].element_id()).bounds();
        assert_eq!(a.left(), b.left());
        assert!(a.bottom() <= b.top());
    })
    .unwrap();
    ui.click(tabs[2].element_id(), cx);
    assert_eq!(ui.top_tab(cx), TopTab::Session(first));
    shell.update(cx, |shell, cx| shell.persist_layout(cx));
    assert!(cx.update(|cx| placement::layout(&ui.state, cx).3));
    cx.update(|cx| crate::theme::zoom::set(1.5, cx));
    ui.frame(cx);
    assert!(ui.visible("session-tabs", cx));
    assert!(!ui.visible("vertical-session-tabs", cx));
    cx.update(|cx| crate::theme::zoom::set(1., cx));
    ui.frame(cx);
    assert!(ui.visible("vertical-session-tabs", cx));
    command(&ui, "vertical session tabs", "vertical_tabs", cx);
    assert!(ui.visible("session-tabs", cx));
    assert_eq!(ui.launches().len(), 4);
    ui.finish(cx);
}

#[gpui_kit::test]
fn palette_focus_and_zoom_keep_the_same_sessions(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    let first = ui.open_tab(SessionRequest::new(SessionKind::Local), cx);
    ui.open_tab(SessionRequest::new(SessionKind::Local), cx);
    let group = ui.group(first, cx);
    ui.shell(cx)
        .update(cx, |shell, cx| shell.join_next(first, cx));
    ui.frame(cx);
    let active = cx.update(|cx| group.read(cx).active_pane());
    command(&ui, "maximize active pane", "zoom_pane", cx);
    assert!(cx.update(|cx| group.read(cx).zoomed()));
    command(&ui, "focus next pane", "next_pane", cx);
    assert_ne!(cx.update(|cx| group.read(cx).active_pane()), active);
    command(&ui, "show all panes", "zoom_pane", cx);
    assert!(!cx.update(|cx| group.read(cx).zoomed()));
    command(&ui, "swap with next pane", "swap_pane", cx);
    assert_eq!(ui.launches().len(), 2);
    ui.finish(cx);
}

#[gpui_kit::test]
fn palette_global_search_keeps_host_priority_and_rejects_stale_actions(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    let host = ui.save_host(json!({"label": "Settings", "address": "192.0.2.10"}), cx);
    let another = ui.save_host(web(), cx);
    let overlay = search(&ui, "settings", cx);
    cx.update(|cx| {
        let overlay = overlay.read(cx);
        assert_eq!(overlay.selected_row().unwrap().choice, Choice::Host(host));
        assert!(
            overlay
                .rows()
                .iter()
                .any(|row| row.choice == Choice::Command("open_settings"))
        );
    });
    ui.press("enter", cx);
    let pane = ui.pane(ui.tabs(cx)[0].id(), cx);
    ui.set_phase(&pane, Phase::Running, cx);
    let overlay = search(&ui, "> open sftp for current host", cx);
    let action = cx.update(|cx| overlay.read(cx).selected_row().unwrap().choice.clone());
    assert_eq!(action, Choice::Command("current_sftp"));
    let other = ui.open_tab(SessionRequest::new(SessionKind::Ssh).host(another), cx);
    let pane = ui.pane(other, cx);
    ui.set_phase(&pane, Phase::Running, cx);
    overlay.update(cx, |_, cx| cx.emit(action.event(false)));
    ui.frame(cx);
    assert_eq!(ui.top_tab(cx), TopTab::Session(other));
    assert_eq!(ui.tabs(cx).len(), 2);
    assert!(!ui.visible("search-overlay", cx));
    ui.finish(cx);
}

#[test]
fn palette_legacy_navigation_defaults_to_horizontal_tabs() {
    let old = json!(["nav-logs", false, 345.0]);
    let navigation: placement::Navigation = serde_json::from_value(old).unwrap();
    assert_eq!(
        serde_json::json!(navigation),
        json!(["nav-logs", false, 345.0, false])
    );
}
