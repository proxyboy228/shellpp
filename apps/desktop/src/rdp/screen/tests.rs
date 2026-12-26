use super::*;
use std::cell::RefCell;

use gpui::{
    AppContext as _, Entity, KeyBinding, Modifiers, ScrollDelta, TestAppContext, VisualTestContext,
    point, px, size,
};
use gpui_kit::test::TestWindowExt as _;

fn frame() -> Frame {
    Frame {
        width: 4,
        height: 2,
        bgra: [12, 35, 91, 255].repeat(8),
    }
}

#[test]
fn bgra_is_moved_without_swapping_channels_or_accepting_bad_lengths() {
    let source = frame();
    let pointer = source.bgra.as_ptr();
    let image = render_image(source).unwrap();
    let data = image.as_bytes(0).unwrap();
    assert_eq!(data.as_ptr(), pointer);
    assert_eq!(data, frame().bgra);
    for bgra in [Vec::new(), vec![0; 31], vec![0; 33]] {
        assert!(render_image(Frame { bgra, ..frame() }).is_none());
    }
    assert!(
        render_image(Frame {
            width: 0,
            height: 1,
            bgra: vec![]
        })
        .is_none()
    );
    assert!(
        render_image(Frame {
            width: u16::MAX,
            height: u16::MAX,
            bgra: vec![]
        })
        .is_none()
    );
}

#[test]
fn fit_and_hits_share_edges_in_wide_tall_and_collapsed_windows() {
    let image = render_image(frame()).unwrap();
    let fit = |w, h| {
        Viewport::fit(
            Bounds::new(point(px(15.), px(27.)), size(px(w), px(h))),
            &image,
        )
    };
    assert!(fit(0., 40.).is_none());
    assert!(fit(40., 0.).is_none());
    let tall = fit(100., 100.).unwrap();
    assert_eq!(
        tall.bounds,
        Bounds::new(point(px(15.), px(52.)), size(px(100.), px(50.)))
    );
    assert_eq!(tall.map(point(px(20.), px(51.)), false), None);
    assert_eq!(tall.map(point(px(15.), px(52.)), false), Some((0, 0)));
    assert_eq!(tall.map(point(px(65.), px(77.)), false), Some((2, 1)));
    assert_eq!(tall.map(point(px(114.9), px(101.9)), false), Some((3, 1)));
    assert_eq!(tall.map(point(px(115.), px(102.)), false), None);
    let wide = fit(200., 40.).unwrap();
    assert_eq!(
        wide.bounds,
        Bounds::new(point(px(75.), px(27.)), size(px(80.), px(40.)))
    );
    assert_eq!(wide.map(point(px(74.), px(31.)), false), None);
    assert_eq!(wide.map(point(px(-40.), px(125.)), true), Some((0, 1)));
    assert_eq!(wide.map(point(px(230.), px(-20.)), true), Some((3, 0)));
}

fn key(code: u8, extended: bool, down: bool) -> Input {
    Input::Key {
        code,
        extended,
        down,
    }
}

#[test]
fn extended_keys_modifiers_repeat_and_shifted_key_up() {
    let log = RefCell::new(Vec::new());
    let send = |input| log.borrow_mut().push(input);
    let mut keys = Keyboard::default();
    let stroke = Keystroke::parse("ctrl-alt-left").unwrap();
    keys.press(&stroke, false, &send);
    keys.press(&stroke, false, &send);
    keys.release(&stroke, &send);
    keys.release(&stroke, &send);
    keys.modifiers(Modifiers::default(), &send);
    assert!(
        log.take()
            == [
                key(0x1d, false, true),
                key(0x38, false, true),
                key(0x4b, true, true),
                key(0x4b, true, true),
                key(0x4b, true, false),
                key(0x1d, false, false),
                key(0x38, false, false)
            ]
    );
    keys.press(&Keystroke::parse("!").unwrap(), false, &send);
    keys.modifiers(Modifiers::default(), &send);
    keys.release(&Keystroke::parse("1").unwrap(), &send);
    assert!(
        log.take()
            == [
                key(0x2a, false, true),
                key(0x02, false, true),
                key(0x2a, false, false),
                key(0x02, false, false)
            ]
    );
}

#[test]
fn altgr_and_local_text_do_not_turn_into_remote_chords() {
    let log = RefCell::new(Vec::new());
    let send = |input| log.borrow_mut().push(input);
    let mut keys = Keyboard::default();
    let mut stroke = Keystroke::parse("ctrl-alt-q").unwrap();
    keys.modifiers(stroke.modifiers, &send);
    stroke.key_char = Some("@".into());
    keys.press(&stroke, true, &send);
    stroke.key_char = None;
    keys.release(&stroke, &send);
    assert!(
        log.take()
            == [
                key(0x1d, false, true),
                key(0x38, false, true),
                key(0x1d, false, false),
                key(0x38, false, false),
                Input::Unicode {
                    ch: '@',
                    down: true
                },
                Input::Unicode {
                    ch: '@',
                    down: false
                }
            ]
    );
    let mut local = Keystroke::parse("q").unwrap();
    local.key_char = Some("й".into());
    keys.press(&local, false, &send);
    keys.release(&local, &send);
    assert!(
        log.take()
            == [
                Input::Unicode {
                    ch: 'й',
                    down: true
                },
                Input::Unicode {
                    ch: 'й',
                    down: false
                }
            ]
    );
    keys.press(&stroke, false, &send);
    assert!(
        log.take()
            == [
                key(0x1d, false, true),
                key(0x38, false, true),
                key(0x10, false, true)
            ]
    );
}

