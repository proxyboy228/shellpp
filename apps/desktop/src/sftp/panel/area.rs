//! The overlay consumes one rectangular drag. Without the overlay, a
//! drag from a row still transfers files and blank space starts selection.
use super::{FilePanel, PanelEvent, ROW_HEIGHT, listing};
use crate::language::tr;
use crate::theme::metrics;
use gpui::prelude::*;
use gpui::{Context, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point, Window, div, px};
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::ActiveTheme as _;

pub(super) struct Area {
    start: Point<Pixels>,
    end: Point<Pixels>,
}

fn rows(a: f32, b: f32, height: f32, parent: bool, count: usize) -> std::ops::Range<usize> {
    let skip = usize::from(parent);
    let first = (a.min(b) / height).floor() as usize;
    let last = (a.max(b) / height).floor() as usize;
    first.saturating_sub(skip).min(count)..last.saturating_add(1).saturating_sub(skip).min(count)
}

impl FilePanel {
    pub(crate) fn select_area(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        self.area = None;
        self.selecting = !self.selecting;
        cx.notify();
    }

    pub(super) fn start_area(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let bounds = self.scroll.bounds();
        let start = event.position - bounds.origin;
        let height = metrics::scaled(
            metrics::at_100(crate::theme::list_height(ROW_HEIGHT, cx)).as_f32(),
            cx,
        );
        if !self.selecting
            && (start.y - self.scroll.offset().y < height * self.row_sizes.len() as f32
                || start.x > bounds.size.width - metrics::scaled(16., cx))
        {
            return;
        }
        self.focus.focus(window, cx);
        self.area = Some(Area { start, end: start });
        self.selecting = true;
        cx.notify();
    }

    pub(super) fn move_area(
        &mut self,
        event: &MouseMoveEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(area) = &mut self.area else {
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            self.end_area(cx);
            return;
        }
        let bounds = self.scroll.bounds();
        area.end = event.position - bounds.origin;
        let offset = self.scroll.offset().y;
        let height = metrics::scaled(
            metrics::at_100(crate::theme::list_height(ROW_HEIGHT, cx)).as_f32(),
            cx,
        );
        let range = rows(
            (area.start.y - offset).as_f32(),
            (area.end.y - offset).as_f32(),
            height.as_f32(),
            listing::parent(self.path(), self.style).is_some(),
            self.rows.len(),
        );
        self.selected = self.rows[range.clone()]
            .iter()
            .map(|e| e.name.clone())
            .collect();
        self.anchor = self.rows[range.clone()].first().map(|e| e.name.clone());
        self.cursor = self.rows[range].last().map(|e| e.name.clone());
        cx.notify();
    }
    pub(super) fn end_area(&mut self, cx: &mut Context<Self>) {
        if !self.selecting {
            return;
        }
        self.selecting = false;
        self.area = None;
        cx.emit(PanelEvent::Changed);
        cx.notify();
    }

    pub(super) fn area_overlay(&self, cx: &Context<Self>) -> impl IntoElement {
        let color = cx.theme().ring;
        div()
            .id(self.id("area"))
            .test_support()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .on_mouse_down(MouseButton::Left, cx.listener(Self::start_area))
            .on_mouse_move(cx.listener(Self::move_area))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.end_area(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.end_area(cx)),
            )
            .border_1()
            .border_color(color)
            .when(self.area.is_none(), |this| {
                this.child(
                    div()
                        .bg(cx.theme().popover)
                        .text_size(metrics::FONT_SIZE_DENSE)
                        .child(tr(
                            "Drag to select · Esc to exit",
                            "Потяните мышью для выделения · Esc для выхода",
                        )),
                )
            })
            .when_some(self.area.as_ref(), |this, a| {
                this.child(
                    div()
                        .absolute()
                        .left(a.start.x.min(a.end.x))
                        .top(a.start.y.min(a.end.y))
                        .w((a.start.x - a.end.x).abs().max(px(1.)))
                        .h((a.start.y - a.end.y).abs().max(px(1.)))
                        .border_1()
                        .border_color(color)
                        .bg(color.opacity(0.13)),
                )
            })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn drag_excludes_parent_and_clips_both_directions() {
        assert_eq!(rows(3., 16., 40., true, 8), 0..0);
        assert_eq!(rows(150., 50., 40., true, 8), 0..3);
        assert_eq!(rows(100., 700., 40., false, 5), 2..5);
        assert_eq!(rows(540., 980., 40., true, 5), 5..5);
    }
}
