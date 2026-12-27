//! The Hosts screen (UI 2): the search bar with quick connect (2.1), the
//! action bar (2.2), groups as folders with breadcrumbs, the adaptive card
//! grid or the list (2.3), and the card actions: clicks, keys, the context
//! menu, multiple selection and drag and drop (2.3, 2.4).
//!
//! Stage 2a step 0: the list layout has columns Name | Address | User |
//! Tags (or the group) under a header whose dividers resize them (widths
//! remembered); a search that is an address and matches nothing offers
//! "Press Enter to connect to ..." and "Save as host"; the empty vault's
//! "Create host" is the accent button while no details panel is open (an
//! open host or group panel holds the screen's one accent button).
//!
//! The screen talks to the shell through two event types:
//! - [`HostsEvent`]: open the host or group panel, show a plain toast;
//! - [`HostsRequest`]: open a session tab (a placeholder until terminals
//!   exist), open the host panel focused on Address (E), a toast with an
//!   action button (Undo), and whether the search text is a
//!   recognized address (then the host panel's Connect is not the accent
//!   button: one accent-filled button per screen, lead decision 3).
//!
//! Module map: [`address`] (quick-connect parser), [`columns`] (the list
//! layout's column widths and their settings), [`layout`] (grid columns,
//! the action bar at narrow widths, keyboard navigation, subtitle, tile
//! icon), [`menu`] (context menu model and builder), [`tag_filter`] (the tag
//! dropdown and its chips), [`controls`] (buttons and chips per
//! design-system 6), `view` (rendering), `dialogs` (removal confirmation,
//! placeholders), [`strings`] (English texts). The filter, sort and layout
//! preferences are in [`crate::state::hosts_view`].
//!
//! Every operation goes through the app state into the encrypted store and
//! survives a restart: create, edit, remove (with Undo for 5 seconds),
//! drag to reorder (Manual sort) and onto a group, Duplicate, Move to and
//! Copy to a group.

pub mod address;
mod batch;
pub mod columns;
pub mod controls;
mod dialogs;
mod duplicates;
pub mod layout;
mod marquee;
pub mod menu;
mod profiles;
mod searches;
pub mod strings;
pub mod tag_filter;
mod view;

#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::rc::Rc;

use gpui::{
    App, AppContext as _, ClickEvent, ClipboardItem, Context, Entity, EventEmitter, FocusHandle,
    Focusable, KeyDownEvent, Pixels, SharedString, Size, Subscription, Window,
};
use gpui_kit::component::VirtualListScrollHandle;
use gpui_kit::component::input::{InputEvent, InputState};
use serde_json::{Map, Value, json};
use shellpp_core::service::dto::MovePosition;
use uuid::Uuid;

use crate::state::hosts_view::{
    self, HostsFilter, HostsLayout, HostsSort, TagCount, group_tree, subtree_of,
};
use crate::state::{AppState, AppStateEvent, GroupItem, HostItem, SelectMode};
use crate::sync_ui::duplicates::DuplicatesHint;
use columns::{Column, ListColumns};
use layout::BarPlan;
use profiles::{HostCard, HostsListing};
use tag_filter::{TagFilterEvent, TagFilterMenu};

pub use address::{QuickTarget, parse_address};
pub use menu::{MenuCommand, MenuEntry};

/// What the Hosts screen asks the shell to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostsEvent {
    /// Open the host panel (single click on a card, arrows).
    OpenHost(Uuid),
    /// Open an empty host panel (New host, Create host).
    NewHost,
    /// Open the group panel of a group (Edit in the group menu).
    EditGroup(Uuid),
    /// Open an empty group panel (New host ▸ New Group).
    NewGroup,
    /// Show a toast.
    Toast(SharedString),
}

/// The kind of a session tab the screen opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionKind {
    /// Terminal session over SSH (Connect, Quick Connect, double click).
    Ssh,
    /// SFTP session tab (Connect ▸ via SFTP).
    Sftp,
    /// Open an RDP form, optionally prefilled with a single host address.
    Rdp,
    /// Local terminal (Terminal button).
    Terminal,
    /// Serial port (Serial button).
    Serial,
    /// Telnet to the host's Telnet block (Connect ▸ via Telnet, or the
    /// host's primary protocol; D87).
    Telnet,
}

/// A session tab to open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionRequest {
    pub kind: SessionKind,
    /// The saved host, if any.
    pub host: Option<Uuid>,
    /// The quick-connect target of the search bar (no saved host).
    pub target: Option<QuickTarget>,
    /// Tab title: the host title, `user@host`, "Terminal" or "Serial".
    pub title: SharedString,
    /// Alt was held: open in a new window (UI 2.4).
    pub new_window: bool,
}

/// The action button of a toast.
#[derive(Clone)]
pub struct ToastAction {
    /// Element id of the button (`toast-undo`).
    pub id: SharedString,
    pub label: SharedString,
    pub run: ToastHandler,
}

/// What a toast action button runs.
pub type ToastHandler = Rc<dyn Fn(&mut Window, &mut App)>;

impl std::fmt::Debug for ToastAction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ToastAction")
            .field("id", &self.id)
            .field("label", &self.label)
            .finish_non_exhaustive()
    }
}

/// Requests of the Hosts screen beyond [`HostsEvent`]. A separate event
/// type, so the shell adopts them without breaking its `HostsEvent` match.
#[derive(Clone, Debug)]
pub enum HostsRequest {
    /// A single record panel no longer describes the selected cards.
    DismissRecordPanel,
    /// Open a session tab.
    OpenSession(SessionRequest),
    /// Load this exact profile, including its route, into a new RDP form.
    OpenRdpProfile { id: Uuid, new_window: bool },
    /// Edit a saved desktop without starting a connection.
    EditRdpProfile(Uuid),
    /// Open the host panel with the focus in Address (E, Edit Host Details;
    /// lead decision 8).
    EditHost(Uuid),
    /// Focus and select a host label or a group name.
    Rename(Uuid),
    /// A toast with one action button, shown for 5 seconds (Undo after
    /// Remove).
    ToastWithAction {
        message: SharedString,
        action: ToastAction,
    },
    /// The search text became (or stopped being) a connectable address.
    /// While true, the search bar's Connect is the accent button and the
    /// host panel's Connect must be neutral (lead decision 3).
    SearchAddressChanged(bool),
}

/// What Enter or Connect in the search bar would do (UI 2.1).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum SearchTarget {
    /// Not an address: Connect is disabled.
    #[default]
    None,
    /// The text exactly matches the label or address of a saved host.
    Saved(Uuid),
    /// A quick-connect address, connected without saving.
    Quick(QuickTarget),
}

/// The value carried while cards are dragged (UI 2.3).
#[derive(Clone, Debug)]
pub struct DraggedCards {
    /// The dragged records: the selection when the dragged card is part of
    /// it, otherwise the card alone.
    pub ids: Vec<Uuid>,
    /// The card under the pointer when the drag started.
    pub origin: Uuid,
    /// Groups among `ids`.
    pub groups: Vec<Uuid>,
    pub label: SharedString,
}

/// Stable element id of a host card (grid and list layouts).
pub fn host_card_id(id: Uuid) -> SharedString {
    format!("host-card-{id}").into()
}

/// Stable element id of a host card's sync conflict badge (UI 13.6).
pub fn host_conflict_badge_id(id: Uuid) -> SharedString {
    format!("host-conflict-{id}").into()
}

/// Stable element id of a group card (grid and list layouts).
pub fn group_card_id(id: Uuid) -> SharedString {
    format!("group-card-{id}").into()
}

/// Stable element id of a group card's sync conflict badge (UI 13.6).
pub fn group_conflict_badge_id(id: Uuid) -> SharedString {
    format!("group-conflict-{id}").into()
}

/// Stable element id of a cell of a list row: `column` is `name`,
/// `address`, `user` or `tags`.
pub fn list_cell_id(record: Uuid, column: &str) -> SharedString {
    format!("list-cell-{column}-{record}").into()
}

/// Stable element id of the chip of a tag that is on (the tag filter).
pub fn tag_chip_id(tag: &str) -> SharedString {
    format!("tag-chip-{}", tag.to_lowercase()).into()
}

/// One row of the virtualized content.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Row {
    GroupsHeading,
    /// Groups `start..start + columns` of the listing (one in the list layout).
    Groups(usize),
    HostsHeading,
    /// Hosts `start..start + columns` of the listing (one in the list layout).
    Hosts(usize),
}

