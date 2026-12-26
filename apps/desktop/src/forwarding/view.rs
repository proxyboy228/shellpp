//! Rendering of the Port Forwarding screen: the action bar, the card grid,
//! the empty states, the rule panel and the removal confirmation. Cards and
//! the panel follow the Hosts and Known Hosts screens (design-system 6).

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, DragMoveEvent, Focusable as _,
    FontWeight, Hsla, InteractiveElement as _, IntoElement, KeyDownEvent, Modifiers, MouseButton,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    canvas, div, prelude::FluentBuilder as _, px,
};
use gpui_kit::TestSupportExt as _;
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::input::Input;
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::{
    ActiveTheme as _, Icon, IconName, WindowExt as _, button::ButtonVariant, h_flex, v_flex,
};
use shellpp_core::service::dto::TagColor;
use shellpp_core::service::snippets::{ForwardType, ForwardingRuleView};
use uuid::Uuid;

use super::{
    FormMode, ForwardingScreen, RemovalSource, StatusTone, card_id, card_title, conflict_badge_id,
    status_id, status_text, strings, type_letter,
};
use crate::hosts::controls::{self, ControlButton, ControlKind, ICON_SIZE};
use crate::hosts::layout as grid;
use crate::language::tr;
use crate::shell::details::{self, DetailsHeader, ResizeDetails, ResizePreview};
use crate::state::selection::{SelectMode, Selection};
use crate::theme::focus::FocusRingExt as _;
use crate::theme::{self, metrics, palette};

/// Horizontal padding of the content (`--space-5`), as on the Hosts screen.
pub(super) const CONTENT_PADDING: gpui::Rems = metrics::SPACE_5;
/// A card holds at least three lines: title, summary, status.
const CARD_HEIGHT: gpui::Rems = metrics::rpx(80.);
const SEARCH_MIN_WIDTH: gpui::Rems = metrics::rpx(160.);
const SEARCH_MAX_WIDTH: gpui::Rems = metrics::rpx(320.);
const DIALOG_WIDTH: gpui::Rems = metrics::rpx(420.);

/// The tile color of a rule type.
fn type_color(kind: ForwardType) -> TagColor {
    match kind {
        ForwardType::Local => TagColor::Ocean,
        ForwardType::Remote => TagColor::Plum,
        ForwardType::Dynamic => TagColor::Jade,
    }
}

/// The square badge with the type letter (UI 8.2).
fn badge(kind: ForwardType, size: gpui::Rems) -> impl IntoElement {
    div()
        .flex_none()
        .size(size)
        .rounded(metrics::RADIUS_TILE)
        .bg(palette::tag_color(type_color(kind)).hsla())
        .flex()
        .items_center()
        .justify_center()
        .text_size(metrics::FONT_SIZE_BODY)
        .font_weight(FontWeight::BOLD)
        .text_color(palette::TEXT_ON_TAG.hsla())
        .child(type_letter(kind))
}

/// A theme color (the literal scan of `theme::literals` reads `Hsla {` as
/// a struct literal).
type Color = Hsla;

fn tone_color(tone: StatusTone, cx: &App) -> Color {
    let theme = cx.theme();
    match tone {
        StatusTone::Stopped => theme.muted_foreground,
        StatusTone::Busy => theme.warning,
        StatusTone::Running => theme.success,
        StatusTone::Error => theme.danger,
    }
}

/// The status indicator: a dot and the words.
/// The panel and error cards show the full message.
fn status_line(
    id: SharedString,
    tone: StatusTone,
    text: String,
    wrap: bool,
    cx: &App,
) -> impl IntoElement {
    let color = tone_color(tone, cx);
    h_flex()
        .id(id)
        .test_support()
        .min_w_0()
        .gap(metrics::SPACE_2)
        .when(wrap, |this| this.items_start())
        .when(!wrap, |this| this.items_center())
        .child(
            div()
                .flex_none()
                .when(wrap, |this| this.mt(metrics::rpx(5.)))
                .size(metrics::rpx(8.))
                .rounded_full()
                .bg(color),
        )
        .child(
            div()
                .min_w_0()
                .when(!wrap, |this| this.truncate())
                .text_size(metrics::FONT_SIZE_CAPTION)
                .text_color(if tone == StatusTone::Stopped {
                    cx.theme().muted_foreground
                } else {
                    color
                })
                .child(text),
        )
}

/// A plain menu item with a stable id; `danger` items use `--danger`.
fn menu_item(id: &'static str, label: &'static str, danger: bool, cx: &App) -> AnyElement {
    let theme = cx.theme();
    div()
        .id(id)
        .test_support()
        .flex_1()
        .text_color(if danger {
            theme.danger
        } else {
            theme.foreground
        })
        .child(label)
        .into_any_element()
}

