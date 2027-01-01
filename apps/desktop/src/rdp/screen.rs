//! The RDP framebuffer. Painting and pointer input share one fitted
//! rectangle in window coordinates, independently of display and UI scale.

mod keyboard;
#[cfg(test)]
mod tests;

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    App, Bounds, Context, DispatchPhase, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, KeyDownEvent, KeyUpEvent, Keystroke, KeystrokeEvent,
    ModifiersChangedEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit,
    ParentElement as _, Pixels, Point, Render, RenderImage, ScrollWheelEvent, Styled as _,
    Subscription, Window, canvas, div,
};
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::ActiveTheme as _;
use secrecy::SecretString;
use shellpp_rdp::{ClipboardImage, Frame, Input, InputSender};

use super::clipboard::Sharing;
use crate::shell::actions::{Exit, LockApp};
use keyboard::Keyboard;

const CONTEXT: &str = "RdpScreen";

pub(super) struct ReleaseFocus;

pub(super) struct Screen {
    focus: FocusHandle,
    send: Box<dyn Fn(Input)>,
    image: Option<Arc<RenderImage>>,
    viewport: Rc<Cell<Option<Viewport>>>,
    keyboard: Keyboard,
    sharing: Sharing,
    buttons: u8,
    wheel: Point<f32>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ReleaseFocus> for Screen {}

impl Focusable for Screen {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn render_image(frame: Frame) -> Option<Arc<RenderImage>> {
    let (width, height) = (u32::from(frame.width), u32::from(frame.height));
    let bytes = width.checked_mul(height)?.checked_mul(4)?;
    if bytes == 0 || bytes as usize != frame.bgra.len() {
        return None;
    }
    // RenderImage consumes BGRA despite the name of the image container.
    // Move the existing buffer into it without a copy or channel swap.
    let pixels = image::RgbaImage::from_raw(width, height, frame.bgra)?;
    Some(Arc::new(RenderImage::new([image::Frame::new(pixels)])))
}

#[derive(Clone, Copy)]
struct Viewport {
    bounds: Bounds<Pixels>,
    width: u16,
    height: u16,
}

impl Viewport {
    fn fit(area: Bounds<Pixels>, image: &RenderImage) -> Option<Self> {
        if area.size.width <= Pixels::ZERO || area.size.height <= Pixels::ZERO {
            return None;
        }
        let size = image.size(0);
        Some(Self {
            bounds: ObjectFit::Contain.get_bounds(area, size),
            width: u32::from(size.width) as u16,
            height: u32::from(size.height) as u16,
        })
    }

    fn map(self, position: Point<Pixels>, dragging: bool) -> Option<(u16, u16)> {
        if !dragging && !self.bounds.contains(&position) {
            return None;
        }
        let p = position - self.bounds.origin;
        let x = p.x / self.bounds.size.width * f32::from(self.width);
        let y = p.y / self.bounds.size.height * f32::from(self.height);
        Some((
            (x as u16).min(self.width - 1),
            (y as u16).min(self.height - 1),
        ))
    }
}

fn button_index(button: MouseButton) -> Option<u8> {
    match button {
        MouseButton::Left => Some(1),
        MouseButton::Right => Some(2),
        MouseButton::Middle => Some(3),
        MouseButton::Navigate(_) => None,
    }
}

impl Screen {
    pub(super) fn new(
        input: InputSender,
        clipboard: bool,
        images: bool,
        endpoint: gpui::SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let keys = input.clone();
        let mut screen = Self::with_input(
            move |event| {
                // The sender can drop motion under pressure and terminates the
                // session on a dropped discrete event, including releases.
                keys.send(event);
            },
            window,
            cx,
        );
        if clipboard {
            screen.sharing = Sharing::new(input, images, endpoint);
        }
        screen
    }

    pub(super) fn clipboard_ready(&mut self, files: bool, cx: &mut Context<Self>) {
        if self.sharing.files_ready && !files {
            self.deactivate(cx);
        }
        self.sharing.ready(files);
    }