struct Ui {
    cx: VisualTestContext,
    screen: Entity<Screen>,
    events: Rc<RefCell<Vec<Input>>>,
}

impl Ui {
    fn open(cx: &mut TestAppContext) -> Self {
        let events = Rc::new(RefCell::new(Vec::new()));
        let log = events.clone();
        let (handle, screen) = cx.update(|cx| {
            crate::testing::init_ui(cx);
            gpui_kit::open_window(Default::default(), cx, |window, cx| {
                cx.new(|cx| {
                    Screen::with_input(move |input| log.borrow_mut().push(input), window, cx)
                })
            })
            .unwrap()
        });
        let mut cx = VisualTestContext::from_window(handle, cx);
        cx.update(|window, cx| {
            window.activate_window();
            window.focus(&screen.focus_handle(cx), cx);
            screen.update(cx, |this, cx| this.frame(frame(), cx));
        });
        cx.run_until_parked();
        cx.update(|window, cx| window.render_frame(cx));
        events.borrow_mut().clear();
        Self { cx, screen, events }
    }
}

#[gpui_kit::test]
fn replacing_a_frame_evicts_the_previous_atlas_entry(cx: &mut TestAppContext) {
    let Ui { mut cx, screen, .. } = Ui::open(cx);
    for _ in 0..4 {
        let previous = cx.update(|window, cx| {
            let previous = screen.read(cx).image.clone().unwrap();
            assert!(window.has_image_atlas_entry(&previous));
            screen.update(cx, |this, cx| this.frame(frame(), cx));
            previous
        });
        cx.update(|window, cx| {
            window.render_frame(cx);
            assert!(!window.has_image_atlas_entry(&previous));
            assert!(window.has_image_atlas_entry(screen.read(cx).image.as_ref().unwrap()));
        });
    }
}

#[gpui_kit::test]
fn keyboard_capture_keeps_lock_local_and_releases_on_ctrl_alt_home(cx: &mut TestAppContext) {
    let Ui {
        mut cx,
        screen,
        events,
    } = Ui::open(cx);
    let locked = Rc::new(Cell::new(false));
    let released = Rc::new(Cell::new(false));
    let lock = locked.clone();
    let release = released.clone();
    let _subscription = cx.update(|window, cx| {
        cx.bind_keys([
            KeyBinding::new("ctrl-shift-j", LockApp, None),
            KeyBinding::new("ctrl-t", crate::shell::actions::NewTab, None),
        ]);
        cx.on_action(move |_: &LockApp, _| lock.set(true));
        cx.on_action(|_: &crate::shell::actions::NewTab, _| panic!("captured key escaped"));
        window.render_frame(cx);
        cx.subscribe(&screen, move |_, _: &ReleaseFocus, _| release.set(true))
    });
    cx.simulate_keystrokes("ctrl-shift-j");
    assert!(locked.get());
    assert!(events.take().is_empty());
    cx.simulate_keystrokes("ctrl-t");
    assert!(events.take() == [key(0x1d, false, true), key(0x14, false, true)]);
    cx.simulate_keystrokes("ctrl-alt-home");
    assert!(released.get());
    assert!(events.take() == [Input::ReleaseAll]);
}

#[gpui_kit::test]
fn drag_outside_the_window_scroll_and_focus_loss(cx: &mut TestAppContext) {
    let Ui {
        mut cx,
        screen,
        events,
    } = Ui::open(cx);
    let center = cx.update(|_, cx| screen.read(cx).viewport.get().unwrap().bounds.center());
    cx.simulate_mouse_down(center, MouseButton::Right, Modifiers::default());
    cx.simulate_mouse_up(
        point(px(-10.), px(-10.)),
        MouseButton::Right,
        Modifiers::default(),
    );
    assert!(
        events.take()
            == [
                Input::MouseButton {
                    button: 2,
                    down: true,
                    x: 2,
                    y: 1
                },
                Input::MouseButton {
                    button: 2,
                    down: false,
                    x: 0,
                    y: 0
                },
            ]
    );
    cx.simulate_event(ScrollWheelEvent {
        position: center,
        delta: ScrollDelta::Lines(point(-1., 0.5)),
        ..Default::default()
    });
    assert!(
        events.take()
            == [
                Input::Wheel {
                    x: 2,
                    y: 1,
                    delta: 60,
                    horizontal: false
                },
                Input::Wheel {
                    x: 2,
                    y: 1,
                    delta: 120,
                    horizontal: true
                },
            ]
    );
    cx.simulate_keystrokes("shift-f12");
    cx.simulate_mouse_down(center, MouseButton::Left, Modifiers::default());
    events.take();
    cx.update(|window, cx| {
        window.blur(cx);
        window.render_frame(cx);
    });
    assert!(events.take() == [Input::ReleaseAll]);
    cx.simulate_mouse_up(center, MouseButton::Left, Modifiers::default());
    cx.simulate_keystrokes("a");
    assert!(events.take().is_empty());
}
