//! The Logs screen (UI 11; stage 6, D67): the connection log as a table.
//!
//! - Date: the session's start date, its start and end times below
//!   (`(+1d)` when it ended on a later day, "now" while it is open); the
//!   header toggles newest or oldest first. Times use the local time zone.
//! - Search filters the displayed host titles, protocols and local dates.
//!   It never reads recordings or sends the query to the core.
//! - User: the device ("This device" in local mode: there are no accounts
//!   before stage 8, UI 11.1).
//! - Host: the OS icon, the host's title (its name now, else the snapshot)
//!   and the protocol with the remote user.
//! - Saved: the bookmark; saved entries are kept by the auto-cleanup. The
//!   header shows only the saved entries.
//! - A click opens the connection's details on the right. Ctrl and Shift
//!   select rows; copying takes their summaries in the current table order.
//!
//! The log is read on a background thread and again when records change.
//! Nothing here logs addresses or names.

pub mod recording;
pub mod strings;

#[cfg(test)]
mod tests;

use std::collections::HashSet;

use gpui::prelude::*;
use gpui::{
    AnyElement, ClickEvent, ClipboardItem, Context, Entity, FocusHandle, FontWeight, IntoElement,
    KeyDownEvent, Modifiers, Pixels, Render, ScrollHandle, SharedString, Subscription, Task,
    Window, div,
};
use gpui_kit::TestSupportExt as _;
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{
    ActiveTheme as _, Icon, Selectable as _, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use shellpp_core::service::dto::ConnectionLogView;
use uuid::Uuid;

use crate::hosts::controls::{ControlButton, ControlKind};
use crate::hosts::layout::{Arrow, arrow_target};
use crate::panels::widgets;
use crate::shell::details::DetailsHeader;
use crate::state::{AppState, AppStateEvent, SelectMode, Selection};
use crate::theme::focus::FocusRingExt as _;
use crate::theme::metrics;

const CONTENT_PADDING: gpui::Rems = metrics::SPACE_5;
const DATE_COLUMN: gpui::Rems = metrics::rpx(200.);
const USER_COLUMN: gpui::Rems = metrics::rpx(160.);
const SAVED_COLUMN: gpui::Rems = metrics::rpx(72.);

/// Stable element id of a row and of its bookmark.
pub fn row_id(id: Uuid) -> SharedString {
    format!("log-row-{id}").into()
}

pub fn saved_id(id: Uuid) -> SharedString {
    format!("log-saved-{id}").into()
}

/// The two lines of the Date column, in local time (D68): the start date,
/// then "18:04 – 19:10", "23:50 – 00:20 (+1d)" (by local dates) or
/// "18:04 – now".
pub fn date_lines(entry: &ConnectionLogView) -> (String, String) {
    let Some(start) = crate::dates::parse(&entry.started_at) else {
        return (entry.started_at.clone(), String::new());
    };
    let begun = crate::dates::time(start);
    let times = match &entry.ended_at {
        _ if entry.is_active() => format!("{begun} – {}", crate::language::label(strings::NOW)),
        Some(ended) => match crate::dates::parse(ended) {
            Some(end) => {
                let finished = crate::dates::time(end);
                match crate::dates::days_apart(start, end) {
                    0 => format!("{begun} – {finished}"),
                    days => format!(
                        "{begun} – {finished} (+{days}{})",
                        crate::language::tr("d", " дн.")
                    ),
                }
            }
            None => format!("{begun} – {}", crate::language::label(strings::UNKNOWN_END)),
        },
        None => format!("{begun} – {}", crate::language::label(strings::UNKNOWN_END)),
    };
    (crate::dates::date(start), times)
}

/// The tooltip of the Date column: start and end in UTC.
pub fn date_tooltip(entry: &ConnectionLogView) -> Option<String> {
    let start = crate::dates::timestamp_tooltip(&entry.started_at)?;
    Some(
        match entry
            .ended_at
            .as_deref()
            .and_then(crate::dates::timestamp_tooltip)
        {
            Some(end) => format!("{start} – {end}"),
            None => start,
        },
    )
}

/// How the session ended, in words.
pub fn end_text(entry: &ConnectionLogView) -> String {
    match entry.end_reason.as_deref() {
        _ if entry.is_active() => crate::language::label(strings::ACTIVE).to_owned(),
        Some("closed") => crate::language::label(strings::END_CLOSED).to_owned(),
        Some("exit_status") => strings::end_exit(entry.exit_status),
        Some("dropped") => crate::language::label(strings::END_DROPPED).to_owned(),
        _ => crate::language::label(strings::END_UNKNOWN).to_owned(),
    }
}

/// One line from the Date and Host columns. Only use the displayed title
/// (which can itself be an address), never the separate connection details
/// or recording.
fn clipboard_line(entry: &ConnectionLogView) -> String {
    let (date, times) = date_lines(entry);
    let field = |value: &str| {
        if shellpp_core::history::looks_like_secret(value) {
            crate::language::tr("[hidden]", "[скрыто]").to_owned()
        } else {
            value.replace(char::is_control, " ")
        }
    };
    format!(
        "{} {times} · {} · {}",
        field(&date),
        field(&entry.title),
        field(&entry.protocol).to_uppercase()
    )
}

pub struct LogsScreen {
    state: Entity<AppState>,
    entries: Vec<ConnectionLogView>,
    search: Entity<InputState>,
    /// Indices in display order, shared by rendering, selection and copy.
    shown_indices: Vec<usize>,
    newest_first: bool,
    saved_only: bool,
    selection: Selection,
    focus: FocusHandle,
    scroll: ScrollHandle,
    loading: Option<Task<()>>,
    /// The records changed while a load ran: one more after it.
    stale: bool,
    failed: bool,
    /// The recording viewer opened last, while its dialog holds it: the
    /// decrypted output goes with the dialog (and with a lock, which
    /// closes the dialogs).
    viewer: Option<gpui::WeakEntity<recording::RecordingViewer>>,
    _subscriptions: Vec<Subscription>,
}

impl std::fmt::Debug for LogsScreen {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LogsScreen")
            .field("entries", &self.entries.len())
            .finish_non_exhaustive()
    }
}

