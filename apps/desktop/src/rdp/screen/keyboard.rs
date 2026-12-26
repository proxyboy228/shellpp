//! GPUI exposes logical keys. Use PC set-1 scan codes for keys and chords,
//! and RDP Unicode input for local text the US scan codes cannot express.

use std::collections::HashSet;

use gpui::{Keystroke, Modifiers};
use shellpp_rdp::Input;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Scan(u8, bool);

impl Scan {
    fn input(self, down: bool) -> Input {
        Input::Key {
            code: self.0,
            extended: self.1,
            down,
        }
    }
}

const CTRL: Scan = Scan(0x1d, false);
const ALT: Scan = Scan(0x38, false);
const SHIFT: Scan = Scan(0x2a, false);
const WIN: Scan = Scan(0x5b, true);

// GPUI can fold Shift into punctuation. Map both spellings to the same
// physical key so releasing Shift before the key still sends its break.
const ROWS: &[(u8, &[u8], &[u8])] = &[
    (0x02, b"1234567890-=", b"!@#$%^&*()_+"),
    (0x10, b"qwertyuiop[]", b"QWERTYUIOP{}"),
    (0x1e, b"asdfghjkl;'`", b"ASDFGHJKL:\"~"),
    (0x2b, b"\\", b"|"),
    (0x2c, b"zxcvbnm,./", b"ZXCVBNM<>?"),
];

fn scan(key: &str) -> Option<Scan> {
    if let [byte] = key.as_bytes() {
        for &(start, plain, shifted) in ROWS {
            if let Some(i) = plain
                .iter()
                .position(|k| k == byte)
                .or_else(|| shifted.iter().position(|k| k == byte))
            {
                return Some(Scan(start + i as u8, false));
            }
        }
    }
    let code = match key {
        "escape" => 0x01,
        "backspace" => 0x0e,
        "tab" => 0x0f,
        "enter" | "return" => 0x1c,
        "space" | " " => 0x39,
        "capslock" => 0x3a,
        "numlock" => 0x45,
        "scrolllock" => 0x46,
        "f1" => 0x3b,
        "f2" => 0x3c,
        "f3" => 0x3d,
        "f4" => 0x3e,
        "f5" => 0x3f,
        "f6" => 0x40,
        "f7" => 0x41,
        "f8" => 0x42,
        "f9" => 0x43,
        "f10" => 0x44,
        "f11" => 0x57,
        "f12" => 0x58,
        "numpad7" => 0x47,
        "numpad8" => 0x48,
        "numpad9" => 0x49,
        "numpad4" => 0x4b,
        "numpad5" => 0x4c,
        "numpad6" => 0x4d,
        "numpad1" => 0x4f,
        "numpad2" => 0x50,
        "numpad3" => 0x51,
        "numpad0" => 0x52,
        "numpaddecimal" => 0x53,
        "numpadadd" => 0x4e,
        "numpadsubtract" => 0x4a,
        "numpadmultiply" => 0x37,
        _ => {
            return Some(Scan(
                match key {
                    "home" => 0x47,
                    "up" => 0x48,
                    "pageup" => 0x49,
                    "left" => 0x4b,
                    "right" => 0x4d,
                    "end" => 0x4f,
                    "down" => 0x50,
                    "pagedown" => 0x51,
                    "insert" => 0x52,
                    "delete" => 0x53,
                    "menu" => 0x5d,
                    "numpadenter" => 0x1c,
                    "numpaddivide" => 0x35,
                    _ => return None,
                },
                true,
            ));
        }
    };
    Some(Scan(code, false))
}

#[derive(Default)]
pub(super) struct Keyboard {
    held: HashSet<Scan>,
    sent: Modifiers,
}

impl Keyboard {
    pub(super) fn modifiers_changed(
        &mut self,
        mut mods: Modifiers,
        defer_command: bool,
        send: &dyn Fn(Input),
    ) {
        // macOS announces Cmd before we know whether the chord is Cmd+C/X/V.
        // Do not open the Windows Start menu with an isolated Win down/up.
        if defer_command && mods.platform && !self.sent.platform {
            mods.platform = false;
            mods.control |= self.sent.control;
        }
        self.modifiers(mods, send);
    }

    /// Release changed modifiers before pressing any new ones.
    pub(super) fn modifiers(&mut self, to: Modifiers, send: &dyn Fn(Input)) {
        let from = self.sent;
        let changes = [
            (CTRL, from.control, to.control),
            (ALT, from.alt, to.alt),
            (SHIFT, from.shift, to.shift),
            (WIN, from.platform, to.platform),
        ];
        for down in [false, true] {
            for (scan, old, new) in changes {
                if old != new && new == down {
                    send(scan.input(down));
                }
            }
        }
        self.sent = to;
    }

    pub(super) fn press(&mut self, stroke: &Keystroke, prefer_text: bool, send: &dyn Fn(Input)) {
        let mut mods = stroke.modifiers;
        let key = stroke.key.as_str();
        let code = scan(key);
        let text = stroke
            .key_char
            .as_deref()
            .or_else(|| (key.chars().count() == 1).then_some(key));
        if let Some(text) = text.filter(|s| !s.is_empty() && !s.chars().any(char::is_control)) {
            let altgr = mods.alt
                && stroke.key_char.is_some()
                && !mods.platform
                && (mods.control || !text.eq_ignore_ascii_case(key));
            let ordinary = !mods.alt && !mods.control && !mods.platform;
            if prefer_text
                || altgr
                || ordinary
                    && (code.is_none()
                        || !text.is_ascii()
                        || key.len() == 1 && !text.eq_ignore_ascii_case(key) && scan(text) != code)
            {
                // AltGr is often reported as Ctrl+Alt. Do not send the text as
                // a shortcut. A Unicode press is complete even if GPUI gives
                // us a different key_char (or none at all) on key-up.
                self.modifiers(Modifiers::default(), send);
                for ch in text.chars() {
                    send(Input::Unicode { ch, down: true });
                    send(Input::Unicode { ch, down: false });
                }
                return;
            }
        }
        if let Some(code) = code {
            if let [byte] = key.as_bytes()
                && ROWS.iter().any(|&(_, _, shifted)| shifted.contains(byte))
            {
                mods.shift = true;
            }
            self.modifiers(mods, send);
            self.held.insert(code);
            send(code.input(true));
        }
    }

    pub(super) fn release(&mut self, stroke: &Keystroke, send: &dyn Fn(Input)) {
        if let Some(code) = scan(&stroke.key)
            && self.held.remove(&code)
        {
            send(code.input(false));
        }
    }
}
