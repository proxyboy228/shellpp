//! The Port Forwarding screen (UI 8; stage 5, D66): the action bar (split
//! New forwarding with Local, Remote and Dynamic in its menu; search), the
//! grid of rule cards, and the rule panel on the right.
//!
//! - A card shows the type letter (L, R, D), the label (the summary when
//!   there is none), the summary line and the status: stopped, starting,
//!   running, reconnecting, or the error in words (a busy port names the
//!   port, UI 8.4).
//! - A click selects the card and opens the rule in the panel: the full
//!   form of 8.4 with Start or Stop and Remove. A double click starts or
//!   stops the rule. Right click: Start/Stop, Edit, Duplicate, Remove.
//!   Duplicate opens a new rule filled from the card ("<label> Copy"); it
//!   is saved only by Create.
//! - New forwarding opens the form of a Local rule; its menu picks the
//!   type. The step-by-step wizard of 8.3 is not built yet (D66): the
//!   form is what "Skip wizard" shows.
//! - Ctrl toggles cards, Shift selects a range and Ctrl+A selects the
//!   filtered grid. Remove confirms the active count, stops the selected
//!   rules and offers a separate Undo for each removal for 5 s.
//!
//! The rules are those of the personal vault (the only vault whose
//! autostart flags count, data-model 11). Statuses live in the session
//! layer's forwarding service; the screen reads them once a second while
//! any rule is started. Nothing here logs addresses or ports.

mod diagram;
mod form;
pub mod strings;
mod view;

#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use gpui::{
    App, AppContext as _, Context, Entity, FocusHandle, Focusable, Modifiers, Pixels, ScrollHandle,
    SharedString, Subscription, Task, Window,
};
use gpui_kit::component::input::{InputEvent, InputState};
use shellpp_core::service::snippets::{ForwardType, ForwardingRuleView};
use shellpp_ssh::forward::ForwardTraffic;
use shellpp_ssh::{ForwardError, RuleStatus};
use uuid::Uuid;

pub use form::{FormMode, RuleForm, Step, steps};

use crate::shell::Toast;
use crate::state::selection::{SelectMode, Selection};
use crate::state::{AppState, AppStateEvent};
use crate::theme::metrics;

/// How often the statuses of started rules are read again.
const POLL_INTERVAL: Duration = Duration::from_secs(1);

/// Stable element id of a rule card.
pub fn card_id(id: Uuid) -> SharedString {
    format!("fwd-card-{id}").into()
}

/// Stable element id of a rule card's sync conflict badge (UI 13.6).
pub fn conflict_badge_id(id: Uuid) -> SharedString {
    format!("fwd-conflict-{id}").into()
}

/// Stable element id of a card's status line.
pub fn status_id(id: Uuid) -> SharedString {
    format!("fwd-status-{id}").into()
}

/// The badge letter of a rule type (UI 8.2).
pub fn type_letter(kind: ForwardType) -> &'static str {
    match kind {
        ForwardType::Local => "L",
        ForwardType::Remote => "R",
        ForwardType::Dynamic => "D",
    }
}

/// The title of a card: the label, else the summary.
pub fn card_title(rule: &ForwardingRuleView) -> String {
    rule.label.clone().unwrap_or_else(|| rule.summary.clone())
}

/// What a card's status indicator shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusTone {
    Stopped,
    Busy,
    Running,
    Error,
}

/// The tone and the words of a rule's status (`None`: not started).
pub fn status_text(status: Option<&RuleStatus>) -> (StatusTone, String) {
    match status {
        None => (
            StatusTone::Stopped,
            crate::language::label(strings::STOPPED).to_owned(),
        ),
        Some(RuleStatus::Starting) => (
            StatusTone::Busy,
            crate::language::label(strings::STARTING).to_owned(),
        ),
        Some(RuleStatus::Running(_)) => (
            StatusTone::Running,
            crate::language::label(strings::RUNNING).to_owned(),
        ),
        Some(RuleStatus::Reconnecting { attempt }) => {
            (StatusTone::Busy, strings::reconnecting(*attempt))
        }
        Some(RuleStatus::Failed(error)) => (StatusTone::Error, forward_error_text(*error)),
        Some(RuleStatus::ConnectFailed(kind)) => (
            StatusTone::Error,
            crate::session_ui::bridge::failure_of(crate::sessions::SessionError::Ssh(*kind))
                .text()
                .to_owned(),
        ),
    }
}