    pub(super) fn clipboard_unavailable(&mut self, cx: &mut App) {
        self.sharing.cancel_files(cx);
        self.sharing.unavailable();
    }

    pub(super) fn clipboard_files(
        &mut self,
        gesture: u64,
        files: Vec<shellpp_rdp::ClipboardFile>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(sharing) = self.focused_sharing(window, cx) {
            sharing.receive_files(gesture, files, window, cx);
        }
    }

    pub(super) fn choose_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(sharing) = self.focused_sharing(window, cx)
            && sharing.files_ready
        {
            sharing.deactivate();
            if let Some(exchange) = &mut sharing.files {
                exchange.choose(window, cx);
            }
        }
    }

    // The confirmation dialog owns keyboard focus while a transfer is pending.
    pub(super) fn file_exchange(
        &mut self,
        window: &Window,
        cx: &App,
    ) -> Option<&mut super::clipboard::files::Exchange> {
        if self.sharing.is_ready()
            && self.viewport.get().is_some()
            && window.is_window_active()
            && !window.has_active_prompt()
            && unlocked(window, cx)
        {
            self.sharing.files.as_mut()
        } else {
            None
        }
    }

    pub(super) fn focused_sharing(&mut self, window: &Window, cx: &App) -> Option<&mut Sharing> {
        if self.focused(window) && self.viewport.get().is_some() && unlocked(window, cx) {
            Some(&mut self.sharing)
        } else {
            self.sharing.deactivate();
            None
        }
    }

    pub(super) fn clipboard_text(
        &mut self,
        gesture: u64,
        text: SecretString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(sharing) = self.focused_sharing(window, cx) {
            sharing.receive(gesture, text, cx);
        }
    }

    pub(super) fn clipboard_image(
        &mut self,
        gesture: u64,
        image: ClipboardImage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(sharing) = self.focused_sharing(window, cx) {
            sharing.receive_image(gesture, image, window, cx);
        }
    }

    pub(super) fn share_clipboard(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.sharing.send(None, window, cx)
    }

    fn with_input(
        send: impl Fn(Input) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        let screen = cx.weak_entity();
        let key_focus = focus.clone();
        let subscriptions = vec![
            // Opening our own confirmation or native picker must release
            // remote keys, while keeping the explicit file request alive.
            cx.on_blur(&focus, window, |this, _, _| this.reset_input()),
            cx.observe_window_activation(window, |this, window, cx| {
                if !window.is_window_active() {
                    this.window_inactive(cx);
                }
            }),
            cx.intercept_keystrokes(move |event, window, cx| {
                if key_focus.is_focused(window)
                    && event
                        .context_stack
                        .iter()
                        .any(|context| context.contains(CONTEXT))
                {
                    let _ = screen.update(cx, |this, cx| this.shortcut(event, window, cx));
                }
            }),
            cx.on_release(|this, cx| {
                this.sharing.cancel_files(cx);
                this.reset_input();
                if let Some(image) = this.image.take() {
                    discard(image, cx);
                }
            }),
        ];
        Self {
            focus,
            send: Box::new(send),
            image: None,
            viewport: Rc::default(),
            keyboard: Keyboard::default(),
            sharing: Sharing::default(),
            buttons: 0,
            wheel: Point::default(),
            _subscriptions: subscriptions,
        }
    }

    pub(super) fn frame(&mut self, frame: Frame, cx: &mut Context<Self>) {
        let Some(image) = render_image(frame) else {
            return;
        };
        if let Some(old) = self.image.replace(image) {
            discard(old, cx);
        }
        cx.notify();
    }

    pub(super) fn deactivate(&mut self, cx: &mut Context<Self>) {
        self.sharing.cancel_files(cx);
        self.reset_input();
    }

    fn window_inactive(&mut self, cx: &mut Context<Self>) {
        // A system picker temporarily deactivates the window. An already
        // confirmed transfer, however, must never resume on Alt+Tab back.
        if let Some(exchange) = &mut self.sharing.files {
            exchange.window_inactive(cx);
        }
        self.reset_input();
    }