pub struct HostsScreen {
    state: Entity<AppState>,
    search: Entity<InputState>,
    filter: HostsFilter,
    compact: bool,
    comfortable: bool,
    card_fields: searches::CardFields,
    activity: hosts_view::HostActivity,
    log_load: Option<gpui::Task<()>>,
    log_loaded: bool,
    activity_vault: Option<Uuid>,
    restored_location: Option<Uuid>,
    layout: HostsLayout,
    sort: HostsSort,
    /// Snapshot of the state's lists, refreshed on `RecordsChanged`.
    hosts: Rc<Vec<HostItem>>,
    profiles: Rc<Vec<crate::rdp::Profile>>,
    groups: Rc<Vec<GroupItem>>,
    listing: HostsListing,
    /// Every tag in use (the names of `tag_options`).
    tags: Vec<String>,
    /// Every tag with its host count (the tag filter's options).
    tag_options: Vec<TagCount>,
    /// The tag filter's dropdown.
    tag_menu: Entity<TagFilterMenu>,
    tag_menu_open: bool,
    /// The action bar of the last frame (labels, wrapping, chips).
    bar_plan: Option<BarPlan>,
    search_target: SearchTarget,
    rows: Vec<Row>,
    row_sizes: Rc<Vec<Size<Pixels>>>,
    /// (columns, rows, width) the rows were built for.
    layout_key: (usize, usize, i32),
    columns: usize,
    card_width: f32,
    /// The chosen widths of the list layout's columns (remembered).
    list_columns: ListColumns,
    /// The widths on display in the last frame: Name, Address, User, Tags.
    fitted_columns: [f32; 4],
    /// A header divider is being dragged: the widths are saved when the
    /// mouse button goes up.
    column_resizing: bool,
    /// Width of the content area, measured after layout (the details panel
    /// narrows it).
    measured_width: Option<f32>,
    /// Width of the search bar's text area, measured after layout: picks a
    /// hint that fits ([`layout::search_placeholder`]).
    search_text_width: Option<f32>,
    scroll: VirtualListScrollHandle,
    marquee: Option<marquee::Marquee>,
    keyboard_menu: Option<menu::KeyboardMenu>,
    /// Keyboard focus of the cards (Enter, E, arrows).
    focus: FocusHandle,
    /// The card of the last single click: a second click counts as a double
    /// click only on the same card.
    last_click: Option<Uuid>,
    /// A card to scroll into view once its row exists (the next layout).
    reveal: Option<Uuid>,
    /// "2 hosts may be duplicates" with Review (UI 13.7).
    duplicates_hint: Entity<DuplicatesHint>,
    _subscriptions: Vec<Subscription>,
}

impl std::fmt::Debug for HostsScreen {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HostsScreen")
            .field("hosts", &self.listing.hosts.len())
            .field("groups", &self.listing.groups.len())
            .finish_non_exhaustive()
    }
}

impl EventEmitter<HostsEvent> for HostsScreen {}
impl EventEmitter<HostsRequest> for HostsScreen {}