/// The card menu (8.2): Start/Stop, Edit, Duplicate, Remove.
fn card_menu(
    menu: PopupMenu,
    screen: gpui::WeakEntity<ForwardingScreen>,
    id: Uuid,
    started: bool,
    removal: Option<RemovalSource>,
) -> PopupMenu {
    let toggle = screen.clone();
    let edit = screen.clone();
    let duplicate = screen.clone();
    let (toggle_id, toggle_label) = if started {
        ("fwd-menu-stop", crate::language::label(strings::STOP))
    } else {
        ("fwd-menu-start", crate::language::label(strings::START))
    };
    menu.min_w(px(200.))
        .item(
            PopupMenuItem::element(move |_, cx| menu_item(toggle_id, toggle_label, false, cx))
                .on_click(move |_, window, cx| {
                    let _ = toggle.update(cx, |screen, cx| screen.toggle(id, window, cx));
                }),
        )
        .item(
            PopupMenuItem::element(|_, cx| {
                menu_item(
                    "fwd-menu-edit",
                    crate::language::label(strings::EDIT),
                    false,
                    cx,
                )
            })
            .on_click(move |_, window, cx| {
                let _ = edit.update(cx, |screen, cx| screen.select(Some(id), window, cx));
            }),
        )
        .item(
            PopupMenuItem::element(|_, cx| {
                menu_item(
                    "fwd-menu-duplicate",
                    crate::language::label(strings::DUPLICATE),
                    false,
                    cx,
                )
            })
            .on_click(move |_, window, cx| {
                let _ = duplicate.update(cx, |screen, cx| screen.duplicate(id, window, cx));
            }),
        )
        .separator()
        .item(
            PopupMenuItem::element(|_, cx| {
                menu_item(
                    "fwd-menu-remove",
                    crate::language::label(strings::REMOVE),
                    true,
                    cx,
                )
            })
            .disabled(removal.is_none())
            .on_click(move |_, window, cx| {
                let _ = screen.update(cx, |screen, cx| match removal {
                    Some(RemovalSource::Panel) => screen.confirm_remove(id, window, cx),
                    Some(RemovalSource::Grid) if screen.selected() == Some(id) => {
                        screen.confirm_selected(window, cx);
                    }
                    _ => {}
                });
            }),
        )
}

/// Only deletion applies to the whole selection. Starting and stopping
/// remain single-rule operations.
fn selection_menu(
    menu: PopupMenu,
    screen: gpui::WeakEntity<ForwardingScreen>,
    ids: Vec<Uuid>,
) -> PopupMenu {
    menu.item(
        PopupMenuItem::element(|_, cx| {
            menu_item(
                "fwd-menu-remove",
                tr("Remove selected…", "Удалить выбранные…"),
                true,
                cx,
            )
        })
        .on_click(move |_, window, cx| {
            let _ = screen.update(cx, |screen, cx| {
                if screen.selected_ids() == ids.as_slice() {
                    screen.confirm_selected(window, cx);
                }
            });
        }),
    )
}

pub(super) fn confirm_discard(
    window: &mut Window,
    cx: &mut App,
    on_discard: impl FnOnce(&mut Window, &mut App) + 'static,
) {
    let on_discard = Rc::new(RefCell::new(Some(on_discard)));
    window.open_alert_dialog(cx, move |dialog, _, _| {
        let on_discard = on_discard.clone();
        dialog
            .title(tr(
                "Discard changes to this rule?",
                "Отменить изменения правила?",
            ))
            .description(tr(
                "Leaving this form will discard your unsaved changes.",
                "При закрытии формы несохранённые изменения пропадут.",
            ))
            .show_cancel(true)
            .cancel_text(tr("Keep editing", "Остаться"))
            .ok_text(tr("Discard changes", "Отменить изменения"))
            .ok_variant(ButtonVariant::Danger)
            .on_ok(move |_, window, cx| {
                let discard = on_discard.borrow_mut().take();
                if let Some(discard) = discard {
                    discard(window, cx);
                }
                true
            })
    });
}

