//! Recovery navigates to live panes without starting, answering or retrying them.
use super::*;
use crate::session_ui::{HostKeyAsk, HostKeyInfo, Keep, Prompt};

fn label(ui: &Ui, id: impl Into<SharedString>, cx: &mut TestAppContext) -> String {
    let id = id.into();
    cx.update_window(ui.handle, move |_, window, cx| {
        window.render_frame(cx);
        window.find(id.clone()).label().unwrap().to_owned()
    })
    .unwrap()
}

#[gpui_kit::test]
fn recovery_follows_split_panes_without_answering_a_prompt(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    let host = ui.save_host(web(), cx);
    let tab = ui.open_tab(SessionRequest::new(SessionKind::Ssh).host(host), cx);
    let group = ui.group(tab, cx);
    let first = ui.pane(tab, cx);
    let target = cx.update(|cx| PaneTarget::from_open(first.read(cx).request()));
    group.update(cx, |group, cx| {
        let id = group.split(Direction::Row, cx).unwrap();
        group.open_in(id, &target, cx);
    });
    ui.frame(cx);
    let second = ui.pane(tab, cx);
    assert_ne!(first, second);
    let first_id = format!("recovery-pane-{}", first.entity_id());
    let second_id = format!("recovery-pane-{}", second.entity_id());
    let local = ui.open_tab(SessionRequest::new(SessionKind::Local), cx);
    let local = ui.pane(local, cx);
    ui.set_phase(&local, Phase::Dropped(Failure::Other), cx);
    ui.set_phase(&first, Phase::Running, cx);
    ui.set_phase(&second, Phase::Running, cx);
    assert!(!ui.visible("top-bar-recovery", cx));
    ui.set_phase(&first, Phase::Dropped(Failure::ConnectionLost), cx);
    let before = ui.record.calls();
    ui.click("top-bar-recovery", cx);
    assert!(ui.visible("session-recovery", cx));
    assert!(!ui.visible(format!("recovery-pane-{}", local.entity_id()), cx));
    assert!(label(&ui, first_id.clone(), cx).ends_with("Disconnected"));
    assert!(label(&ui, second_id.clone(), cx).ends_with("Connected"));
    assert!(label(&ui, "top-bar-recovery", cx).contains("0 of 1"));
    second.update(cx, |pane, cx| {
        pane.ask_signature(3, "private-fingerprint".into(), cx);
    });
    ui.frame(cx);
    let approval = label(&ui, second_id.clone(), cx);
    assert!(approval.ends_with("Signature approval required"));
    assert!(!approval.contains("private-fingerprint"));

    ui.set_phase(&second, Phase::Dropped(Failure::KeepaliveTimeout), cx);
    ui.set_phase(&second, Phase::Running, cx);
    assert!(label(&ui, second_id, cx).ends_with("Reconnected"));
    assert!(label(&ui, "top-bar-recovery", cx).contains("1 of 2"));
    ui.set_phase(&first, Phase::Reconnecting(ConnectStep::HostKey), cx);
    assert!(label(&ui, first_id.clone(), cx).ends_with("Reconnecting"));
    first.update(cx, |pane, cx| {
        pane.ask_host_key(
            HostKeyAsk::Unknown(HostKeyInfo {
                address: "example.invalid".into(),
                key_type: "ssh-ed25519".into(),
                fingerprint: "test".into(),
            }),
            cx,
        );
    });
    ui.frame(cx);
    assert!(label(&ui, first_id.clone(), cx).ends_with("Verify host key"));
    first.update(cx, |pane, cx| {
        pane.ask_prompt(
            Prompt::Password {
                username: "test".into(),
                error: false,
                keep: Keep::None,
            },
            cx,
        );
    });
    ui.frame(cx);
    assert!(label(&ui, first_id.clone(), cx).ends_with("Password required"));
    ui.click(first_id, cx);
    assert_eq!(ui.top_tab(cx), TopTab::Session(tab));
    assert_eq!(ui.pane(tab, cx), first);
    assert!(!ui.visible("session-recovery", cx));
    assert_eq!(ui.record.calls(), before);
    ui.finish(cx);
}

#[gpui_kit::test]
fn palette_opens_recovery_and_lock_removes_it(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    ui.press(app_key("ctrl-shift-p", "cmd-shift-p"), cx);
    ui.input("session recovery", cx);
    ui.press("enter", cx);
    assert!(ui.visible("session-recovery", cx));
    ui.click("recovery-sftp", cx);
    assert_eq!(ui.top_tab(cx), TopTab::Sftp);
    assert!(ui.launches().is_empty());

    let host = ui.save_host(web(), cx);
    let tab = ui.open_tab(SessionRequest::new(SessionKind::Ssh).host(host), cx);
    let pane = ui.pane(tab, cx);
    ui.set_phase(&pane, Phase::Running, cx);
    ui.set_phase(&pane, Phase::Dropped(Failure::ConnectionLost), cx);
    ui.click("top-bar-recovery", cx);
    assert!(ui.visible("session-recovery", cx));
    ui.shell(cx).update(cx, |shell, cx| shell.lock_app(cx));
    ui.frame(cx);
    assert!(ui.visible("lock-card", cx));
    assert!(!ui.visible("session-recovery", cx));
    assert!(!ui.visible("top-bar-recovery", cx));
    ui.finish(cx);
}
