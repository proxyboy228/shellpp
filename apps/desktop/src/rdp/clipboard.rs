//! Clipboard access is deliberate. Neither negotiation nor an unsolicited
//! server message may read or replace the user's system clipboard.

pub(super) mod files;
mod images;

use std::time::{Duration, Instant};

use gpui::{App, AppContext as _, ClipboardEntry, ClipboardItem, Context, Keystroke, Task, Window};
use secrecy::{ExposeSecret, SecretString};
use shellpp_rdp::{ClipboardFile, ClipboardImage, InputSender, MAX_TEXT_BYTES, PasteKey};
use zeroize::Zeroizing;

use super::Screen;
use crate::language::tr;

type SendClipboard = std::rc::Rc<dyn Fn(SecretString, Option<PasteKey>) -> bool>;
type SendImage = Box<dyn Fn(ClipboardImage, Option<PasteKey>) -> bool>;

const GESTURE_LIFETIME: Duration = Duration::from_secs(5);

#[derive(Default)]
pub(super) struct Sharing {
    send: Option<SendClipboard>,
    send_image: Option<SendImage>,
    pub(super) files: Option<files::Exchange>,
    pub(super) files_ready: bool,
    writer: images::Writer,
    copying: Option<Task<()>>,
    pasting: Option<Task<()>>,
    arm: Option<Box<dyn Fn(u64, bool) -> bool>>,
    ready: bool,
    copy: Option<(Instant, bool)>,
    gesture: u64,
}

impl Sharing {
    pub(super) fn new(input: InputSender, images: bool, endpoint: gpui::SharedString) -> Self {
        let outgoing = input.clone();
        let bitmap = input.clone();
        let file_sender = input.clone();
        let mut sharing = Self::with_callbacks(
            move |text, key| outgoing.share_text(text, key),
            move |id, copy| {
                if copy {
                    input.expect_copy(id)
                } else {
                    input.expect_text_copy(id)
                }
            },
        );
        sharing.files = Some(files::Exchange::new(endpoint, move |batch, key| {
            file_sender.share_files(batch, key)
        }));
        if images {
            sharing.with_images(move |image, key| bitmap.share_image(image, key))
        } else {
            sharing
        }
    }

    pub(super) fn with_images(
        mut self,
        send: impl Fn(ClipboardImage, Option<PasteKey>) -> bool + 'static,
    ) -> Self {
        self.send_image = Some(Box::new(send));
        self
    }

    pub(super) fn with_callbacks(
        send: impl Fn(SecretString, Option<PasteKey>) -> bool + 'static,
        arm: impl Fn(u64, bool) -> bool + 'static,
    ) -> Self {
        Self {
            send: Some(std::rc::Rc::new(send)),
            arm: Some(Box::new(arm)),
            ..Self::default()
        }
    }

    pub(super) fn ready(&mut self, files: bool) {
        self.ready = self.send.is_some();
        self.files_ready = self.ready && files && self.files.is_some();
    }

    pub(super) fn unavailable(&mut self) {
        self.files_ready = false;
        self.ready = false;
        self.deactivate();
    }

    pub(super) fn is_ready(&self) -> bool {
        self.ready
    }

    pub(super) fn cancel_files(&mut self, cx: &mut App) {
        if let Some(exchange) = &mut self.files {
            exchange.cancel(cx);
        }
    }

    pub(super) fn receive_files(
        &mut self,
        gesture: u64,
        files: Vec<ClipboardFile>,
        window: &mut Window,
        cx: &mut Context<Screen>,
    ) {
        if self.files_ready
            && gesture == self.gesture
            && let Some((start, true)) = self.copy.take()
            && start.elapsed() < ClipboardFile::COPY_TIMEOUT
            && let Some(exchange) = &mut self.files
        {
            exchange.receive(files, window, cx);
        }
    }

    pub(super) fn deactivate(&mut self) {
        self.copy = None;
        self.copying = None;
        self.cancel_paste();
    }

    /// Input in the same desktop may change the paste destination. Keep
    /// waiting for the result of a Copy or Cut while focus has not changed.
    pub(super) fn cancel_paste(&mut self) {
        self.pasting = None;
    }

