//! The Snippets screen (UI 9; stage 5, D66): the action bar (split New
//! snippet with New snippet package in its menu; search), packages at the
//! top and snippet cards below, and the snippet panel on the right.
//!
//! - Packages are folders: a click opens one (its snippets only, with the
//!   way back above them); its menu has Open, Rename and Remove (its
//!   snippets stay, outside any package). A search looks through every
//!   package.
//! - A snippet card shows the label, else the first line of the script,
//!   and its targets. A click opens the snippet in the panel, a double click
//!   runs it on its targets; the menu has Run, Edit and Remove (with Undo).
//!   Ctrl and Shift select multiple snippets in display order. Packages
//!   remain navigation targets and are never part of a bulk removal.
//! - The panel (9.3): description, package, tags, the script in a
//!   monospaced multi-line field and the targets with Add targets; Run is
//!   pinned at the bottom with Save (Create for a new snippet). It saves
//!   only on Save (UI 1.3's exception): leaving it with changes not saved
//!   asks Save, Discard changes or Stay, and Run asks Save and run (D68).
//! - Run (9.4, [`run`]): the values of the script's `{{name}}` variables
//!   first, then the hosts to confirm when there are two or more, then the
//!   results table: status, exit code and the output on click, per host.
//!
//! Snippets of the open vault (the personal one in local mode). Nothing
//! here logs scripts, their output or host names.

mod form;
pub mod generate;
pub mod history;
mod run;
pub mod shell_highlight;
pub mod strings;
mod view;

#[cfg(test)]
mod tests;

use gpui::{
    App, AppContext as _, Context, Entity, FocusHandle, Focusable, Pixels, SharedString,
    Subscription, Task, Window,
};
use gpui_kit::component::input::{InputEvent, InputState};
use shellpp_core::service::snippets::{RecordInput, SnippetPackageView, SnippetView};
use uuid::Uuid;

pub use form::{FormMode, SnippetForm};
pub use history::ShellHistory;
pub use run::{RunResults, RunRow, RunState, ask_script_values, ask_values};

use crate::shell::Toast;
use crate::state::{AppState, AppStateEvent, SelectMode, Selection};
use crate::sync_ui::duplicates::DuplicatesHint;
use crate::theme::metrics;

/// Stable element id of a snippet card.
pub fn card_id(id: Uuid) -> SharedString {
    format!("snippet-card-{id}").into()
}

/// Stable element id of a package card.
pub fn package_id(id: Uuid) -> SharedString {
    format!("snippet-package-{id}").into()
}

/// Stable element id of a snippet card's sync conflict badge (UI 13.6).
pub fn conflict_badge_id(id: Uuid) -> SharedString {
    format!("snippet-conflict-{id}").into()
}

/// Stable element id of a package card's sync conflict badge (UI 13.6).
pub fn package_conflict_badge_id(id: Uuid) -> SharedString {
    format!("package-conflict-{id}").into()
}

/// The title of a card: the label, else the first line of the script.
pub fn card_title(snippet: &SnippetView) -> String {
    if let Some(label) = &snippet.label {
        return label.clone();
    }
    snippet
        .script
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map_or_else(
            || crate::language::label(strings::UNTITLED).to_owned(),
            str::to_owned,
        )
}

/// Whether a snippet matches the search text (case-insensitive substring of
/// the label, the script or a tag).
pub fn matches_search(snippet: &SnippetView, text: &str) -> bool {
    let text = text.trim().to_lowercase();
    if text == "is:favorite" {
        return snippet
            .tags
            .iter()
            .any(|tag| tag.eq_ignore_ascii_case("Favorite"));
    }
    if let Some(tag) = text.strip_prefix("tag:") {
        return snippet.tags.iter().any(|t| t.to_lowercase() == tag);
    }
    text.is_empty()
        || snippet
            .label
            .iter()
            .chain(std::iter::once(&snippet.script))
            .chain(snippet.tags.iter())
            .any(|field| field.to_lowercase().contains(&text))
}

/// A removal that can still be undone.
struct PendingUndo {
    batch: Uuid,
    ids: Vec<Uuid>,
    _expiry: Task<()>,
}