impl Focusable for HostsScreen {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl HostsScreen {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        // No autofocus: the search bar is focused only by the user (2.1).
        let search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(crate::language::label(strings::SEARCH_PLACEHOLDER))
        });
        let search_subscription = cx.subscribe_in(
            &search,
            window,
            |this: &mut Self, input, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    let text = input.read(cx).value().to_string();
                    this.filter.set_text(text);
                    this.apply_query(cx);
                    this.scroll_to_top();
                }
                InputEvent::PressEnter { .. } => this.connect_from_search(window, cx),
                InputEvent::Focus => cx.notify(),
                InputEvent::Blur => {
                    this.record_filter(cx);
                    cx.notify();
                }
            },
        );
        let state_subscription =
            cx.subscribe(&state, |this: &mut Self, _, event, cx| match event {
                AppStateEvent::RecordsChanged => this.refresh(cx),
                AppStateEvent::LocationChanged(location) => {
                    this.remember_location(*location, cx);
                    this.refresh(cx);
                    this.scroll_to_top();
                }
                AppStateEvent::SelectionChanged => {
                    if this.state.read(cx).selection().len() > 1 {
                        cx.emit(HostsRequest::DismissRecordPanel);
                    }
                    cx.notify();
                }
                AppStateEvent::LockChanged(_) => this.refresh(cx),
                AppStateEvent::AutoLockDue => {}
            });
        let profiles_subscription = cx.subscribe(
            &state,
            |this: &mut Self, _, _: &crate::rdp::ProfilesChanged, cx| {
                this.refresh(cx);
            },
        );
        let tag_menu = cx.new(|cx| TagFilterMenu::new(window, cx));
        let tag_subscription = cx.subscribe(
            &tag_menu,
            |this: &mut Self, _, event: &TagFilterEvent, cx| match event {
                TagFilterEvent::Toggle(tag) => this.toggle_tag(tag, cx),
                TagFilterEvent::Clear => this.clear_tags(cx),
            },
        );
        let (layout, sort, list_columns) = {
            let state = state.read(cx);
            (
                state.hosts_layout(),
                state.hosts_sort(),
                state.hosts_list_columns(),
            )
        };
        let duplicates_hint = cx.new(|cx| {
            DuplicatesHint::new(
                state.clone(),
                "hosts-duplicates",
                crate::sync_ui::duplicates::HOSTS,
                view::CONTENT_PADDING,
                cx,
            )
        });
        let mut this = Self {
            state,
            search,
            filter: HostsFilter::default(),
            compact: false,
            comfortable: false,
            card_fields: searches::CardFields::default(),
            activity: hosts_view::HostActivity::default(),
            log_load: None,
            log_loaded: false,
            activity_vault: None,
            restored_location: None,
            layout,
            sort,
            hosts: Rc::default(),
            profiles: Rc::default(),
            groups: Rc::default(),
            listing: HostsListing::default(),
            tags: Vec::new(),
            tag_options: Vec::new(),
            tag_menu,
            tag_menu_open: false,
            bar_plan: None,
            search_target: SearchTarget::None,
            rows: Vec::new(),
            row_sizes: Rc::default(),
            layout_key: (0, 0, 0),
            columns: 1,
            card_width: 0.,
            list_columns,
            fitted_columns: [0.; 4],
            column_resizing: false,
            measured_width: None,
            search_text_width: None,
            scroll: VirtualListScrollHandle::new(),
            marquee: None,
            keyboard_menu: None,
            // The cards are one tab stop; the arrows move inside them.
            focus: cx.focus_handle().tab_stop(true),
            last_click: None,
            reveal: None,
            duplicates_hint,
            _subscriptions: vec![
                search_subscription,
                state_subscription,
                profiles_subscription,
                tag_subscription,
            ],
        };
        this.refresh(cx);
        this
    }

    // -- Reading (tests and the shell) ----------------------------------------

    /// The search input (tests type into it through its element id `search`).
    pub fn search(&self) -> &Entity<InputState> {
        &self.search
    }

    /// The duplicates hint above the cards (UI 13.7).
    pub fn duplicates_hint(&self) -> &Entity<DuplicatesHint> {
        &self.duplicates_hint
    }

    /// Whether the search field has the keyboard focus (its one focus ring).
    pub fn search_focused(&self, window: &Window, cx: &App) -> bool {
        self.search
            .read(cx)
            .focus_handle(cx)
            .contains_focused(window, cx)
    }

    /// What Enter / Connect in the search bar would do.
    pub fn search_target(&self) -> &SearchTarget {
        &self.search_target
    }

    /// Whether the search bar's Connect is enabled (and the accent button).
    pub fn connect_enabled(&self) -> bool {
        self.search_target != SearchTarget::None
    }

    /// Ids of the host cards on screen, in screen order.
    pub fn visible_host_ids(&self) -> Vec<Uuid> {
        self.listing
            .hosts
            .iter()
            .map(|&card| self.card_id(card))
            .collect()
    }

    /// Ids of the group cards on screen, in screen order.
    pub fn visible_group_ids(&self) -> Vec<Uuid> {
        self.listing
            .groups
            .iter()
            .map(|&ix| self.groups[ix].record_id)
            .collect()
    }

    /// The first card on screen, where the arrows start when nothing is
    /// selected.
    pub(crate) fn first_visible_id(&self) -> Option<Uuid> {
        self.listing
            .groups
            .first()
            .map(|&ix| self.groups[ix].record_id)
            .or_else(|| self.listing.hosts.first().map(|&card| self.card_id(card)))
    }

    /// Every card on screen: groups first, then hosts (selection order).
    fn visible_ids(&self) -> Vec<Uuid> {
        let mut ids = self.visible_group_ids();
        ids.extend(self.visible_host_ids());
        ids
    }

    /// The selected cards that are on screen, in screen order (not in the
    /// order they were clicked): commands and drags place records in it.
    pub(crate) fn selected_hosts(&self, cx: &App) -> Vec<Uuid> {
        let selection = self.state.read(cx).selection();
        self.listing
            .hosts
            .iter()
            .map(|&card| self.card_id(card))
            .filter(|id| selection.contains(id))
            .collect()
    }

    fn selected_on_screen(&self, cx: &App) -> Vec<Uuid> {
        let selected = self.state.read(cx).selection();
        self.visible_ids()
            .into_iter()
            .filter(|id| selected.contains(id))
            .collect()
    }

    pub fn layout(&self) -> HostsLayout {
        self.layout
    }

    pub fn sort(&self) -> HostsSort {
        self.sort
    }

    pub fn filter(&self) -> &HostsFilter {
        &self.filter
    }

    /// Every tag in use.
    pub fn tags(&self) -> &[String] {
        &self.tags
    }

    /// Every tag with its host count (the options of the tag filter).
    pub fn tag_options(&self) -> &[TagCount] {
        &self.tag_options
    }

    /// The tags that are on (lower case, in the order they were turned on).
    pub fn selected_tags(&self) -> &[String] {
        self.filter.tags()
    }

    /// The tag filter's dropdown (its search field, its options).
    pub fn tag_menu(&self) -> &Entity<TagFilterMenu> {
        &self.tag_menu
    }

    /// Whether the tag filter's dropdown is open.
    pub fn tag_menu_open(&self) -> bool {
        self.tag_menu_open
    }

    /// The action bar of the last frame.
    pub fn bar_plan(&self) -> Option<BarPlan> {
        self.bar_plan
    }

    /// The tags that are on but collapsed into "+N" in the last frame (their
    /// display names, in selection order): the "+N" tooltip lists them.
    pub fn hidden_tags(&self) -> Vec<String> {
        let shown = self.bar_plan.map_or(0, |plan| plan.chips);
        self.filter
            .tags()
            .iter()
            .skip(shown)
            .map(|key| self.tag_name(key))
            .collect()
    }

    /// Card columns of the last layout (1 in the list layout).
    pub fn columns(&self) -> usize {
        self.columns
    }

    /// The width of one card column of the last layout, in pixels.
    pub fn card_width(&self) -> f32 {
        self.card_width
    }

    /// The chosen column widths of the list layout.
    pub fn list_columns(&self) -> ListColumns {
        self.list_columns
    }

    /// The column widths of the list layout on display in the last frame:
    /// Name, Address, User, Tags.
    pub fn fitted_columns(&self) -> [f32; 4] {
        self.fitted_columns
    }

    /// The context menu a right click on `card` would show (the model).
    pub fn context_menu_for(&self, card: Uuid, cx: &App) -> Vec<MenuEntry> {
        let targets = self.menu_targets(card, cx);
        if self.includes_profile(&targets) {
            return menu::profile_actions(
                targets.len(),
                self.only_profiles(&targets),
                self.profiles_are_favorites(&targets),
            );
        }
        let move_targets = self.move_targets(&targets, cx);
        if self.is_group(card) {
            menu::group_menu(targets.len(), &move_targets)
        } else {
            menu::host_menu(
                targets.len(),
                &move_targets,
                &self.workspaces(cx),
                self.all_telnet(&targets),
            )
        }
    }

    // -- Changing the view ------------------------------------------------------

    /// Apply a committed preferences import without writing the values again.
    pub(crate) fn reload_preferences(&mut self, cx: &mut Context<Self>) {
        let state = self.state.read(cx);
        self.layout = state.hosts_layout();
        self.sort = state.hosts_sort();
        self.list_columns = state.hosts_list_columns();
        self.refresh(cx);
    }

    /// Tiles or list (remembered in the settings).
    pub fn set_layout(&mut self, layout: HostsLayout, cx: &mut Context<Self>) {
        if self.layout == layout {
            return;
        }
        self.layout = layout;
        if let Err(error) = self
            .state
            .update(cx, |state, _| state.set_hosts_layout(layout))
        {
            tracing::warn!(code = error.code(), "hosts layout not saved");
        }
        self.layout_key = (0, 0, 0);
        cx.notify();
    }

    /// A header divider of the list layout dragged to `x` px from the start
    /// of the rows' content: the column on its left follows the pointer.
    fn drag_column(&mut self, column: Column, x: f32, cx: &mut Context<Self>) {
        let next = self
            .list_columns
            .dragged(column, x, self.list_row_inner_width());
        self.column_resizing = true;
        if next != self.list_columns {
            self.list_columns = next;
            self.fitted_columns = next.fit(self.list_row_inner_width());
            cx.notify();
        }
    }

    /// The end of a divider drag: the widths are remembered.
    fn finish_column_resize(&mut self, cx: &mut Context<Self>) {
        if !self.column_resizing {
            return;
        }
        self.column_resizing = false;
        let columns = self.list_columns;
        if let Err(error) = self
            .state
            .update(cx, |state, _| state.set_hosts_list_columns(columns))
        {
            tracing::warn!(code = error.code(), "list column widths not saved");
        }
        cx.notify();
    }

    /// Manual, Name, Date created or Date modified (remembered).
    pub fn set_sort(&mut self, sort: HostsSort, cx: &mut Context<Self>) {
        if self.sort == sort {
            return;
        }
        self.sort = sort;
        if let Err(error) = self.state.update(cx, |state, _| state.set_hosts_sort(sort)) {
            tracing::warn!(code = error.code(), "hosts sort not saved");
        }
        self.refresh(cx);
    }

    /// Turns a tag of the tag filter on or off.
    pub fn toggle_tag(&mut self, tag: &str, cx: &mut Context<Self>) {
        self.filter.toggle_tag(tag);
        self.refilter(cx);
        self.scroll_to_top();
    }

    /// Turns every tag off ("Clear").
    pub fn clear_tags(&mut self, cx: &mut Context<Self>) {
        if !self.filter.tags().is_empty() {
            self.filter.clear_tags();
            self.refilter(cx);
            self.scroll_to_top();
        }
    }

    /// Opens or closes the tag filter's dropdown (the tag button, the "+N"
    /// chip, a click outside, Esc). It opens with an empty search.
    pub fn set_tag_menu_open(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.tag_menu_open == open {
            return;
        }
        self.tag_menu_open = open;
        if open {
            self.tag_menu
                .update(cx, |menu, cx| menu.reset_search(window, cx));
        }
        cx.notify();
    }

    /// New results start at the top.
    fn scroll_to_top(&self) {
        self.scroll.scroll_to_item(0, gpui::ScrollStrategy::Top);
    }

    /// [`HostsScreen::refresh`] after the search text or the tag filter
    /// changed: the selection then keeps only the cards still on screen, so
    /// a search never leaves hidden cards selected. (Commands and drags use
    /// only the selected cards on screen in any case.)
    fn refilter(&mut self, cx: &mut Context<Self>) {
        self.refresh(cx);
        self.retain_visible(cx);
    }

    // Records and tag counts only change on a state event. Typing should
    // not clone the full vault or rebuild the tag picker per keystroke.
    fn apply_query(&mut self, cx: &mut Context<Self>) {
        let location = self.state.read(cx).location();
        self.listing = self.build_listing(location);
        self.ensure_activity(cx);
        self.update_search_target(cx);
        self.layout_key = (0, 0, 0);
        self.retain_visible(cx);
        cx.notify();
    }

    fn retain_visible(&mut self, cx: &mut Context<Self>) {
        if self.state.read(cx).is_unlocked() {
            let visible = self.visible_ids();
            self.state
                .update(cx, |state, cx| state.retain_selection(&visible, cx));
        }
    }

    /// Re-reads the lists from the state and applies location, filter and
    /// sort; recomputes the search target.
    ///
    /// While locked the lists are empty: the selected tags stay as they
    /// were, so the window returns to its state after unlock (UI 13.3).
    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.restored_location != self.state.read(cx).vault_id()
            && self.state.read(cx).is_unlocked()
        {
            self.restore_location(cx);
        }
        let state = self.state.read(cx);
        let unlocked = state.is_unlocked();
        let vault = state.vault_id().filter(|_| unlocked);
        if self.activity_vault != vault {
            self.activity_vault = vault;
            self.activity.last.clear();
            self.log_load = None;
            self.log_loaded = false;
            self.card_fields = if unlocked {
                searches::CardFields::load(state)
            } else {
                Default::default()
            };
        }
        self.hosts = state.hosts();
        self.profiles = state.rdp_profiles();
        self.groups = state.groups();
        let location = state.location();
        self.tag_options = hosts_view::count_tag_lists(
            self.hosts
                .iter()
                .map(|host| host.tags.as_slice())
                .chain(self.profiles.iter().map(|profile| profile.tags.as_slice())),
        );
        self.tags = self
            .tag_options
            .iter()
            .map(|tag| tag.name.clone())
            .collect();
        if unlocked {
            self.filter.retain_tags(&self.tags);
            let options = self.tag_options.clone();
            let selected = self.filter.tags().to_vec();
            self.tag_menu
                .update(cx, |menu, cx| menu.set_options(options, selected, cx));
        }
        self.listing = self.build_listing(location);
        self.ensure_activity(cx);
        self.update_search_target(cx);
        // Force a rebuild of the rows on the next render.
        self.layout_key = (0, 0, 0);
        cx.notify();
    }

    fn update_search_target(&mut self, cx: &mut Context<Self>) {
        let text = self.filter.text().trim();
        let target = self.search_destination(text, cx);
        let was_enabled = self.connect_enabled();
        self.search_target = target;
        if was_enabled != self.connect_enabled() {
            cx.emit(HostsRequest::SearchAddressChanged(self.connect_enabled()));
        }
    }

    fn is_group(&self, id: Uuid) -> bool {
        self.groups.iter().any(|group| group.record_id == id)
    }

    fn host(&self, id: Uuid) -> Option<&HostItem> {
        self.hosts.iter().find(|host| host.record_id == id)
    }

    fn group(&self, id: Uuid) -> Option<&GroupItem> {
        self.groups.iter().find(|group| group.record_id == id)
    }

    fn title_of(&self, id: Uuid) -> Option<String> {
        self.host(id)
            .map(|host| host.title().to_owned())
            .or_else(|| self.profile(id).map(|profile| profile.name.clone()))
            .or_else(|| self.group(id).map(|group| group.name.clone()))
    }

    // -- Clicks and keys ------------------------------------------------------------

    fn select_mode(event: &ClickEvent) -> SelectMode {
        let modifiers = event.modifiers();
        if modifiers.shift {
            SelectMode::Range
        } else if modifiers.secondary() {
            SelectMode::Toggle
        } else {
            SelectMode::Replace
        }
    }

    fn select_card(
        &self,
        id: Uuid,
        mode: SelectMode,
        additive: bool,
        order: &[Uuid],
        cx: &mut Context<Self>,
    ) {
        self.state.update(cx, |state, cx| {
            if mode == SelectMode::Range && additive {
                state.update_selection(cx, |selection| selection.add_range(id, order));
            } else {
                state.select(id, mode, order, cx);
            }
        });
    }

    // Click counts may span windows. Never activate the last card of a
    // window that lost focus between the first and second press.
    pub(crate) fn reset_last_click(&mut self) {
        self.last_click = None;
    }

    /// Single click: select and open the panel; Ctrl/Shift: change the
    /// selection; double click: connect (UI 2.4).
    fn on_host_click(
        &mut self,
        id: Uuid,
        event: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus.focus(window, cx);
        let mode = Self::select_mode(event);
        if event.click_count() >= 2 && mode == SelectMode::Replace {
            // The double click connects the card of its first click: that
            // click opened the details panel, which narrows the grid, so the
            // second click may land on a card that moved under the pointer.
            // After a click on a group card (which opened the group) there is
            // no first card, and nothing connects.
            if let Some(first) = self.last_click.take() {
                self.connect_primary(&[first], event.modifiers().alt, cx);
            }
            return;
        }
        self.last_click = Some(id);
        let order = self.visible_ids();
        self.select_card(id, mode, event.modifiers().secondary(), &order, cx);
        if mode == SelectMode::Replace {
            cx.emit(HostsEvent::OpenHost(id));
        }
    }

    /// Click on a group card: open it like a folder; Ctrl/Shift select it.
    fn on_group_click(
        &mut self,
        id: Uuid,
        event: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus.focus(window, cx);
        let mode = Self::select_mode(event);
        if mode != SelectMode::Replace {
            let order = self.visible_ids();
            self.select_card(id, mode, event.modifiers().secondary(), &order, cx);
            return;
        }
        if event.click_count() >= 2 {
            // The first click already opened the group.
            return;
        }
        self.last_click = None;
        self.open_group(id, window, cx);
    }

    fn open_group(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        if self.filter.text().trim().eq_ignore_ascii_case("is:group") {
            self.filter.set_text("");
            self.search
                .update(cx, |field, cx| field.set_value("", window, cx));
        }
        self.state
            .update(cx, |state, cx| state.set_location(Some(id), cx));
    }

    /// Enter, E and the arrows on the focused cards (UI 2.4); Esc leaves
    /// the open group for its parent.
    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        use gpui_kit::component::WindowExt as _;
        if !self.focus.is_focused(window) || window.has_active_dialog(cx) {
            return;
        }
        if crate::hosts::controls::list_navigation(
            self,
            event,
            window,
            cx,
            |screen| &screen.search,
            |screen, cx| {
                screen
                    .state
                    .update(cx, |state, cx| state.reload_records(cx))
            },
        ) {
            return;
        }
        if event.keystroke.key == "f10" && event.keystroke.modifiers == gpui::Modifiers::shift() {
            cx.stop_propagation();
            if !event.is_held {
                self.open_keyboard_menu(window, cx);
            }
            return;
        }
        let selection_key = crate::state::selection::SelectionKey::parse(&event.keystroke);
        if let Some(action) = selection_key {
            cx.stop_propagation();
            if !event.is_held {
                let order = self.visible_host_ids();
                self.state.update(cx, |state, cx| {
                    state.update_selection(cx, |selection| action.apply(selection, &order))
                });
            }
            return;
        }
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        let rename = keystroke.key == "f2" && !modifiers.modified();
        let details = keystroke.key == "enter" && modifiers == gpui::Modifiers::alt();
        let duplicate = keystroke.key == "d" && modifiers == gpui::Modifiers::secondary_key();
        if rename || details || duplicate {
            cx.stop_propagation();
            if !event.is_held
                && let [id] = self.selected_on_screen(cx).as_slice()
            {
                if self.profile(*id).is_some() {
                    if rename || details {
                        cx.emit(HostsRequest::EditRdpProfile(*id));
                    }
                } else if rename {
                    cx.emit(HostsRequest::Rename(*id));
                } else if details {
                    if self.is_group(*id) {
                        cx.emit(HostsEvent::EditGroup(*id));
                    } else {
                        cx.emit(HostsRequest::EditHost(*id));
                    }
                } else if !self.is_group(*id) {
                    self.run_command(MenuCommand::Duplicate, vec![*id], window, cx);
                }
            }
            return;
        }
        if keystroke.key == "f" && modifiers == gpui::Modifiers::secondary_key() {
            cx.stop_propagation();
            self.search.update(cx, |input, cx| input.focus(window, cx));
            return;
        }
        if keystroke.key == "c" && modifiers == gpui::Modifiers::secondary_key() {
            cx.stop_propagation();
            if !event.is_held {
                self.copy_selected_addresses(cx);
            }
            return;
        }
        if keystroke.key == "a" && modifiers == gpui::Modifiers::secondary_key() {
            cx.stop_propagation();
            // Selecting all hosts must not include folders and their hidden descendants.
            let ids = self.visible_host_ids();
            self.state.update(cx, |state, cx| {
                state.update_selection(cx, |selection| selection.select_all(ids))
            });
            return;
        }
        if matches!(keystroke.key.as_str(), "home" | "end")
            && (!modifiers.modified()
                || modifiers == gpui::Modifiers::shift()
                || (modifiers.shift && modifiers.secondary() && !modifiers.alt))
        {
            cx.stop_propagation();
            let order = self.visible_ids();
            if !order.is_empty() {
                let target = if keystroke.key == "home" {
                    0
                } else {
                    order.len() - 1
                };
                let mode = if modifiers.shift {
                    SelectMode::Range
                } else {
                    SelectMode::Replace
                };
                self.select_target(target, &order, mode, modifiers.secondary(), cx);
            }
            return;
        }
        if modifiers.shift
            && !modifiers.alt
            && !modifiers.function
            && (modifiers.secondary() || modifiers == gpui::Modifiers::shift())
            && let Some(arrow) = layout::Arrow::from_key(&keystroke.key)
        {
            cx.stop_propagation();
            self.move_selection(arrow, SelectMode::Range, modifiers.secondary(), cx);
            return;
        }
        if modifiers.modified() {
            return;
        }
        let selection = self.state.read(cx).selection().clone();
        match keystroke.key.as_str() {
            "enter" | "s" | "n" | "f" | "c" if event.is_held => {
                cx.stop_propagation();
            }
            "enter" => {
                if selection.is_empty() {
                    return;
                }
                cx.stop_propagation();
                if let Some(group) = selection.single().filter(|id| self.is_group(*id)) {
                    self.open_group(group, window, cx);
                } else {
                    let hosts: Vec<Uuid> = self
                        .selected_on_screen(cx)
                        .into_iter()
                        .filter(|id| !self.is_group(*id))
                        .collect();
                    self.run_command(MenuCommand::QuickConnect, hosts, window, cx);
                }
            }
            "s" | "n" | "f" | "c" => {
                let mut ids = self.selected_on_screen(cx);
                // Keep mixed selections intact when checking a profile write.
                if keystroke.key != "f" || !self.includes_profile(&ids) {
                    ids.retain(|id| !self.is_group(*id));
                }
                let command = match keystroke.key.as_str() {
                    "s" => MenuCommand::ConnectSftp,
                    "n" => MenuCommand::ConnectNewWindow,
                    "f" => MenuCommand::Patch(menu::HostField::Favorite),
                    "c" => MenuCommand::CopyAddress,
                    _ => return,
                };
                if !ids.is_empty() {
                    cx.stop_propagation();
                    self.run_command(command, ids, window, cx);
                }
            }
            "e" => {
                if let Some(id) = selection.single().filter(|id| !self.is_group(*id)) {
                    cx.stop_propagation();
                    self.run_command(MenuCommand::EditHost, vec![id], window, cx);
                }
            }
            "delete" | "backspace" if !selection.is_empty() => {
                cx.stop_propagation();
                self.confirm_remove(self.selected_on_screen(cx), window, cx);
            }
            "escape" if !selection.is_empty() => {
                // Allow the shell to dismiss an overlaid details panel too.
                self.state.update(cx, |state, cx| state.clear_selection(cx));
            }
            "escape" => {
                let state = self.state.read(cx);
                let Some(location) = state.location() else {
                    return;
                };
                let parent = state.group(location).and_then(|group| group.parent_id);
                cx.stop_propagation();
                self.state
                    .update(cx, |state, cx| state.set_location(parent, cx));
            }
            key => {
                if let Some(arrow) = layout::Arrow::from_key(key) {
                    cx.stop_propagation();
                    self.move_selection(arrow, SelectMode::Replace, false, cx);
                }
            }
        }
    }

    /// Copy only addresses, in the same order as the filtered list.
    fn copy_selected_addresses(&self, cx: &mut Context<Self>) {
        self.copy_host_list(&self.selected_hosts(cx), batch::CopyFormat::Address, cx);
    }

    fn copy_host_list(&self, ids: &[Uuid], format: batch::CopyFormat, cx: &mut Context<Self>) {
        if ids.is_empty() || !self.state.read(cx).is_unlocked() {
            return;
        }
        let selected: HashSet<_> = ids.iter().copied().collect();
        let cards = self
            .listing
            .hosts
            .iter()
            .copied()
            .filter(|&card| selected.contains(&self.card_id(card)));
        let lines = if format == batch::CopyFormat::Address {
            cards
                .map(|card| {
                    batch::CopyFormat::address(match card {
                        HostCard::Vault(ix) => &self.hosts[ix].address,
                        HostCard::Rdp(ix) => &self.profiles[ix].details.host,
                    })
                    .map(str::to_owned)
                })
                .collect()
        } else {
            format.lines(cards.filter_map(|card| match card {
                HostCard::Vault(ix) => Some(&self.hosts[ix]),
                HostCard::Rdp(_) => None,
            }))
        };
        let Some(lines) = lines else {
            cx.emit(HostsEvent::Toast(
                crate::language::tr(
                    "Nothing copied. Check the addresses, usernames and SSH ports.",
                    "Ничего не скопировано. Проверьте адреса, имена пользователей и порты SSH.",
                )
                .into(),
            ));
            return;
        };
        if lines.len() != selected.len() {
            cx.emit(HostsEvent::Toast(strings::selection_changed().into()));
            return;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(lines.join("\n")));
        cx.emit(HostsEvent::Toast(format.copied(lines.len()).into()));
    }

    /// Arrow keys: move the selection across the groups and the hosts.
    fn move_selection(
        &mut self,
        arrow: layout::Arrow,
        mode: SelectMode,
        additive: bool,
        cx: &mut Context<Self>,
    ) {
        let order = self.visible_ids();
        let groups = self.listing.groups.len();
        let current = {
            let selection = self.state.read(cx).selection();
            selection
                .cursor()
                .or_else(|| selection.anchor())
                .or_else(|| selection.ids().first().copied())
                .and_then(|id| order.iter().position(|item| *item == id))
        };
        let columns = match self.layout {
            HostsLayout::Tiles => self.columns,
            HostsLayout::List => 1,
        };
        let Some(target) = sections_target(groups, order.len() - groups, current, columns, arrow)
        else {
            return;
        };
        self.select_target(target, &order, mode, additive, cx);
    }

    fn select_target(
        &self,
        target: usize,
        order: &[Uuid],
        mode: SelectMode,
        additive: bool,
        cx: &mut Context<Self>,
    ) {
        let id = order[target];
        self.select_card(id, mode, additive, order, cx);
        if let Some(row) = self.row_of(target) {
            self.scroll
                .scroll_to_item(row, gpui::ScrollStrategy::Nearest);
        }
        if target >= self.listing.groups.len() && mode == SelectMode::Replace {
            cx.emit(HostsEvent::OpenHost(id));
        }
        cx.notify();
    }

    #[cfg(feature = "screenshots")]
    pub(crate) fn reveal_first_host(&mut self, cx: &mut Context<Self>) {
        self.reveal = self.visible_host_ids().first().copied();
        cx.notify();
    }

    /// Scrolls the card waiting in `reveal` into view (after the rows were
    /// rebuilt for the frame).
    fn reveal_pending(&mut self) {
        let Some(id) = self.reveal.take() else {
            return;
        };
        if let Some(row) = self
            .visible_ids()
            .iter()
            .position(|visible| *visible == id)
            .and_then(|index| self.row_of(index))
        {
            self.scroll
                .scroll_to_item(row, gpui::ScrollStrategy::Nearest);
        }
    }

    /// The virtual-list row that shows item `index` of `visible_ids`.
    fn row_of(&self, index: usize) -> Option<usize> {
        let groups = self.listing.groups.len();
        self.rows.iter().position(|row| match *row {
            Row::Groups(start) => index < groups && (start..start + self.columns).contains(&index),
            Row::Hosts(start) => {
                index >= groups && (start..start + self.columns).contains(&(index - groups))
            }
            Row::GroupsHeading | Row::HostsHeading => false,
        })
    }

    // -- Search and connect -------------------------------------------------------

    /// Enter or Connect in the search bar (UI 2.1).
    fn connect_from_search(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        match self.search_target.clone() {
            SearchTarget::None
                if !self.state.read(cx).rdp_profiles_available()
                    && !self.filter.text().trim().is_empty() =>
            {
                cx.emit(HostsEvent::Toast(crate::language::tr(
                    "Could not read RDP profiles. Select a host card or use an explicit ssh command.",
                    "Не удалось прочитать профили RDP. Выберите карточку хоста или укажите команду ssh.",
                ).into()));
            }
            SearchTarget::None => {}
            SearchTarget::Saved(id) => self.connect_primary(&[id], false, cx),
            // The offer to save the host (2.1) comes from the shell once the
            // session has connected, not here.
            SearchTarget::Quick(target) => {
                cx.emit(HostsRequest::OpenSession(SessionRequest {
                    kind: SessionKind::Ssh,
                    host: None,
                    title: target.title().into(),
                    target: Some(target),
                    new_window: false,
                }));
            }
        }
    }

    /// "Save host?" accepted: creates the host from the quick-connect
    /// target in the group on screen (like New host), selects it and opens
    /// its panel. Returns its id.
    pub fn save_quick_target(
        &mut self,
        target: &QuickTarget,
        cx: &mut Context<Self>,
    ) -> Option<Uuid> {
        let mut data = Map::new();
        data.insert("address".to_owned(), Value::from(target.host.clone()));
        if let Some(group) = self.state.read(cx).location() {
            data.insert("group_id".to_owned(), json!(group));
        }
        let mut ssh = Map::new();
        if let Some(user) = &target.username {
            ssh.insert("username".to_owned(), Value::from(user.clone()));
        }
        if let Some(port) = target.port {
            ssh.insert("port".to_owned(), json!(port));
        }
        if !ssh.is_empty() {
            data.insert("ssh".to_owned(), Value::Object(ssh));
        }
        let result = self
            .state
            .update(cx, |state, cx| state.save_host(None, data, cx));
        match result {
            Ok(host) => {
                let id = host.record_id;
                let order = self.visible_ids();
                self.state.update(cx, |state, cx| {
                    state.select(id, SelectMode::Replace, &order, cx)
                });
                cx.emit(HostsEvent::OpenHost(id));
                Some(id)
            }
            Err(error) => {
                tracing::warn!(code = error.code(), "quick-connect host not saved");
                cx.emit(HostsEvent::Toast(
                    crate::language::label(strings::FAILED).into(),
                ));
                None
            }
        }
    }

    /// "Save as host" of an empty search result (owner's step 0.2): saves
    /// the address like "Save host?", then empties the search, so the group
    /// on screen shows the new host, selected and scrolled into view.
    fn save_search_address(
        &mut self,
        target: &QuickTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.save_quick_target(target, cx) else {
            return;
        };
        self.search
            .update(cx, |search, cx| search.set_value("", window, cx));
        self.filter.set_text("");
        self.refilter(cx);
        self.reveal = Some(id);
    }

    /// Opens one session tab per host.
    fn connect_hosts(
        &mut self,
        ids: &[Uuid],
        kind: SessionKind,
        new_window: bool,
        cx: &mut Context<Self>,
    ) {
        for &id in ids {
            let Some(host) = self.host(id) else {
                continue;
            };
            let title: SharedString = host.title().to_owned().into();
            cx.emit(HostsRequest::OpenSession(SessionRequest {
                kind,
                host: Some(id),
                target: None,
                title,
                new_window,
            }));
        }
    }

    /// Desktops have no SSH record, even if an address is shared.
    fn connect_primary(&mut self, ids: &[Uuid], new_window: bool, cx: &mut Context<Self>) {
        for &id in ids {
            if self.profile(id).is_some() {
                cx.emit(HostsRequest::OpenRdpProfile { id, new_window });
                continue;
            }
            let kind = if self.host(id).is_some_and(HostItem::primary_telnet) {
                SessionKind::Telnet
            } else {
                SessionKind::Ssh
            };
            self.connect_hosts(&[id], kind, new_window, cx);
        }
    }

    /// Ask once for the entire selection, including mixed primary protocols.
    /// Remember the modifier at invocation, not when the dialog is accepted.
    fn connect_selection(
        &mut self,
        ids: Vec<Uuid>,
        kind: Option<SessionKind>,
        new_window: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        const DIRECT_LIMIT: usize = 10;

        let open = move |screen: &mut Self, ids: &[Uuid], cx: &mut Context<Self>| {
            if let Some(kind) = kind {
                screen.connect_hosts(ids, kind, new_window, cx);
            } else {
                screen.connect_primary(ids, new_window, cx);
            }
        };
        if ids.len() <= DIRECT_LIMIT {
            open(self, &ids, cx);
            return;
        }
        let protocol = match kind {
            Some(SessionKind::Sftp) => "SFTP".to_owned(),
            Some(SessionKind::Telnet) => "Telnet".to_owned(),
            Some(SessionKind::Ssh) => "SSH".to_owned(),
            None => {
                let selected: HashSet<_> = ids.iter().copied().collect();
                let rdp = self
                    .profiles
                    .iter()
                    .filter(|p| selected.contains(&p.id))
                    .count();
                let telnet = self
                    .hosts
                    .iter()
                    .filter(|host| selected.contains(&host.record_id) && host.primary_telnet())
                    .count();
                [
                    (telnet + rdp < ids.len()).then_some("SSH"),
                    (telnet > 0).then_some("Telnet"),
                    (rdp > 0).then_some("RDP"),
                ]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" / ")
            }
            Some(SessionKind::Terminal | SessionKind::Serial | SessionKind::Rdp) => return,
        };
        let generation = self.state.read(cx).records_generation();
        let vault = self.state.read(cx).vault_id();
        let profiles = self
            .includes_profile(&ids)
            .then(|| Rc::downgrade(&self.profiles));
        let screen = cx.entity().downgrade();
        dialogs::open_connect_confirmation(
            strings::connect_title(ids.len(), &protocol),
            strings::connect_body(new_window),
            window,
            cx,
            move |cx| {
                let _ = screen.update(cx, |screen, cx| {
                    let state = screen.state.read(cx);
                    if !state.is_unlocked()
                        || state.vault_id() != vault
                        || state.records_generation() != generation
                        || profiles.as_ref().is_some_and(|snapshot| {
                            !snapshot.ptr_eq(&Rc::downgrade(&screen.profiles))
                        })
                        || screen.selected_hosts(cx) != ids
                    {
                        cx.emit(HostsEvent::Toast(strings::selection_changed().into()));
                        return;
                    }
                    open(screen, &ids, cx);
                });
            },
        );
    }

    /// Whether every one of `ids` has a Telnet block (Connect ▸ via
    /// Telnet).
    pub(crate) fn all_telnet(&self, ids: &[Uuid]) -> bool {
        !ids.is_empty()
            && ids
                .iter()
                .all(|id| self.host(*id).is_some_and(HostItem::has_telnet))
    }

    /// Opens a terminal, the serial port dialog or a blank RDP form.
    fn open_connection(&mut self, kind: SessionKind, alt: bool, cx: &mut Context<Self>) {
        let title = match kind {
            SessionKind::Serial => crate::language::label(strings::SERIAL),
            SessionKind::Rdp => crate::i18n::sessions::RDP,
            _ => crate::language::label(strings::TERMINAL),
        };
        cx.emit(HostsRequest::OpenSession(SessionRequest {
            kind,
            host: None,
            target: None,
            title: title.into(),
            new_window: kind == SessionKind::Rdp && alt,
        }));
    }

    // -- Context menu commands -------------------------------------------------------

    /// The records a menu (or a drag) on `card` acts on: the selected cards
    /// on screen, in screen order, when the card is one of them; otherwise
    /// the card alone.
    fn menu_targets(&self, card: Uuid, cx: &App) -> Vec<Uuid> {
        let selected = self.selected_on_screen(cx);
        if selected.len() > 1 && selected.contains(&card) {
            selected
        } else {
            vec![card]
        }
    }

    /// Right click: a card outside the selection becomes the selection.
    fn prepare_menu(&mut self, card: Uuid, cx: &mut Context<Self>) -> Vec<Uuid> {
        let selected = self.state.read(cx).selection().contains(&card);
        if !selected {
            let order = self.visible_ids();
            self.state.update(cx, |state, cx| {
                state.select(card, SelectMode::Replace, &order, cx)
            });
        }
        self.menu_targets(card, cx)
    }

    /// The Move to ▸ targets for `records`: the top level and every group in
    /// tree order; inactive where the records already are and inside a
    /// moved group.
    fn move_targets(&self, records: &[Uuid], cx: &App) -> Vec<menu::MoveTarget> {
        let mut blocked: HashSet<Uuid> = HashSet::new();
        for id in records {
            if self.is_group(*id) {
                blocked.extend(subtree_of(&self.groups, *id));
            }
        }
        let parents: HashSet<Option<Uuid>> = records
            .iter()
            .map(|id| {
                self.host(*id)
                    .map(|host| host.group_id)
                    .or_else(|| self.group(*id).map(|group| group.parent_id))
                    .unwrap_or(self.state.read(cx).location())
            })
            .collect();
        let all_in = |parent: Option<Uuid>| parents.len() == 1 && parents.contains(&parent);
        let mut targets = vec![menu::MoveTarget {
            group: None,
            name: crate::language::label(strings::MENU_TOP_LEVEL).to_owned(),
            depth: 0,
            enabled: !all_in(None),
        }];
        targets.extend(group_tree(&self.groups).into_iter().map(|(ix, depth)| {
            let group = &self.groups[ix];
            let id = group.record_id;
            menu::MoveTarget {
                group: Some(id),
                name: group.name.clone(),
                depth,
                enabled: !blocked.contains(&id) && !all_in(Some(id)),
            }
        }));
        targets
    }

    /// Runs a context menu command on `records`.
    pub fn run_command(
        &mut self,
        command: MenuCommand,
        records: Vec<Uuid>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let hosts: Vec<Uuid> = records
            .iter()
            .copied()
            .filter(|id| !self.is_group(*id))
            .collect();
        let alt = window.modifiers().alt;
        // RDP profiles have their own write API. A shortcut or a mixed
        // selection must never send them to a vault action or SSH launcher.
        if self.includes_profile(&records)
            && matches!(
                command,
                MenuCommand::SetFavorite(_) | MenuCommand::Patch(menu::HostField::Favorite)
            )
        {
            if self.only_profiles(&records) {
                let enabled = match command {
                    MenuCommand::SetFavorite(enabled) => enabled,
                    _ => !self.profiles_are_favorites(&records),
                };
                self.set_profile_favorites(&records, enabled, cx);
            }
            return;
        }
        if self.includes_profile(&records)
            && !matches!(
                command,
                MenuCommand::QuickConnect
                    | MenuCommand::ConnectNewWindow
                    | MenuCommand::CopyAddress
                    | MenuCommand::Remove
                    | MenuCommand::EditHost
            )
        {
            return;
        }
        match command {
            MenuCommand::QuickConnect => self.connect_selection(hosts, None, alt, window, cx),
            MenuCommand::ConnectNewWindow => self.connect_selection(hosts, None, true, window, cx),
            MenuCommand::ConnectSsh => {
                self.connect_selection(hosts, Some(SessionKind::Ssh), alt, window, cx)
            }
            MenuCommand::ConnectSftp => {
                self.connect_selection(hosts, Some(SessionKind::Sftp), alt, window, cx)
            }
            MenuCommand::ConnectRdp => {
                if hosts.len() == 1 && records.len() == 1 {
                    self.connect_hosts(&hosts, SessionKind::Rdp, alt, cx);
                }
            }
            MenuCommand::ConnectTelnet => {
                self.connect_selection(hosts, Some(SessionKind::Telnet), alt, window, cx)
            }
            MenuCommand::CopyAddress => self.copy_host_list(&hosts, batch::CopyFormat::Address, cx),
            MenuCommand::CopyUserHost => {
                self.copy_host_list(&hosts, batch::CopyFormat::UserHost, cx)
            }
            MenuCommand::CopySsh => self.copy_host_list(&hosts, batch::CopyFormat::Ssh, cx),
            MenuCommand::SetFavorite(enabled) => {
                batch::set_favorite(self.state.clone(), &hosts, enabled, window, cx)
            }
            MenuCommand::Patch(field) => {
                batch::open(self.state.clone(), hosts, Some(field), window, cx)
            }
            MenuCommand::EditMultiple => batch::open(self.state.clone(), hosts, None, window, cx),
            MenuCommand::EditHost => {
                if let [id] = records.as_slice()
                    && !self.is_group(*id)
                {
                    if self.profile(*id).is_some() {
                        cx.emit(HostsRequest::EditRdpProfile(*id));
                    } else {
                        cx.emit(HostsRequest::EditHost(*id));
                    }
                }
            }
            MenuCommand::Collaborate | MenuCommand::MoveToVault => {
                dialogs::open_placeholder(
                    "vault-dialog",
                    crate::language::label(strings::MOVE_OR_COPY_TITLE),
                    window,
                    cx,
                );
            }
            MenuCommand::MoveTo(group) => self.move_records(records, group, cx),
            MenuCommand::CopyTo(group) => self.copy_hosts(hosts, group, cx),
            MenuCommand::AddToWorkspace(workspace) => {
                self.add_to_workspace(hosts, workspace, window, cx)
            }
            MenuCommand::Duplicate => {
                if let [id] = hosts.as_slice() {
                    self.duplicate(*id, cx);
                }
            }
            MenuCommand::CopyLink => {
                if let [id] = hosts.as_slice() {
                    cx.write_to_clipboard(ClipboardItem::new_string(format!(
                        "shellpp://host/{id}"
                    )));
                    cx.emit(HostsEvent::Toast(
                        crate::language::label(strings::LINK_COPIED).into(),
                    ));
                }
            }
            MenuCommand::Remove => self.confirm_remove(records, window, cx),
            MenuCommand::OpenGroup => {
                if let [id] = records.as_slice() {
                    self.open_group(*id, window, cx);
                }
            }
            MenuCommand::EditGroup => {
                if let [id] = records.as_slice() {
                    cx.emit(HostsEvent::EditGroup(*id));
                }
            }
        }
    }

    fn duplicate(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let result = self
            .state
            .update(cx, |state, cx| state.duplicate_record(id, cx));
        match result {
            Ok(view) => {
                let copy = view.record_id();
                let order = self.visible_ids();
                self.state.update(cx, |state, cx| {
                    state.select(copy, SelectMode::Replace, &order, cx)
                });
                cx.emit(HostsEvent::OpenHost(copy));
            }
            Err(error) => {
                tracing::warn!(code = error.code(), "duplicate failed");
                cx.emit(HostsEvent::Toast(
                    crate::language::label(strings::FAILED).into(),
                ));
            }
        }
    }

    /// Moves records into a group (`None`: the top level), at the end.
    fn move_records(&mut self, records: Vec<Uuid>, group: Option<Uuid>, cx: &mut Context<Self>) {
        if records.is_empty() {
            return;
        }
        let result = self
            .state
            .update(cx, |state, cx| state.move_records(records, group, cx));
        match result {
            Ok(()) => {
                let name = group.and_then(|id| self.group(id).map(|group| group.name.clone()));
                cx.emit(HostsEvent::Toast(strings::moved_to(name.as_deref()).into()));
            }
            Err(error) => {
                tracing::warn!(code = error.code(), "move failed");
                cx.emit(HostsEvent::Toast(
                    crate::language::label(strings::FAILED).into(),
                ));
            }
        }
    }

    /// The saved workspaces (id and name), for Add to Workspace ▸.
    pub(crate) fn workspaces(&self, cx: &App) -> Vec<(Uuid, String)> {
        self.state
            .read(cx)
            .workspaces()
            .iter()
            .map(|workspace| (workspace.id, workspace.name.to_string()))
            .collect()
    }

    /// Add to Workspace ▸ (UI 4.5): a tab with one pane for each host,
    /// after the workspace's tabs; `None` asks the name of a new one.
    fn add_to_workspace(
        &mut self,
        hosts: Vec<Uuid>,
        workspace: Option<Uuid>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::language::tr;
        use crate::new_tab::workspace_dialog::{self, Draft};
        use shellpp_core::model::workspace::{MAX_TABS, host_links};
        use shellpp_core::service::last_session::{SavedPane, SavedSession, SavedTab};

        let state = self.state.read(cx);
        let (Some(core), Some(vault_id)) = (state.core().cloned(), state.vault_id()) else {
            return;
        };
        let existing = match workspace {
            Some(record_id) => {
                let Ok(view) = core.workspace_get(shellpp_core::service::dto::RecordRef {
                    vault_id,
                    record_id,
                }) else {
                    cx.emit(HostsEvent::Toast(
                        crate::language::label(strings::FAILED).into(),
                    ));
                    return;
                };
                Some(view)
            }
            None => None,
        };
        // A linked host also counts when it's nested in a split.
        let mut linked: HashSet<_> = existing
            .as_ref()
            .map(|view| {
                host_links(&view.tabs)
                    .into_iter()
                    .map(|link| link.record_id)
                    .collect()
            })
            .unwrap_or_default();
        let tabs: Vec<_> = hosts
            .into_iter()
            .filter_map(|record_id| {
                let host = state.host(record_id)?;
                if !linked.insert(record_id) {
                    return None;
                }
                let link = shellpp_core::service::dto::RecordRef {
                    vault_id: host.vault_id,
                    record_id,
                };
                let session = if host.primary_telnet() {
                    SavedSession::Telnet(link)
                } else {
                    SavedSession::Host(link)
                };
                Some(SavedTab {
                    title: None,
                    root: SavedPane::Leaf { session },
                })
            })
            .collect();
        if tabs.is_empty() {
            cx.emit(HostsEvent::Toast(
                tr("No new hosts to add", "Нет новых хостов для добавления").into(),
            ));
            return;
        }
        if tabs.len() + existing.as_ref().map_or(0, |view| view.tabs.len()) > MAX_TABS {
            cx.emit(HostsEvent::Toast(
                tr(
                    "A workspace can hold up to 32 tabs.",
                    "В рабочем пространстве может быть до 32 вкладок.",
                )
                .into(),
            ));
            return;
        }
        if let Some(view) = existing {
            let mut styles = workspace_dialog::styles::read(&core, &view);
            let mut all = view.tabs.clone();
            all.extend(tabs);
            styles.resize(all.len(), Default::default());
            let message = match core.workspace_edit(
                &view,
                Map::from_iter([
                    ("name".to_owned(), json!(view.name)),
                    ("tabs".to_owned(), json!(all)),
                ]),
            ) {
                Ok(view) => {
                    if workspace_dialog::styles::write(&core, &view, styles).is_ok() {
                        strings::added_to_workspace(&view.name)
                    } else {
                        tr(
                            "Hosts added. Could not update local tab settings.",
                            "Хосты добавлены. Не удалось обновить локальные настройки вкладок.",
                        )
                        .to_owned()
                    }
                }
                Err(error) => {
                    tracing::info!(code = error.code(), "workspace not saved");
                    crate::language::label(strings::FAILED).to_owned()
                }
            };
            cx.emit(HostsEvent::Toast(message.into()));
        } else {
            let screen = cx.weak_entity();
            workspace_dialog::edit(
                self.state.clone(),
                Draft::New(tabs),
                window,
                cx,
                move |name, cx| {
                    let _ = screen.update(cx, |_, cx| {
                        cx.emit(HostsEvent::Toast(strings::added_to_workspace(name).into()));
                    });
                },
            );
        }
    }

    /// Copy to ▸ a group (lead decision 7): a copy of every host with the
    /// same label in the group (`None`: the top level).
    fn copy_hosts(&mut self, hosts: Vec<Uuid>, group: Option<Uuid>, cx: &mut Context<Self>) {
        if hosts.is_empty() {
            return;
        }
        let result = self
            .state
            .update(cx, |state, cx| state.copy_hosts_to(hosts, group, cx));
        match result {
            Ok(_) => {
                let name = group.and_then(|id| self.group(id).map(|group| group.name.clone()));
                cx.emit(HostsEvent::Toast(
                    strings::copied_to(name.as_deref()).into(),
                ));
            }
            Err(error) => {
                tracing::warn!(code = error.code(), "copy failed");
                cx.emit(HostsEvent::Toast(
                    crate::language::label(strings::FAILED).into(),
                ));
            }
        }
    }

    /// Remove: a confirmation dialog first (UI 2.4).
    fn confirm_remove(&mut self, records: Vec<Uuid>, window: &mut Window, cx: &mut Context<Self>) {
        if records.is_empty() {
            return;
        }
        if self.includes_profile(&records) {
            self.confirm_remove_profiles(records, window, cx);
            return;
        }
        let groups = records.iter().filter(|id| self.is_group(**id)).count();
        let non_empty = records
            .iter()
            .filter_map(|id| self.group(*id))
            .filter(|group| group.child_count > 0)
            .count();
        let name = match records.as_slice() {
            [id] => self.title_of(*id),
            _ => None,
        };
        let title = strings::remove_title(records.len(), groups);
        let body = strings::remove_body(name.as_deref(), records.len(), non_empty);
        let generation = self.state.read(cx).records_generation();
        let vault = self.state.read(cx).vault_id();
        let screen = cx.entity().downgrade();
        dialogs::open_remove_confirmation(title, body, window, cx, move |window, cx| {
            let _ = screen.update(cx, |screen, cx| {
                let state = screen.state.read(cx);
                if state.vault_id() != vault
                    || state.records_generation() != generation
                    || screen.selected_on_screen(cx) != records
                {
                    cx.emit(HostsEvent::Toast(
                        crate::language::tr(
                            "List changed. Review your selection before removing.",
                            "Список изменился. Проверьте выделение перед удалением.",
                        )
                        .into(),
                    ));
                    return;
                }
                screen.remove_now(records.clone(), name.clone(), cx);
                screen.focus.focus(window, cx);
            });
        });
    }

    /// Removes the records and offers Undo for 5 seconds.
    pub fn remove_now(&mut self, records: Vec<Uuid>, name: Option<String>, cx: &mut Context<Self>) {
        let count = records.len();
        let result = self
            .state
            .update(cx, |state, cx| state.delete_records(records, cx));
        match result {
            Ok(result) => {
                let deleted = result.deleted;
                let state = self.state.clone();
                cx.emit(HostsRequest::ToastWithAction {
                    message: strings::removed(name.as_deref(), count).into(),
                    action: ToastAction {
                        id: "toast-undo".into(),
                        label: crate::language::label(strings::UNDO).into(),
                        run: Rc::new(move |_, cx| {
                            let deleted = deleted.clone();
                            if let Err(error) =
                                state.update(cx, |state, cx| state.restore_records(deleted, cx))
                            {
                                tracing::warn!(code = error.code(), "undo of remove failed");
                            }
                        }),
                    },
                });
            }
            Err(error) => {
                tracing::warn!(code = error.code(), "remove failed");
                cx.emit(HostsEvent::Toast(
                    crate::language::label(strings::FAILED).into(),
                ));
            }
        }
    }

    // -- Drag and drop ---------------------------------------------------------------

    /// The value of a drag that starts on `card`.
    fn drag_value(&self, card: Uuid, cx: &App) -> DraggedCards {
        let ids = self.menu_targets(card, cx);
        let groups: Vec<Uuid> = ids
            .iter()
            .copied()
            .filter(|id| self.is_group(*id))
            .collect();
        let label: SharedString = match ids.as_slice() {
            [id] => self.title_of(*id).unwrap_or_default().into(),
            _ => format!("{} items", ids.len()).into(),
        };
        DraggedCards {
            ids,
            origin: card,
            groups,
            label,
        }
    }

    /// Whether a drop onto group `target` is allowed (never into itself or
    /// below a dragged group).
    fn can_drop_into(&self, dragged: &DraggedCards, target: Option<Uuid>) -> bool {
        if self.includes_profile(&dragged.ids) {
            return false;
        }
        let Some(target) = target else {
            return true;
        };
        !dragged
            .groups
            .iter()
            .any(|group| subtree_of(&self.groups, *group).contains(&target))
    }

    /// Whether dragging reorders cards: Manual sort, a folder (no filter),
    /// hosts only.
    fn can_reorder(&self, dragged: &DraggedCards, target: Uuid) -> bool {
        self.sort == HostsSort::Manual
            && !self.filter.is_active()
            && !self.includes_profile(&dragged.ids)
            && dragged.groups.is_empty()
            && !dragged.ids.contains(&target)
    }

    /// Drop on a group card or a breadcrumb: move into it (any sort mode).
    fn drop_into(&mut self, dragged: &DraggedCards, target: Option<Uuid>, cx: &mut Context<Self>) {
        if !self.can_drop_into(dragged, target) {
            return;
        }
        let ids: Vec<Uuid> = dragged
            .ids
            .iter()
            .copied()
            .filter(|id| Some(*id) != target)
            .collect();
        self.move_records(ids, target, cx);
    }

    /// Drop on a host card in Manual mode: the dragged hosts go before the
    /// target when they came from below it, else after it.
    fn drop_on_host(&mut self, dragged: &DraggedCards, target: Uuid, cx: &mut Context<Self>) {
        if !self.can_reorder(dragged, target) {
            return;
        }
        let order = self.visible_host_ids();
        let from = order.iter().position(|id| *id == dragged.origin);
        let to = order.iter().position(|id| *id == target);
        let position = match (from, to) {
            (Some(from), Some(to)) if from > to => MovePosition::Before { record_id: target },
            _ => MovePosition::After { record_id: target },
        };
        let location = self.state.read(cx).location();
        let ids = dragged.ids.clone();
        let result = self.state.update(cx, |state, cx| {
            state.move_records_to(ids, location, position, cx)
        });
        if let Err(error) = result {
            tracing::warn!(code = error.code(), "reorder failed");
            cx.emit(HostsEvent::Toast(
                crate::language::label(strings::FAILED).into(),
            ));
        }
    }
}