/// Why a rule did not start, in words (UI 8.4: a busy port names the port
/// and asks for another).
pub fn forward_error_text(error: ForwardError) -> String {
    match error {
        ForwardError::PortBusy(port) => strings::port_busy(port),
        ForwardError::PortDenied(port) => strings::port_denied(port),
        ForwardError::AddressUnavailable => {
            crate::language::label(strings::ADDRESS_UNAVAILABLE).to_owned()
        }
        ForwardError::Refused => crate::language::label(strings::REFUSED).to_owned(),
        ForwardError::Disconnected => crate::language::label(strings::DISCONNECTED).to_owned(),
        ForwardError::Timeout => crate::language::label(strings::TIMEOUT).to_owned(),
    }
}

/// Whether a status means the rule is meant to run (Stop applies).
pub fn is_started(status: Option<&RuleStatus>) -> bool {
    matches!(
        status,
        Some(RuleStatus::Starting | RuleStatus::Running(_) | RuleStatus::Reconnecting { .. })
    )
}

/// Whether a rule matches the search text (case-insensitive substring of
/// the label or the summary).
pub fn matches_search(rule: &ForwardingRuleView, text: &str) -> bool {
    let text = text.trim().to_lowercase();
    text.is_empty()
        || rule
            .label
            .iter()
            .chain(std::iter::once(&rule.summary))
            .any(|field| field.to_lowercase().contains(&text))
}

/// A removal that can still be undone.
struct PendingUndo {
    batch: Uuid,
    ids: Vec<Uuid>,
    _expiry: Task<()>,
}

#[derive(Clone, Copy)]
enum RemovalSource {
    Grid,
    Panel,
}

pub struct ForwardingScreen {
    state: Entity<AppState>,
    search: Entity<InputState>,
    /// Every rule of the personal vault, in the core's order (by title).
    items: Vec<ForwardingRuleView>,
    /// Indices of `items` on display.
    shown: Vec<usize>,
    /// Statuses of the started rules, read from the session layer.
    statuses: HashMap<Uuid, RuleStatus>,
    /// The latest sample for each running listener.
    traffic: HashMap<Uuid, ForwardTraffic>,
    /// Why the last start of a rule failed (the rule was stopped then, so
    /// the session layer has no status for it).
    failures: HashMap<Uuid, RuleStatus>,
    /// Rules with a start in flight.
    starting: HashSet<Uuid>,
    /// Stopped or saved while their start was in flight: stopped, or
    /// started again with the saved values, once it ends.
    stop_after: HashSet<Uuid>,
    restart_after: HashSet<Uuid>,
    selection: Selection,
    /// The rule panel: the form of the selected rule or of a new one.
    form: Option<Entity<RuleForm>>,
    /// The chosen width of the panel (UI 1.3: 320-560 px).
    panel_width: Pixels,
    /// The width of the whole screen and of the card grid, measured after
    /// layout; the grid's card columns.
    measured_width: Option<f32>,
    grid_width: Option<f32>,
    columns: usize,
    focus: FocusHandle,
    scroll: ScrollHandle,
    undo: Vec<PendingUndo>,
    poll: Option<Task<()>>,
    /// Screenshots: the statuses on screen are set by hand, not read.
    frozen: bool,
    _subscriptions: Vec<Subscription>,
    /// The duplicates-from-sync hint (UI 13.7).
    duplicates_hint: Entity<crate::sync_ui::duplicates::DuplicatesHint>,
}

impl std::fmt::Debug for ForwardingScreen {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ForwardingScreen")
            .field("items", &self.items.len())
            .field("shown", &self.shown.len())
            .finish_non_exhaustive()
    }
}

