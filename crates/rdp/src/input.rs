use ironrdp::input::{Database, MouseButton, MousePosition, Operation, Scancode};
use ironrdp::pdu::input::fast_path::FastPathInputEvent;

use crate::{Input, PasteKey};

pub(super) fn paste(db: &mut Database, key: PasteKey) -> Vec<FastPathInputEvent> {
    use Operation::{KeyPressed, KeyReleased};
    let (scan, left, right) = match key {
        PasteKey::V => (
            Scancode::from_u8(false, 0x2f),
            Scancode::from_u8(false, 0x1d),
            Scancode::from_u8(true, 0x1d),
        ),
        PasteKey::Insert => (
            Scancode::from_u8(true, 0x52),
            Scancode::from_u8(false, 0x2a),
            Scancode::from_u8(false, 0x36),
        ),
    };
    // Image decoding is asynchronous. A key release may have reached the
    // remote machine before this paste was queued. Never release a modifier
    // that the user is still holding.
    if db.is_key_pressed(left) || db.is_key_pressed(right) {
        db.apply([KeyPressed(scan), KeyReleased(scan)]).into_vec()
    } else {
        db.apply([
            KeyPressed(left),
            KeyPressed(scan),
            KeyReleased(scan),
            KeyReleased(left),
        ])
        .into_vec()
    }
}

#[test]
fn delayed_paste_recreates_only_missing_modifiers() {
    for (key, left, right) in [
        (
            PasteKey::V,
            Scancode::from_u8(false, 0x1d),
            Scancode::from_u8(true, 0x1d),
        ),
        (
            PasteKey::Insert,
            Scancode::from_u8(false, 0x2a),
            Scancode::from_u8(false, 0x36),
        ),
    ] {
        let mut db = Database::new();
        assert_eq!(paste(&mut db, key).len(), 4);
        assert!(db.release_all().is_empty());
        for held in [left, right] {
            db.apply([Operation::KeyPressed(held)]);
            assert_eq!(paste(&mut db, key).len(), 2);
            assert!(db.is_key_pressed(held));
            assert_eq!(db.release_all().len(), 1);
        }
    }
}

pub(super) fn translate(db: &mut Database, event: Input) -> Vec<FastPathInputEvent> {
    use Operation::*;
    match event {
        Input::MouseMove { x, y } => db.apply([MouseMove(MousePosition { x, y })]),
        Input::MouseButton { button, down, x, y } => {
            let button = match button {
                1 => MouseButton::Left,
                2 => MouseButton::Right,
                3 => MouseButton::Middle,
                _ => return Vec::new(),
            };
            let action = if down {
                MouseButtonPressed(button)
            } else {
                MouseButtonReleased(button)
            };
            db.apply([MouseMove(MousePosition { x, y }), action])
        }
        Input::Wheel {
            x,
            y,
            delta,
            horizontal,
        } => db.apply([
            MouseMove(MousePosition { x, y }),
            WheelRotations(ironrdp::input::WheelRotations {
                is_vertical: !horizontal,
                rotation_units: delta,
            }),
        ]),
        Input::Key {
            code,
            extended,
            down,
        } => {
            let key = Scancode::from_u8(extended, code);
            db.apply([if down {
                KeyPressed(key)
            } else {
                KeyReleased(key)
            }])
        }
        Input::Unicode { ch, down } => db.apply([if down {
            UnicodeKeyPressed(ch)
        } else {
            UnicodeKeyReleased(ch)
        }]),
        Input::ReleaseAll => db.release_all(),
        Input::CtrlAltDel => {
            let mut events = db.release_all();
            let ctrl = Scancode::from_u8(false, 0x1d);
            let alt = Scancode::from_u8(false, 0x38);
            let delete = Scancode::from_u8(true, 0x53);
            events.extend(db.apply([
                KeyPressed(ctrl),
                KeyPressed(alt),
                KeyPressed(delete),
                KeyReleased(delete),
                KeyReleased(alt),
                KeyReleased(ctrl),
            ]));
            events
        }
    }
    .into_vec()
}
