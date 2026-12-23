//! Exercise the captured mouse path through GPUI with an injected native hit.
use super::*;
use crate::shell::tab_drag::Destination;
use gpui::point;

fn running(cx: &mut TestAppContext) -> (Ui, SessionId, Entity<SessionPane>) {
    let ui = Ui::open(cx);
    let id = ui.open_tab(SessionRequest::new(SessionKind::Local), cx);
    let pane = ui.pane(id, cx);
    ui.set_phase(&pane, Phase::Running, cx);
    (ui, id, pane)
}

fn second(ui: &Ui, cx: &mut TestAppContext) -> AnyWindowHandle {
    cx.update_window(ui.handle, |_, window, cx| {
        windows::open_in_new_window(ui.state.clone(), window, cx, |_, _, _| {});
    })
    .unwrap();
    ui.frame(cx);
    let dest = Ui::windows(cx)
        .into_iter()
        .find(|h| h.window_id() != ui.handle.window_id())
        .unwrap();
    Ui::frame_of(dest, cx);
    dest
}

fn press_tab(ui: &Ui, cx: &mut TestAppContext) -> MouseMoveEvent {
    let tab = ui.tabs(cx)[0].element_id();
    cx.update_window(ui.handle, |_, window, cx| {
        window.render_frame(cx);
        window.hover(tab.clone(), cx);
        let position = window.find(tab).bounds().center();
        window.dispatch_event(
            MouseDownEvent {
                button: MouseButton::Left,
                position,
                click_count: 1,
                modifiers: Default::default(),
                first_mouse: false,
            }
            .to_platform_input(),
            cx,
        );
        window.render_frame(cx);
        MouseMoveEvent {
            pressed_button: Some(MouseButton::Left),
            position: position + point(px(12.), px(0.)),
            modifiers: Default::default(),
        }
    })
    .unwrap()
}

fn start(ui: &Ui, cx: &mut TestAppContext) {
    let movement = press_tab(ui, cx);
    cx.update_window(ui.handle, |_, window, cx| {
        window.dispatch_event(movement.to_platform_input(), cx);
        window.render_frame(cx);
        assert!(cx.has_active_drag());
    })
    .unwrap();
}

fn release(ui: &Ui, hit: Destination, cx: &mut TestAppContext) {
    cx.update_window(ui.handle, |_, window, cx| {
        cx.set_global(hit);
        window.dispatch_event(
            MouseUpEvent {
                button: MouseButton::Left,
                position: point(px(-100.), px(50.)),
                click_count: 1,
                modifiers: Default::default(),
            }
            .to_platform_input(),
            cx,
        );
        assert!(!cx.has_active_drag());
    })
    .unwrap();
    ui.frame(cx);
}

#[gpui_kit::test]
fn outside_and_back_keep_the_live_pane(cx: &mut TestAppContext) {
    let (ui, id, pane) = running(cx);
    let group = ui.group(id, cx);
    let active = cx.update(|cx| group.read(cx).active_pane());
    start(&ui, cx);
    release(&ui, Destination::Outside, cx);
    assert!(ui.tabs(cx).is_empty());
    let windows = Ui::windows(cx);
    assert_eq!(windows.len(), 2);
    let handle = windows
        .into_iter()
        .find(|h| h.window_id() != ui.handle.window_id())
        .unwrap();
    Ui::frame_of(handle, cx);
    let other = Ui::shell_of(handle, cx);
    cx.update(|cx| {
        let dest = other.read(cx);
        let tab = dest.sessions().tabs()[0].id();
        assert_eq!(dest.pane(tab), Some(&pane));
        assert_eq!(dest.group(tab), Some(&group));
        assert_eq!(group.read(cx).active_pane(), active);
    });
    let tab = cx.update(|cx| other.read(cx).sessions().tabs()[0].element_id());
    cx.update_window(handle, |_, window, cx| {
        cx.set_global(Destination::Window(ui.handle));
        let from = window.find(tab).bounds().center();
        window.drag(from, point(px(-55.), px(125.)), cx);
    })
    .unwrap();
    ui.frame(cx);
    assert!(cx.update(|cx| other.read(cx).sessions().tabs().is_empty()));
    assert_eq!(ui.pane(ui.tabs(cx)[0].id(), cx), pane);
    assert_eq!(ui.launches().len(), 1);
    ui.finish(cx);
}

