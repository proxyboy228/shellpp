//! Drag selection stays in virtual-list coordinates. Only the preview changes
//! during a drag: publishing a multi-selection can close the details panel
//! and reflow the grid under the pointer.

use std::collections::HashMap;
use std::time::Duration;

use gpui::{
    App, BorderStyle, Bounds, Context, DispatchPhase, IntoElement, Modifiers, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Styled, Subscription, Task,
    Window, canvas, point, px, quad, size,
};
use gpui_kit::component::ActiveTheme as _;
use uuid::Uuid;

use super::{HostsLayout, HostsScreen, Row};
use crate::theme::metrics;

pub(super) struct Marquee {
    /// Origin relative to the first row, pointer in window coordinates.
    start: Point<Pixels>,
    pointer: Point<Pixels>,
    modifiers: Modifiers,
    /// Built once, when a press crosses the drag threshold.
    cards: Option<HashMap<Uuid, Bounds<Pixels>>>,
    autoscroll: Option<Task<()>>,
    _subscriptions: [Subscription; 2],
}

fn rectangle(start: Point<Pixels>, end: Point<Pixels>) -> Bounds<Pixels> {
    Bounds::from_corners(start.min(&end), start.max(&end))
}

fn selected(previous: bool, hit: bool, modifiers: Modifiers) -> bool {
    if modifiers.shift {
        previous || hit
    } else if modifiers.secondary() {
        previous ^ hit
    } else {
        hit
    }
}

/// Accelerate as the pointer approaches and crosses the viewport edge.
fn scroll_step(y: Pixels, viewport: Bounds<Pixels>, band: Pixels) -> Pixels {
    let band = band.min(viewport.size.height / 2.);
    let above = (viewport.top() + band - y).max(px(0.));
    let below = (y - viewport.bottom() + band).max(px(0.));
    (above - below).clamp(-band * 2., band * 2.)
}

impl HostsScreen {
    pub(super) fn content_origin(&self) -> Point<Pixels> {
        self.scroll.bounds().origin + self.scroll.offset()
    }

    /// Use the same row heights and order as the virtual list, including
    /// headings, partial last rows and cards outside the viewport.
    pub(super) fn card_bounds(&self, cx: &App) -> HashMap<Uuid, Bounds<Pixels>> {
        let zoom = metrics::zoom(cx);
        let width = px(self.card_width * zoom);
        let gap = match self.layout {
            HostsLayout::Tiles => metrics::to_px(metrics::HOST_CARD_GAP, cx),
            HostsLayout::List => px(0.),
        };
        let mut ids = self.visible_ids().into_iter();
        let mut cards = HashMap::with_capacity(ids.len());
        let mut top = px(0.);
        for (&row, row_size) in self.rows.iter().zip(self.row_sizes.iter()) {
            let height = row_size.height * zoom;
            let remaining = match row {
                Row::GroupsHeading | Row::HostsHeading => 0,
                Row::Groups(start) => self.listing.groups.len().saturating_sub(start),
                Row::Hosts(start) => self.listing.hosts.len().saturating_sub(start),
            };
            for (column, id) in ids.by_ref().take(remaining.min(self.columns)).enumerate() {
                let origin = point((width + gap) * column as f32, top);
                cards.insert(id, Bounds::new(origin, size(width, height - gap)));
            }
            top += height;
        }
        cards
    }

    pub(super) fn start_marquee(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A press on a row's trailing space must not arm its card drag.
        cx.stop_propagation();
        self.focus.focus(window, cx);
        self.last_click = None;
        self.marquee = Some(Marquee {
            start: event.position - self.content_origin(),
            pointer: event.position,
            modifiers: event.modifiers,
            cards: None,
            autoscroll: None,
            _subscriptions: [
                cx.on_blur(&self.focus, window, |this, _, cx| {
                    this.cancel_marquee(cx);
                }),
                cx.observe_window_activation(window, |this, window, cx| {
                    if !window.is_window_active() {
                        this.cancel_marquee(cx);
                    }
                }),
            ],
        });
    }

    pub(super) fn cancel_marquee(&mut self, cx: &mut Context<Self>) -> bool {
        if self.marquee.take().is_none() {
            return false;
        }
        cx.notify();
        true
    }

