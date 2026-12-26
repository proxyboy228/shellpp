//! Shell integration only. The forms never start a network connection.
use super::*;
use crate::rdp::{RdpTab, TitleChanged};

fn view(shell: &Entity<Shell>, id: SessionId, cx: &mut TestAppContext) -> Entity<RdpTab> {
    cx.update(|cx| match shell.read(cx).content(id) {
        Some(TabContent::Rdp {
            view: Some((tab, _)),
            ..
        }) => tab.clone(),
        _ => panic!("missing RDP view"),
    })
}

#[gpui_kit::test]
fn rdp_host_menu_prefills_only_the_address_and_preserves_a_custom_title(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    let host = ui.save_host(web(), cx);
    let shell = ui.shell(cx);
    cx.update_window(ui.handle, |_, window, cx| {
        let hosts = shell.read(cx).hosts_screen().clone();
        hosts.update(cx, |screen, cx| {
            screen.run_command(hosts::MenuCommand::ConnectRdp, vec![host], window, cx);
        });
    })
    .unwrap();
    ui.frame(cx);
    let tab = ui.tabs(cx)[0].clone();
    let id = tab.id();
    let rdp = view(&shell, id, cx);
    assert_eq!(tab.kind(), SessionKind::Rdp);
    assert_eq!(tab.host(), None);
    assert_eq!(tab.title().as_ref(), "RDP");
    assert_eq!(cx.update(|cx| rdp.read(cx).host_value(cx)), "192.0.2.10");
    assert!(ui.focused("rdp-username", cx));
    assert!(!ui.visible("session-pane", cx));
    assert!(!ui.visible("top-bar-terminal-sidebar", cx));
    assert!(ui.launches().is_empty());
    assert_eq!(cx.update(|cx| shell.read(cx).active_sessions(cx)), 0);
    assert_eq!(cx.update(|cx| shell.read(cx).tab_status(id, cx)), None);

    rdp.update(cx, |_, cx| {
        cx.emit(TitleChanged("RDP · 192.0.2.10:3389".into()))
    });
    assert_eq!(ui.tabs(cx)[0].title().as_ref(), "RDP · 192.0.2.10:3389");
    shell.update(cx, |shell, _| shell.sessions.rename(id, Some("Work")));
    rdp.update(cx, |_, cx| cx.emit(TitleChanged("RDP".into())));
    let tab = ui.tabs(cx)[0].clone();
    assert_eq!(tab.title().as_ref(), "Work");
    assert_eq!(tab.host_title().as_ref(), "RDP");
    assert!(cx.update(|cx| shell.read(cx).snapshot(cx).is_empty()));
    ui.finish(cx);
}

#[gpui_kit::test]
fn rdp_menu_action_hides_the_terminal_sidebar_until_keyboard_close(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    let local = ui.open_tab(SessionRequest::new(SessionKind::Local), cx);
    ui.set_phase(&ui.pane(local, cx), Phase::Running, cx);
    ui.click("top-bar-terminal-sidebar", cx);
    assert!(ui.visible("terminal-sidebar", cx));
    cx.update_window(ui.handle, |_, window, cx| {
        window.dispatch_action(Box::new(NewRdpConnection), cx)
    })
    .unwrap();
    ui.frame(cx);
    assert!(ui.focused("rdp-host", cx));
    assert!(!ui.visible("terminal-sidebar", cx));
    assert!(!ui.visible("top-bar-terminal-sidebar", cx));
    ui.press(app_key("ctrl-shift-w", "cmd-w"), cx);
    assert_eq!(ui.top_tab(cx), TopTab::Session(local));
    assert!(ui.visible("terminal-sidebar", cx));
    assert_eq!(ui.launches().len(), 1);
    ui.finish(cx);
}

#[gpui_kit::test]
fn rdp_reorders_in_its_window_and_forgets_passwords_on_lock_and_close(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    let shell = ui.shell(cx);
    ui.click("rdp", cx);
    let first = ui.tabs(cx)[0].clone();
    let rdp = view(&shell, first.id(), cx);
    assert!(ui.focused("rdp-host", cx));
    let password_empty =
        |cx: &mut TestAppContext| cx.update(|cx| rdp.read(cx).password_is_empty(cx));
    ui.click("rdp-password", cx);
    ui.input("temporary", cx);
    assert!(!password_empty(cx));
    ui.click("tab-new", cx);
    let second = ui.tabs(cx)[1].id();
    shell.update(cx, |shell, cx| shell.move_tab(first.id(), second, cx));
    ui.frame(cx);
    assert_eq!(ui.tabs(cx)[1].id(), first.id());
    assert!(cx.update(|cx| shell.read(cx).transferable(first.id(), cx).is_none()));
    assert!(!password_empty(cx));

    // Lock while the form is hidden. Unlock must leave the field empty.
    shell.update(cx, |shell, cx| shell.lock_app(cx));
    ui.frame(cx);
    assert!(password_empty(cx));
    ui.state
        .update(cx, |state, cx| state.unlock(ui.password.clone(), cx))
        .detach();
    ui.frame(cx);
    ui.click(first.element_id(), cx);
    assert!(ui.focused("rdp-host", cx));
    assert!(password_empty(cx));
    ui.click("rdp-password", cx);
    ui.input("temporary", cx);
    assert!(!password_empty(cx));
    ui.click(first.close_element_id(), cx);
    assert_eq!(ui.top_tab(cx), TopTab::Session(second));
    assert!(password_empty(cx), "even if the view outlives its tab");
    assert!(cx.update(|cx| shell.read(cx).recently_closed.is_empty()));
    assert!(ui.launches().is_empty());
    ui.finish(cx);
}

#[gpui_kit::test]
fn rdp_alt_click_starts_a_separate_form_and_rejects_live_transfer(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    Ui::alt_click(ui.handle, "rdp", 1, cx);
    assert!(ui.tabs(cx).is_empty());
    let other = Ui::windows(cx)
        .into_iter()
        .find(|h| h.window_id() != ui.handle.window_id())
        .unwrap();
    Ui::frame_of(other, cx);
    let source = Ui::shell_of(other, cx);
    let dest = ui.shell(cx);
    let id = cx.update(|cx| source.read(cx).sessions.tabs()[0].id());
    assert!(Ui::visible_in(other, "rdp-host", cx));
    let accepted = cx
        .update_window(ui.handle, |_, window, cx| {
            dest.update(cx, |shell, cx| {
                shell.accept_tab(source.clone(), id, None, window, cx)
            })
        })
        .unwrap();
    assert!(!accepted);
    assert!(ui.tabs(cx).is_empty());
    assert!(Ui::visible_in(other, "rdp-host", cx));
    ui.finish(cx);
}
