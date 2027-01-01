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
fn input_follows_the_frame_after_a_remote_resolution_change(cx: &mut TestAppContext) {
    let Ui {
        mut cx,
        screen,
        events,
    } = Ui::open(cx);
    let center = cx.update(|window, cx| {
        let center = screen.read(cx).viewport.get().unwrap().bounds.center();
        screen.update(cx, |this, cx| {
            this.frame(
                Frame {
                    width: 8,
                    height: 6,
                    bgra: [12, 35, 91, 255].repeat(48),
                },
                cx,
            );
        });
        window.render_frame(cx);
        center
    });
    cx.simulate_mouse_down(center, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_up(center, MouseButton::Left, Modifiers::default());
    assert!(
        events.take()
            == [
                Input::MouseButton {
                    button: 1,
                    down: true,
                    x: 4,
                    y: 3
                },
                Input::MouseButton {
                    button: 1,
                    down: false,
                    x: 4,
                    y: 3
                },
            ]
    );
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
    let quit = Rc::new(Cell::new(false));
    let exit = quit.clone();
    let locked = Rc::new(Cell::new(false));
    let released = Rc::new(Cell::new(false));
    let lock = locked.clone();
    let release = released.clone();
    let _subscription = cx.update(|window, cx| {
        cx.bind_keys([
            KeyBinding::new("cmd-q", Exit, None),
            KeyBinding::new("ctrl-shift-j", LockApp, None),
            KeyBinding::new("ctrl-t", crate::shell::actions::NewTab, None),
        ]);
        cx.on_action(move |_: &Exit, _| exit.set(true));
        cx.on_action(move |_: &LockApp, _| lock.set(true));
        cx.on_action(|_: &crate::shell::actions::NewTab, _| panic!("captured key escaped"));
        window.render_frame(cx);
        cx.subscribe(&screen, move |_, _: &ReleaseFocus, _| release.set(true))
    });
    cx.simulate_keystrokes("cmd-q");
    assert!(quit.get());
    assert!(events.take().is_empty());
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
fn clipboard_requires_a_fresh_gesture_on_the_focused_screen(cx: &mut TestAppContext) {
    use secrecy::ExposeSecret as _;
    use shellpp_rdp::{MAX_TEXT_BYTES, PasteKey};
    let Ui {
        mut cx,
        screen,
        events,
    } = Ui::open(cx);
    let sent = Rc::new(RefCell::new(Vec::new()));
    let sends = sent.clone();
    let arm = Rc::new(Cell::new(0));
    let copy = arm.clone();
    cx.update(|window, cx| {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("Было".into()));
        screen.update(cx, |this, cx| {
            assert!(!this.share_clipboard(window, cx));
            this.sharing = Sharing::with_callbacks(
                move |text, key| {
                    sends
                        .borrow_mut()
                        .push((text.expose_secret().to_owned(), key));
                    true
                },
                move |id, full| {
                    assert_eq!(full, id != 2);
                    copy.set(id);
                    true
                },
            );
            assert!(!this.share_clipboard(window, cx));
            this.clipboard_ready(true, cx);
            this.clipboard_text(0, "unsolicited".into(), window, cx);
        });
    });
    assert!(sent.borrow().is_empty());
    cx.simulate_keystrokes(crate::testing::app_key("ctrl-v", "cmd-v"));
    // The worker is responsible for sending V *after* acknowledgment.
    assert_eq!(sent.take(), [("Было".to_owned(), Some(PasteKey::V))]);
    assert!(events.take() == [key(0x1d, false, true)]);
    cx.simulate_keystrokes(crate::testing::app_key("ctrl-c ctrl-x", "cmd-c cmd-x"));
    assert_eq!(arm.get(), 2);
    // The target may change before a Cut response arrives. Losing that
    // response would leave the user without the text they just removed.
    cx.simulate_keystrokes("right");
    cx.update(|window, cx| {
        screen.update(cx, |this, cx| {
            this.clipboard_text(1, "late".into(), window, cx);
            this.clipboard_text(2, "Получено 🖥".into(), window, cx);
            this.clipboard_text(2, "duplicate".into(), window, cx);
            assert!(this.share_clipboard(window, cx));
        });
    });
    assert_eq!(sent.take(), [("Получено 🖥".to_owned(), None)]);
    cx.simulate_keystrokes("ctrl-c");
    cx.update(|window, cx| {
        screen.update(cx, |this, cx| {
            this.deactivate(cx);
            this.clipboard_text(arm.get(), "background".into(), window, cx);
            assert_eq!(
                cx.read_from_clipboard().unwrap().text().unwrap(),
                "Получено 🖥"
            );
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                "a".repeat(MAX_TEXT_BYTES + 1),
            ));
            assert!(!this.share_clipboard(window, cx));
            this.clipboard_unavailable(cx);
            cx.write_to_clipboard(gpui::ClipboardItem::new_string("disabled".into()));
            assert!(!this.share_clipboard(window, cx));
        });
    });
    assert!(sent.borrow().is_empty());
}