    fn take_copy(&mut self, gesture: u64) -> Option<(Instant, bool)> {
        if !self.ready || gesture != self.gesture {
            return None;
        }
        self.copy
            .take()
            .filter(|(start, _)| start.elapsed() < GESTURE_LIFETIME)
    }

    pub(super) fn receive(&mut self, gesture: u64, text: SecretString, cx: &mut App) {
        if self.take_copy(gesture).is_some() {
            let text = text.expose_secret();
            #[cfg(windows)]
            let text = text.replace("\r\n", "\n").replace('\n', "\r\n");
            cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
        }
    }

    pub(super) fn receive_image(
        &mut self,
        gesture: u64,
        image: ClipboardImage,
        window: &Window,
        cx: &mut Context<Screen>,
    ) {
        let Some((start, true)) = self.take_copy(gesture) else {
            return;
        };
        if self.send_image.is_none() {
            return;
        }
        let job = cx.background_spawn(async move { images::prepare(image) });
        self.copying = Some(cx.spawn_in(window, async move |screen, cx| {
            let prepared = job.await;
            let _ = screen.update_in(cx, |screen, window, cx| {
                if let Some(sharing) = screen.focused_sharing(window, cx)
                    && sharing.ready
                    && sharing.gesture == gesture
                    && start.elapsed() < GESTURE_LIFETIME
                    && !prepared.is_some_and(|item| sharing.writer.write(item, cx))
                {
                    crate::shell::show_toast(
                        tr(
                            "Could not copy the remote image.",
                            "Не удалось скопировать изображение с сервера.",
                        ),
                        window,
                        cx,
                    );
                }
            });
        }));
    }

    fn text(item: ClipboardItem) -> Option<SecretString> {
        // ClipboardItem::text also stringifies file paths. Reject them
        // explicitly, including mixed system clipboard formats.
        if item
            .entries()
            .iter()
            .any(|entry| matches!(entry, ClipboardEntry::ExternalPaths(_)))
        {
            return None;
        }
        let text = item.text()?;
        (!text.is_empty() && text.len() <= MAX_TEXT_BYTES && !text.contains('\0'))
            .then(|| text.into())
    }

    pub(super) fn paste(
        &mut self,
        key: PasteKey,
        window: &mut Window,
        cx: &mut Context<Screen>,
    ) -> bool {
        self.send(Some(key), window, cx)
    }

    pub(super) fn send(
        &mut self,
        key: Option<PasteKey>,
        window: &mut Window,
        cx: &mut Context<Screen>,
    ) -> bool {
        self.deactivate();
        if !self.ready {
            return false;
        }
        let item = cx.read_from_clipboard();
        if let Some(paths) = item.as_ref().and_then(files::external_paths) {
            return self.offer_paths(paths, key, window, cx);
        }
        // GPUI on Linux does not expose text/uri-list. Query the native
        // format even for text-only commands and never interpret plain text
        // as a file offer. Abort if the GPUI snapshot changed during the probe.
        #[cfg(all(target_os = "linux", not(test)))]
        {
            let start = Instant::now();
            let job = cx.background_spawn(async { files::linux_paths() });
            self.pasting = Some(cx.spawn_in(window, async move |screen, cx| {
                let paths = job.await;
                let _ = screen.update_in(cx, |screen, window, cx| {
                    let Some(sharing) = screen.focused_sharing(window, cx) else {
                        return;
                    };
                    if !sharing.ready
                        || start.elapsed() >= GESTURE_LIFETIME
                        || item != cx.read_from_clipboard()
                    {
                        return;
                    }
                    let handled = match paths {
                        Ok(Some(paths)) => sharing.offer_paths(paths, key, window, cx),
                        Ok(None) => sharing.paste_item(item, key, window, cx),
                        Err(()) => sharing.unverified(item, key, window, cx),
                    };
                    if !handled {
                        crate::shell::show_toast(sharing.paste_error(), window, cx);
                    }
                });
            }));
            true
        }
        #[cfg(any(not(target_os = "linux"), test))]
        self.paste_item(item, key, window, cx)
    }

    fn offer_paths(
        &mut self,
        paths: Vec<std::path::PathBuf>,
        key: Option<PasteKey>,
        window: &mut Window,
        cx: &mut Context<Screen>,
    ) -> bool {
        if self.files_ready
            && key == Some(PasteKey::V)
            && let Some(exchange) = &mut self.files
        {
            exchange.offer(paths, window, cx);
            true
        } else {
            false
        }
    }