/// "Remove forwarding rule?" with Cancel and Remove (`--danger`).
pub(super) fn open_remove_confirmation(
    count: usize,
    body: String,
    window: &mut Window,
    cx: &mut App,
    on_confirm: impl Fn(&mut Window, &mut App) + 'static,
) {
    let on_confirm = Rc::new(on_confirm);
    let body: SharedString = body.into();
    window.open_dialog(cx, move |dialog, _, cx| {
        let confirm = on_confirm.clone();
        let on_ok = on_confirm.clone();
        dialog
            .w(metrics::to_px(DIALOG_WIDTH, cx))
            .bg(cx.theme().popover)
            .rounded(metrics::RADIUS_OVERLAY)
            .close_button(false)
            .title(
                div()
                    .text_size(metrics::FONT_SIZE_TITLE)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(if count == 1 {
                        crate::language::label(strings::REMOVE_TITLE)
                    } else {
                        tr(
                            "Remove forwarding rules?",
                            "Удалить правила проброса портов?",
                        )
                    }),
            )
            .child(
                div()
                    .id("fwd-remove-dialog")
                    .test_support()
                    .text_size(metrics::FONT_SIZE_BODY)
                    .text_color(cx.theme().muted_foreground)
                    .child(body.clone()),
            )
            .on_ok(move |_, window, cx| {
                on_ok(window, cx);
                true
            })
            .footer(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap(metrics::SPACE_2)
                    .child(
                        ControlButton::new("fwd-remove-cancel", ControlKind::Neutral)
                            .label(crate::language::label(strings::CANCEL))
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        ControlButton::new("fwd-remove-confirm", ControlKind::Danger)
                            .label(crate::language::label(strings::REMOVE))
                            .on_click(move |_, window, cx| {
                                window.close_dialog(cx);
                                confirm(window, cx);
                            }),
                    ),
            )
    });
}

impl ForwardingScreen {
    // -- Action bar --------------------------------------------------------------

    fn focus_first_result(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(&first) = self.shown.first() else {
            return;
        };
        let id = self.items[first].record.record_id;
        if self.dirty_form(cx) {
            // Navigate the results without replacing the open draft.
            self.selection.apply(id, SelectMode::Replace, &[]);
            self.reveal_cursor();
            cx.notify();
        } else {
            self.select(Some(id), window, cx);
        }
        self.focus.focus(window, cx);
    }

    fn render_search(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let tokens = theme::tokens(cx);
        let focused = self
            .search
            .read(cx)
            .focus_handle(cx)
            .contains_focused(window, cx);
        h_flex()
            .id("fwd-search-field")
            .test_support()
            .map(|bar| {
                controls::list_search_keys(
                    bar,
                    &self.search,
                    &self.focus,
                    cx,
                    Self::focus_first_result,
                    |this, window, cx| {
                        this.search
                            .update(cx, |input, cx| input.set_value("", window, cx));
                        this.refilter(cx);
                        this.reveal_cursor();
                        this.focus.focus(window, cx);
                    },
                )
            })
            .relative()
            .flex_1()
            .min_w(SEARCH_MIN_WIDTH)
            .max_w(SEARCH_MAX_WIDTH)
            .h(metrics::HEIGHT_CONTROL)
            .gap(metrics::SPACE_2)
            .px(metrics::SPACE_3)
            .rounded(metrics::RADIUS_CONTROL)
            .bg(tokens.bg_input.hsla())
            .border_1()
            .border_color(tokens.border_strong.hsla())
            .child(
                Icon::new(IconName::Search)
                    .size(ICON_SIZE)
                    .text_color(theme.muted_foreground),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .child(theme::controls::muted_placeholder(&self.search, cx))
                    .child(
                        Input::new(&self.search)
                            .id("fwd-search")
                            .appearance(false)
                            .cleanable(true)
                            .pl_0()
                            .text_size(metrics::FONT_SIZE_BODY),
                    ),
            )
            .when(focused, |this| {
                this.child(controls::focus_ring(
                    metrics::RADIUS_CONTROL,
                    metrics::rpx(1.),
                    cx,
                ))
            })
    }

