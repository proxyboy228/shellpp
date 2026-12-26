use super::*;
use crate::sftp::{
    SftpScreen, local,
    panel::Side,
    queue::{Place, Transfers},
};
use shellpp_ssh::transfer_queue::State;

// Use a real local job. The existing destination prevents publication before
// pause, even on a machine that has already started the worker.
fn paused_tab(
    ui: &Ui,
    cx: &mut TestAppContext,
) -> (SessionId, Entity<Transfers>, tempfile::TempDir) {
    let shell = ui.shell(cx);
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("from");
    let target = dir.path().join("to");
    std::fs::create_dir(&source).unwrap();
    std::fs::create_dir(&target).unwrap();
    std::fs::write(source.join("data"), b"new").unwrap();
    std::fs::write(target.join("data"), b"old").unwrap();
    let entry = local::entry_of(&source.join("data")).unwrap();
    let (id, queue) = cx
        .update_window(ui.handle, |_, window, cx| {
            let screen = cx.new(|cx| SftpScreen::new(ui.state.clone(), window, cx));
            let queue = screen.read(cx).transfers().clone();
            let id = shell.update(cx, |shell, cx| {
                let host = Uuid::new_v4();
                let id = shell.sessions.open(
                    SessionRequest::new(SessionKind::Sftp)
                        .host(host)
                        .title("files"),
                );
                shell.contents.push((
                    id,
                    TabContent::Sftp {
                        host,
                        initial_folder: None,
                        screen: Some(screen),
                    },
                ));
                shell.after_open(id, cx);
                id
            });
            queue.update(cx, |queue, cx| {
                queue.add(
                    vec![entry],
                    Place::Local(source),
                    Place::Local(target),
                    Side::Right,
                    window,
                    cx,
                );
                let job = queue.transfers()[0].id;
                queue.pause(job, window, cx);
                queue.set_collapsed(true, cx);
            });
            (id, queue)
        })
        .unwrap();
    ui.frame(cx);
    assert_eq!(
        queue.read_with(cx, |q, _| q.transfers()[0].state.clone()),
        State::Paused
    );
    (id, queue, dir)
}