impl LogsScreen {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(strings::search()));
        let search_subscription = cx.subscribe_in(
            &search,
            window,
            |this: &mut Self, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => this.filters_changed(cx),
                InputEvent::PressEnter {
                    secondary: false,
                    shift: false,
                } => this.focus_first_match(window, cx),
                InputEvent::Focus | InputEvent::Blur | InputEvent::PressEnter { .. } => cx.notify(),
            },
        );
        let subscription = cx.subscribe_in(
            &state,
            window,
            |this: &mut Self, _, event, window, cx| match event {
                AppStateEvent::RecordsChanged => this.reload(cx),
                AppStateEvent::LockChanged(_) => {
                    this.loading = None;
                    this.stale = false;
                    this.selection.clear();
                    this.entries = Vec::new();
                    this.shown_indices.clear();
                    if !this.state.read(cx).is_unlocked() {
                        this.search
                            .update(cx, |input, cx| input.set_value("", window, cx));
                    }
                    this.reload(cx);
                }
                AppStateEvent::SelectionChanged
                | AppStateEvent::LocationChanged(_)
                | AppStateEvent::AutoLockDue => {}
            },
        );
        let mut screen = Self {
            state,
            entries: Vec::new(),
            search,
            shown_indices: Vec::new(),
            newest_first: true,
            saved_only: false,
            selection: Selection::default(),
            focus: cx.focus_handle().tab_stop(true),
            scroll: ScrollHandle::new(),
            loading: None,
            stale: false,
            failed: false,
            viewer: None,
            _subscriptions: vec![subscription, search_subscription],
        };
        screen.reload(cx);
        screen
    }

    // -- Reading -----------------------------------------------------------------

    pub fn entries(&self) -> &[ConnectionLogView] {
        &self.entries
    }

    /// The entries on display, in display order.
    pub fn shown(&self) -> Vec<&ConnectionLogView> {
        self.shown_indices
            .iter()
            .map(|ix| &self.entries[*ix])
            .collect()
    }

    pub fn selected(&self) -> Option<Uuid> {
        self.selection.single()
    }

    fn shown_ids(&self) -> Vec<Uuid> {
        self.shown_indices
            .iter()
            .map(|ix| self.entries[*ix].record_id)
            .collect()
    }

    /// Recompute on changes only. In particular, formatting local dates for a
    /// search should not run again on every arrow key or selection change.
    fn refilter(&mut self, cx: &gpui::App) {
        let query = self.search.read(cx).value().trim().to_lowercase();
        self.shown_indices = (0..self.entries.len())
            .filter(|&ix| {
                let entry = &self.entries[ix];
                (!self.saved_only || entry.saved)
                    && (query.is_empty()
                        || entry.title.to_lowercase().contains(&query)
                        || entry.protocol.to_lowercase().contains(&query)
                        || date_lines(entry).0.to_lowercase().contains(&query))
            })
            .collect();
        if !self.newest_first {
            self.shown_indices.reverse();
        }
        if self.selection.is_empty() && self.selection.cursor().is_none() {
            return;
        }
        let visible: HashSet<_> = self.shown_ids().into_iter().collect();
        self.selection.retain(|id| visible.contains(id));
    }

    fn cursor(&self) -> Option<Uuid> {
        self.selection
            .cursor()
            .or_else(|| self.selection.ids().last().copied())
    }

    pub fn is_loading(&self) -> bool {
        self.loading.is_some()
    }

    pub fn newest_first(&self) -> bool {
        self.newest_first
    }

    pub fn saved_only(&self) -> bool {
        self.saved_only
    }

    /// The panel's width while an entry is open (the shell collapses its
    /// sidebar by it, UI 1.2).
    pub fn open_panel_width(&self) -> Option<Pixels> {
        self.selected_entry()
            .map(|_| metrics::at_100(metrics::WIDTH_DETAILS))
    }

    fn selected_entry(&self) -> Option<&ConnectionLogView> {
        let id = self.selected()?;
        self.entries.iter().find(|entry| entry.record_id == id)
    }

    // -- Loading -------------------------------------------------------------------

    /// Reads the log again on a background thread (empty while locked).
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        if self.loading.is_some() {
            self.stale = true;
            return;
        }
        let state = self.state.read(cx);
        let Some(core) = state.core().filter(|_| state.is_unlocked()).cloned() else {
            self.entries = Vec::new();
            self.shown_indices.clear();
            self.selection.clear();
            cx.notify();
            return;
        };
        let listed = cx.background_spawn(async move { core.connection_log_list() });
        self.loading = Some(cx.spawn(async move |this, cx| {
            let listed = listed.await;
            let _ = this.update(cx, |screen, cx| {
                screen.loading = None;
                match listed {
                    Ok(entries) => {
                        screen.entries = entries;
                        screen.refilter(cx);
                        screen.failed = false;
                    }
                    Err(error) => {
                        tracing::warn!(code = error.code(), "connection log could not be read");
                        screen.failed = true;
                    }
                }
                if std::mem::take(&mut screen.stale) {
                    screen.reload(cx);
                }
                cx.notify();
            });
        }));
    }

    // -- Commands --------------------------------------------------------------------

    pub fn toggle_sort(&mut self, cx: &mut Context<Self>) {
        self.newest_first = !self.newest_first;
        self.shown_indices.reverse();
        self.reveal_cursor();
        cx.notify();
    }

    fn reveal_cursor(&self) {
        if let Some(id) = self.cursor()
            && let Some(ix) = self.shown().iter().position(|row| row.record_id == id)
        {
            self.scroll.scroll_to_item(ix);
        }
    }

    pub fn toggle_saved_only(&mut self, cx: &mut Context<Self>) {
        self.saved_only = !self.saved_only;
        self.filters_changed(cx);
    }

    fn filters_changed(&mut self, cx: &mut Context<Self>) {
        self.refilter(cx);
        if self.cursor().is_some() {
            self.reveal_cursor();
        } else {
            self.scroll.scroll_to_item(0);
        }
        cx.notify();
    }

    fn focus_first_match(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(&ix) = self.shown_indices.first() {
            self.focus.focus(window, cx);
            self.selection
                .apply(self.entries[ix].record_id, SelectMode::Replace, &[]);
            self.scroll.scroll_to_item(0);
            cx.notify();
        }
    }

    pub fn select(&mut self, id: Option<Uuid>, cx: &mut Context<Self>) {
        if let Some(id) = id.filter(|id| {
            self.shown_indices
                .iter()
                .any(|ix| self.entries[*ix].record_id == *id)
        }) {
            self.selection.apply(id, SelectMode::Replace, &[]);
        } else {
            self.selection.clear();
        }
        cx.notify();
    }

    fn select_row(&mut self, id: Uuid, modifiers: Modifiers, order: &[Uuid]) {
        if modifiers.shift && modifiers.secondary() {
            self.selection.add_range(id, order);
        } else {
            let mode = if modifiers.shift {
                SelectMode::Range
            } else if modifiers.secondary() {
                SelectMode::Toggle
            } else {
                SelectMode::Replace
            };
            self.selection.apply(id, mode, order);
        }
    }

    fn copy_selected(&self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.state.read(cx).is_unlocked() || self.selection.is_empty() {
            return;
        }
        let selected: HashSet<_> = self.selection.ids().iter().copied().collect();
        let lines: Vec<_> = self
            .shown()
            .into_iter()
            .filter(|entry| selected.contains(&entry.record_id))
            .map(clipboard_line)
            .collect();
        if !lines.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(lines.join("\n")));
            crate::shell::show_toast(crate::language::label("Copied"), window, cx);
        }
    }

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
        let selection_key = crate::state::selection::SelectionKey::parse(&event.keystroke);
        if let Some(action) = selection_key {
            cx.stop_propagation();
            if !event.is_held {
                let order = self.shown_ids();
                action.apply(&mut self.selection, &order);
                cx.notify();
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
                self.search.update(cx, |input, cx| {
                    input.focus(window, cx);
                    input.select_all(window, cx);
                });
            }
            "a" if modifiers == primary => self.selection.select_all(self.shown_ids()),
            "c" if modifiers == primary && !self.selection.is_empty() => {
                self.copy_selected(window, cx);
            }
            "escape" if !modifiers.modified() && self.cursor().is_some() => {
                self.selection.clear();
            }
            "up" | "down" | "left" | "right" | "home" | "end" | "enter"
                if !modifiers.modified()
                    || (key != "enter" && (modifiers == Modifiers::shift() || additive)) =>
            {
                let order = self.shown_ids();
                if order.is_empty() {
                    return;
                }
                let current = self
                    .cursor()
                    .and_then(|id| order.iter().position(|row| *row == id));
                let target = match key {
                    "home" => Some(0),
                    "end" => Some(order.len() - 1),
                    "enter" => Some(current.unwrap_or(0)),
                    _ => Arrow::from_key(key)
                        .and_then(|arrow| arrow_target(current, order.len(), 1, arrow)),
                };
                let Some(ix) = target else { return };
                self.select_row(order[ix], modifiers, &order);
                self.scroll.scroll_to_item(ix);
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// The recording viewer of the selected entry (UI 11.2): read and
    /// decrypted off the app's thread, then shown in a dialog.
    pub fn open_recording(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.selected_entry().cloned() else {
            return;
        };
        let Some(core) = self.state.read(cx).core().cloned() else {
            return;
        };
        let log_id = entry.record_id;
        let read = cx.background_spawn(async move {
            core.recording_read(log_id).map(|recording| {
                recording.map(|recording| (recording.plain_text(), recording.complete))
            })
        });
        let title = format!(
            "{} · {}",
            entry.title,
            crate::dates::timestamp_text(&entry.started_at)
        );
        cx.spawn_in(window, async move |this, cx| {
            let read = read.await;
            let _ = this.update_in(cx, |screen, window, cx| match read {
                // Locked while it was read: the output never shows over the
                // lock screen (security.md 8; run 8, C5).
                Ok(Some(_)) if !screen.state.read(cx).is_unlocked() => {}
                Ok(Some((text, complete))) => {
                    let state = screen.state.clone();
                    let viewer = cx.new(|cx| {
                        recording::RecordingViewer::new(
                            log_id, title, &text, complete, state, window, cx,
                        )
                    });
                    screen.viewer = Some(viewer.downgrade());
                    recording::open(viewer, window, cx);
                }
                Ok(None) => crate::shell::show_toast(
                    crate::language::label(strings::NOT_RECORDED),
                    window,
                    cx,
                ),
                Err(shellpp_core::error::CoreError::NotFound) => crate::shell::show_toast(
                    crate::language::label(strings::RECORDING_ELSEWHERE),
                    window,
                    cx,
                ),
                Err(error) => {
                    tracing::warn!(code = error.code(), "recording not opened");
                    crate::shell::show_toast(
                        crate::language::label(strings::RECORDING_FAILED),
                        window,
                        cx,
                    );
                }
            });
        })
        .detach();
    }

    /// The viewer opened last, while it is open (tests).
    pub fn viewer(&self) -> Option<Entity<recording::RecordingViewer>> {
        self.viewer.as_ref().and_then(gpui::WeakEntity::upgrade)
    }

    /// The bookmark of an entry (11.1).
    pub fn toggle_saved(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.entries.iter_mut().find(|entry| entry.record_id == id) else {
            return;
        };
        let saved = !entry.saved;
        let Some(core) = self.state.read(cx).core().cloned() else {
            return;
        };
        match core.connection_log_set_saved(id, saved) {
            Ok(()) => {
                entry.saved = saved;
                if self.saved_only {
                    self.refilter(cx);
                }
                // A read started before the bookmark change may still hold
                // the old value. Drop that result and fetch a fresh snapshot.
                if self.loading.take().is_some() {
                    self.stale = false;
                    self.reload(cx);
                }
                cx.notify();
            }
            Err(error) => {
                tracing::warn!(code = error.code(), "log entry bookmark not saved");
                crate::shell::show_toast(crate::language::label(strings::SAVE_FAILED), window, cx);
            }
        }
    }

    // -- Rendering -------------------------------------------------------------------

    fn render_search(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let icon = Icon::new(gpui_kit::component::IconName::Search)
            .small()
            .text_color(cx.theme().muted_foreground);
        h_flex()
            .id("log-search-field")
            .test_support()
            .w_full()
            .flex_none()
            .justify_end()
            .pb(metrics::SPACE_2)
            .map(|bar| {
                crate::hosts::controls::list_search_keys(
                    bar,
                    &self.search,
                    &self.focus,
                    cx,
                    Self::focus_first_match,
                    |this, window, cx| {
                        this.search
                            .update(cx, |input, cx| input.set_value("", window, cx));
                        this.filters_changed(cx);
                        this.focus.focus(window, cx);
                    },
                )
            })
            .child(div().flex_1().min_w_0().max_w(metrics::rpx(360.)).child(
                widgets::text_input_with(
                    Input::new(&self.search).prefix(icon).cleanable(true),
                    &self.search,
                    "log-search",
                    false,
                    window,
                    cx,
                ),
            ))
    }

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let cell = |text: &'static str| {
            div()
                .text_size(metrics::FONT_SIZE_CAPTION)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.muted_foreground)
                .child(text)
        };
        let sort = ControlButton::new("log-sort", ControlKind::Ghost)
            .label(crate::language::label(strings::DATE))
            .trailing_icon(if self.newest_first {
                Lucide::ArrowDown
            } else {
                Lucide::ArrowUp
            })
            .tooltip(if self.newest_first {
                crate::language::label(strings::SORT_NEWEST)
            } else {
                crate::language::label(strings::SORT_OLDEST)
            })
            .height(metrics::rpx(28.))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.toggle_sort(cx);
                this.focus.focus(window, cx);
            }));
        let saved = ControlButton::new("log-saved-filter", ControlKind::Ghost)
            .icon(if self.saved_only {
                Lucide::BookmarkCheck
            } else {
                Lucide::Bookmark
            })
            .tooltip(if self.saved_only {
                crate::language::label(strings::SAVED_ALL)
            } else {
                crate::language::label(strings::SAVED_ONLY)
            })
            .height(metrics::rpx(28.))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.toggle_saved_only(cx);
                this.focus.focus(window, cx);
            }));
        h_flex()
            .id("log-header")
            .test_support()
            .w_full()
            .h(crate::theme::list_height(metrics::HEIGHT_ROW, cx))
            .px(metrics::SPACE_2)
            .gap(metrics::SPACE_3)
            .items_center()
            .border_b_1()
            .border_color(theme.border)
            // The button's own padding: its label lines up with the dates.
            .child(
                h_flex()
                    .flex_none()
                    .w(DATE_COLUMN)
                    .child(div().ml(-metrics::SPACE_3).child(sort)),
            )
            .child(
                cell(crate::language::label(strings::USER))
                    .flex_none()
                    .w(USER_COLUMN),
            )
            .child(
                cell(crate::language::label(strings::HOST))
                    .flex_1()
                    .min_w_0(),
            )
            .child(
                h_flex()
                    .flex_none()
                    .w(SAVED_COLUMN)
                    .justify_center()
                    .child(saved),
            )
    }

    fn render_selection_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .id("log-selection-bar")
            .test_support()
            .w_full()
            .flex_none()
            .gap(metrics::SPACE_2)
            .p(metrics::SPACE_2)
            .border_t_1()
            .border_color(cx.theme().border)
            .child(widgets::caption(
                strings::selected(self.selection.len()),
                cx,
            ))
            .child(div().flex_1())
            .child(
                ControlButton::new("log-copy-selection", ControlKind::Neutral)
                    .icon(Lucide::Copy)
                    .label(crate::language::label(crate::i18n::menu::COPY))
                    .tooltip(strings::copy_hint())
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.copy_selected(window, cx);
                        this.focus.focus(window, cx);
                    })),
            )
            .child(
                ControlButton::new("log-clear-selection", ControlKind::Ghost)
                    .icon(Lucide::X)
                    .tooltip(crate::language::tr(
                        "Clear selection (Esc)",
                        "Снять выделение (Esc)",
                    ))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.select(None, cx);
                        this.focus.focus(window, cx);
                    })),
            )
    }

    fn render_row(
        &self,
        entry: &ConnectionLogView,
        selected: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let tokens = crate::theme::tokens(cx);
        let id = entry.record_id;
        let current = self.cursor() == Some(id);
        let keyboard_cursor =
            current && self.focus.is_focused(window) && window.last_input_was_keyboard();
        let hover = theme.secondary_hover;
        let (date, times) = date_lines(entry);
        let secondary = |text: String| {
            div()
                .truncate()
                .text_size(metrics::FONT_SIZE_CAPTION)
                .text_color(theme.muted_foreground)
                .child(text)
        };
        let protocol = match &entry.username {
            Some(user) => format!("{} · {user}", entry.protocol.to_uppercase()),
            None => entry.protocol.to_uppercase(),
        };
        let os_icon = crate::hosts::layout::os_icon(
            entry
                .os
                .as_ref()
                .map(|os| crate::session_ui::bridge::os_family(os.family)),
        );
        h_flex()
            .id(row_id(id))
            .role(gpui::Role::ListBoxOption)
            .aria_label(format!("{date} {times} · {}", entry.title))
            .aria_selected(selected)
            .when(current, |this| this.aria_active_descendant())
            .test_support()
            .relative()
            .flex_none()
            .w_full()
            .min_h(metrics::rpx(52.))
            .px(metrics::SPACE_2)
            .gap(metrics::SPACE_3)
            .items_center()
            .border_b_1()
            .border_color(theme.border)
            .cursor_pointer()
            .map(|this| {
                if selected {
                    this.bg(tokens.accent_subtle.hsla())
                } else {
                    this.hover(move |style| style.bg(hover))
                }
            })
            .child(
                v_flex()
                    .id(SharedString::from(format!("log-date-{id}")))
                    .flex_none()
                    .w(DATE_COLUMN)
                    .child(div().text_size(metrics::FONT_SIZE_BODY).child(date))
                    .child(secondary(times))
                    .when_some(date_tooltip(entry), |this, utc| {
                        this.tooltip(crate::dates::utc_tooltip(utc))
                    }),
            )
            .child(
                v_flex().flex_none().w(USER_COLUMN).child(
                    div().truncate().text_size(metrics::FONT_SIZE_BODY).child(
                        if entry.this_device {
                            crate::language::label(strings::THIS_DEVICE)
                        } else {
                            crate::language::label(strings::OTHER_DEVICE)
                        },
                    ),
                ),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(metrics::SPACE_2)
                    .items_center()
                    .child(
                        Icon::new(os_icon)
                            .small()
                            .text_color(theme.muted_foreground),
                    )
                    .child(
                        v_flex()
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .text_size(metrics::FONT_SIZE_BODY)
                                    .child(entry.title.clone()),
                            )
                            .child(secondary(protocol)),
                    ),
            )
            .child(
                h_flex().flex_none().w(SAVED_COLUMN).justify_center().child(
                    ControlButton::new(saved_id(id), ControlKind::Ghost)
                        .icon(if entry.saved {
                            Lucide::BookmarkCheck
                        } else {
                            Lucide::Bookmark
                        })
                        .selected(entry.saved)
                        .tooltip(if entry.saved {
                            crate::language::label(strings::UNSAVE)
                        } else {
                            crate::language::label(strings::SAVE)
                        })
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            cx.stop_propagation();
                            this.toggle_saved(id, window, cx)
                        })),
                ),
            )
            .when(keyboard_cursor, |this| {
                this.child(
                    div()
                        .absolute()
                        .inset_0()
                        .border(metrics::FOCUS_RING_WIDTH)
                        .border_color(theme.ring),
                )
            })
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.focus.focus(window, cx);
                let modifiers = event.modifiers();
                if !modifiers.shift && !modifiers.secondary() && this.selected() == Some(id) {
                    this.select(None, cx);
                } else {
                    let order = if modifiers.shift {
                        this.shown_ids()
                    } else {
                        Vec::new()
                    };
                    this.select_row(id, modifiers, &order);
                    // The selection bar may have just shortened the viewport.
                    this.reveal_cursor();
                    cx.notify();
                }
            }))
            .into_any_element()
    }

    fn render_panel(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let entry = self.selected_entry()?.clone();
        let theme = cx.theme();
        let screen = cx.entity().downgrade();
        let header = DetailsHeader::new(crate::language::label(strings::PANEL_TITLE)).on_collapse(
            move |_, window, cx| {
                let _ = screen.update(cx, |screen, cx| {
                    screen.select(None, cx);
                    screen.focus.focus(window, cx);
                });
            },
        );
        let row = |id: &'static str, label: &'static str, value: String| {
            v_flex()
                .id(id)
                .test_support()
                .gap(metrics::SPACE_1)
                .child(widgets::caption(label, cx))
                .child(div().text_size(metrics::FONT_SIZE_BODY).child(value))
        };
        let started = crate::dates::timestamp_text(&entry.started_at);
        let ended = entry.ended_at.as_deref().map_or_else(
            || {
                if entry.is_active() {
                    crate::language::label(strings::NOW).to_owned()
                } else {
                    crate::language::label(strings::UNKNOWN_END).to_owned()
                }
            },
            crate::dates::timestamp_text,
        );
        let block = widgets::block("log-panel-block", None, cx)
            .child(row(
                "log-panel-host",
                crate::language::label(strings::FIELD_HOST),
                entry.title.clone(),
            ))
            .child(row(
                "log-panel-address",
                crate::language::label(strings::FIELD_ADDRESS),
                format!("{}:{}", entry.address, entry.port),
            ))
            .when_some(entry.username.clone(), |this, user| {
                this.child(row(
                    "log-panel-user",
                    crate::language::label(strings::FIELD_USER),
                    user,
                ))
            })
            .child(row(
                "log-panel-protocol",
                crate::language::label(strings::FIELD_PROTOCOL),
                entry.protocol.to_uppercase(),
            ))
            .child(
                row(
                    "log-panel-started",
                    crate::language::label(strings::FIELD_STARTED),
                    started,
                )
                .when_some(
                    crate::dates::timestamp_tooltip(&entry.started_at),
                    |this, utc| this.tooltip(crate::dates::utc_tooltip(utc)),
                ),
            )
            .child(
                row(
                    "log-panel-ended",
                    crate::language::label(strings::FIELD_ENDED),
                    ended,
                )
                .when_some(
                    entry
                        .ended_at
                        .as_deref()
                        .and_then(crate::dates::timestamp_tooltip),
                    |this, utc| this.tooltip(crate::dates::utc_tooltip(utc)),
                ),
            )
            .child(row(
                "log-panel-end",
                crate::language::label(strings::FIELD_END),
                end_text(&entry),
            ))
            .child(row(
                "log-panel-device",
                crate::language::label(strings::FIELD_DEVICE),
                if entry.this_device {
                    crate::language::label(strings::THIS_DEVICE)
                } else {
                    crate::language::label(strings::OTHER_DEVICE)
                }
                .to_owned(),
            ));
        // The recording, when the output was recorded (11.2, D75).
        let recording = if entry.recorded {
            v_flex()
                .id("log-panel-recording")
                .test_support()
                .gap(metrics::SPACE_2)
                .child(widgets::caption(
                    crate::language::label(strings::RECORDED),
                    cx,
                ))
                .child(
                    h_flex().child(
                        crate::hosts::controls::ControlButton::new(
                            "log-open-recording",
                            crate::hosts::controls::ControlKind::Neutral,
                        )
                        .label(crate::language::label(strings::OPEN_RECORDING))
                        .on_click(cx.listener(
                            |this, _: &gpui::ClickEvent, window, cx| {
                                this.open_recording(window, cx)
                            },
                        )),
                    ),
                )
                .into_any_element()
        } else {
            widgets::caption(crate::language::label(strings::NOT_RECORDED), cx).into_any_element()
        };
        // Too narrow for the panel beside the log (175 and 200 %, D100): it
        // covers the log's right, with a shadow.
        let frame = if crate::shell::details::overlays_in(window) {
            let room = window.viewport_size().width / metrics::zoom_of(window)
                - crate::shell::sidebar::WIDTH_COLLAPSED;
            crate::shell::details::over_area(div().id("log-panel"), cx).w(metrics::rems_of(
                crate::shell::details::overlay_width(metrics::at_100(metrics::WIDTH_DETAILS), room),
            ))
        } else {
            div().id("log-panel").w(metrics::WIDTH_DETAILS)
        };
        Some(
            frame
                .test_support()
                .flex_none()
                .h_full()
                .border_l_1()
                .border_color(theme.border)
                .bg(theme.colors.list)
                .child(
                    v_flex().size_full().child(header).child(
                        v_flex()
                            .id("log-panel-body")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .px(metrics::SPACE_4)
                            .pb(metrics::SPACE_4)
                            .gap(metrics::SPACE_3)
                            .child(block)
                            .child(recording),
                    ),
                )
                .into_any_element(),
        )
    }
}