    /// Split New forwarding (▾: Local, Remote, Dynamic) on the left, search
    /// on the right (8.1).
    fn render_action_bar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let screen = cx.entity().downgrade();
        // The main part is the wizard (8.3); the menu skips it.
        let new_rule = ControlButton::new("fwd-new", ControlKind::Neutral)
            .icon(Lucide::Plus)
            .label(crate::language::label(strings::NEW_RULE))
            .rounded_sides(true, false)
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.new_wizard(window, cx)));
        let new_menu = ControlButton::new("fwd-new-menu", ControlKind::Neutral)
            .icon(IconName::ChevronDown)
            .tooltip(crate::language::label(strings::NEW_RULE_MENU))
            .rounded_sides(false, true)
            .dropdown_menu(move |mut menu, _, cx| {
                menu = menu.min_w(metrics::scaled(220., cx));
                for (id, label, kind) in [
                    (
                        "fwd-new-local",
                        crate::language::label(strings::NEW_LOCAL),
                        ForwardType::Local,
                    ),
                    (
                        "fwd-new-remote",
                        crate::language::label(strings::NEW_REMOTE),
                        ForwardType::Remote,
                    ),
                    (
                        "fwd-new-dynamic",
                        crate::language::label(strings::NEW_DYNAMIC),
                        ForwardType::Dynamic,
                    ),
                ] {
                    let screen = screen.clone();
                    menu = menu.item(
                        PopupMenuItem::element(move |_, cx| menu_item(id, label, false, cx))
                            .on_click(move |_, window, cx| {
                                let _ = screen
                                    .update(cx, |screen, cx| screen.new_rule(kind, window, cx));
                            }),
                    );
                }
                menu
            });
        h_flex()
            .id("fwd-action-bar")
            .test_support()
            .w_full()
            .flex_wrap()
            .items_center()
            .gap(metrics::SPACE_2)
            .child(
                h_flex()
                    .flex_none()
                    .child(new_rule)
                    .child(
                        div()
                            .w(metrics::rpx(1.))
                            .h(metrics::HEIGHT_CONTROL)
                            .bg(theme.border),
                    )
                    .child(new_menu),
            )
            .when(!self.selection.is_empty() && self.form.is_none(), |bar| {
                bar.child(
                    h_flex()
                        .flex_none()
                        .gap(metrics::SPACE_2)
                        .child(
                            div()
                                .id("fwd-selection-count")
                                .test_support()
                                .text_size(metrics::FONT_SIZE_BODY)
                                .child(strings::selected(self.selection.len())),
                        )
                        .child(
                            ControlButton::new("fwd-remove-selection", ControlKind::Neutral)
                                .icon(Lucide::Trash)
                                .label(tr("Remove…", "Удалить…"))
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.confirm_selected(window, cx);
                                })),
                        ),
                )
            })
            .child(
                h_flex()
                    .flex_1()
                    .min_w(SEARCH_MIN_WIDTH)
                    .justify_end()
                    .child(self.render_search(window, cx)),
            )
    }

    // -- Content -------------------------------------------------------------------

    fn rule_status_text(&self, id: Uuid) -> (StatusTone, String) {
        match self.traffic(id) {
            Some(sample) => (
                StatusTone::Running,
                strings::running_with_connections(sample.active_connections()),
            ),
            None => status_text(self.status(id)),
        }
    }

    fn render_card(
        &self,
        rule: &ForwardingRuleView,
        selected: bool,
        width: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = rule.record.record_id;
        let theme = cx.theme();
        let current = self.selection.cursor() == Some(id);
        let keyboard_cursor =
            current && self.focus.is_focused(window) && window.last_input_was_keyboard();
        let hover = theme.secondary_hover;
        let pressed = theme.secondary_active;
        let (tone, text) = self.rule_status_text(id);
        let title = card_title(rule);
        let screen = cx.entity().downgrade();
        div()
            .id(card_id(id))
            .role(gpui::Role::ListBoxOption)
            .aria_label(title.clone())
            .aria_selected(selected)
            .when(current, |this| this.aria_active_descendant())
            .test_support()
            .relative()
            .flex_none()
            .w(metrics::rpx(width))
            .min_h(CARD_HEIGHT)
            .flex()
            .items_center()
            .gap(metrics::SPACE_3)
            .px(metrics::SPACE_3)
            .py(metrics::SPACE_2)
            .rounded(metrics::RADIUS_CARD)
            .bg(if selected {
                theme::tokens(cx).accent_subtle.hsla()
            } else {
                theme.secondary
            })
            .border_1()
            .border_color(if selected {
                theme.primary
            } else {
                theme.border
            })
            .cursor_default()
            .hover(move |style| style.bg(hover))
            .active(move |style| style.bg(pressed))
            .child(badge(rule.kind, metrics::HOST_TILE_SIZE))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(metrics::rpx(2.))
                    .child(
                        div()
                            .text_size(metrics::FONT_SIZE_BODY)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.foreground)
                            .truncate()
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(metrics::FONT_SIZE_CAPTION)
                            .text_color(theme.muted_foreground)
                            .truncate()
                            .child(rule.summary.clone()),
                    )
                    .child(status_line(
                        status_id(id),
                        tone,
                        text,
                        tone == StatusTone::Error,
                        cx,
                    )),
            )
            // Sync kept another version of the rule (UI 13.6).
            .when(
                self.state.read(cx).sync_conflicted().contains(&id),
                |this| {
                    this.child(crate::sync_ui::compare::conflict_badge(
                        conflict_badge_id(id),
                        &self.state,
                        id,
                        cx,
                    ))
                },
            )
            .when(keyboard_cursor, |this| {
                this.child(controls::focus_ring(
                    metrics::RADIUS_CARD,
                    metrics::rpx(1.),
                    cx,
                ))
            })
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.focus.focus(window, cx);
                let modifiers = event.modifiers();
                if event.click_count() >= 2 && !modifiers.modified() && this.selected() == Some(id)
                {
                    this.toggle(id, window, cx);
                } else {
                    this.select_card(id, modifiers, window, cx);
                }
            }))
            .context_menu(move |menu, window, cx| {
                let (group, started, removal) = screen
                    .update(cx, |screen, cx| {
                        if screen.selection.len() > 1 && screen.selection.contains(&id) {
                            return (Some(screen.selected_ids().to_vec()), false, None);
                        }
                        // Opening a context menu must never replace a draft.
                        if screen.selected() != Some(id) && !screen.dirty_form(cx) {
                            screen.select(Some(id), window, cx);
                        }
                        let removal =
                            (screen.selected() == Some(id)).then_some(RemovalSource::Grid);
                        (None, screen.is_running(id), removal)
                    })
                    .unwrap_or_default();
                match group {
                    Some(ids) => selection_menu(menu, screen.clone(), ids),
                    None => card_menu(menu, screen.clone(), id, started, removal),
                }
            })
            .into_any_element()
    }

    fn render_empty(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let none = self.items.is_empty();
        let (id, title, body) = if none {
            (
                "fwd-empty",
                crate::language::label(strings::EMPTY_TITLE),
                Some(crate::language::label(strings::EMPTY_BODY)),
            )
        } else {
            (
                "fwd-no-matches",
                crate::language::label(strings::NO_MATCHES),
                None,
            )
        };
        v_flex()
            .id(id)
            .test_support()
            .flex_1()
            .items_center()
            .justify_center()
            .gap(metrics::SPACE_2)
            .px(CONTENT_PADDING)
            .child(
                div()
                    .max_w_full()
                    .text_center()
                    .text_size(metrics::FONT_SIZE_HEADING)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.foreground)
                    .child(title),
            )
            .when_some(body, |this, body| {
                this.child(
                    div()
                        .max_w(metrics::rpx(420.))
                        .text_center()
                        .text_color(theme.muted_foreground)
                        .child(body),
                )
            })
            .when(none && self.form.is_none(), |this| {
                this.child(
                    h_flex().pt(metrics::SPACE_2).child(
                        ControlButton::new("fwd-empty-new", ControlKind::Accent)
                            .icon(Lucide::Plus)
                            .label(crate::language::label(strings::NEW_RULE))
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.new_wizard(window, cx)
                            })),
                    ),
                )
            })
            .into_any_element()
    }

    fn render_grid(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let width = self.grid_width.unwrap_or(0.).max(1.);
        let columns = grid::columns_for(width);
        let card_width = grid::card_width(width, columns);
        let screen = cx.entity().downgrade();
        let measure = canvas(
            move |bounds, _, cx| {
                let width = metrics::unscaled(bounds.size.width, cx).as_f32();
                let _ = screen.update(cx, |screen, cx| {
                    if screen
                        .grid_width
                        .is_none_or(|measured| (measured - width).abs() >= 0.5)
                    {
                        screen.grid_width = Some(width);
                        screen.columns = grid::columns_for(width);
                        screen.reveal_cursor();
                        cx.notify();
                    }
                });
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top(metrics::FOCUS_RING_OFFSET + metrics::FOCUS_RING_WIDTH)
        .left(CONTENT_PADDING)
        .right(CONTENT_PADDING)
        .h(CARD_HEIGHT);
        let selected: HashSet<_> = self.selected_ids().iter().copied().collect();
        div()
            .id("fwd-grid")
            .test_support()
            .relative()
            .flex()
            .flex_wrap()
            .content_start()
            .gap(metrics::HOST_CARD_GAP)
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .px(CONTENT_PADDING)
            .pt(metrics::FOCUS_RING_OFFSET + metrics::FOCUS_RING_WIDTH)
            .pb(metrics::SPACE_4)
            .children(self.shown.iter().map(|&index| {
                let rule = &self.items[index];
                self.render_card(
                    rule,
                    selected.contains(&rule.record.record_id),
                    card_width,
                    window,
                    cx,
                )
            }))
            // ScrollHandle indices correspond to the visible cards above.
            .child(measure)
            .into_any_element()
    }

    // -- Panel ---------------------------------------------------------------------

    fn render_panel(&self, total: f32, over: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let form = self.form.clone()?;
        let theme = cx.theme();
        let mode = form.read(cx).mode();
        let screen = cx.entity().downgrade();
        let title = match mode {
            FormMode::New => crate::language::label(strings::PANEL_NEW),
            FormMode::Edit(_) => crate::language::label(strings::PANEL_EDIT),
        };
        let edited = match mode {
            FormMode::Edit(id) => self.rule(id).map(|_| id),
            FormMode::New => None,
        };
        let mut header = DetailsHeader::new(title).on_collapse({
            let screen = screen.clone();
            move |_, window, cx| {
                let _ = screen.update(cx, |screen, cx| screen.select(None, window, cx));
            }
        });
        if let Some(id) = edited {
            let started = self.is_running(id);
            let screen = screen.clone();
            header = header.menu(move |menu, _, _| {
                card_menu(
                    menu,
                    screen.clone(),
                    id,
                    started,
                    Some(RemovalSource::Panel),
                )
            });
        }
        // The rule's status with Start or Stop.
        let status = edited.map(|id| {
            let started = self.is_running(id);
            let status = self.status(id);
            let (tone, text) = self.rule_status_text(id);
            let bound = match status {
                Some(shellpp_ssh::RuleStatus::Running(shellpp_ssh::Bound::Local(address))) => {
                    Some(address.to_string())
                }
                Some(shellpp_ssh::RuleStatus::Running(shellpp_ssh::Bound::Remote(port))) => {
                    Some(port.to_string())
                }
                _ => None,
            };
            let button = if started {
                ControlButton::new("fwd-panel-stop", ControlKind::Neutral)
                    .icon(Lucide::Square)
                    .label(crate::language::label(strings::STOP))
            } else {
                ControlButton::new("fwd-panel-start", ControlKind::Neutral)
                    .icon(Lucide::Play)
                    .label(crate::language::label(strings::START))
            };
            crate::panels::widgets::block("fwd-panel-status", None, cx)
                .child(
                    h_flex()
                        .w_full()
                        .gap(metrics::SPACE_3)
                        .items_center()
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .child(status_line(
                                    "fwd-panel-status-line".into(),
                                    tone,
                                    text,
                                    true,
                                    cx,
                                ))
                                .when_some(bound, |column, endpoint| {
                                    column.child(crate::panels::widgets::caption(endpoint, cx))
                                }),
                        )
                        .child(button.on_click(cx.listener(
                            move |this, _: &ClickEvent, window, cx| this.toggle(id, window, cx),
                        ))),
                )
                .when_some(self.traffic(id), |block, sample| {
                    let totals = [sample.bytes_to_host(), sample.bytes_from_host()];
                    block.child(
                        v_flex()
                            .id("fwd-panel-traffic")
                            .test_support()
                            .gap(metrics::SPACE_1)
                            .children(strings::traffic_labels().into_iter().zip(totals).map(
                                |(label, bytes)| {
                                    h_flex()
                                        .justify_between()
                                        .gap(metrics::SPACE_2)
                                        .child(crate::panels::widgets::caption(label, cx))
                                        .child(crate::panels::widgets::caption(
                                            crate::sftp::listing::human_size(bytes),
                                            cx,
                                        ))
                                },
                            )),
                    )
                })
        });
        let danger = theme.danger;
        let danger_hover = theme.danger_hover;
        let hover = theme.secondary_hover;
        let pressed = theme.secondary_active;
        let step = form.read(cx).step();
        let last_step = step.is_some_and(|step| step == super::Step::Summary);
        // The wizard: Back on the left; Skip wizard on its first step,
        // Continue, and Create on its last (8.3).
        let back = step.filter(|step| *step != super::Step::Type).map(|_| {
            let form = form.clone();
            ControlButton::new("fwd-wizard-back", ControlKind::Neutral)
                .label(crate::language::label(strings::BACK))
                .on_click(move |_, _, cx| form.update(cx, |form, cx| form.back(cx)))
        });
        let wizard_buttons: Option<Vec<ControlButton>> = step.filter(|_| !last_step).map(|step| {
            let mut buttons = Vec::new();
            if step == super::Step::Type {
                let form = form.clone();
                buttons.push(
                    ControlButton::new("fwd-wizard-skip", ControlKind::Neutral)
                        .label(crate::language::label(strings::SKIP_WIZARD))
                        .on_click(move |_, _, cx| form.update(cx, |form, cx| form.skip_wizard(cx))),
                );
            }
            let form = form.clone();
            buttons.push(
                ControlButton::new("fwd-wizard-next", ControlKind::Accent)
                    .label(crate::language::label(strings::CONTINUE))
                    .on_click(move |_, _, cx| {
                        form.update(cx, |form, cx| {
                            form.next(cx);
                        })
                    }),
            );
            buttons
        });
        let save = match wizard_buttons {
            Some(buttons) => buttons,
            None => match mode {
                FormMode::New => vec![
                    ControlButton::new("fwd-create", ControlKind::Neutral)
                        .label(crate::language::label(strings::CREATE))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.save(false, window, cx)
                        })),
                    ControlButton::new("fwd-create-start", ControlKind::Accent)
                        .label(crate::language::label(strings::CREATE_AND_START))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.save(true, window, cx)
                        })),
                ],
                FormMode::Edit(_) => vec![
                    ControlButton::new("fwd-save", ControlKind::Accent)
                        .label(crate::language::label(strings::SAVE))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.save(false, window, cx)
                        })),
                ],
            },
        };
        let remove = edited.map(|id| {
            div()
                .id("fwd-panel-remove")
                .test_support()
                .tab_index(0)
                .focus_ring_visible(theme.colors.list, cx)
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .h(metrics::HEIGHT_CONTROL)
                .px(metrics::SPACE_3)
                .rounded(metrics::RADIUS_CONTROL)
                .border_1()
                .border_color(theme.input)
                .text_size(metrics::FONT_SIZE_BODY)
                .font_weight(FontWeight::MEDIUM)
                .text_color(danger)
                .cursor_default()
                .hover(move |style| style.bg(hover).text_color(danger_hover))
                .active(move |style| style.bg(pressed).text_color(danger_hover))
                .child(crate::language::label(strings::REMOVE))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.confirm_remove(id, window, cx)
                }))
        });
        let room = px(total) - details::MAIN_AREA_MIN;
        let handle_hover = theme.drag_border;
        // Too narrow for the panel beside the list (175 and 200 %, D100): it
        // covers the list's right, with a shadow.
        let (frame, width) = if over {
            (
                details::over_area(div().id("fwd-panel"), cx),
                details::overlay_width(self.panel_width, px(total)),
            )
        } else {
            (
                div().id("fwd-panel").relative(),
                details::clamp_width(self.panel_width)
                    .min(room.max(metrics::at_100(metrics::WIDTH_DETAILS_MIN))),
            )
        };
        Some(
            frame
                .test_support()
                .w(metrics::rems_of(width))
                .flex_none()
                .h_full()
                .border_l_1()
                .border_color(theme.border)
                .bg(theme.colors.list)
                .child(
                    v_flex()
                        .size_full()
                        .child(header)
                        .child(
                            v_flex()
                                .id("fwd-panel-body")
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scroll()
                                .px(metrics::SPACE_4)
                                .pb(metrics::SPACE_4)
                                .gap(metrics::SPACE_3)
                                .when(form.read(cx).recovered(), |body| {
                                    body.child(crate::panels::widgets::caption(
                                        tr(
                                            "The original rule was removed. You can save your changes as a new rule.",
                                            "Исходное правило удалено. Изменения можно сохранить как новое правило.",
                                        ),
                                        cx,
                                    ))
                                })
                                .children(status)
                                .child(form),
                        )
                        // The actions stay in view below the long form.
                        .child(
                            h_flex()
                                .id("fwd-panel-footer")
                                .test_support()
                                .flex_none()
                                .w_full()
                                .gap(metrics::SPACE_2)
                                .px(metrics::SPACE_4)
                                .py(metrics::SPACE_3)
                                .border_t_1()
                                .border_color(theme.border)
                                .children(remove)
                                .children(back)
                                .child(div().flex_1())
                                .children(save),
                        ),
                )
                .child(
                    div()
                        .id("fwd-panel-resize")
                        .test_support()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(metrics::rpx(-3.))
                        .w(metrics::rpx(6.))
                        .cursor_col_resize()
                        .hover(move |style| style.bg(handle_hover.opacity(0.5)))
                        .on_drag(ResizeDetails, |_, _, _, cx| cx.new(|_| ResizePreview)),
                )
                .into_any_element(),
        )
    }

    /// Only the grid owns these commands. Enter never toggles a group.
    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus.is_focused(window) || window.has_active_dialog(cx) {
            return;
        }
        if crate::hosts::controls::list_navigation(
            self,
            event,
            window,
            cx,
            |screen| &screen.search,
            Self::reload,
        ) {
            return;
        }
        let edit = crate::hosts::controls::edit_label_key(&event.keystroke);
        let duplicate = event.keystroke.key == "d"
            && event.keystroke.modifiers == gpui::Modifiers::secondary_key();
        if edit || duplicate {
            cx.stop_propagation();
            if !event.is_held
                && let Some(id) = self.selection.single()
            {
                if duplicate {
                    self.duplicate(id, window, cx);
                } else {
                    self.select(Some(id), window, cx);
                    if self.selected() == Some(id)
                        && let Some(form) = &self.form
                    {
                        let label = form.read(cx).label_input().clone();
                        crate::hosts::controls::focus_label(&label, window, cx);
                    }
                }
            }
            return;
        }
        let selection_key = crate::state::selection::SelectionKey::parse(&event.keystroke);
        if let Some(action) = selection_key {
            cx.stop_propagation();
            if !event.is_held {
                let mut selection = self.selection.clone();
                action.apply(&mut selection, &self.shown_ids());
                self.select_cards(selection, window, cx);
            }
            return;
        }
        let key = event.keystroke.key.as_str();
        let modifiers = event.keystroke.modifiers;
        let primary = Modifiers::secondary_key();
        let additive = modifiers
            == Modifiers {
                shift: true,
                ..primary
            };
        match key {
            "f" if modifiers == primary => {
                self.search.update(cx, |input, cx| input.focus(window, cx));
            }
            "a" if modifiers == primary && !self.shown.is_empty() => {
                let mut selection = Selection::default();
                selection.select_all(self.shown_ids());
                self.select_cards(selection, window, cx);
            }
            "enter" if !modifiers.modified() && event.is_held => {
                cx.stop_propagation();
                return;
            }
            "enter" if !modifiers.modified() => {
                let Some(id) = self
                    .selected()
                    .filter(|id| self.visible_index(*id).is_some())
                else {
                    return;
                };
                self.toggle(id, window, cx);
            }
            "delete" | "backspace" if !modifiers.modified() && !self.selection.is_empty() => {
                self.confirm_selected(window, cx);
            }
            "escape"
                if !modifiers.modified()
                    && (self.form.is_some()
                        || !self.selection.is_empty()
                        || self.selection.cursor().is_some()) =>
            {
                self.select(None, window, cx);
            }
            "up" | "down" | "left" | "right" | "home" | "end"
                if !modifiers.modified() || modifiers == Modifiers::shift() || additive =>
            {
                let ids = self.shown_ids();
                let current = self
                    .selection
                    .cursor()
                    .or_else(|| self.selected_ids().last().copied())
                    .and_then(|id| ids.iter().position(|row| *row == id));
                let target = match key {
                    "home" => (!ids.is_empty()).then_some(0),
                    "end" => ids.len().checked_sub(1),
                    _ => grid::Arrow::from_key(key).and_then(|arrow| {
                        grid::arrow_target(current, ids.len(), self.columns, arrow)
                    }),
                };
                let Some(index) = target else { return };
                self.select_card(ids[index], modifiers, window, cx);
            }
            _ => return,
        }
        cx.stop_propagation();
    }
}