/// The first host whose label or address equals `text` (case-insensitive).
/// Also the new tab search's exact match (UI 6).
pub(crate) fn exact_match(hosts: &[HostItem], text: &str) -> Option<Uuid> {
    let exact = hosts
        .iter()
        .find(|host| host.label.as_deref() == Some(text) || host.address == text);
    exact
        .or_else(|| {
            hosts.iter().find(|host| {
                host.label
                    .as_deref()
                    .is_some_and(|label| label.eq_ignore_ascii_case(text))
                    || host.address.eq_ignore_ascii_case(text)
            })
        })
        .map(|host| host.record_id)
}

/// Arrow navigation over two sections (groups, then hosts), each laid out
/// in rows of `columns`. Up from the first host row goes to the last group
/// row; down from the last group row goes to the first host row. Snippets
/// use it for their folders, then snippets.
pub(crate) fn sections_target(
    groups: usize,
    hosts: usize,
    current: Option<usize>,
    columns: usize,
    arrow: layout::Arrow,
) -> Option<usize> {
    use layout::Arrow;
    let total = groups + hosts;
    if total == 0 {
        return None;
    }
    let Some(current) = current.filter(|current| *current < total) else {
        return Some(0);
    };
    let columns = columns.max(1);
    let (start, len) = if current < groups {
        (0, groups)
    } else {
        (groups, hosts)
    };
    let local = current - start;
    let next = layout::arrow_target(Some(local), len, columns, arrow).unwrap_or(local);
    if next != local {
        return Some(start + next);
    }
    let column = local % columns;
    let in_groups = start == 0 && groups > 0;
    match arrow {
        Arrow::Down if in_groups && hosts > 0 => Some(groups + column.min(hosts - 1)),
        Arrow::Right if in_groups && hosts > 0 && local + 1 == len => Some(groups),
        Arrow::Up if !in_groups && groups > 0 && local < columns => {
            let last_row = (groups - 1) / columns * columns;
            Some((last_row + column).min(groups - 1))
        }
        Arrow::Left if !in_groups && groups > 0 && local == 0 => Some(groups - 1),
        _ => Some(current),
    }
}
