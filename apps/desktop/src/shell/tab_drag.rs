//! GPUI owns the drag and releases its preview on drop or cancellation.
//! The preview owns the short-lived listeners, never a session or a window.
use super::*;
use gpui::Point;

#[cfg(windows)]
mod windows;

pub(super) struct TabDrag(
    pub(super) gpui::EntityId,
    pub(super) SessionId,
    pub(super) SharedString,
);

pub(super) enum Preview {
    Hidden,
    Visible {
        title: SharedString,
        _subscriptions: [Subscription; 3],
    },
}

impl Render for Preview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Self::Visible { title, .. } = self else {
            return div();
        };
        div()
            .bg(cx.theme().secondary_hover)
            .px(metrics::SPACE_3)
            .py(metrics::SPACE_2)
            .child(title.clone())
    }
}

impl TabDrag {
    pub(super) fn begin(
        &self,
        _: Point<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Preview> {
        // A pre-lock mouse down can cross the drag threshold after LockChanged
        // has already cleared overlays but before the old frame is replaced.
        // GPUI installs the drag after this callback, so cancel it on defer.
        let owner = shell_for(window, cx).filter(|owner| {
            owner.entity_id() == self.0 && owner.read(cx).state.read(cx).is_unlocked()
        });
        if owner.is_none() {
            let preview = cx.new(|_| Preview::Hidden);
            let pending = preview.downgrade();
            window.defer(cx, move |window, cx| {
                if pending.upgrade().is_some() {
                    cx.stop_active_drag(window);
                }
            });
            return preview;
        }
        let preview = cx.new(|cx: &mut Context<Preview>| {
            // Consume Escape before a terminal or a key binding can take it.
            let escape = cx.intercept_keystrokes(|event, window, cx| {
                if event.keystroke.key == "escape" && cx.stop_active_drag(window) {
                    cx.stop_propagation();
                }
            });
            let activation = cx.observe_window_activation(window, |_, window, cx| {
                if !window.is_window_active() {
                    cx.stop_active_drag(window);
                }
            });
            // A disappearing target must not turn a drop into a new window.
            // Cancel conservatively even if another window was closed.
            let drag = cx.weak_entity();
            let closed = cx.on_window_closed(move |cx, _| {
                let drag = drag.clone();
                cx.defer(move |cx| {
                    if drag.upgrade().is_some()
                        && let Some(handle) = cx.windows().first()
                    {
                        let _ = handle.update(cx, |_, window, cx| cx.stop_active_drag(window));
                    }
                });
            });
            Preview::Visible {
                title: self.2.clone(),
                _subscriptions: [escape, activation, closed],
            }
        });
        #[cfg(any(windows, test))]
        if let Some(owner) = owner {
            owner.update(cx, |shell, _| {
                shell.tab_drag = Some((self.1, preview.downgrade()));
            });
        }
        preview
    }
}

#[cfg(any(windows, test))]
#[derive(Clone, Copy)]
pub(super) enum Destination {
    Outside,
    Window(AnyWindowHandle),
}

// GPUI test windows have no native handle. Substitute just the OS hit test.
#[cfg(test)]
impl Global for Destination {}

#[cfg(any(windows, test))]
impl Shell {
    pub(super) fn release_tab(
        &mut self,
        event: &gpui::MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // An occluding child can also make on_mouse_up_out fire. Preserve
        // GPUI's normal on_drop for reordering inside the source window.
        if gpui::Bounds::new(Point::default(), window.viewport_size()).contains(&event.position) {
            return;
        }
        let Some((id, preview)) = self.tab_drag.take() else {
            return;
        };
        if preview.upgrade().is_none()
            || !cx.stop_active_drag(window)
            || !self.state.read(cx).is_unlocked()
            || window.has_active_dialog(cx)
        {
            return;
        }
        #[cfg(windows)]
        let destination = windows::destination(window, event.position, cx);
        #[cfg(not(windows))]
        let destination = None;
        #[cfg(test)]
        let destination = destination.or_else(|| cx.try_global::<Destination>().copied());
        match destination {
            Some(Destination::Outside) => self.detach_tab(id, window, cx),
            Some(Destination::Window(handle)) => self.move_to_window(id, handle, window, cx),
            None => {}
        }
    }
}