#[test]
fn paste_is_native_only_when_sharing_is_off() {
    use shellpp_rdp::PasteKey;
    for (stroke, key) in [("ctrl-v", PasteKey::V), ("shift-insert", PasteKey::Insert)] {
        let mut stroke = Keystroke::parse(stroke).unwrap();
        assert_eq!(Sharing::default().shortcut(&mut stroke), None);
        let mut sharing = Sharing::with_callbacks(|_, _| unreachable!(), |_, _| unreachable!());
        assert_eq!(sharing.shortcut(&mut stroke), Some(key));
        assert!(!sharing.is_ready());
        sharing.ready(false);
        sharing.unavailable();
        assert_eq!(sharing.shortcut(&mut stroke), Some(key));
        assert!(!sharing.is_ready());
    }
}

#[gpui_kit::test]
fn clipboard_images_require_permission_focus_and_one_explicit_gesture(cx: &mut TestAppContext) {
    use gpui::{ClipboardEntry, ClipboardItem, ExternalPaths};
    use shellpp_rdp::PasteKey;

    let Ui { mut cx, screen, .. } = Ui::open(cx);
    let sent = Rc::new(Cell::new(0));
    let images = sent.clone();
    let pixels = [12, 31, 72, 255, 44, 35, 198, 255];
    let bitmap = || ClipboardImage::from_rgba(2, 1, pixels.to_vec()).unwrap();
    let text = Rc::new(Cell::new(0));
    let texts = text.clone();
    cx.update(|window, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string("original".into()));
        screen.update(cx, |this, cx| {
            this.sharing = Sharing::with_callbacks(
                move |_, _| {
                    texts.set(texts.get() + 1);
                    true
                },
                |_, _| true,
            )
            .with_images(move |image, key| {
                assert_eq!(key, Some(PasteKey::V));
                assert_eq!(image.rgba(), pixels);
                images.set(images.get() + 1);
                true
            });
            this.clipboard_ready(true, cx);
            this.clipboard_image(0, bitmap(), window, cx);
        });
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().as_deref(),
            Some("original")
        )
    });
    cx.simulate_keystrokes(crate::testing::app_key("ctrl-c", "cmd-c"));
    cx.update(|window, cx| {
        screen.update(cx, |this, cx| {
            this.clipboard_image(1, bitmap(), window, cx);
            this.clipboard_text(1, "duplicate".into(), window, cx);
        });
    });
    cx.run_until_parked();
    let item = cx.update(|_, cx| cx.read_from_clipboard().unwrap());
    assert!(matches!(item.entries(), [ClipboardEntry::Image(_)]));
    cx.simulate_keystrokes(crate::testing::app_key("ctrl-v", "cmd-v"));
    cx.run_until_parked();
    assert_eq!(sent.get(), 1);
    cx.update(|window, cx| {
        screen.update(cx, |this, cx| {
            assert!(
                this.sharing
                    .unverified(Some(item.clone()), Some(PasteKey::V), window, cx)
            );
        });
    });
    cx.run_until_parked();
    assert_eq!(sent.get(), 2);
    cx.update(|window, cx| {
        screen.update(cx, |this, cx| {
            assert!(!this.share_clipboard(window, cx));
            let mut mixed = item.clone();
            mixed.entries.push("text first".to_owned().into());
            cx.write_to_clipboard(mixed);
            assert!(this.sharing.paste(PasteKey::V, window, cx));
            cx.write_to_clipboard(ClipboardItem {
                entries: vec![ClipboardEntry::ExternalPaths(ExternalPaths(
                    [std::path::PathBuf::from("private.txt")]
                        .into_iter()
                        .collect(),
                ))],
            });
            assert!(!this.share_clipboard(window, cx));
            cx.write_to_clipboard(item.clone());
            assert!(this.sharing.paste(PasteKey::V, window, cx));
            this.sharing.cancel_paste();
            this.sharing =
                Sharing::with_callbacks(|_, _| panic!("text-only clipboard"), |_, _| true);
            this.clipboard_ready(true, cx);
            assert!(!this.sharing.paste(PasteKey::V, window, cx));
        });
    });
    cx.run_until_parked();
    assert_eq!(sent.get(), 2);
    assert_eq!(text.get(), 1);
    cx.simulate_keystrokes("ctrl-c");
    cx.update(|window, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string("keep".into()));
        screen.update(cx, |this, cx| this.clipboard_image(1, bitmap(), window, cx));
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().as_deref(),
            Some("keep")
        )
    });
}