impl Render for LogsScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let selected: HashSet<_> = self.selection.ids().iter().copied().collect();
        let rows: Vec<AnyElement> = self
            .shown()
            .into_iter()
            .map(|entry| self.render_row(entry, selected.contains(&entry.record_id), window, cx))
            .collect();
        let theme = cx.theme();
        let empty = (rows.is_empty() && self.loading.is_none()).then(|| {
            let (title, body) = if self.failed {
                (crate::language::label(strings::LOAD_FAILED), None)
            } else if !self.search.read(cx).value().trim().is_empty() {
                (strings::no_matches(), None)
            } else if self.saved_only && !self.entries.is_empty() {
                (crate::language::label(strings::NO_SAVED), None)
            } else {
                (
                    crate::language::label(strings::EMPTY_TITLE),
                    Some(crate::language::label(strings::EMPTY_BODY)),
                )
            };
            v_flex()
                .id("log-empty")
                .test_support()
                .flex_1()
                .items_center()
                .justify_center()
                .gap(metrics::SPACE_2)
                .child(
                    div()
                        .text_size(metrics::FONT_SIZE_HEADING)
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title),
                )
                .when_some(body, |this, body| {
                    this.child(div().text_color(theme.muted_foreground).child(body))
                })
        });
        let main = v_flex()
            .id("log-main")
            .role(gpui::Role::ListBox)
            .aria_label(crate::language::label(crate::i18n::nav::LOGS))
            .track_focus(&self.focus)
            .when(self.cursor().is_none(), |this| {
                this.focus_ring_visible(cx.theme().colors.list, cx)
            })
            .on_key_down(cx.listener(Self::on_key_down))
            .flex_1()
            .min_w_0()
            .h_full()
            .px(CONTENT_PADDING)
            .pt(metrics::SPACE_4)
            .child(self.render_search(window, cx))
            .child(self.render_header(cx))
            .children(empty)
            .when(!rows.is_empty(), |this| {
                this.child(
                    v_flex()
                        .id("log-rows")
                        .test_support()
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(&self.scroll)
                        .children(rows),
                )
            })
            .when(!self.selection.is_empty(), |this| {
                this.child(self.render_selection_bar(cx))
            });
        h_flex()
            .id("logs-screen")
            .test_support()
            .relative()
            .size_full()
            // A panel over the log (D100) closes with Esc.
            .when(
                self.selected_entry().is_some() && crate::shell::details::overlays_in(window),
                |screen| {
                    screen.on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                        if event.keystroke.key == "escape"
                            && !event.keystroke.modifiers.modified()
                            && !window.has_active_dialog(cx)
                        {
                            cx.stop_propagation();
                            this.select(None, cx);
                            this.focus.focus(window, cx);
                        }
                    }))
                },
            )
            .bg(cx.theme().colors.list)
            .text_color(cx.theme().foreground)
            .child(main)
            .children(self.render_panel(window, cx))
    }
}