    fn move_marquee(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(mut drag) = self.marquee.take() else {
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            cx.notify();
            return;
        }
        // Same logical-pixel tolerance as GPUI's card drag.
        if drag.cards.is_none() && (event.position - drag.pointer).magnitude() <= 2. {
            self.marquee = Some(drag);
            return;
        }
        drag.cards.get_or_insert_with(|| self.card_bounds(cx));
        drag.pointer = event.position;
        let step = scroll_step(
            drag.pointer.y,
            self.scroll.bounds(),
            metrics::to_px(metrics::SPACE_5, cx),
        );
        if step == px(0.) {
            drag.autoscroll = None;
        } else if drag.autoscroll.as_ref().is_none_or(Task::is_ready) {
            drag.autoscroll = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(32))
                        .await;
                    if !this
                        .update(cx, |this, cx| this.scroll_marquee(cx))
                        .unwrap_or(false)
                    {
                        break;
                    }
                }
            }));
        }
        self.marquee = Some(drag);
        cx.notify();
    }

    fn scroll_marquee(&self, cx: &mut Context<Self>) -> bool {
        let Some(drag) = &self.marquee else {
            return false;
        };
        let step = scroll_step(
            drag.pointer.y,
            self.scroll.bounds(),
            metrics::to_px(metrics::SPACE_5, cx),
        );
        let offset = self.scroll.offset();
        let next = (offset.y + step).clamp(-self.scroll.max_offset().y, px(0.));
        if next == offset.y {
            return false;
        }
        self.scroll.set_offset(point(offset.x, next));
        cx.notify();
        true
    }

    fn marquee_bounds(&self, drag: &Marquee) -> Bounds<Pixels> {
        let viewport = self.scroll.bounds();
        let y = drag.pointer.y.clamp(viewport.top(), viewport.bottom());
        rectangle(drag.start, point(drag.pointer.x, y) - self.content_origin())
    }

    pub(super) fn card_selected(&self, id: Uuid, cx: &App) -> bool {
        let previous = self.state.read(cx).selection().contains(&id);
        let Some(drag) = &self.marquee else {
            return previous;
        };
        let Some(card) = drag.cards.as_ref().and_then(|cards| cards.get(&id)) else {
            return previous;
        };
        selected(
            previous,
            self.marquee_bounds(drag).intersects(card),
            drag.modifiers,
        )
    }

    fn finish_marquee(&mut self, event: &MouseUpEvent, cx: &mut Context<Self>) {
        let Some(mut drag) = self.marquee.take() else {
            return;
        };
        let Some(cards) = drag.cards.take() else {
            if !drag.modifiers.secondary() && !drag.modifiers.shift {
                self.state.update(cx, |state, cx| {
                    state.update_selection(cx, |selection| selection.clear())
                });
            }
            return;
        };
        drag.pointer = event.position;
        let rect = self.marquee_bounds(&drag);
        let selection = self.state.read(cx).selection();
        let ids = self
            .visible_ids()
            .into_iter()
            .filter(|id| {
                let hit = cards.get(id).is_some_and(|card| rect.intersects(card));
                selected(selection.contains(id), hit, drag.modifiers)
            })
            .collect();
        self.state.update(cx, |state, cx| {
            state.update_selection(cx, |selection| selection.select_all(ids));
        });
        cx.notify();
    }

    /// Capture motion and release even outside the list. The canvas paints
    /// no hitbox, so controls, menus and the scrollbar remain interactive.
    pub(super) fn marquee_layer(&self, cx: &Context<Self>) -> impl IntoElement + 'static {
        let screen = cx.entity();
        canvas(
            |_, _, _| {},
            move |bounds, _, window, cx| {
                let view = screen.read(cx);
                if let Some(drag) = &view.marquee
                    && drag.cards.is_some()
                {
                    let mut rect = view.marquee_bounds(drag);
                    rect.origin += view.content_origin();
                    rect.size.width = rect.size.width.max(px(1.));
                    rect.size.height = rect.size.height.max(px(1.));
                    let color = cx.theme().ring;
                    window.paint_quad(quad(
                        rect.intersect(&bounds),
                        px(0.),
                        color.opacity(0.13),
                        px(1.),
                        color,
                        BorderStyle::Solid,
                    ));
                }
                let moving = screen.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture && moving.read(cx).marquee.is_some() {
                        moving.update(cx, |this, cx| this.move_marquee(event, cx));
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture
                        && event.button == MouseButton::Left
                        && screen.read(cx).marquee.is_some()
                    {
                        screen.update(cx, |this, cx| this.finish_marquee(event, cx));
                    }
                });
            },
        )
        .absolute()
        .size_full()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vertical_or_reversed_drag_does_not_hit_the_next_column_or_gap() {
        let tile = Bounds::new(point(px(0.), px(40.)), size(px(240.), px(64.)));
        let start = point(px(246.), px(110.));
        assert!(rectangle(start, point(px(120.), px(80.))).intersects(&tile));
        assert!(!rectangle(start, point(px(246.), px(0.))).intersects(&tile));
        assert!(!rectangle(start, point(px(0.), px(104.))).intersects(&tile));
        assert!(rectangle(point(px(120.), px(110.)), point(px(120.), px(0.))).intersects(&tile));
    }

    #[test]
    fn autoscroll_uses_both_edges_and_limits_speed_outside_viewport() {
        let viewport = Bounds::new(point(px(20.), px(100.)), size(px(600.), px(400.)));
        let step = |y| scroll_step(px(y), viewport, px(24.));
        assert_eq!(step(300.), px(0.));
        assert_eq!(step(110.), px(14.));
        assert_eq!(step(490.), px(-14.));
        assert_eq!(step(-500.), px(48.));
        assert_eq!(step(1500.), px(-48.));
    }
}
