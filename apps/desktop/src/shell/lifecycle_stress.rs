//! Opt-in lifecycle checks, isolated GPUI window and fake transport.
use super::*;

#[gpui_kit::test]
#[ignore = "1000 tab lifecycle cycles with frame presentation"]
fn repeated_tab_open_close(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    let shell = ui.shell(cx);
    for _ in 0..1000 {
        let id = ui.open_tab(SessionRequest::new(SessionKind::Local), cx);
        let pane = ui.pane(id, cx).downgrade();
        shell.update(cx, |shell, cx| shell.close_session(id, cx));
        ui.frame(cx);
        assert!(
            pane.upgrade().is_none(),
            "the closed pane is still reachable"
        );
        cx.update(|cx| {
            let shell = shell.read(cx);
            assert!(shell.contents.is_empty());
            assert!(shell.recently_closed.len() <= 10);
            assert!(!shell.recent.contains(&id));
        });
    }
    ui.finish(cx);
}

#[gpui_kit::test]
#[ignore = "500 lock cycles on an isolated profile"]
fn repeated_vault_lock_unlock(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    let core = cx.update(|cx| ui.state.read(cx).core().cloned().unwrap());
    ui.open_tab(SessionRequest::new(SessionKind::Local), cx);
    for _ in 0..500 {
        ui.shell(cx).update(cx, |shell, cx| shell.lock_app(cx));
        ui.frame(cx);
        assert!(core.last_session().is_err());
        assert!(!cx.update(|cx| ui.state.read(cx).is_unlocked()));
        ui.state
            .update(cx, |state, cx| state.unlock(ui.password.clone(), cx))
            .detach();
        ui.frame(cx);
        assert!(cx.update(|cx| ui.state.read(cx).is_unlocked()));
        let saved = core.last_session().unwrap().expect("lock checkpoint");
        assert_eq!(saved.windows[0].tabs.len(), 1);
    }
    ui.finish(cx);
}