#[test]
fn defer_command_until_the_chord_is_known_without_a_lone_windows_key() {
    let mut kb = Keyboard::default();
    let events = RefCell::new(Vec::new());
    let send = |event| events.borrow_mut().push(event);
    let cmd = Modifiers {
        platform: true,
        ..Default::default()
    };
    kb.modifiers_changed(cmd, true, &send);
    assert!(events.borrow().is_empty());
    kb.modifiers(
        Modifiers {
            control: true,
            ..Default::default()
        },
        &send,
    );
    kb.modifiers_changed(cmd, true, &send);
    kb.modifiers_changed(Modifiers::default(), true, &send);
    assert!(events.take() == [key(0x1d, false, true), key(0x1d, false, false)]);
    kb.modifiers_changed(cmd, false, &send);
    assert!(events.take() == [key(0x5b, true, true)]);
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

#[gpui_kit::test]
fn pasting_files_requires_permission_and_confirmation_before_reading(cx: &mut TestAppContext) {
    use crate::rdp::clipboard::files::Exchange;
    use gpui::{ClipboardEntry, ClipboardItem, ExternalPaths};
    use shellpp_rdp::PasteKey;

    let Ui { mut cx, screen, .. } = Ui::open(cx);
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().canonicalize().unwrap().join("notes.txt");
    let sent = Rc::new(RefCell::new(Vec::new()));
    let uploads = sent.clone();
    cx.update(|window, cx| {
        cx.write_to_clipboard(ClipboardItem {
            entries: vec![ClipboardEntry::ExternalPaths(ExternalPaths(
                [path.clone()].into_iter().collect(),
            ))],
        });
        screen.update(cx, |this, cx| {
            this.sharing = Sharing::with_callbacks(|_, _| panic!("path as text"), |_, _| true);
            this.clipboard_ready(true, cx);
            assert!(!this.sharing.paste(PasteKey::V, window, cx));
            this.sharing.files = Some(Exchange::new("office.example".into(), move |files, key| {
                assert_eq!(key, Some(PasteKey::V));
                *uploads.borrow_mut() = files;
                true
            }));
            this.clipboard_ready(false, cx);
            assert!(!this.sharing.paste(PasteKey::V, window, cx));
            this.clipboard_ready(true, cx);
            assert!(!this.sharing.paste(PasteKey::Insert, window, cx));
            assert!(!this.share_clipboard(window, cx));
        });
    });
    cx.simulate_keystrokes(crate::testing::app_key("ctrl-v", "cmd-v"));
    cx.run_until_parked();
    assert!(sent.borrow().is_empty());
    // The source only exists once the local user has had a chance to confirm.
    std::fs::write(&path, b"confirmed").unwrap();
    cx.update(|window, cx| {
        window.render_frame(cx);
        window.click("rdp-files-submit", cx);
    });
    cx.run_until_parked();
    let files = sent.take();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].name(), "notes.txt");
    assert_eq!(files[0].bytes(), b"confirmed");
}

#[gpui_kit::test]
fn clipboard_files_save_only_after_copy_folder_choice_and_confirmation(app: &mut TestAppContext) {
    use crate::rdp::clipboard::files::Exchange;
    use shellpp_rdp::ClipboardFile;

    let Ui { mut cx, screen, .. } = Ui::open(app);
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path().canonicalize().unwrap();
    let output = folder.join("received.txt");
    let files = || vec![ClipboardFile::new("received.txt".into(), b"remote".to_vec()).unwrap()];
    cx.update(|window, cx| {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("keep".into()));
        screen.update(cx, |this, cx| {
            this.sharing = Sharing::with_callbacks(|_, _| panic!("unexpected send"), |_, _| true);
            this.sharing.files = Some(Exchange::new("office.example".into(), |_, _| false));
            this.clipboard_ready(true, cx);
            this.clipboard_files(0, files(), window, cx);
        });
    });
    cx.simulate_keystrokes(crate::testing::app_key("ctrl-x", "cmd-x"));
    cx.update(|window, cx| {
        screen.update(cx, |this, cx| this.clipboard_files(1, files(), window, cx));
        window.render_frame(cx);
        assert!(window.try_find("rdp-files-dialog").is_none());
    });
    cx.simulate_keystrokes(crate::testing::app_key("ctrl-c", "cmd-c"));
    cx.update(|window, cx| {
        screen.update(cx, |this, cx| {
            this.clipboard_files(1, files(), window, cx);
            this.clipboard_files(2, files(), window, cx);
        });
        window.render_frame(cx);
        assert!(window.try_find("rdp-files-submit").is_none());
        window.click("rdp-files-folder", cx);
    });
    app.simulate_path_prompt_response(|options| {
        assert!(options.directories && !options.files && !options.multiple);
        Some(vec![folder.clone()])
    });
    cx.run_until_parked();
    assert!(!output.exists());
    cx.update(|window, cx| {
        window.render_frame(cx);
        window.click("rdp-files-submit", cx);
    });
    cx.run_until_parked();
    assert_eq!(std::fs::read(output).unwrap(), b"remote");
    cx.update(|_, cx| {
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().as_deref(),
            Some("keep")
        );
    });
}