    // Some compositors expose GPUI's text clipboard but no data-control
    // protocol or XWayland bridge. Require a second gesture and refuse
    // obvious path lists when native format detection is unavailable.
    #[cfg(any(target_os = "linux", test))]
    pub(in crate::rdp) fn unverified(
        &mut self,
        item: Option<ClipboardItem>,
        key: Option<PasteKey>,
        window: &mut Window,
        cx: &mut Context<Screen>,
    ) -> bool {
        // A pure bitmap has no textual representation to leak. The normal
        // image permission and size limits still apply.
        if item
            .as_ref()
            .is_some_and(|item| matches!(item.entries(), [ClipboardEntry::Image(_)]))
        {
            return self.paste_item(item, key, window, cx);
        }
        let Some(text) = item.and_then(Self::text) else {
            return false;
        };
        if text.expose_secret().lines().any(|line| {
            let line = line.trim();
            line.starts_with(['/', '\\'])
                || line.starts_with("~/")
                || line
                    .get(..5)
                    .is_some_and(|s| s.eq_ignore_ascii_case("file:"))
                || line
                    .as_bytes()
                    .get(1..3)
                    .is_some_and(|s| s == b":\\" || s == b":/")
        }) {
            return false;
        }
        let (Some(send), Some(exchange)) = (self.send.clone(), &mut self.files) else {
            return false;
        };
        let started = Instant::now();
        exchange.confirm_text(
            move |cx| {
                started.elapsed() < files::TEXT_CONFIRM_TIMEOUT
                    && cx
                        .read_from_clipboard()
                        .and_then(Self::text)
                        .is_some_and(|current| current.expose_secret() == text.expose_secret())
                    && send(text, key)
            },
            window,
            cx,
        );
        true
    }

    fn paste_item(
        &mut self,
        item: Option<ClipboardItem>,
        key: Option<PasteKey>,
        window: &Window,
        cx: &mut Context<Screen>,
    ) -> bool {
        let Some(mut item) = item else {
            return false;
        };
        if key != Some(PasteKey::V)
            || self.send_image.is_none()
            || !matches!(item.entries(), [ClipboardEntry::Image(_)])
        {
            return Self::text(item)
                .is_some_and(|text| self.send.as_ref().is_some_and(|send| send(text, key)));
        }
        let Some(ClipboardEntry::Image(image)) = item.entries.pop() else {
            return false;
        };
        let bytes = Zeroizing::new(image.bytes);
        let start = Instant::now();
        let job = cx.background_spawn(async move { images::decode(bytes) });
        self.pasting = Some(cx.spawn_in(window, async move |screen, cx| {
            let result = job.await;
            let _ = screen.update_in(cx, |screen, window, cx| {
                if let Some(sharing) = screen.focused_sharing(window, cx)
                    && sharing.ready
                    && start.elapsed() < GESTURE_LIFETIME
                    && let Some(send) = &sharing.send_image
                    && !result.is_some_and(|image| send(image, key))
                {
                    crate::shell::show_toast(sharing.paste_error(), window, cx);
                }
            });
        }));
        true
    }

    pub(super) fn paste_error(&self) -> &'static str {
        if self.send_image.is_some() {
            tr(
                "Could not paste. Use plain text up to 256 KiB or an image up to 2 MP.",
                "Вставка отменена. Нужен обычный текст до 256 КиБ или изображение до 2 Мп.",
            )
        } else {
            tr(
                "Could not send clipboard text. Use plain text up to 256 KiB.",
                "Не удалось передать текст из буфера. Нужен обычный текст до 256 КиБ.",
            )
        }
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
            self.deactivate();
            self.gesture = self.gesture.wrapping_add(1);
            let copy = key == "c" && !m.shift;
            self.copy = self
                .arm
                .as_ref()
                .is_some_and(|arm| arm(self.gesture, copy))
                .then(|| (Instant::now(), copy));
        } else if m.control && key == "v" {
            return Some(PasteKey::V);
        } else if m.shift && !m.control && key == "insert" {
            return Some(PasteKey::Insert);
        }
        None
    }
}
