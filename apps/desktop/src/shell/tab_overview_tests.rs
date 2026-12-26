use super::*;
use std::time::Duration;

fn modifiers(ui: &Ui, control: bool, shift: bool, cx: &mut TestAppContext) {
    cx.update_window(ui.handle, move |_, window, cx| {
        window.dispatch_event(
            gpui::ModifiersChangedEvent {
                modifiers: Modifiers {
                    control,
                    shift,
                    ..Default::default()
                },
                ..Default::default()
            }
            .to_platform_input(),
            cx,
        );
    })
    .unwrap();
    ui.frame(cx);
}

fn wait_for_switcher(ui: &Ui, cx: &mut TestAppContext) {
    cx.executor().advance_clock(Duration::from_millis(250));
    ui.frame(cx);
}

#[gpui_kit::test]
fn tab_switches_immediately_and_only_holding_control_shows_the_list(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    let id = ui.open_tab(SessionRequest::new(SessionKind::Serial), cx);
    modifiers(&ui, true, false, cx);
    ui.press("ctrl-tab", cx);
    assert_eq!(ui.top_tab(cx), TopTab::Vaults);
    assert!(!ui.visible("tab-switcher", cx));
    modifiers(&ui, false, false, cx);
    wait_for_switcher(&ui, cx);
    assert!(!ui.visible("tab-switcher", cx));

    modifiers(&ui, true, true, cx);
    ui.press("ctrl-shift-tab", cx);
    assert_eq!(ui.top_tab(cx), TopTab::Session(id));
    wait_for_switcher(&ui, cx);
    assert!(ui.visible("tab-switcher", cx));
    let selected = |id: String, cx: &mut TestAppContext| {
        let id = SharedString::from(format!("tab-switcher-{id}"));
        cx.update_window(ui.handle, move |_, window, _| {
            window.find(id.clone()).selected()
        })
        .unwrap()
            == Some(true)
    };
    assert!(selected(id.to_string(), cx));
    modifiers(&ui, true, false, cx);
    ui.press("ctrl-tab", cx);
    assert!(selected("vaults".to_owned(), cx));
    assert!(!selected(id.to_string(), cx));
    modifiers(&ui, false, false, cx);
    assert!(!ui.visible("tab-switcher", cx));
    assert_eq!(ui.top_tab(cx), TopTab::Vaults);

    // A user binding still selects the next tab but does not open the guide.
    cx.update(|cx| {
        shortcuts::apply(
            json!({"next_tab": "ctrl-pagedown"}).as_object().unwrap(),
            shortcuts::Preset::Pc,
            cx,
        );
    });
    modifiers(&ui, true, false, cx);
    ui.press("ctrl-pagedown", cx);
    assert_eq!(ui.top_tab(cx), TopTab::Sftp);
    wait_for_switcher(&ui, cx);
    assert!(!ui.visible("tab-switcher", cx));
    modifiers(&ui, false, false, cx);
    ui.finish(cx);
}

#[gpui_kit::test]
fn hover_shows_only_tab_metadata_and_preserves_background_activity(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    let host = ui.save_host(web(), cx);
    let id = ui.open_tab(SessionRequest::new(SessionKind::Ssh).host(host), cx);
    let first = ui.pane(id, cx);
    ui.set_phase(&first, Phase::Running, cx);
    let group = ui.group(id, cx);
    let target = cx.update(|cx| PaneTarget::from_open(first.read(cx).request()));
    group.update(cx, |group, cx| {
        let second = group.split(Direction::Row, cx).unwrap();
        group.open_in(second, &target, cx);
    });
    ui.frame(cx);
    let second = ui.pane(id, cx);
    ui.set_phase(&second, Phase::Running, cx);
    let handle = cx.update(|cx| first.read(cx).terminal().unwrap().read(cx).handle());
    ui.click("tab-vaults", cx);
    handle.feed_blocking(b"private-terminal-line").unwrap();
    handle.flush_blocking();
    ui.frame(cx);
    ui.set_phase(&first, Phase::Dropped(Failure::ConnectionLost), cx);
    let tab = ui.tabs(cx)[0].element_id();
    let dropped = format!("{tab}-dropped");
    let unread = format!("{tab}-unread");
    assert!(ui.visible(dropped.clone(), cx));
    assert!(ui.visible(unread.clone(), cx));

    let before = ui.record.calls();
    cx.update_window(ui.handle, move |_, window, cx| {
        window.hover(tab.clone(), cx)
    })
    .unwrap();
    ui.frame(cx);
    cx.executor().advance_clock(Duration::from_millis(600));
    ui.frame(cx);
    let preview = cx
        .update_window(ui.handle, |_, window, _| {
            window
                .find("session-tab-preview")
                .label()
                .unwrap()
                .to_owned()
        })
        .unwrap();
    assert!(preview.contains("web"));
    assert!(preview.contains("Connection lost"));
    assert!(preview.contains("New terminal output"));
    assert!(!preview.contains("private-terminal-line"));
    assert!(!preview.contains("192.0.2.10"));
    for pane in cx.update(|cx| group.read(cx).pane_ids()) {
        assert!(ui.visible(format!("tab-preview-pane-{pane}"), cx));
    }
    assert_eq!(ui.top_tab(cx), TopTab::Vaults);
    assert_eq!(ui.record.calls(), before);
    ui.set_phase(&first, Phase::Running, cx);
    assert!(!ui.visible(dropped, cx));
    assert!(ui.visible(unread, cx));
    ui.finish(cx);
}