#[gpui_kit::test]
fn leaving_rdp_revokes_a_pending_file_picker(app: &mut TestAppContext) {
    use crate::rdp::clipboard::files::Exchange;
    let Ui { mut cx, screen, .. } = Ui::open(app);
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().canonicalize().unwrap().join("report.txt");
    cx.update(|window, cx| {
        screen.update(cx, |this, cx| {
            this.sharing = Sharing::with_callbacks(|_, _| panic!("unexpected send"), |_, _| true);
            this.sharing.files = Some(Exchange::new("office.example".into(), |_, _| {
                panic!("inactive")
            }));
            this.clipboard_ready(true, cx);
            this.choose_files(window, cx);
            this.deactivate(cx);
        });
    });
    app.simulate_path_prompt_response(|options| {
        assert!(options.files && options.multiple && !options.directories);
        Some(vec![path.clone()])
    });
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("rdp-files-submit").is_none());
    });
}

#[gpui_kit::test]
fn unavailable_format_probe_never_sends_paths_or_stale_text(cx: &mut TestAppContext) {
    use crate::rdp::clipboard::files::Exchange;
    use gpui::ClipboardItem;
    for change in ["keep", "replace", "blur"] {
        let Ui { mut cx, screen, .. } = Ui::open(cx);
        let sent = Rc::new(Cell::new(false));
        let out = sent.clone();
        let item = |value: &str| Some(ClipboardItem::new_string(value.to_string()));
        cx.update(|window, cx| {
            cx.write_to_clipboard(item("current").unwrap());
            screen.update(cx, |this, cx| {
                this.sharing = Sharing::with_callbacks(
                    move |_, _| {
                        out.set(true);
                        true
                    },
                    |_, _| true,
                );
                this.sharing.files = Some(Exchange::new("office.example".into(), |_, _| {
                    panic!("file")
                }));
                this.clipboard_ready(false, cx);
                for path in [
                    "copy\nfile:///home/test",
                    "FILE:///private",
                    "/tmp/file",
                    r"C:\report.txt",
                    r"\\server\file",
                ] {
                    assert!(!this.sharing.unverified(item(path), None, window, cx));
                }
                assert!(this.sharing.unverified(item("current"), None, window, cx));
            });
        });
        cx.run_until_parked();
        assert!(!sent.get());
        cx.update(|window, cx| {
            match change {
                "replace" => cx.write_to_clipboard(item("new").unwrap()),
                "blur" => screen.update(cx, |this, cx| this.window_inactive(cx)),
                _ => {}
            }
            window.render_frame(cx);
            if change == "blur" {
                assert!(window.try_find("rdp-files-submit").is_none());
            } else {
                window.click("rdp-files-submit", cx);
            }
        });
        cx.run_until_parked();
        assert_eq!(sent.get(), change == "keep");
    }
}

#[gpui_kit::test]
fn file_picker_survives_native_blur_but_a_submitted_paste_does_not(app: &mut TestAppContext) {
    use crate::rdp::clipboard::files::Exchange;
    use shellpp_rdp::PasteKey;

    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().canonicalize().unwrap().join("report.txt");
    std::fs::write(&path, b"report").unwrap();
    for change in ["keep", "blur", "revoke"] {
        let Ui { mut cx, screen, .. } = Ui::open(app);
        let sent = Rc::new(Cell::new(false));
        let out = sent.clone();
        cx.update(|window, cx| {
            screen.update(cx, |this, cx| {
                this.sharing = Sharing::with_callbacks(|_, _| panic!("text"), |_, _| true);
                this.sharing.files =
                    Some(Exchange::new("office.example".into(), move |files, key| {
                        assert_eq!(key, Some(PasteKey::V));
                        assert_eq!(files[0].bytes(), b"report");
                        out.set(true);
                        true
                    }));
                this.clipboard_ready(true, cx);
                this.choose_files(window, cx);
                this.window_inactive(cx);
            });
        });
        app.simulate_path_prompt_response(|_| Some(vec![path.clone()]));
        cx.run_until_parked();
        assert!(!sent.get());
        cx.update(|window, cx| {
            window.render_frame(cx);
            window.click("rdp-files-submit", cx);
            screen.update(cx, |this, cx| match change {
                "blur" => this.window_inactive(cx),
                "revoke" => this.clipboard_ready(false, cx),
                _ => {}
            });
        });
        cx.run_until_parked();
        assert_eq!(sent.get(), change == "keep");
    }
}