    fn reset_input(&mut self) {
        self.sharing.deactivate();
        self.keyboard = Keyboard::default();
        self.buttons = 0;
        self.wheel = Point::default();
        (self.send)(Input::ReleaseAll);
    }

    fn focused(&self, window: &Window) -> bool {
        self.focus.is_focused(window) && window.is_window_active() && !window.has_active_prompt()
    }

    // GPUI resolves application actions (including Tab) before a view sees
    // KeyDown. Only take over matched shortcuts, leaving the normal KeyDown
    // path its platform character preference. Keep lock and application quit local.
    fn shortcut(&mut self, event: &KeystrokeEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focused(window)
            || window.pending_input().is_some()
            || matches!(
                event.keystroke.key.as_str(),
                "control" | "shift" | "alt" | "platform" | "function"
            )
        {
            return;
        }
        let stroke = &event.keystroke;
        let input = std::slice::from_ref(stroke);
        let (bindings, pending) = cx
            .key_bindings()
            .borrow()
            .bindings_for_input(input, &event.context_stack);
        if bindings.is_empty() && !pending {
            return;
        }
        let local = |action: &dyn gpui::Action| {
            window
                .bindings_for_action_in(action, &self.focus)
                .iter()
                .any(|binding| binding.match_keystrokes(input).is_some())
        };
        if local(&LockApp) || local(&Exit) {
            return;
        }
        self.press(stroke, false, window, cx);
    }