#[gpui_kit::test]
fn center_controls_only_its_group_and_refocuses_the_same_tab(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    let (parked_id, parked, parked_dir) = paused_tab(&ui, cx);
    ui.press(app_key("ctrl-shift-w", "cmd-w"), cx);
    ui.click("sftp-close-keep", cx);
    let (active_id, active, active_dir) = paused_tab(&ui, cx);
    ui.click("sftp-transfer-center", cx);
    assert!(ui.visible(format!("sftp-reopen-{parked_id}"), cx));
    assert!(ui.visible(format!("sftp-center-open-{active_id}"), cx));
    ui.click(
        format!("sftp-group-{}-resume", parked.entity_id().as_u64()),
        cx,
    );
    for _ in 0..200 {
        ui.frame(cx);
        if parked.read_with(cx, |q, _| q.transfers()[0].state == State::Conflict) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(
        parked.read_with(cx, |q, _| q.transfers()[0].state.clone()),
        State::Conflict
    );
    assert_eq!(
        active.read_with(cx, |q, _| q.transfers()[0].state.clone()),
        State::Paused
    );
    assert!(!ui.visible("sftp-conflict", cx));
    assert_eq!(
        std::fs::read(parked_dir.path().join("to/data")).unwrap(),
        b"old"
    );
    assert_eq!(
        std::fs::read(active_dir.path().join("to/data")).unwrap(),
        b"old"
    );
    ui.click(format!("sftp-center-open-{active_id}"), cx);
    assert_eq!(ui.top_tab(cx), TopTab::Session(active_id));
    assert!(ui.visible("sftp-queue-rows", cx));
    assert!(!ui.visible("sftp-background-list", cx));
    ui.finish(cx);
}

#[gpui_kit::test]
fn background_transfers_keep_their_owner_and_reopen_once(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    let shell = ui.shell(cx);
    let (id, queue, dir) = paused_tab(&ui, cx);
    ui.press(app_key("ctrl-shift-w", "cmd-w"), cx);
    assert!(ui.visible("sftp-close-dialog", cx));
    ui.press("escape", cx);
    assert_eq!(ui.top_tab(cx), TopTab::Session(id));
    ui.click(format!("session-tab-{id}-close"), cx);
    ui.click("sftp-close-keep", cx);
    assert!(ui.tabs(cx).is_empty());
    assert_eq!(shell.read_with(cx, |s, cx| s.transfers_active(cx)), 1);
    assert!(!VisualTestContext::from_window(ui.handle, cx).simulate_close());
    ui.press("escape", cx);
    ui.click("tab-sftp", cx);
    ui.click("sftp-background", cx);
    ui.click(format!("sftp-reopen-{id}"), cx);
    let TopTab::Session(reopened) = ui.top_tab(cx) else {
        panic!("no reopened tab")
    };
    assert_ne!(id, reopened);
    assert_eq!(shell.read_with(cx, |s, cx| s.transfers_active(cx)), 1);
    assert!(shell.read_with(cx, |s, cx| matches!(
        s.content(reopened), Some(TabContent::Sftp { screen: Some(screen), .. })
        if screen.read(cx).transfers() == &queue
    )));
    assert!(ui.visible("sftp-queue", cx));
    ui.press(app_key("ctrl-shift-w", "cmd-w"), cx);
    ui.click("sftp-close-stop", cx);
    assert!(ui.tabs(cx).is_empty());
    assert_eq!(queue.read_with(cx, |q, _| q.active()), 0);
    assert_eq!(std::fs::read(dir.path().join("to/data")).unwrap(), b"old");
    ui.click("tab-sftp", cx);
    assert!(!ui.visible("sftp-background", cx));
    ui.finish(cx);
}

#[gpui_kit::test]
fn background_copy_finishes_with_only_the_window_holding_the_queue(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    let (id, queue, dir) = paused_tab(&ui, cx);
    ui.press(app_key("ctrl-shift-w", "cmd-w"), cx);
    ui.click("sftp-close-keep", cx);
    std::fs::rename(dir.path().join("to/data"), dir.path().join("to/old")).unwrap();
    cx.update_window(ui.handle, |_, window, cx| {
        queue.update(cx, |q, cx| q.resume(q.transfers()[0].id, window, cx));
    })
    .unwrap();
    drop(queue);
    let shell = ui.shell(cx);
    for _ in 0..200 {
        ui.frame(cx);
        if shell.read_with(cx, |s, cx| s.transfers_active(cx)) == 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(std::fs::read(dir.path().join("to/data")).unwrap(), b"new");
    ui.click("tab-sftp", cx);
    ui.click("sftp-background", cx);
    ui.click(format!("sftp-reopen-{id}"), cx);
    assert!(ui.visible("sftp-queue", cx));
    assert_eq!(shell.read_with(cx, |s, cx| s.transfers_active(cx)), 0);
    ui.finish(cx);
}

fn parked_conflict(
    ui: &Ui,
    cx: &mut TestAppContext,
) -> (SessionId, Entity<Transfers>, tempfile::TempDir) {
    let (id, queue, dir) = paused_tab(ui, cx);
    ui.press(app_key("ctrl-shift-w", "cmd-w"), cx);
    ui.click("sftp-close-keep", cx);
    cx.update_window(ui.handle, |_, window, cx| {
        queue.update(cx, |q, cx| q.resume(q.transfers()[0].id, window, cx));
    })
    .unwrap();
    for _ in 0..200 {
        ui.frame(cx);
        if queue.read_with(cx, |q, _| q.transfers()[0].state == State::Conflict) {
            assert!(!ui.visible("sftp-conflict", cx));
            assert_eq!(std::fs::read(dir.path().join("to/data")).unwrap(), b"old");
            return (id, queue, dir);
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("background transfer did not reach conflict");
}

#[gpui_kit::test]
fn background_conflict_waits_for_reopen_even_after_unlock(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    let (id, queue, dir) = parked_conflict(&ui, cx);
    ui.shell(cx).update(cx, |shell, cx| shell.lock_app(cx));
    ui.frame(cx);
    assert!(ui.visible("lock-card", cx));
    let password = ui.password.clone();
    ui.state
        .update(cx, |state, cx| state.unlock(password, cx))
        .detach();
    ui.frame(cx);
    assert!(!ui.visible("sftp-conflict", cx));
    ui.click("tab-sftp", cx);
    ui.click("sftp-background", cx);
    let row = SharedString::from(format!("sftp-reopen-{id}"));
    let label = cx
        .update_window(ui.handle, |_, window, cx| {
            window.render_frame(cx);
            window.find(row.clone()).label().unwrap().to_owned()
        })
        .unwrap();
    assert!(label.contains("Needs attention"));
    ui.click(row, cx);
    assert!(matches!(ui.top_tab(cx), TopTab::Session(_)));
    assert!(ui.visible("sftp-conflict-destination", cx));
    ui.click("sftp-conflict-rename", cx);
    for _ in 0..200 {
        ui.frame(cx);
        if queue.read_with(cx, |q, _| q.active()) == 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(std::fs::read(dir.path().join("to/data")).unwrap(), b"old");
    assert_eq!(
        std::fs::read(dir.path().join("to/data (2)")).unwrap(),
        b"new"
    );
    ui.finish(cx);
}

#[gpui_kit::test]
fn cancelling_parked_conflict_prevents_a_stale_question(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    let (id, queue, dir) = parked_conflict(&ui, cx);
    cx.update_window(ui.handle, |_, window, cx| {
        queue.update(cx, |q, cx| q.cancel(q.transfers()[0].id, window, cx));
    })
    .unwrap();
    ui.click("tab-sftp", cx);
    ui.click("sftp-background", cx);
    ui.click(format!("sftp-reopen-{id}"), cx);
    assert!(!ui.visible("sftp-conflict", cx));
    assert_eq!(queue.read_with(cx, |q, _| q.active()), 0);
    assert_eq!(std::fs::read(dir.path().join("to/data")).unwrap(), b"old");
    ui.finish(cx);
}

#[gpui_kit::test]
fn lock_hides_background_transfers_and_window_shutdown_stops_them(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    let shell = ui.shell(cx);
    let (id, queue, _dir) = parked_conflict(&ui, cx);
    ui.click("tab-sftp", cx);
    ui.click("sftp-background", cx);
    let row = format!("sftp-reopen-{id}");
    assert!(ui.visible(row.clone(), cx));
    shell.update(cx, |s, cx| s.lock_app(cx));
    ui.frame(cx);
    assert!(ui.visible("lock-card", cx));
    assert!(!ui.visible(row, cx));
    shell.update(cx, |s, cx| s.shutdown_sessions(cx));
    assert_eq!(queue.read_with(cx, |q, _| q.active()), 0);
    assert!(shell.read_with(cx, |s, _| s.background_sftp.is_empty()));
    ui.finish(cx);
}