#[gpui_kit::test]
fn escape_and_lock_cancel_the_drag(cx: &mut TestAppContext) {
    let (ui, id, pane) = running(cx);
    let source = ui.shell(cx);
    start(&ui, cx);
    ui.press("escape", cx);
    assert!(!cx.update(|cx| cx.has_active_drag()));
    release(&ui, Destination::Outside, cx);
    assert_eq!(ui.pane(id, cx), pane);
    start(&ui, cx);
    ui.state.update(cx, |state, cx| state.lock(cx)).unwrap();
    ui.frame(cx);
    assert!(!cx.update(|cx| cx.has_active_drag()));
    release(&ui, Destination::Outside, cx);
    assert!(cx.update(|cx| source.read(cx).pane(id) == Some(&pane)));
    assert_eq!(Ui::windows(cx).len(), 1);
    assert_eq!(ui.launches().len(), 1);
    ui.finish(cx);
}

#[gpui_kit::test]
fn lock_between_press_and_drag_threshold_cancels_stale_gesture(cx: &mut TestAppContext) {
    let (ui, _, _) = running(cx);
    let movement = press_tab(&ui, cx);
    let handle = ui.handle;
    cx.update(|cx| {
        ui.state.update(cx, |state, cx| state.lock(cx)).unwrap();
        // Deliver the movement after LockChanged, using the old frame's listeners.
        cx.defer(move |cx| {
            handle
                .update(cx, |_, window, cx| {
                    assert!(!cx.has_active_drag());
                    window.dispatch_event(movement.to_platform_input(), cx);
                })
                .unwrap();
        });
    });
    assert!(!cx.update(|cx| cx.has_active_drag()));
    ui.finish(cx);
}

#[gpui_kit::test]
fn closing_target_cannot_turn_into_detach(cx: &mut TestAppContext) {
    let (ui, id, pane) = running(cx);
    let dest = second(&ui, cx);
    start(&ui, cx);
    cx.update_window(dest, |_, window, _| window.remove_window())
        .unwrap();
    ui.frame(cx);
    assert!(!cx.update(|cx| cx.has_active_drag()));
    release(&ui, Destination::Outside, cx);
    // A window can also disappear after the native lookup. A stale
    // handle must never fall back to another window or a detach.
    start(&ui, cx);
    release(&ui, Destination::Window(dest), cx);
    assert_eq!(Ui::windows(cx).len(), 1);
    assert_eq!(ui.pane(id, cx), pane);
    assert_eq!(ui.launches().len(), 1);
    ui.finish(cx);
}

#[gpui_kit::test]
fn drag_inside_the_strip_still_reorders(cx: &mut TestAppContext) {
    let (ui, first, pane) = running(cx);
    let second = ui.open_tab(SessionRequest::new(SessionKind::Local), cx);
    let tabs = ui.tabs(cx);
    cx.update_window(ui.handle, |_, window, cx| {
        cx.set_global(Destination::Outside);
        window.drag_to(tabs[0].element_id(), tabs[1].element_id(), cx);
    })
    .unwrap();
    ui.frame(cx);
    assert_eq!(Ui::windows(cx).len(), 1);
    let tabs = ui.tabs(cx);
    assert_eq!((tabs[0].id(), tabs[1].id()), (second, first));
    assert_eq!(ui.pane(first, cx), pane);
    assert_eq!(ui.launches().len(), 2);
    ui.finish(cx);
}