    fn press(
        &mut self,
        stroke: &Keystroke,
        prefer_text: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        // Another interceptor can have triggered auto-lock on this same
        // keystroke. The old focus tree remains until the window redraws.
        if !unlocked(window, cx) {
            return;
        }
        let mods = stroke.modifiers;
        if mods.control && mods.alt && !mods.platform && !mods.shift && stroke.key == "home" {
            self.deactivate(cx);
            cx.emit(ReleaseFocus);
        } else if self.viewport.get().is_some() {
            // A later keystroke can change the target of an asynchronous
            // paste. Modifier releases alone do not invalidate the gesture.
            self.sharing.cancel_paste();
            let mut stroke = stroke.clone();
            if let Some(key) = self.sharing.shortcut(&mut stroke) {
                self.keyboard.modifiers(stroke.modifiers, &self.send);
                if !self.sharing.is_ready() {
                    crate::shell::show_toast(
                        crate::language::tr(
                            "RDP clipboard is unavailable. Nothing was pasted.",
                            "Буфер RDP недоступен. Вставка отменена.",
                        ),
                        window,
                        cx,
                    );
                } else if !self.sharing.paste(key, window, cx) {
                    crate::shell::show_toast(self.sharing.paste_error(), window, cx);
                }
            } else {
                self.keyboard.press(&stroke, prefer_text, &self.send);
            }
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.focused(window) {
            self.press(&event.keystroke, event.prefer_character_input, window, cx);
        }
    }

    fn key_up(&mut self, event: &KeyUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.focused(window) {
            self.keyboard.release(&event.keystroke, &self.send);
            cx.stop_propagation();
        }
    }

    fn modifiers(
        &mut self,
        event: &ModifiersChangedEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.focused(window) && self.viewport.get().is_some() {
            self.keyboard.modifiers_changed(
                event.modifiers,
                self.sharing.maps_command(),
                &self.send,
            );
            cx.stop_propagation();
        }
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.sharing.cancel_paste();
        window.prevent_default();
        let Some(button) = button_index(event.button) else {
            return;
        };
        let Some((x, y)) = self
            .viewport
            .get()
            .and_then(|v| v.map(event.position, false))
        else {
            return;
        };
        window.focus(&self.focus, cx);
        self.keyboard.modifiers(event.modifiers, &self.send);
        self.buttons |= 1 << button;
        (self.send)(Input::MouseButton {
            button,
            down: true,
            x,
            y,
        });
        cx.stop_propagation();
    }

    fn mouse_up(&mut self, event: &MouseUpEvent, cx: &mut Context<Self>) {
        let Some(button) = button_index(event.button) else {
            return;
        };
        if self.buttons & (1 << button) == 0 {
            return;
        }
        self.buttons &= !(1 << button);
        if let Some((x, y)) = self
            .viewport
            .get()
            .and_then(|v| v.map(event.position, true))
        {
            (self.send)(Input::MouseButton {
                button,
                down: false,
                x,
                y,
            });
        } else {
            self.deactivate(cx);
        }
        cx.stop_propagation();
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.focused(window)
            && let Some((x, y)) = self
                .viewport
                .get()
                .and_then(|v| v.map(event.position, self.buttons != 0))
        {
            (self.send)(Input::MouseMove { x, y });
            cx.stop_propagation();
        }
    }

    fn scroll(&mut self, event: &ScrollWheelEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focused(window) {
            return;
        }
        let Some((x, y)) = self
            .viewport
            .get()
            .and_then(|v| v.map(event.position, false))
        else {
            return;
        };
        self.keyboard.modifiers(event.modifiers, &self.send);
        let line = window.line_height();
        let delta = event.delta.pixel_delta(line);
        // GPUI reports content movement. RDP's horizontal wheel is positive
        // to the right. Keep fractional wheel units from a trackpad.
        for (horizontal, remainder, lines) in [
            (false, &mut self.wheel.y, delta.y / line),
            (true, &mut self.wheel.x, -delta.x / line),
        ] {
            *remainder += lines.clamp(-12., 12.) * 120.;
            let mut units = *remainder as i16;
            *remainder -= f32::from(units);
            while units != 0 {
                // A pointer wheel event carries a signed 9-bit rotation.
                let delta = units.clamp(-240, 240);
                (self.send)(Input::Wheel {
                    x,
                    y,
                    delta,
                    horizontal,
                });
                units -= delta;
            }
        }
        cx.stop_propagation();
    }
}

fn unlocked(window: &Window, cx: &App) -> bool {
    window
        .root::<gpui_kit::base::Root>()
        .flatten()
        .and_then(|root| {
            root.read(cx)
                .view()
                .clone()
                .downcast::<crate::app::RootView>()
                .ok()
        })
        .is_none_or(|root| root.read(cx).state().read(cx).is_unlocked())
}

fn discard(image: Arc<RenderImage>, cx: &mut App) {
    // During update_in, GPUI temporarily removes the current window from
    // App.windows. Defer until it is back so its atlas is purged too.
    cx.defer(move |cx| cx.drop_image(image, None));
}

/// A full-screen desktop should match the native monitor resolution.
pub(super) fn border(window: &Window) -> Pixels {
    if window.is_fullscreen() {
        Pixels::ZERO
    } else {
        gpui::px(1.)
    }
}

impl Render for Screen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let image = self.image.clone();
        let viewport = self.viewport.clone();
        let screen = cx.weak_entity();
        let surface = canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                viewport.set(None);
                if let Some(image) = image
                    && let Some(view) = Viewport::fit(bounds, &image)
                    && window
                        .paint_image(
                            view.bounds,
                            view.bounds,
                            Default::default(),
                            image,
                            0,
                            false,
                        )
                        .is_ok()
                {
                    viewport.set(Some(view));
                }

                // Keep a drag paired with its release beyond the letterbox,
                // including when it ends over another part of the window.
                let drag = screen.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture {
                        let _ = drag.update(cx, |this, cx| {
                            if this.buttons != 0 {
                                this.mouse_move(event, window, cx);
                            }
                        });
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        let _ = screen.update(cx, |this, cx| this.mouse_up(event, cx));
                    }
                });
            },
        )
        .size_full();

        let ring = cx.theme().ring;
        div()
            .id("rdp-screen")
            .test_support()
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .bg(cx.theme().background)
            .border(border(window))
            .border_color(cx.theme().border)
            .focus(move |style| style.border_color(ring))
            .on_key_down(cx.listener(Self::key_down))
            .on_key_up(cx.listener(Self::key_up))
            .on_modifiers_changed(cx.listener(Self::modifiers))
            .on_any_mouse_down(cx.listener(Self::mouse_down))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_scroll_wheel(cx.listener(Self::scroll))
            .child(surface)
    }
}