impl Render for ForwardingScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Shown: the statuses are read again (rules that autostarted
        // elsewhere show up), and polled while any rule runs.
        self.read_statuses(cx);
        self.poll_if_needed(cx);
        let total = self.measured_width.unwrap_or_else(|| {
            (metrics::unscaled(window.viewport_size().width, cx)
                - metrics::at_100(metrics::WIDTH_SIDEBAR))
            .as_f32()
        });
        let screen = cx.entity().downgrade();
        let measure = canvas(
            move |bounds, _, cx| {
                let width = metrics::unscaled(bounds.size.width, cx).as_f32();
                let _ = screen.update(cx, |screen, cx| {
                    if screen
                        .measured_width
                        .is_none_or(|measured| (measured - width).abs() >= 0.5)
                    {
                        screen.measured_width = Some(width);
                        cx.notify();
                    }
                });
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        let content = if self.shown.is_empty() {
            self.render_empty(cx)
        } else {
            self.render_grid(window, cx)
        };
        let main = v_flex()
            .id("fwd-main")
            .test_support()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(
                div()
                    .flex_none()
                    .px(CONTENT_PADDING)
                    .pt(metrics::SPACE_4)
                    .pb(metrics::SPACE_3)
                    .child(self.render_action_bar(window, cx)),
            )
            .child(self.duplicates_hint.clone())
            .child(
                div()
                    .id("fwd-content")
                    .role(gpui::Role::ListBox)
                    .aria_label(crate::language::label(crate::i18n::nav::PORT_FORWARDING))
                    .test_support()
                    .key_context("ForwardingGrid")
                    .track_focus(&self.focus)
                    .when(self.selection.cursor().is_none(), |this| {
                        this.focus_ring_visible(cx.theme().colors.list, cx)
                    })
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .on_key_down(cx.listener(Self::on_key_down))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| this.focus.focus(window, cx)),
                    )
                    .child(content),
            );
        let panel = self.render_panel(total, details::overlays_in(window), cx);
        h_flex()
            .id("forwarding-screen")
            .test_support()
            .relative()
            // A panel over the list (D100) closes with Esc wherever the focus is.
            .when(
                self.form.is_some() && details::overlays_in(window),
                |screen| {
                    screen.on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                        if event.keystroke.key == "escape"
                            && !event.keystroke.modifiers.modified()
                            && !window.has_active_dialog(cx)
                        {
                            cx.stop_propagation();
                            this.select(None, window, cx);
                        }
                    }))
                },
            )
            .size_full()
            .bg(cx.theme().colors.list)
            .text_color(cx.theme().foreground)
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<ResizeDetails>, _, cx| {
                    let width = details::width_for_drag(
                        metrics::unscaled(event.bounds.right(), cx),
                        metrics::unscaled(event.event.position.x, cx),
                    );
                    this.set_panel_width(width, cx);
                }),
            )
            .child(measure)
            .child(main)
            .children(panel)
    }
}
