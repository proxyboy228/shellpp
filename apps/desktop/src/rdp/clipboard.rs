//! Clipboard access is deliberate. Neither negotiation nor an unsolicited
//! server message may read or replace the user's system clipboard.

use std::time::{Duration, Instant};

use gpui::{App, ClipboardItem, Keystroke};
use secrecy::{ExposeSecret, SecretString};
use shellpp_rdp::{InputSender, MAX_TEXT_BYTES, PasteKey};

type SendClipboard = Box<dyn Fn(SecretString, Option<PasteKey>) -> bool>;

#[derive(Default)]
pub(super) struct Sharing {
    send: Option<SendClipboard>,
    arm: Option<Box<dyn Fn(u64) -> bool>>,
    ready: bool,
    copy: Option<Instant>,
    gesture: u64,
}

impl Sharing {
    pub(super) fn new(input: InputSender) -> Self {
        let outgoing = input.clone();
        Self::with_callbacks(
            move |text, key| outgoing.share_text(text, key),
            move |id| input.expect_copy(id),
        )
    }

    pub(super) fn with_callbacks(
        send: impl Fn(SecretString, Option<PasteKey>) -> bool + 'static,
        arm: impl Fn(u64) -> bool + 'static,
    ) -> Self {
        Self {
            send: Some(Box::new(send)),
            arm: Some(Box::new(arm)),
            ..Self::default()
        }
    }

    pub(super) fn ready(&mut self) {
        self.ready = self.send.is_some();
    }

    pub(super) fn unavailable(&mut self) {
        self.ready = false;
        self.deactivate();
    }

    pub(super) fn is_ready(&self) -> bool {
        self.ready
    }

    pub(super) fn deactivate(&mut self) {
        self.copy = None;
    }

    pub(super) fn receive(&mut self, gesture: u64, text: SecretString, cx: &mut App) {
        if self.ready
            && gesture == self.gesture
            && self
                .copy
                .take()
                .is_some_and(|start| start.elapsed() < Duration::from_secs(5))
        {
            let text = text.expose_secret();
            #[cfg(windows)]
            let text = text.replace("\r\n", "\n").replace('\n', "\r\n");
            cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
        }
    }

    pub(super) fn send(&mut self, key: Option<PasteKey>, cx: &App) -> bool {
        self.copy = None;
        self.ready
            && self.send.as_ref().is_some_and(|send| {
                cx.read_from_clipboard()
                    .and_then(|item| item.text())
                    .is_some_and(|text| {
                        !text.is_empty()
                            && text.len() <= MAX_TEXT_BYTES
                            && !text.contains('\0')
                            && send(text.into(), key)
                    })
            })
    }

    pub(super) fn maps_command(&self) -> bool {
        cfg!(target_os = "macos") && self.send.is_some()
    }

    /// The network worker sends the paste key only after a successful ACK.
    pub(super) fn shortcut(&mut self, stroke: &mut Keystroke) -> Option<PasteKey> {
        // Disabled explicitly: let the remote desktop use its own clipboard.
        // Waiting or unavailable: suppress a paste of stale remote contents.
        self.send.as_ref()?;
        let m = &mut stroke.modifiers;
        let key = stroke.key.as_str();
        if m.alt {
            return None;
        }
        if self.maps_command() && m.platform && !m.control && matches!(key, "c" | "x" | "v") {
            m.platform = false;
            m.control = true;
        }
        if m.platform {
            return None;
        }
        if self.ready && m.control && matches!(key, "c" | "x" | "insert") {
            self.gesture = self.gesture.wrapping_add(1);
            self.copy = self
                .arm
                .as_ref()
                .is_some_and(|arm| arm(self.gesture))
                .then(Instant::now);
        } else if m.control && key == "v" {
            return Some(PasteKey::V);
        } else if m.shift && !m.control && key == "insert" {
            return Some(PasteKey::Insert);
        }
        None
    }
}