pub struct SnippetsScreen {
    state: Entity<AppState>,
    search: Entity<InputState>,
    snippets: Vec<SnippetView>,
    packages: Vec<SnippetPackageView>,
    /// The package open (`None`: the top level).
    package: Option<Uuid>,
    /// Indices of `snippets` and `packages` on display.
    shown: Vec<usize>,
    shown_packages: Vec<usize>,
    /// The open editor can outlive a filter change. Delete in the grid
    /// acts on its own selection, which only includes visible cards.
    selected: Option<Uuid>,
    selection: Selection,
    /// The folder card the arrow keys stand on (Enter opens it).
    package_cursor: Option<Uuid>,
    form: Option<Entity<SnippetForm>>,
    panel_width: Pixels,
    measured_width: Option<f32>,
    grid_width: Option<f32>,
    grid_scroll: gpui::ScrollHandle,
    columns: usize,
    focus: FocusHandle,
    undo: Vec<PendingUndo>,
    /// The results of the last run, while its dialog is open.
    results: Option<Entity<RunResults>>,
    /// Shell History, while it is shown instead of the snippets.
    history: Option<Entity<ShellHistory>>,
    /// "2 snippets may be duplicates" with Review (UI 13.7).
    duplicates_hint: Entity<DuplicatesHint>,
    _subscriptions: Vec<Subscription>,
}

impl std::fmt::Debug for SnippetsScreen {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SnippetsScreen")
            .field("snippets", &self.snippets.len())
            .field("packages", &self.packages.len())
            .finish_non_exhaustive()
    }
}