impl Focusable for ForwardingScreen {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ForwardingScreen {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(crate::language::label(strings::SEARCH_PLACEHOLDER))
        });
        let search_subscription = cx.subscribe_in(
            &search,
            window,
            |this: &mut Self, _, event: &InputEvent, _, cx| match event {
                InputEvent::Change => this.refilter(cx),
                InputEvent::PressEnter { .. } | InputEvent::Focus | InputEvent::Blur => cx.notify(),
            },
        );
        let state_subscription =
            cx.subscribe(&state, |this: &mut Self, _, event, cx| match event {
                AppStateEvent::RecordsChanged | AppStateEvent::LockChanged(_) => this.reload(cx),
                AppStateEvent::SelectionChanged
                | AppStateEvent::LocationChanged(_)
                | AppStateEvent::AutoLockDue => {}
            });
        let duplicates_hint = cx.new(|cx| {
            crate::sync_ui::duplicates::DuplicatesHint::new(
                state.clone(),
                "fwd-duplicates",
                crate::sync_ui::duplicates::FORWARDING,
                view::CONTENT_PADDING,
                cx,
            )
        });
        let mut screen = Self {
            state,
            search,
            items: Vec::new(),
            shown: Vec::new(),
            statuses: HashMap::new(),
            traffic: HashMap::new(),
            failures: HashMap::new(),
            starting: HashSet::new(),
            stop_after: HashSet::new(),
            restart_after: HashSet::new(),
            selection: Selection::default(),
            form: None,
            panel_width: metrics::at_100(metrics::WIDTH_DETAILS),
            measured_width: None,
            grid_width: None,
            columns: 1,
            focus: cx.focus_handle().tab_stop(true),
            scroll: ScrollHandle::new(),
            undo: Vec::new(),
            poll: None,
            frozen: false,
            duplicates_hint,
            _subscriptions: vec![search_subscription, state_subscription],
        };
        screen.reload(cx);
        screen
    }

    // -- Reading -----------------------------------------------------------------

    pub fn items(&self) -> &[ForwardingRuleView] {
        &self.items
    }

    /// The record ids on display, in display order.
    pub fn shown_ids(&self) -> Vec<Uuid> {
        self.shown
            .iter()
            .map(|index| self.items[*index].record.record_id)
            .collect()
    }

    pub fn rule(&self, id: Uuid) -> Option<&ForwardingRuleView> {
        self.items.iter().find(|rule| rule.record.record_id == id)
    }

    pub fn selected(&self) -> Option<Uuid> {
        self.selection.single()
    }

    pub fn selected_ids(&self) -> &[Uuid] {
        self.selection.ids()
    }

    pub fn form(&self) -> Option<&Entity<RuleForm>> {
        self.form.as_ref()
    }

    /// The status on screen: the session layer's, else why the last start
    /// failed.
    pub fn status(&self, id: Uuid) -> Option<&RuleStatus> {
        if self.is_starting(id) && !self.stop_after.contains(&id) {
            return Some(&RuleStatus::Starting);
        }
        self.statuses.get(&id).or_else(|| self.failures.get(&id))
    }

    fn traffic(&self, id: Uuid) -> Option<ForwardTraffic> {
        match self.status(id) {
            Some(RuleStatus::Running(_)) => self.traffic.get(&id).copied(),
            _ => None,
        }
    }

    /// Whether a start of the rule is in flight.
    pub fn is_starting(&self, id: Uuid) -> bool {
        self.starting.contains(&id)
    }

    /// Whether the rule runs or is on its way (Stop applies).
    pub fn is_running(&self, id: Uuid) -> bool {
        self.starting.contains(&id) || is_started(self.statuses.get(&id))
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    /// The chosen panel width while the panel is open: the shell collapses
    /// its sidebar by it (UI 1.2).
    pub fn open_panel_width(&self) -> Option<Pixels> {
        self.form.as_ref().map(|_| self.panel_width)
    }

    /// Sets the panel width (clamped to 320-560 px).
    pub fn set_panel_width(&mut self, width: Pixels, cx: &mut Context<Self>) {
        let width = crate::shell::details::clamp_width(width);
        if width != self.panel_width {
            self.panel_width = width;
            cx.notify();
        }
    }

    // -- Loading -------------------------------------------------------------------

    /// Reads the rules of the personal vault again (none while locked).
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.refresh_rules(cx);
    }

    fn refresh_rules(&mut self, cx: &mut Context<Self>) -> bool {
        let state = self.state.read(cx);
        if !state.is_unlocked() {
            // A lock always drops drafts and undo history. An unsuccessful
            // read while unlocked leaves both intact.
            self.items.clear();
            self.statuses.clear();
            self.traffic.clear();
            self.failures.clear();
            self.poll = None;
            self.selection.clear();
            self.form = None;
            self.undo.clear();
            self.refilter(cx);
            return false;
        }
        let Some(core) = state.core() else {
            return false;
        };
        self.items = match core.forwarding_rules_personal() {
            Ok(items) => items,
            Err(error) => {
                // A failed read is not evidence that the rule disappeared.
                tracing::warn!(code = error.code(), "forwarding rules could not be loaded");
                return false;
            }
        };
        if let Some(form) = &self.form
            && let FormMode::Edit(id) = form.read(cx).mode()
            && self.rule(id).is_none()
        {
            if form.read(cx).is_dirty(cx) {
                form.update(cx, |form, cx| form.recover_as_new(cx));
            } else {
                self.form = None;
            }
        }
        self.read_statuses(cx);
        self.refilter(cx);
        true
    }

    fn refilter(&mut self, cx: &mut Context<Self>) {
        let text = self.search.read(cx).value().to_string();
        self.shown = (0..self.items.len())
            .filter(|&index| matches_search(&self.items[index], &text))
            .collect();
        if !self.selection.is_empty() || self.selection.cursor().is_some() {
            let visible: HashSet<_> = self.shown_ids().into_iter().collect();
            self.selection.retain(|id| visible.contains(id));
            // A filtered-out card is never a grid target. Keep a draft in
            // the editor until the user saves it or explicitly discards it.
            if let Some(form) = &self.form
                && let FormMode::Edit(id) = form.read(cx).mode()
                && !visible.contains(&id)
                && !form.read(cx).is_dirty(cx)
            {
                self.form = None;
            }
        }
        cx.notify();
    }

    /// Reads the statuses of the rules from the session layer; returns
    /// whether any changed.
    fn read_statuses(&mut self, cx: &App) -> bool {
        if self.frozen {
            return false;
        }
        let Some(manager) = crate::sessions::ui::manager(cx) else {
            return false;
        };
        let statuses: HashMap<Uuid, RuleStatus> = self
            .items
            .iter()
            .filter_map(|rule| {
                let id = rule.record.record_id;
                manager.forward_status(id).map(|status| (id, status))
            })
            .collect();
        let mut traffic = HashMap::new();
        for (&id, status) in &statuses {
            if matches!(status, RuleStatus::Running(_)) {
                // Starting or stopping a sibling rule can skip a sample.
                // Retain it only while this listener is still running.
                if let Some(sample) = manager.forward_traffic(id) {
                    traffic.insert(id, sample);
                } else if self.statuses.get(&id) == Some(status)
                    && let Some(&sample) = self.traffic.get(&id)
                {
                    traffic.insert(id, sample);
                }
            }
        }
        let changed = statuses != self.statuses || traffic != self.traffic;
        self.statuses = statuses;
        self.traffic = traffic;
        changed
    }

    /// Reads the statuses once a second while any rule is started or a
    /// start is in flight. Each render reads them too, so rules that
    /// autostart elsewhere show up when the screen is shown.
    fn poll_if_needed(&mut self, cx: &mut Context<Self>) {
        if self.frozen {
            return;
        }
        let needed =
            !self.starting.is_empty() || self.statuses.values().any(|s| is_started(Some(s)));
        if !needed || self.poll.is_some() {
            return;
        }
        self.poll = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL_INTERVAL).await;
                let more = this.update(cx, |screen, cx| {
                    if screen.read_statuses(cx) {
                        cx.notify();
                    }
                    !screen.starting.is_empty()
                        || screen.statuses.values().any(|s| is_started(Some(s)))
                });
                if !matches!(more, Ok(true)) {
                    break;
                }
            }
            let _ = this.update(cx, |screen, _| screen.poll = None);
        }));
    }

    /// Shows `statuses` on the cards and stops reading the session layer's
    /// (the screenshot run: nothing connects).
    pub fn show_statuses(&mut self, statuses: Vec<(Uuid, RuleStatus)>, cx: &mut Context<Self>) {
        self.frozen = true;
        self.poll = None;
        self.statuses = statuses.into_iter().collect();
        self.traffic.clear();
        cx.notify();
    }

    // -- Commands --------------------------------------------------------------------

    pub(crate) fn dirty_form(&self, cx: &App) -> bool {
        self.form
            .as_ref()
            .is_some_and(|form| form.read(cx).is_dirty(cx))
    }

    /// Never replace a partially filled form just because the user moved
    /// the grid cursor. A cancelled change leaves both selection and form intact.
    fn leave_then(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        if !self.dirty_form(cx) {
            then(self, window, cx);
            return;
        }
        let screen = cx.weak_entity();
        let original = self.form.as_ref().map(|form| form.entity_id());
        view::confirm_discard(window, cx, move |window, cx| {
            let _ = screen.update(cx, |screen, cx| {
                if screen.state.read(cx).is_unlocked()
                    && screen.form.as_ref().map(|form| form.entity_id()) == original
                {
                    then(screen, window, cx);
                }
            });
        });
    }

    /// Selects a card and opens its rule in the panel (`None` closes it).
    pub fn select(&mut self, id: Option<Uuid>, window: &mut Window, cx: &mut Context<Self>) {
        let mut selection = Selection::default();
        if let Some(id) = id.filter(|id| self.rule(*id).is_some()) {
            selection.apply(id, SelectMode::Replace, &[]);
        }
        self.select_cards(selection, window, cx);
    }

    fn select_card(
        &mut self,
        id: Uuid,
        modifiers: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !modifiers.shift && !modifiers.secondary() {
            self.select(Some(id), window, cx);
            return;
        }
        let mut selection = self.selection.clone();
        if modifiers.shift {
            let order = self.shown_ids();
            if modifiers.secondary() {
                selection.add_range(id, &order);
            } else {
                selection.apply(id, SelectMode::Range, &order);
            }
        } else {
            selection.apply(id, SelectMode::Toggle, &[]);
        }
        self.select_cards(selection, window, cx);
    }

    fn select_cards(&mut self, selection: Selection, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = selection.single() {
            // Edit on a filtered-out panel must leave its draft alone,
            // without making the hidden rule a target for grid commands.
            if self.visible_index(id).is_none() {
                return;
            }
            if self
                .form
                .as_ref()
                .is_some_and(|form| form.read(cx).mode() == FormMode::Edit(id))
            {
                self.selection = selection;
                self.reveal_cursor();
                cx.notify();
                return;
            }
        }
        self.leave_then(window, cx, move |screen, window, cx| {
            screen.open_selection(selection, window, cx);
        });
    }

    fn visible_index(&self, id: Uuid) -> Option<usize> {
        self.shown
            .iter()
            .position(|&i| self.items[i].record.record_id == id)
    }

    fn reveal_cursor(&self) {
        if let Some(index) = self
            .selection
            .cursor()
            .and_then(|id| self.visible_index(id))
        {
            self.scroll.scroll_to_item(index);
        }
    }

    fn open_selection(
        &mut self,
        mut selection: Selection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A refresh may have changed the list while the discard prompt was open.
        let visible: HashSet<_> = self.shown_ids().into_iter().collect();
        selection.retain(|id| visible.contains(id));
        self.selection = selection;
        self.form = self
            .selected()
            .and_then(|id| self.rule(id).cloned())
            .map(|rule| {
                let state = self.state.clone();
                cx.new(|cx| RuleForm::edit(&rule, state, window, cx))
            });
        self.reveal_cursor();
        cx.notify();
    }

    pub fn close_panel(&mut self, cx: &mut Context<Self>) {
        self.selection.clear();
        self.form = None;
        cx.notify();
    }

    /// New forwarding (8.1): the wizard of a new rule (8.3).
    pub fn new_wizard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_then(window, cx, |screen, window, cx| {
            screen.selection.clear();
            let state = screen.state.clone();
            screen.form = Some(cx.new(|cx| RuleForm::wizard(state, window, cx)));
            cx.notify();
        });
    }

    /// Opens the form of a new rule of `kind` (the menu of New forwarding:
    /// without the wizard).
    pub fn new_rule(&mut self, kind: ForwardType, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_then(window, cx, move |screen, window, cx| {
            screen.selection.clear();
            let state = screen.state.clone();
            screen.form = Some(cx.new(|cx| RuleForm::new(kind, state, window, cx)));
            cx.notify();
        });
    }

    /// Duplicate: a new rule filled from `id`, labelled "<title> Copy".
    pub fn duplicate(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_then(window, cx, move |screen, window, cx| {
            let Some(rule) = screen.rule(id).cloned() else {
                return;
            };
            screen.selection.clear();
            let state = screen.state.clone();
            screen.form = Some(cx.new(|cx| RuleForm::copy_of(&rule, state, window, cx)));
            cx.notify();
        });
    }

    /// Double click and the menu: starts a stopped rule, stops a started one.
    pub fn toggle(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_running(id) {
            self.stop(id, cx);
        } else {
            self.start(id, window, cx);
        }
    }

    /// Starts a rule on its host's connection; a failure is shown on the
    /// card (and in a toast: the card may be out of view). A rule that
    /// fails is stopped, so it does not come up later on its own (a retry
    /// of its host's connection would bring it up).
    pub fn start(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rule) = self.rule(id).cloned() else {
            return;
        };
        let Some(manager) = crate::sessions::ui::manager(cx) else {
            return;
        };
        if !self.starting.insert(id) {
            return;
        }
        self.failures.remove(&id);
        self.stop_after.remove(&id);
        let started = manager.forward_start(&rule);
        self.statuses.insert(id, RuleStatus::Starting);
        self.traffic.remove(&id);
        self.poll_if_needed(cx);
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let status = started.await;
            let _ = this.update_in(cx, |screen, window, cx| {
                screen.started(id, status, window, cx)
            });
        })
        .detach();
    }

    fn started(
        &mut self,
        id: Uuid,
        status: RuleStatus,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.starting.remove(&id);
        tracing::info!(
            running = matches!(status, RuleStatus::Running(_)),
            "forwarding rule started"
        );
        // Stopped or removed meanwhile: down it goes.
        let stop = self.stop_after.remove(&id) || self.rule(id).is_none();
        let failed = matches!(status, RuleStatus::Failed(_) | RuleStatus::ConnectFailed(_));
        if (stop || failed)
            && let Some(manager) = crate::sessions::ui::manager(cx)
        {
            // The work runs on the session layer's runtime.
            drop(manager.forward_stop(id));
        }
        if failed && !stop {
            let cancelled =
                status == RuleStatus::ConnectFailed(shellpp_ssh::FailureKind::Cancelled);
            if !cancelled && let (StatusTone::Error, text) = status_text(Some(&status)) {
                crate::shell::show_toast(text, window, cx);
            }
            self.failures.insert(id, status);
        }
        self.statuses.remove(&id);
        self.read_statuses(cx);
        if self.restart_after.remove(&id) && !stop {
            self.restart(id, window, cx);
        }
        self.poll_if_needed(cx);
        cx.notify();
    }

    /// Stops a rule (its host's connection closes with its last rule). A
    /// start in flight is stopped too, and again once it ends.
    pub fn stop(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let Some(manager) = crate::sessions::ui::manager(cx) else {
            return;
        };
        if self.starting.contains(&id) {
            self.stop_after.insert(id);
        }
        self.restart_after.remove(&id);
        self.failures.remove(&id);
        let stopped = manager.forward_stop(id);
        cx.notify();
        cx.spawn(async move |this, cx| {
            stopped.await;
            let _ = this.update(cx, |screen, cx| {
                screen.statuses.remove(&id);
                screen.read_statuses(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// The panel always acts on its one rule, even when filtered off the grid.
    pub fn confirm_remove(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_removal(RemovalSource::Panel, vec![id], window, cx);
    }

    fn confirm_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_removal(
            RemovalSource::Grid,
            self.selected_ids().to_vec(),
            window,
            cx,
        );
    }

    fn removal_matches(&self, source: RemovalSource, ids: &[Uuid], cx: &App) -> bool {
        match source {
            RemovalSource::Grid => self.selected_ids() == ids,
            RemovalSource::Panel => self.form.as_ref().is_some_and(
                |form| matches!(form.read(cx).mode(), FormMode::Edit(id) if ids == [id]),
            ),
        }
    }

    fn confirm_removal(
        &mut self,
        source: RemovalSource,
        ids: Vec<Uuid>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.removal_matches(source, &ids, cx) {
            return;
        }
        let targets: HashSet<_> = ids.iter().copied().collect();
        let reviewed: Vec<_> = self
            .items
            .iter()
            .filter(|rule| targets.contains(&rule.record.record_id))
            .cloned()
            .collect();
        if reviewed.len() != ids.len() {
            return;
        }
        self.read_statuses(cx);
        let active: HashSet<_> = ids
            .iter()
            .copied()
            .filter(|id| self.is_running(*id))
            .collect();
        let mut body = match ids.as_slice() {
            [] => return,
            [id] => {
                let Some(rule) = self.rule(*id) else { return };
                strings::remove_body(&card_title(rule), !active.is_empty())
            }
            _ => strings::remove_many_body(ids.len(), active.len()),
        };
        if self.form.as_ref().is_some_and(|form| {
            matches!(form.read(cx).mode(), FormMode::Edit(id) if ids.contains(&id))
                && form.read(cx).is_dirty(cx)
        }) {
            body.push_str(crate::language::tr(
                " Unsaved changes will be lost.",
                " Несохранённые изменения будут потеряны.",
            ));
        }
        let vault = self.state.read(cx).vault_id();
        let screen = cx.entity().downgrade();
        view::open_remove_confirmation(ids.len(), body, window, cx, move |window, cx| {
            let _ = screen.update(cx, |screen, cx| {
                let state = screen.state.read(cx);
                if !state.is_unlocked() || state.vault_id() != vault {
                    return;
                }
                // A sync can edit a rule without changing its id. Compare
                // the fresh values in the core's deterministic title/id order.
                if !screen.refresh_rules(cx) {
                    crate::shell::show_toast(
                        crate::language::tr(
                            "Couldn't check the rules. Nothing was removed.",
                            "Не удалось проверить правила. Ничего не удалено.",
                        ),
                        window,
                        cx,
                    );
                    return;
                }
                if !screen.removal_matches(source, &ids, cx)
                    || !screen
                        .items
                        .iter()
                        .filter(|rule| targets.contains(&rule.record.record_id))
                        .eq(reviewed.iter())
                    || ids
                        .iter()
                        .any(|id| screen.is_running(*id) != active.contains(id))
                {
                    crate::shell::show_toast(
                        crate::language::tr(
                            "Rules changed. Review the selection and try again.",
                            "Правила изменились. Проверьте выбор и повторите удаление.",
                        ),
                        window,
                        cx,
                    );
                    return;
                }
                screen.remove_rules(ids.clone(), window, cx);
            });
        });
    }

    /// Removes a rule now (after the confirmation) and shows the Undo toast.
    pub fn remove(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        if self.rule(id).is_some() {
            self.remove_rules(vec![id], window, cx);
        }
    }

    fn remove_rules(&mut self, ids: Vec<Uuid>, window: &mut Window, cx: &mut Context<Self>) {
        let count = ids.len();
        let removed = match self
            .state
            .update(cx, |state, cx| state.delete_records(ids, cx))
        {
            Ok(result) if !result.deleted.is_empty() => result.deleted,
            Ok(_) => {
                self.reload(cx);
                return;
            }
            Err(error) => {
                tracing::warn!(code = error.code(), "forwarding rules not removed");
                crate::shell::show_toast(strings::remove_failed(count), window, cx);
                return;
            }
        };
        // A failed deletion must leave live listeners alone. Stop only the
        // committed set, including rules with a start still in flight.
        if let Some(form) = &self.form
            && let FormMode::Edit(id) = form.read(cx).mode()
            && removed.contains(&id)
        {
            // This local deletion explicitly confirmed discarding the draft.
            self.form = None;
        }
        for &id in &removed {
            self.stop(id, cx);
            self.failures.remove(&id);
            self.statuses.remove(&id);
            self.traffic.remove(&id);
        }
        let message = strings::removed(removed.len());
        let batch = Uuid::new_v4();
        let expiry = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(crate::state::undo::UNDO_WINDOW)
                .await;
            let _ = this.update(cx, |screen, _| {
                screen.undo.retain(|undo| undo.batch != batch);
            });
        });
        self.undo.push(PendingUndo {
            batch,
            ids: removed,
            _expiry: expiry,
        });
        self.reload(cx);
        self.focus.focus(window, cx);
        let screen = cx.entity().downgrade();
        crate::shell::show_toast(
            Toast::new(message).action_with_id(
                "toast-undo",
                crate::language::label(crate::i18n::notifications::UNDO),
                move |window, cx| {
                    let _ = screen.update(cx, |screen, cx| screen.undo_batch(batch, window, cx));
                },
            ),
            window,
            cx,
        );
    }

    /// Undo the last removal. A toast always targets its own group.
    pub fn undo_remove(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(undo) = self.undo.last() {
            self.undo_batch(undo.batch, window, cx);
        } else {
            crate::shell::show_toast(crate::language::label(strings::UNDO_FAILED), window, cx);
        }
    }

    fn undo_batch(&mut self, batch: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.undo.iter().position(|undo| undo.batch == batch) else {
            crate::shell::show_toast(crate::language::label(strings::UNDO_FAILED), window, cx);
            return;
        };
        let undo = self.undo.remove(index);
        let count = undo.ids.len();
        let restored = self
            .state
            .update(cx, |state, cx| state.restore_records(undo.ids, cx));
        if let Err(error) = restored {
            tracing::warn!(code = error.code(), "undo of rule removal failed");
            crate::shell::show_toast(strings::undo_failed(count), window, cx);
        }
        self.reload(cx);
    }

    /// Saves the form (Create, Create and start, Save). A rule that runs
    /// starts again with the saved values.
    pub fn save(&mut self, start: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.form.clone() else {
            return;
        };
        let (core, vault_id) = {
            let state = self.state.read(cx);
            (state.core().cloned(), state.vault_id())
        };
        let (Some(core), Some(vault_id)) = (core, vault_id) else {
            return;
        };
        let data = match form.read(cx).data(cx) {
            Ok(data) => data,
            Err(errors) => {
                form.update(cx, |form, cx| form.set_errors(errors, cx));
                return;
            }
        };
        let record_id = match form.read(cx).mode() {
            FormMode::Edit(id) => Some(id),
            FormMode::New => None,
        };
        let input = shellpp_core::service::snippets::RecordInput {
            vault_id,
            record_id,
            data,
        };
        match core.forwarding_rule_save(input) {
            Ok(view) => {
                let id = view.record.record_id;
                tracing::info!(created = record_id.is_none(), "forwarding rule saved");
                // The session layer's status: the rule may have autostarted.
                let was_started = is_started(
                    crate::sessions::ui::manager(cx)
                        .and_then(|manager| manager.forward_status(id))
                        .as_ref(),
                );
                let in_flight = self.starting.contains(&id);
                self.reload(cx);
                let mut selection = Selection::default();
                selection.apply(id, SelectMode::Replace, &[]);
                self.open_selection(selection, window, cx);
                if in_flight {
                    self.restart_after.insert(id);
                } else if was_started {
                    self.restart(id, window, cx);
                } else if start {
                    self.start(id, window, cx);
                }
            }
            Err(shellpp_core::error::CoreError::Validation(fields)) => {
                form.update(cx, |form, cx| form.set_core_errors(&fields, cx));
            }
            Err(error) => {
                tracing::warn!(code = error.code(), "forwarding rule not saved");
                crate::shell::show_toast(crate::language::label(strings::SAVE_FAILED), window, cx);
            }
        }
    }

    /// Stops and starts a rule again (its saved values changed).
    fn restart(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let Some(manager) = crate::sessions::ui::manager(cx) else {
            return;
        };
        let stopped = manager.forward_stop(id);
        cx.spawn_in(window, async move |this, cx| {
            stopped.await;
            let _ = this.update_in(cx, |screen, window, cx| {
                screen.statuses.remove(&id);
                screen.start(id, window, cx);
            });
        })
        .detach();
    }
}