impl Focusable for SnippetsScreen {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl SnippetsScreen {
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
                AppStateEvent::RecordsChanged => this.reload(cx),
                AppStateEvent::LockChanged(_) => {
                    this.undo.clear();
                    if !this.state.read(cx).is_unlocked() {
                        this.form = None;
                        this.selected = None;
                        this.selection.clear();
                        this.results = None;
                        this.history = None;
                    }
                    this.reload(cx);
                }
                AppStateEvent::SelectionChanged
                | AppStateEvent::LocationChanged(_)
                | AppStateEvent::AutoLockDue => {}
            });
        let duplicates_hint = cx.new(|cx| {
            DuplicatesHint::new(
                state.clone(),
                "snippet-duplicates",
                crate::sync_ui::duplicates::SNIPPETS,
                view::CONTENT_PADDING,
                cx,
            )
        });
        let mut screen = Self {
            state,
            search,
            snippets: Vec::new(),
            packages: Vec::new(),
            package: None,
            shown: Vec::new(),
            shown_packages: Vec::new(),
            selected: None,
            selection: Selection::default(),
            package_cursor: None,
            form: None,
            panel_width: metrics::at_100(metrics::WIDTH_DETAILS),
            measured_width: None,
            grid_width: None,
            grid_scroll: gpui::ScrollHandle::new(),
            columns: 1,
            focus: cx.focus_handle().tab_stop(true),
            undo: Vec::new(),
            results: None,
            history: None,
            duplicates_hint,
            _subscriptions: vec![search_subscription, state_subscription],
        };
        screen.reload(cx);
        screen
    }

    // -- Reading -----------------------------------------------------------------

    pub fn snippets(&self) -> &[SnippetView] {
        &self.snippets
    }

    pub fn packages(&self) -> &[SnippetPackageView] {
        &self.packages
    }

    pub fn snippet(&self, id: Uuid) -> Option<&SnippetView> {
        self.snippets
            .iter()
            .find(|snippet| snippet.record.record_id == id)
    }

    pub fn package_view(&self, id: Uuid) -> Option<&SnippetPackageView> {
        self.packages
            .iter()
            .find(|package| package.record.record_id == id)
    }

    /// The snippet ids on display, in display order.
    pub fn shown_ids(&self) -> Vec<Uuid> {
        self.shown
            .iter()
            .map(|index| self.snippets[*index].record.record_id)
            .collect()
    }

    /// The package ids on display.
    pub fn shown_package_ids(&self) -> Vec<Uuid> {
        self.shown_packages
            .iter()
            .map(|index| self.packages[*index].record.record_id)
            .collect()
    }

    pub fn open_package(&self) -> Option<Uuid> {
        self.package
    }

    pub fn selected(&self) -> Option<Uuid> {
        self.selected
    }

    pub fn form(&self) -> Option<&Entity<SnippetForm>> {
        self.form.as_ref()
    }

    pub fn results(&self) -> Option<&Entity<RunResults>> {
        self.results.as_ref()
    }

    pub fn history(&self) -> Option<&Entity<ShellHistory>> {
        self.history.as_ref()
    }

    /// Whether the panel holds changes that are not saved (D68).
    pub fn has_unsaved_changes(&self, cx: &App) -> bool {
        self.form
            .as_ref()
            .is_some_and(|form| form.read(cx).is_dirty(cx))
    }

    /// The saved title of the snippet in the panel (`None`: a new one).
    fn form_title(&self, cx: &App) -> Option<String> {
        match self.form.as_ref()?.read(cx).mode() {
            FormMode::Edit(id) => self.snippet(id).map(card_title),
            FormMode::New => None,
        }
    }

    /// Shows Shell History instead of the snippets (9.1), or the snippets
    /// again.
    pub fn show_history(&mut self, show: bool, window: &mut Window, cx: &mut Context<Self>) {
        if show == self.history.is_some() {
            return;
        }
        self.selection.clear();
        self.package_cursor = None;
        self.history = show.then(|| {
            let state = self.state.clone();
            let screen = cx.entity().downgrade();
            cx.new(|cx| ShellHistory::new(state, screen, window, cx))
        });
        cx.notify();
    }

    /// Save as snippet (Shell History): a new snippet with `command` as
    /// its script, targeting `host`.
    pub fn new_snippet_from(
        &mut self,
        command: &str,
        host: Option<Uuid>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let command = command.to_owned();
        self.leave_then(window, cx, move |screen, window, cx| {
            screen.close_panel(cx);
            let state = screen.state.clone();
            let host = host.filter(|id| screen.state.read(cx).host(*id).is_some());
            screen.form =
                Some(cx.new(|cx| SnippetForm::from_command(&command, host, state, window, cx)));
            cx.notify();
        });
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    /// The snippets of a package.
    pub fn package_size(&self, id: Uuid) -> usize {
        self.snippets
            .iter()
            .filter(|snippet| snippet.package_id == Some(id))
            .count()
    }

    /// The chosen panel width while the panel is open (UI 1.2).
    pub fn open_panel_width(&self) -> Option<Pixels> {
        self.form.as_ref().map(|_| self.panel_width)
    }

    pub fn set_panel_width(&mut self, width: Pixels, cx: &mut Context<Self>) {
        let width = crate::shell::details::clamp_width(width);
        if width != self.panel_width {
            self.panel_width = width;
            cx.notify();
        }
    }

    // -- Loading -------------------------------------------------------------------

    /// Reads the snippets and packages of the vault again (none while
    /// locked).
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let state = self.state.read(cx);
        let loaded = state
            .core()
            .filter(|_| state.is_unlocked())
            .zip(state.vault_id())
            .map(|(core, vault)| {
                let snippets = core.snippets_list(vault).unwrap_or_else(|error| {
                    tracing::warn!(code = error.code(), "snippets could not be loaded");
                    Vec::new()
                });
                let packages = core.snippet_packages_list(vault).unwrap_or_else(|error| {
                    tracing::warn!(code = error.code(), "packages could not be loaded");
                    Vec::new()
                });
                (snippets, packages)
            });
        (self.snippets, self.packages) = loaded.unwrap_or_default();
        if self
            .package
            .is_some_and(|id| self.package_view(id).is_none())
        {
            self.package = None;
        }
        if let Some(id) = self.selected
            && self.snippet(id).is_none()
        {
            self.selected = None;
            if self
                .form
                .as_ref()
                .is_some_and(|form| form.read(cx).mode() == FormMode::Edit(id))
            {
                self.form = None;
            }
        }
        if let Some(form) = &self.form {
            form.update(cx, |_, cx| cx.notify());
        }
        self.refilter(cx);
    }

    fn refilter(&mut self, cx: &mut Context<Self>) {
        let text = self.search.read(cx).value().trim().to_lowercase();
        let searching = !text.is_empty();
        self.shown = (0..self.snippets.len())
            .filter(|&index| {
                let snippet = &self.snippets[index];
                // A search looks through every package.
                (searching || snippet.package_id == self.package) && matches_search(snippet, &text)
            })
            .collect();
        self.shown_packages = if self.package.is_some() && !searching {
            Vec::new()
        } else {
            (0..self.packages.len())
                .filter(|&index| self.packages[index].name.to_lowercase().contains(&text))
                .collect()
        };
        self.retain_shown();
        cx.notify();
    }

    fn retain_shown(&mut self) {
        if !self.selection.is_empty() || self.selection.cursor().is_some() {
            let visible: std::collections::HashSet<_> = self.shown_ids().into_iter().collect();
            self.selection.retain(|id| visible.contains(id));
        }
        if self
            .package_cursor
            .is_some_and(|id| !self.shown_package_ids().contains(&id))
        {
            self.package_cursor = None;
        }
    }

    fn grid_cursor(&self) -> Option<Uuid> {
        self.package_cursor
            .or_else(|| self.selection.cursor())
            .or_else(|| self.selection.ids().first().copied())
    }

    fn extend_selection(
        &mut self,
        id: Uuid,
        modifiers: gpui::Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
        if self.selection == selection {
            return;
        }
        self.leave_then(window, cx, move |screen, window, cx| {
            screen.close_panel(cx);
            screen.selection = selection;
            // Saving before leaving may have moved a snippet out of this package.
            screen.retain_shown();
            screen.focus.focus(window, cx);
        });
    }

    // -- Commands --------------------------------------------------------------------

    /// Opens a package (`None`: back to the top level).
    pub fn enter_package(&mut self, id: Option<Uuid>, cx: &mut Context<Self>) {
        self.package_cursor = None;
        self.selection.clear();
        self.package = id.filter(|id| self.package_view(*id).is_some());
        self.refilter(cx);
    }

    /// Selects a card and opens its snippet in the panel (`None` closes it).
    /// The snippet open already keeps its form and what is typed in it;
    /// leaving changes not saved asks first (D68).
    pub fn select(&mut self, id: Option<Uuid>, window: &mut Window, cx: &mut Context<Self>) {
        let id = id.filter(|id| self.snippet(*id).is_some());
        if id.is_some() && id == self.selected && self.form.is_some() {
            self.select_for_editor(id);
            cx.notify();
            return;
        }
        self.leave_then(window, cx, move |screen, window, cx| {
            screen.open_snippet(id, window, cx)
        });
    }

    fn select_for_editor(&mut self, id: Option<Uuid>) {
        self.selection.clear();
        self.package_cursor = None;
        if self.history.is_none()
            && let Some(id) = id
            && self
                .shown
                .iter()
                .any(|ix| self.snippets[*ix].record.record_id == id)
        {
            self.selection.apply(id, SelectMode::Replace, &[]);
        }
    }

    /// Opens the snippet in the panel with its saved values.
    fn open_snippet(&mut self, id: Option<Uuid>, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = id;
        self.select_for_editor(id);
        self.form = id.and_then(|id| self.snippet(id).cloned()).map(|snippet| {
            let state = self.state.clone();
            cx.new(|cx| SnippetForm::edit(&snippet, state, window, cx))
        });
        cx.notify();
    }

    /// Closes the panel; what is typed in it is dropped.
    pub fn close_panel(&mut self, cx: &mut Context<Self>) {
        self.selected = None;
        self.selection.clear();
        self.package_cursor = None;
        self.form = None;
        cx.notify();
    }

    /// The panel's collapse button and Esc: asks first when it holds
    /// changes not saved (D68).
    pub fn leave_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_then(window, cx, |screen, _, cx| screen.close_panel(cx));
    }

    /// Another screen (the shell's sections): asks first when the panel
    /// holds changes not saved, then `then` goes there; Discard changes
    /// brings back the saved values. The shell calls it only then, so
    /// `then` runs after the dialog, outside the shell's update.
    pub fn leave_screen(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Window, &mut App) + 'static,
    ) {
        self.leave_then(window, cx, move |_, window, cx| then(window, cx));
    }

    /// Leaving the panel's snippet (another card, a new snippet, closing
    /// the panel, another screen): with changes not saved, Save, Discard
    /// changes or Stay first (D68), then `then`. Save leaves only when the
    /// snippet was saved; Stay keeps everything as it is.
    fn leave_then(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        if !self.has_unsaved_changes(cx) {
            then(self, window, cx);
            return;
        }
        let title = self.form_title(cx);
        let screen = cx.entity().downgrade();
        view::open_leave_dialog(title, window, cx, move |choice, window, cx| {
            let _ = screen.update(cx, |screen, cx| match choice {
                view::LeaveChoice::Save => {
                    if screen.save(false, window, cx) {
                        then(screen, window, cx);
                    }
                }
                view::LeaveChoice::Discard => {
                    screen.discard(window, cx);
                    then(screen, window, cx);
                }
            });
        });
    }

    /// Discard changes: the snippet's saved values again (a new snippet's
    /// panel closes).
    fn discard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.form.as_ref().map(|form| form.read(cx).mode()) {
            Some(FormMode::Edit(id)) => self.open_snippet(Some(id), window, cx),
            _ => self.close_panel(cx),
        }
    }

    /// New snippet: in the package open, if any.
    pub fn new_snippet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_then(window, cx, |screen, window, cx| {
            screen.close_panel(cx);
            let state = screen.state.clone();
            let package = screen.package;
            screen.form = Some(cx.new(|cx| SnippetForm::new(package, state, window, cx)));
            cx.notify();
        });
    }

    /// Run in the panel: a snippet with changes not saved asks "Save and
    /// run" first (D68), so what runs is what is on screen.
    pub fn run_from_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.form.clone() else {
            return;
        };
        if form.read(cx).is_dirty(cx) {
            self.ask_save_and_run(window, cx);
        } else if let FormMode::Edit(id) = form.read(cx).mode() {
            self.run(id, window, cx);
        }
    }

    fn ask_save_and_run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title = self.form_title(cx);
        let screen = cx.entity().downgrade();
        view::open_save_and_run(title, window, cx, move |window, cx| {
            let _ = screen.update(cx, |screen, cx| screen.save(true, window, cx));
        });
    }

    /// Saves the form; `then_run` runs the saved snippet after. Whether it
    /// was saved (a refusal shows its reasons in the form).
    pub fn save(&mut self, then_run: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(form) = self.form.clone() else {
            return false;
        };
        let (core, vault_id) = {
            let state = self.state.read(cx);
            (state.core().cloned(), state.vault_id())
        };
        let (Some(core), Some(vault_id)) = (core, vault_id) else {
            return false;
        };
        let data = match form.read(cx).data(cx) {
            Ok(data) => data,
            Err(errors) => {
                form.update(cx, |form, cx| form.set_errors(errors, cx));
                return false;
            }
        };
        let record_id = match form.read(cx).mode() {
            FormMode::Edit(id) => Some(id),
            FormMode::New => None,
        };
        match core.snippet_save(RecordInput {
            vault_id,
            record_id,
            data,
        }) {
            Ok(view) => {
                let id = view.record.record_id;
                tracing::info!(created = record_id.is_none(), "snippet saved");
                self.reload(cx);
                // The form again, with the values as saved.
                self.open_snippet(Some(id), window, cx);
                if then_run {
                    self.run(id, window, cx);
                }
                true
            }
            Err(shellpp_core::error::CoreError::Validation(fields)) => {
                form.update(cx, |form, cx| form.set_core_errors(&fields, cx));
                false
            }
            Err(error) => {
                tracing::warn!(code = error.code(), "snippet not saved");
                crate::shell::show_toast(crate::language::label(strings::SAVE_FAILED), window, cx);
                false
            }
        }
    }

    /// Run from a menu: the snippet open in the panel with changes not
    /// saved asks "Save and run" first (as the panel's Run), so what runs
    /// is what is on screen.
    pub fn run_from_menu(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let open_and_changed = self.form.as_ref().is_some_and(|form| {
            let form = form.read(cx);
            form.mode() == FormMode::Edit(id) && form.is_dirty(cx)
        });
        if open_and_changed {
            self.ask_save_and_run(window, cx);
        } else {
            self.run(id, window, cx);
        }
    }

    /// Run (9.4): the variables' values, the confirmation for two or more
    /// hosts, then the results. A snippet without targets (or whose hosts
    /// were all removed) opens in the panel, where they are added.
    pub fn run(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let Some(snippet) = self.snippet(id).cloned() else {
            return;
        };
        if self.target_titles(&snippet, cx).is_empty() {
            if self.selected != Some(id) {
                self.select(Some(id), window, cx);
            }
            return;
        }
        // Each step that needs no dialog goes on here, inside this update.
        if snippet.variables.is_empty() {
            let script = snippet.script.clone();
            self.confirm_run(snippet, script, window, cx);
            return;
        }
        let screen = cx.entity().downgrade();
        let asked = snippet.clone();
        run::ask_values(&asked, window, cx, move |script, window, cx| {
            let _ = screen.update(cx, |screen, cx| {
                screen.confirm_run(snippet.clone(), script, window, cx)
            });
        });
    }

    // Keep only record ids between runs. Re-read the current snippet and ask
    // for variables again, including when a single host failed.
    fn retry_failed(
        &mut self,
        id: Uuid,
        failed: &[Uuid],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mut snippet) = self.snippet(id).cloned() else {
            return;
        };
        snippet.target_host_ids.retain(|host| failed.contains(host));
        let targets = self.target_titles(&snippet, cx);
        if targets.is_empty() {
            crate::shell::show_toast("No remaining targets".to_owned(), window, cx);
            return;
        }
        let weak = cx.weak_entity();
        run::confirm(
            card_title(&snippet),
            targets.clone(),
            window,
            cx,
            move |window, cx| {
                let weak = weak.clone();
                let snippet = snippet.clone();
                let targets = targets.clone();
                let asked = snippet.clone();
                let start = move |script, window: &mut Window, cx: &mut App| {
                    let _ = weak.update(cx, |screen, cx| {
                        screen.start_run(&snippet, script, targets.clone(), window, cx)
                    });
                };
                // Values are scoped to this attempt.
                if asked.variables.is_empty() {
                    start(asked.script.clone(), window, cx);
                } else {
                    run::ask_values(&asked, window, cx, start);
                }
            },
            None,
        );
    }

    fn confirm_run(
        &mut self,
        snippet: SnippetView,
        script: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let hosts = self.target_titles(&snippet, cx);
        if hosts.len() < 2 {
            self.start_run(&snippet, script, hosts, window, cx);
            return;
        }
        let title = card_title(&snippet);
        let screen = cx.entity().downgrade();
        // The run takes the hosts the confirmation listed.
        let confirmed = hosts.clone();
        // Two to four hosts: also a split tab, one pane per host (D81).
        let split: Option<run::SplitRun> = (2..=4).contains(&hosts.len()).then(|| {
            let title = title.clone();
            let ids: Vec<Uuid> = hosts.iter().map(|(id, _)| *id).collect();
            let script = script.clone();
            std::rc::Rc::new(move |window: &mut Window, cx: &mut App| {
                crate::shell::open_split_run(
                    title.clone(),
                    ids.clone(),
                    script.clone(),
                    window,
                    cx,
                );
            }) as run::SplitRun
        });
        run::confirm(
            title,
            hosts,
            window,
            cx,
            move |window, cx| {
                let _ = screen.update(cx, |screen, cx| {
                    screen.start_run(&snippet, script.clone(), confirmed.clone(), window, cx)
                });
            },
            split,
        );
    }

    /// The (host id, title) of the snippet's targets, in its order; a host
    /// removed since is left out.
    fn target_titles(&self, snippet: &SnippetView, cx: &App) -> Vec<(Uuid, String)> {
        let state = self.state.read(cx);
        snippet
            .target_host_ids
            .iter()
            .filter_map(|id| state.host(*id).map(|host| (*id, host.title().to_owned())))
            .collect()
    }

    fn start_run(
        &mut self,
        snippet: &SnippetView,
        script: String,
        targets: Vec<(Uuid, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let vault_id = snippet.record.vault_id;
        let weak = cx.weak_entity();
        let results = cx.new(|cx| {
            RunResults::start(card_title(snippet), script, vault_id, targets, cx)
                .with_retry(weak, snippet.record.record_id)
        });
        self.results = Some(results.clone());
        run::open_results(results, window, cx);
    }

    /// Shows `results` in the results dialog (the screenshot run).
    pub fn show_results(
        &mut self,
        results: Entity<RunResults>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.results = Some(results.clone());
        run::open_results(results, window, cx);
    }

    fn removal_revision(&self, cx: &App) -> (Option<Uuid>, u64) {
        let state = self.state.read(cx);
        (state.vault_id(), state.records_generation())
    }

    fn review_removal(window: &mut Window, cx: &mut Context<Self>) {
        crate::shell::show_toast(
            crate::language::tr(
                "List changed. Review your selection before removing.",
                "Список изменился. Проверьте выделение перед удалением.",
            ),
            window,
            cx,
        );
    }

    fn removal_message(&self, mut body: String, ids: &[Uuid], cx: &App) -> String {
        if self.selected.is_some_and(|id| ids.contains(&id)) && self.has_unsaved_changes(cx) {
            body.push_str(crate::language::tr(
                " Unsaved changes will be lost.",
                " Несохранённые изменения будут потеряны.",
            ));
        }
        body
    }

    /// Remove (with Undo for 5 s).
    pub fn confirm_remove(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        if self.selection.contains(&id) {
            self.confirm_selected(window, cx);
            return;
        }
        // The panel has its own explicit Remove command even when a search
        // has hidden its card. The grid's Delete key never takes this path.
        if self.selected != Some(id) {
            return;
        }
        let Some(snippet) = self.snippet(id) else {
            return;
        };
        let body = strings::remove_body(&card_title(snippet));
        let revision = self.removal_revision(cx);
        let screen = cx.entity().downgrade();
        view::open_confirmation(
            "snippet-remove",
            crate::language::label(strings::REMOVE_SNIPPET_TITLE),
            self.removal_message(body, &[id], cx),
            window,
            cx,
            move |window, cx| {
                let _ = screen.update(cx, |screen, cx| {
                    if screen.selected == Some(id) && screen.removal_revision(cx) == revision {
                        screen.remove(id, window, cx);
                    } else {
                        Self::review_removal(window, cx);
                    }
                });
            },
        );
    }

    fn confirm_selected(&self, window: &mut Window, cx: &mut Context<Self>) {
        let revision = self.removal_revision(cx);
        let ids = self.selection.ids().to_vec();
        let (title, body) = match ids.as_slice() {
            [] => return,
            [id] => {
                let Some(snippet) = self.snippet(*id) else {
                    return;
                };
                (
                    strings::REMOVE_SNIPPET_TITLE,
                    strings::remove_body(&card_title(snippet)),
                )
            }
            _ => (strings::REMOVE, strings::remove_selected(ids.len())),
        };
        let screen = cx.entity().downgrade();
        view::open_confirmation(
            "snippet-remove",
            crate::language::label(title),
            self.removal_message(body, &ids, cx),
            window,
            cx,
            move |window, cx| {
                let _ = screen.update(cx, |screen, cx| {
                    // A filter change or reload may have dropped some of the
                    // selected cards since the dialog opened.
                    if screen.history.is_none()
                        && screen.selection.ids() == ids.as_slice()
                        && screen.removal_revision(cx) == revision
                    {
                        screen.remove_many(ids.clone(), window, cx);
                    } else {
                        Self::review_removal(window, cx);
                    }
                });
            },
        );
    }

    pub fn remove(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        self.remove_many(vec![id], window, cx);
    }

    fn remove_many(&mut self, ids: Vec<Uuid>, window: &mut Window, cx: &mut Context<Self>) {
        let removed = self
            .state
            .update(cx, |state, cx| state.delete_records(ids, cx));
        let ids = match removed {
            Ok(result) => result.deleted,
            Err(error) => {
                tracing::warn!(code = error.code(), "snippet not removed");
                crate::shell::show_toast(
                    crate::language::label(strings::REMOVE_FAILED),
                    window,
                    cx,
                );
                return;
            }
        };
        let count = ids.len();
        if self.selected.is_some_and(|id| ids.contains(&id)) {
            self.close_panel(cx);
        }
        let batch = Uuid::new_v4();
        let expiry = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(crate::known_hosts::UNDO_WINDOW)
                .await;
            let _ = this.update(cx, |screen, _| {
                screen.undo.retain(|undo| undo.batch != batch);
            });
        });
        self.undo.push(PendingUndo {
            batch,
            ids,
            _expiry: expiry,
        });
        self.reload(cx);
        if self.history.is_none() {
            self.focus.focus(window, cx);
        }
        let screen = cx.entity().downgrade();
        crate::shell::show_toast(
            Toast::new(strings::removed(count)).action_with_id(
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
        let restored = self
            .state
            .update(cx, |state, cx| state.restore_records(undo.ids, cx));
        if let Err(error) = restored {
            tracing::warn!(code = error.code(), "undo of snippet removal failed");
            crate::shell::show_toast(crate::language::label(strings::UNDO_FAILED), window, cx);
        }
        self.reload(cx);
    }

    /// New snippet package / Rename: a dialog asks for the name.
    pub fn edit_package(&mut self, id: Option<Uuid>, window: &mut Window, cx: &mut Context<Self>) {
        let name = id
            .and_then(|id| self.package_view(id))
            .map(|package| package.name.clone())
            .unwrap_or_default();
        let screen = cx.entity().downgrade();
        view::open_package_dialog(id, name, window, cx, move |name, window, cx| {
            screen
                .update(cx, |screen, cx| screen.save_package(id, name, window, cx))
                .unwrap_or(false)
        });
    }

    /// Saves a package's name; false (the dialog stays) when it is refused.
    pub fn save_package(
        &mut self,
        id: Option<Uuid>,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let (core, vault_id) = {
            let state = self.state.read(cx);
            (state.core().cloned(), state.vault_id())
        };
        let (Some(core), Some(vault_id)) = (core, vault_id) else {
            return false;
        };
        let name = name.trim().to_owned();
        if name.is_empty() {
            return false;
        }
        let mut data = serde_json::Map::new();
        data.insert("name".into(), serde_json::Value::String(name));
        match core.snippet_package_save(RecordInput {
            vault_id,
            record_id: id,
            data,
        }) {
            Ok(_) => {
                tracing::info!(created = id.is_none(), "snippet package saved");
                self.reload(cx);
                true
            }
            Err(error) => {
                tracing::warn!(code = error.code(), "snippet package not saved");
                crate::shell::show_toast(crate::language::label(strings::SAVE_FAILED), window, cx);
                false
            }
        }
    }

    /// Remove of a package: its snippets stay, outside any package.
    pub fn confirm_remove_package(
        &mut self,
        id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(package) = self.package_view(id) else {
            return;
        };
        let body = strings::remove_package_body(&package.name, self.package_size(id));
        let revision = self.removal_revision(cx);
        let screen = cx.entity().downgrade();
        view::open_confirmation(
            "package-remove",
            crate::language::label(strings::REMOVE_PACKAGE_TITLE),
            body,
            window,
            cx,
            move |window, cx| {
                let _ = screen.update(cx, |screen, cx| {
                    if screen.removal_revision(cx) != revision {
                        Self::review_removal(window, cx);
                        return;
                    }
                    let removed = screen
                        .state
                        .update(cx, |state, cx| state.delete_records(vec![id], cx));
                    match removed {
                        Ok(_) => {
                            if screen.package == Some(id) {
                                screen.package = None;
                            }
                            screen.reload(cx);
                            crate::shell::show_toast(
                                crate::language::label(strings::PACKAGE_REMOVED),
                                window,
                                cx,
                            );
                        }
                        Err(error) => {
                            tracing::warn!(code = error.code(), "snippet package not removed");
                            crate::shell::show_toast(
                                crate::language::label(strings::REMOVE_FAILED),
                                window,
                                cx,
                            );
                        }
                    }
                });
            },
        );
    }
}
