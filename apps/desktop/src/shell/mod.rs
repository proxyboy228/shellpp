//! The shell of an unlocked window (UI 1): the top bar, then the content of
//! the active top-bar tab:
//!
//! - Vaults: the sidebar (UI 1.2), the main area with the toasts at its
//!   bottom center, and the details panel on the right (UI 1.3);
//! - SSH and local terminal tabs: their panes ([`PaneGroup`], UI 4.7), each
//!   with its session (`crate::session_ui`), and the terminal sidebar on the
//!   right when it is shown (UI 4.2; `crate::terminal_sidebar`);
//! - SFTP and RDP: standalone views without terminal panes.
//!
//! Session tabs (UI 1.1, 4.4, 4.6, 4.7, 12.5): a session opens from a
//! double click or Enter on a card, Quick Connect, the host panel's Connect
//! and the search bar's quick connect; the Terminal button, New Local
//! Terminal and Ctrl+L (outside a terminal) open a local terminal. Alt held
//! on these opens the session in a new window (UI 2.4). A tab shows the
//! active pane's OS icon (the server icon until the OS is known), its title
//! (or the one set with Rename), the state dot (the worst state of its
//! panes) and the type icon; the close button replaces the OS icon on the
//! active and the hovered tab; a right click opens the tab menu
//! ([`tab_menu`]). Ctrl+1..9, Alt+Left/Right, Ctrl+Shift+T, Ctrl+Shift+K and
//! Ctrl+Shift+W work everywhere, a terminal included; Ctrl+T and Ctrl+K
//! only outside a terminal. Ctrl+Shift+W closes the active pane of a tab
//! with splits, else the tab. When the active tab closes, the left neighbor
//! (else the right one, else Vaults) becomes active (UI 4.6). Tabs that do
//! not fit scroll sideways: the wheel scrolls the strip, and the active tab
//! always scrolls into view (UI 1.1).
//!
//! Windows (UI 1.4; lead decision L3): every window has its own shell; the
//! app state, the session layer and the lock are shared. Window > New
//! Window, Duplicate in a New Window and Alt on a connect action open
//! another window at the size of the current one, offset by `--space-6`
//! ([`windows`]). Restore (UI 6; lead decision L5) is in [`restore`].
//!
//! Other modules talk to the shell through events (`HostsEvent`,
//! `HostsRequest`, `PanelEvent`, `PanelRequest`, `PaneGroupEvent`) or the
//! window-level functions [`show_toast`], [`notify`], [`in_development`] and
//! [`open_session_tab`].

pub mod actions;
pub mod app_menu;
pub mod broadcast_dialog;
mod command_status;
pub mod details;
#[cfg(any(test, target_os = "macos"))]
pub(crate) mod macos;
pub mod notifications;
mod palette;
mod rdp_tabs;
mod recovery;
mod sftp_background;
mod tab_drag;
mod tab_overview;
mod transfers;
#[cfg(test)]
pub(crate) use command_status::TestTerminalAccess;
use tab_drag::TabDrag;
pub mod placeholder;
pub(crate) mod placement;
pub mod restore;
pub mod serial_dialog;
pub mod sessions;
pub mod shortcuts;
pub mod sidebar;
pub mod strings;
pub mod tab_menu;
pub mod title_bar;
mod tmux;
pub mod toasts;
pub mod windows;

use gpui::{
    Animation, AnimationExt as _, AnyElement, AnyWindowHandle, App, AppContext as _, ClickEvent,
    Context, DragMoveEvent, Entity, FocusHandle, Global, IntoElement, KeyDownEvent,
    ParentElement as _, Pixels, Render, ScrollHandle, SharedString, Styled as _, Subscription,
    WeakEntity, WeakFocusHandle, Window, div, prelude::*, px,
};
use gpui_kit::TestSupportExt as _;
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::button::ButtonVariant;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::{
    ActiveTheme as _, IconName, Selectable as _, WindowExt as _, h_flex, v_flex,
};
use uuid::Uuid;

use crate::hosts::{self, HostsEvent, HostsRequest, HostsScreen};
use crate::i18n;
use crate::new_tab::{NewTabEvent, NewTabPage, OpenTab, SearchOverlay};
use crate::panels::{GroupPanel, HostPanel, PanelEvent, PanelRequest};
use crate::panes::{Direction, Layout, PaneGroup, PaneGroupEvent, PaneStatus, PaneTarget};
use crate::session_ui::{Phase, SessionPane};
use crate::state::AppState;
use crate::terminal_sidebar::{FindInTerminal, SidebarTarget, TerminalSidebar};
use crate::theme::{self, metrics, motion};

pub use actions::{KEY_CONTEXT, ShowSftp, ShowVaults, bind_keys};
pub use details::DetailsHeader;
pub use notifications::Notifications;
pub use sessions::{SessionId, SessionKind, SessionRequest, SessionTab, SessionTabs};
pub use sidebar::Section;
pub use toasts::{Toast, Toasts};

use actions::*;

/// The top-bar tab whose content is on display.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TopTab {
    #[default]
    Vaults,
    Sftp,
    Session(SessionId),
}

/// The details panel (UI 1.3).
#[derive(Clone, Debug)]
pub enum Panel {
    Host(Entity<HostPanel>),
    Group(Entity<GroupPanel>),
    Rdp { id: Uuid, connect: FocusHandle },
}

/// The record a details panel showed when the app locked (UI 13.3: unlock
/// brings it back).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PanelTarget {
    Host(Uuid),
    Group(Uuid),
    Rdp(Uuid),
}

/// The shell of each open window, so window-level calls find it.
#[derive(Default)]
struct ShellRegistry(Vec<(AnyWindowHandle, WeakEntity<Shell>)>);

impl Global for ShellRegistry {}

/// The shell of `window` (none while locked).
pub fn shell_for(window: &Window, cx: &App) -> Option<Entity<Shell>> {
    let id = window.window_handle().window_id();
    cx.try_global::<ShellRegistry>()?
        .0
        .iter()
        .rev()
        .find(|(handle, _)| handle.window_id() == id)
        .and_then(|(_, shell)| shell.upgrade())
}

/// Text fields of the window chrome that automatic focus requests of panes
/// must not take the focus from (the Rename field of a tab, UI 4.4): such a
/// request waits until the field has closed, or the field would end its
/// edit on the blur.
#[derive(Default)]
struct HeldFocus(Vec<WeakFocusHandle>);

impl Global for HeldFocus {}

/// Whether the focused element of `window` is a field that panes leave
/// alone ([`HeldFocus`]): their automatic focus requests wait meanwhile.
pub fn pane_focus_held(window: &Window, cx: &App) -> bool {
    cx.try_global::<HeldFocus>().is_some_and(|held| {
        held.0
            .iter()
            .filter_map(WeakFocusHandle::upgrade)
            .any(|handle| handle.is_focused(window))
    })
}

fn hold_focus(handle: &FocusHandle, cx: &mut App) {
    let held = cx.default_global::<HeldFocus>();
    held.0.retain(|weak| weak.upgrade().is_some());
    held.0.push(handle.downgrade());
}

fn release_focus(handle: &FocusHandle, cx: &mut App) {
    if cx.has_global::<HeldFocus>() {
        cx.global_mut::<HeldFocus>()
            .0
            .retain(|weak| weak.upgrade().is_some_and(|held| held != *handle));
    }
}

/// A snippet run on two to four hosts in a split tab (UI 9.4, D81): one pane
/// per host, the script typed in each once it connects.
pub fn open_split_run(
    title: String,
    hosts: Vec<Uuid>,
    script: String,
    window: &mut Window,
    cx: &mut App,
) {
    with_shell(window, cx, move |shell, _, cx| {
        if shell.open_split_run(title, &hosts, script, cx).is_none() {
            shell.toast(crate::language::label(strings::SPLIT_RUN_TOO_FEW), cx);
        }
    });
}

/// The panes of a split run: 2 side by side, 3 in a row, 4 in a grid;
/// `None` for fewer than two or more than four.
fn split_run_layout(targets: Vec<PaneTarget>) -> Option<Layout<PaneTarget>> {
    fn split(
        direction: Direction,
        ratio: f32,
        first: Layout<PaneTarget>,
        second: Layout<PaneTarget>,
    ) -> Layout<PaneTarget> {
        Layout::Split {
            direction,
            ratio,
            first: Box::new(first),
            second: Box::new(second),
        }
    }
    let mut leaves: Vec<Layout<PaneTarget>> = targets.into_iter().map(Layout::leaf).collect();
    match leaves.len() {
        2 => {
            let second = leaves.pop()?;
            let first = leaves.pop()?;
            Some(split(Direction::Row, 0.5, first, second))
        }
        3 => {
            let third = leaves.pop()?;
            let second = leaves.pop()?;
            let first = leaves.pop()?;
            Some(split(
                Direction::Row,
                1. / 3.,
                first,
                split(Direction::Row, 0.5, second, third),
            ))
        }
        4 => {
            let fourth = leaves.pop()?;
            let third = leaves.pop()?;
            let second = leaves.pop()?;
            let first = leaves.pop()?;
            Some(split(
                Direction::Column,
                0.5,
                split(Direction::Row, 0.5, first, second),
                split(Direction::Row, 0.5, third, fourth),
            ))
        }
        _ => None,
    }
}

/// Runs `f` on the window's shell after the current update, when no view is
/// borrowed. Does nothing when the window shows no shell.
fn with_shell(
    window: &mut Window,
    cx: &mut App,
    f: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>) + 'static,
) {
    let Some(shell) = shell_for(window, cx) else {
        tracing::debug!("no shell in this window");
        return;
    };
    window.defer(cx, move |window, cx| {
        shell.update(cx, |shell, cx| f(shell, window, cx));
    });
}

/// Opens a sidebar section of the window's Vaults tab (from a dialog: the
/// Recently deleted button of Account & Sync).
pub fn open_section(section: Section, window: &mut Window, cx: &mut App) {
    with_shell(window, cx, move |shell, window, cx| {
        shell.go_to_section(section, window, cx)
    });
}

/// Undo the newest still-visible removal or bulk edit in this window. Run after the
/// list key handler has released the screen that may own the undo callback.
pub(crate) fn undo_last(window: &mut Window, cx: &mut App) {
    let Some(shell) = shell_for(window, cx) else {
        return;
    };
    window.defer(cx, move |window, cx| {
        let toasts = shell.read(cx).toasts().clone();
        if let Some(handler) = toasts.update(cx, |stack, cx| stack.take_undo(cx)) {
            handler(window, cx);
        }
    });
}

/// Shows a toast at the bottom of the window's main area (5 s).
pub fn show_toast(toast: impl Into<Toast>, window: &mut Window, cx: &mut App) {
    let toast = toast.into();
    with_shell(window, cx, move |shell, _, cx| shell.push_toast(toast, cx));
}

/// Adds a notification to the notification center and shows it as a toast
/// (UI 1.5).
pub fn notify(toast: impl Into<Toast>, window: &mut Window, cx: &mut App) {
    let toast = toast.into();
    let message = toast.message().clone();
    let list = Notifications::global(cx);
    window.defer(cx, move |_, cx| {
        list.update(cx, |list, cx| {
            list.push(message, cx);
        });
    });
    show_toast(toast, window, cx);
}

/// The "In development" placeholder of an action whose target is not built
/// yet (audit decision 1): a toast "`feature`: In development".
pub fn in_development(feature: &str, window: &mut Window, cx: &mut App) {
    show_toast(i18n::placeholder::feature(feature), window, cx);
}

/// The window of every open shell, with the shell.
fn all_windows(cx: &App) -> Vec<(AnyWindowHandle, Entity<Shell>)> {
    cx.try_global::<ShellRegistry>()
        .map(|registry| {
            registry
                .0
                .iter()
                .filter_map(|(handle, shell)| Some((*handle, shell.upgrade()?)))
                .collect()
        })
        .unwrap_or_default()
}

/// A click on a system notification: the signature question of a pane
/// (D68) brings its window to the front with the pane's tab.
pub fn open_notification(tag: &str, cx: &mut App) {
    for (handle, shell) in all_windows(cx) {
        let pane = shell.read(cx).groups().into_iter().find_map(|group| {
            group
                .read(cx)
                .sessions()
                .into_iter()
                .map(|pane| pane.entity_id())
                .find(|pane| crate::session_ui::signature_tag(*pane) == tag)
        });
        let Some(pane) = pane else {
            continue;
        };
        if shell.update(cx, |shell, cx| shell.show_pane_of(pane, cx)) {
            let _ = handle.update(cx, |_, window, _| window.activate_window());
            return;
        }
    }
}

/// The shell of every open window.
pub(crate) fn all_shells(cx: &App) -> Vec<Entity<Shell>> {
    cx.try_global::<ShellRegistry>()
        .map(|registry| {
            registry
                .0
                .iter()
                .filter_map(|(_, shell)| shell.upgrade())
                .collect()
        })
        .unwrap_or_default()
}

/// Saves the pending edits of every window's details panel (a window
/// closes, the app quits): the autosave waits 500 ms, and dropping the
/// panel would drop the edit.
pub fn flush_all_panels(cx: &mut App) {
    for shell in all_shells(cx) {
        shell.update(cx, |shell, cx| shell.flush_panel(cx));
    }
}

/// The app quits: every window's sessions end (their connection log
/// entries close), the tabs let go of them, and the session layer shuts
/// down and is dropped, so the core can close its files afterwards (a
/// temporary profile can only be deleted then). Call it before
/// `AppState::shutdown`.
pub fn release_all_sessions(cx: &mut App) {
    for shell in all_shells(cx) {
        shell.update(cx, |shell, cx| {
            shell.shutdown_sftp(cx);
            shell.lock_rdp_tabs(cx);
            for group in shell.groups() {
                group.update(cx, |group, cx| group.release(cx));
            }
        });
    }
    crate::sessions::ui::shutdown(cx);
    if cx.has_global::<crate::sessions::ui::Sessions>() {
        drop(cx.remove_global::<crate::sessions::ui::Sessions>());
    }
}

/// Locks the app (UI 13.3) from outside a shell: Ctrl+Shift+L that no view
/// handled, and a due auto-lock. The open tabs are saved for Restore while
/// the keys are there ([`restore::save_last_session`]); every window's
/// details panel saves its pending edits and closes first, then the core
/// locks once. Does nothing while locked.
pub fn lock_all(state: &Entity<AppState>, cx: &mut App) {
    if !state.read(cx).is_unlocked() {
        return;
    }
    restore::save_last_session(state, None, cx);
    for shell in all_shells(cx) {
        shell.update(cx, |shell, cx| shell.suspend_panel(cx));
    }
    if let Err(error) = state.update(cx, |state, cx| state.lock(cx)) {
        tracing::warn!(code = error.code(), "lock failed");
    }
}

/// Ctrl+Shift+L that no view handled: a kit dialog (Settings, a
/// confirmation) has the focus, so the shell is not on the dispatch path.
/// Locks like the shell's own handler; does nothing while locked (UI 13.3).
fn lock_from_anywhere(_: &LockApp, cx: &mut App) {
    let state = all_shells(cx)
        .first()
        .map(|shell| shell.read(cx).state.clone());
    if let Some(state) = state {
        lock_all(&state, cx);
    }
}

/// Automatic checks share the manual check's signed result and the same
/// operation across windows. Never interrupt a download or a staged update.
pub(crate) fn check_updates_if_due(core: &std::sync::Arc<shellpp_core::Core>, cx: &mut App) {
    if crate::updates::flow::status(cx).busy() {
        return;
    }
    let Ok(values) = core.settings_get() else {
        return;
    };
    let values: serde_json::Map<String, serde_json::Value> = values.into_iter().collect();
    if !crate::updates::due_at_launch(&values, crate::updates::now()) {
        return;
    }
    let previous = crate::updates::found(cx).map(|(version, _)| version);
    crate::updates::flow::check_now(Some(core.clone()), cx, move |result, cx| {
        if let Ok(crate::updates::Outcome::Newer { version, .. }) = result {
            announce_update(&version, previous.as_deref(), cx);
        }
    });
}

fn announce_update(version: &str, previous: Option<&str>, cx: &mut App) {
    if previous == Some(version) {
        return;
    }
    for shell in all_shells(cx) {
        shell.update(cx, |shell, cx| shell.push_toast(update_toast(version), cx));
    }
}

fn update_toast(version: &str) -> Toast {
    Toast::new(crate::updates::strings::available(version)).action_with_id(
        "toast-update-open",
        crate::language::tr("View update", "К обновлению"),
        |window, cx| window.dispatch_action(Box::new(OpenUpdates), cx),
    )
}

/// Zoom In / Zoom Out / Actual Size outside a shell (UI 1.4, D96): kept in
/// the settings when a vault is open.
fn zoom_from_anywhere(up: Option<bool>, cx: &mut App) {
    let core = all_shells(cx)
        .first()
        .and_then(|shell| shell.read(cx).state.read(cx).core().cloned());
    crate::theme::zoom::change(core.as_deref(), up, cx);
}

/// Opens a session tab and makes it active.
pub fn open_session_tab(request: SessionRequest, window: &mut Window, cx: &mut App) {
    with_shell(window, cx, move |shell, _, cx| {
        shell.open_session(request, cx);
    });
}

pub(crate) fn local_directory(path: std::path::PathBuf, window: &mut Window, cx: &mut App) {
    with_shell(window, cx, move |shell, _, cx| {
        shell.open_target(
            PaneTarget::LocalIn(crate::sessions::LocalDirectory(path)),
            None,
            cx,
        );
    });
}

/// What a session tab shows.
enum TabContent {
    /// SSH and local terminal tabs: their panes (UI 4.1, 4.7).
    Panes {
        group: Entity<PaneGroup>,
        /// The active pane's session, kept for [`Shell::pane`] (refreshed
        /// whenever the group changes).
        active: Option<Entity<SessionPane>>,
        _subscriptions: [Subscription; 2],
    },
    /// The new tab page (UI 6) until a target is chosen; created at the
    /// next render (it needs the window).
    NewTab {
        page: Option<(Entity<NewTabPage>, Subscription)>,
    },
    /// Connect → with SFTP (UI 5.1): the dual-pane manager with the host on
    /// the right; created at the next render (it needs the window).
    Sftp {
        host: Uuid,
        initial_folder: Option<String>,
        screen: Option<Entity<crate::sftp::SftpScreen>>,
    },
    /// A direct RDP form. The saved host id supplies the initial address
    /// once, never a username, password, SSH port or terminal target.
    Rdp {
        prefill: Option<Uuid>,
        view: Option<(Entity<crate::rdp::RdpTab>, [Subscription; 2])>,
    },
    /// A request missing its target or configuration.
    Placeholder,
}

/// The inline Rename of a tab (UI 4.4): its field and the field's events.
struct Rename {
    tab: SessionId,
    input: Entity<InputState>,
    /// The field's focus, held from the panes while it is open.
    focus: FocusHandle,
    _subscription: Subscription,
}

pub struct Shell {
    state: Entity<AppState>,
    top_tab: TopTab,
    sessions: SessionTabs,
    unread_output: std::collections::HashSet<SessionId>,
    command_results: std::collections::HashMap<SessionId, u8>,
    pinned: std::collections::HashSet<SessionId>,
    marked: std::collections::HashMap<SessionId, shellpp_core::service::dto::TagColor>,
    sleeping: std::collections::HashSet<SessionId>,
    recent: Vec<SessionId>,
    recently_closed: Vec<restore::TabSnapshot>,
    section: Section,
    sidebar_visible: bool,
    _placement: Subscription,
    geometry: Option<placement::Geometry>,
    layout_task: Option<gpui::Task<()>>,
    _checkpoint: gpui::Task<()>,
    /// Owned by the dialog's builder, including when another modal has focus.
    exit_confirmation: std::rc::Weak<()>,
    hosts: Entity<HostsScreen>,
    /// The Known Hosts section (UI 10.1), with its own details panel.
    known_hosts: Entity<crate::known_hosts::KnownHostsScreen>,
    forwarding: Entity<crate::forwarding::ForwardingScreen>,
    snippets: Entity<crate::snippets::SnippetsScreen>,
    logs: Entity<crate::logs::LogsScreen>,
    /// Recently deleted (UI 14), below the sidebar's separator.
    trash: Entity<crate::trash::TrashScreen>,
    sftp: Entity<crate::sftp::SftpScreen>,
    background_sftp: Vec<sftp_background::BackgroundTab>,
    /// The Keychain section (UI 7), with its own details panel.
    keychain: Entity<crate::keychain::KeychainScreen>,
    panel: Option<Panel>,
    /// Contains all inputs in the host or group form, without adding a Tab stop.
    details_focus: FocusHandle,
    details_width: Pixels,
    /// The search bar holds a connectable address (lead decision 3: the
    /// host panel's Connect is neutral meanwhile).
    search_has_address: bool,
    toasts: Entity<Toasts>,
    notifications: Entity<Notifications>,
    focus: FocusHandle,
    /// Keyboard focus stops: Vaults and SFTP tabs, the sidebar items (in
    /// `Section::ITEMS` order), the session tabs.
    vaults_focus: FocusHandle,
    sftp_focus: FocusHandle,
    nav_focus: [FocusHandle; 7],
    session_focus: Vec<(SessionId, FocusHandle)>,
    vertical_tabs: bool,
    /// Both tab strips have the same direct children in session order.
    tab_scroll: ScrollHandle,
    /// Width in design pixels on the last frame, including the effect of zoom.
    tab_viewport_width: Pixels,
    tab_switcher: tab_overview::Switcher,
    #[cfg(any(windows, test))]
    tab_drag: Option<(SessionId, WeakEntity<tab_drag::Preview>)>,
    /// Reveal the active tab once more after the next frame (see
    /// [`Shell::reveal_active_tab`]).
    reveal_after_frame: bool,
    /// The content of every session tab.
    contents: Vec<(SessionId, TabContent)>,
    /// The terminal sidebar of this window (UI 4.2), shown on the right of
    /// a session tab.
    terminal_sidebar: Entity<TerminalSidebar>,
    /// The tab being renamed in place, if any.
    renaming: Option<Rename>,
    /// The tabs of Broadcast input (UI 4.4, D86): what is typed in a
    /// member pane of one goes to the member panes of all.
    broadcast_tabs: Vec<SessionId>,
    /// The Ctrl+K search over this window (UI 6), while open.
    search: Option<(Entity<SearchOverlay>, Subscription)>,
    /// Give the keyboard focus back to the shell at the next render (the
    /// active tab changed to one without a terminal).
    focus_shell: bool,
    /// Focus the active new tab page or RDP tab at the next render.
    focus_page: bool,
    _subscriptions: Vec<Subscription>,
    /// Subscriptions to the open details panel (replaced with the panel).
    panel_subscriptions: Vec<Subscription>,
    /// The panel closed by the last lock, reopened after unlock.
    panel_before_lock: Option<PanelTarget>,
}

impl std::fmt::Debug for Shell {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Shell")
            .field("top_tab", &self.top_tab)
            .field("section", &self.section)
            .finish_non_exhaustive()
    }
}

impl Shell {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let hosts = cx.new(|cx| HostsScreen::new(state.clone(), window, cx));
        let known_hosts =
            cx.new(|cx| crate::known_hosts::KnownHostsScreen::new(state.clone(), window, cx));
        let forwarding =
            cx.new(|cx| crate::forwarding::ForwardingScreen::new(state.clone(), window, cx));
        let snippets = cx.new(|cx| crate::snippets::SnippetsScreen::new(state.clone(), window, cx));
        let logs = cx.new(|cx| crate::logs::LogsScreen::new(state.clone(), window, cx));
        let trash = cx.new(|cx| crate::trash::TrashScreen::new(state.clone(), window, cx));
        let keychain = cx.new(|cx| crate::keychain::KeychainScreen::new(state.clone(), window, cx));
        let sftp = cx.new(|cx| crate::sftp::SftpScreen::new(state.clone(), window, cx));
        let toasts = cx.new(|_| Toasts::new());
        let notifications = Notifications::global(cx);
        let subscriptions = vec![
            cx.subscribe_in(&hosts, window, Self::on_hosts_event),
            cx.subscribe_in(&hosts, window, Self::on_hosts_request),
            cx.subscribe_in(
                &state,
                window,
                |shell, _, _: &crate::rdp::ProfilesChanged, window, cx| {
                    if let Some(Panel::Rdp { id, .. }) = &shell.panel {
                        if shell.hosts.read(cx).profile(*id).is_some() {
                            cx.notify();
                        } else if shell.details_focus.contains_focused(window, cx) {
                            shell.close_rdp_panel(window, cx);
                        } else {
                            shell.close_panel(cx);
                        }
                    }
                },
            ),
            cx.observe(&notifications, |_, _, cx| cx.notify()),
            cx.observe_window_activation(window, |shell, window, cx| {
                if !window.is_window_active() {
                    shell.hide_tab_switcher(cx);
                    shell.hosts.update(cx, |hosts, _| hosts.reset_last_click());
                }
            }),
            // The update button of the top bar follows the update found in
            // this run, whichever window checked (UI 1.1, D100).
            cx.observe_global::<crate::updates::Found>(|_, cx| cx.notify()),
        ];

        let this = cx.weak_entity();
        let registry = cx.default_global::<ShellRegistry>();
        registry.0.retain(|(_, shell)| shell.upgrade().is_some());
        registry.0.push((window.window_handle(), this));

        // Closing the window while sessions are active asks first (UI 1.4,
        // 4.6). An edit still waiting for the autosave is saved before the
        // window (and the panel with it) goes; the last window saves the
        // open tabs for Restore (UI 6).
        // macOS installed its minimize handler before unlock.
        #[cfg(not(target_os = "macos"))]
        {
            let this = cx.weak_entity();
            window.on_window_should_close(cx, move |window, cx| match this.upgrade() {
                Some(shell) => window_may_close(&shell, window, cx),
                None => true,
            });
        }

        // Session tabs start through the session layer (`crate::sessions`,
        // installed at startup); tests install their own launcher first.
        if !cx.has_global::<crate::session_ui::Launcher>() {
            cx.set_global(crate::session_ui::Launcher(std::rc::Rc::new(
                crate::session_ui::bridge::Bridge,
            )));
        }
        // The terminals follow the `terminal.*` settings (Settings >
        // Terminal replaces the global after each change).
        if let Some(core) = state.read(cx).core().cloned() {
            crate::settings::terminal::TerminalPrefs::refresh(&core, cx);
            // The user's shortcuts (UI 12.5) on top of the defaults.
            shortcuts::apply_stored(&core, cx);
        }
        // The user's keyword highlighting rules (UI 12.4, D77).
        crate::terminal::highlight::load(&state, cx);
        // What Restore offers: the tabs of the previous launch, read once
        // at the first unlock (UI 6).
        if restore::load_previous_launch(&state, cx)
            && restore::can_restore(cx)
            && let Some(mode) = state
                .read(cx)
                .core()
                .map(|core| restore::restore_mode(core))
            && matches!(mode.as_str(), "auto" | "layout")
        {
            let weak = cx.weak_entity();
            window.defer(cx, move |window, cx| {
                let _ = weak.update(cx, |shell, cx| {
                    if shell
                        .state
                        .read(cx)
                        .core()
                        .is_some_and(|core| restore::restore_mode(core) == mode)
                    {
                        restore::restore_previous_launch(shell, window, cx);
                    }
                });
            });
        }
        let terminal_sidebar = cx.new(|cx| TerminalSidebar::new(state.clone(), window, cx));

        // Shortcuts live in the shell's key context: keep the focus inside
        // the shell from the start (not in the search bar, UI 2.1). The
        // shell replaces the lock screens, so their focus goes with them.
        let focus = cx.focus_handle();
        window.focus(&focus, cx);

        let (section, sidebar_visible, details_width, vertical_tabs) =
            placement::layout(&state, cx);
        let placement =
            cx.observe_window_bounds(window, |this, window, cx| this.queue_geometry(window, cx));
        Self {
            state,
            _placement: placement,
            geometry: placement::Geometry::capture(window, cx),
            layout_task: None,
            _checkpoint: placement::checkpoints(cx),
            top_tab: TopTab::Vaults,
            sessions: SessionTabs::default(),
            unread_output: Default::default(),
            command_results: Default::default(),
            pinned: Default::default(),
            marked: Default::default(),
            sleeping: Default::default(),
            recent: Vec::new(),
            recently_closed: Vec::new(),
            section,
            sidebar_visible,
            exit_confirmation: Default::default(),
            hosts,
            known_hosts,
            forwarding,
            snippets,
            logs,
            trash,
            sftp,
            background_sftp: Vec::new(),
            keychain,
            panel: None,
            details_focus: cx.focus_handle(),
            details_width,
            search_has_address: false,
            toasts,
            notifications,
            focus,
            vaults_focus: cx.focus_handle().tab_stop(true),
            sftp_focus: cx.focus_handle().tab_stop(true),
            nav_focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            session_focus: Vec::new(),
            vertical_tabs,
            tab_scroll: ScrollHandle::new(),
            tab_viewport_width: px(0.),
            tab_switcher: Default::default(),
            #[cfg(any(windows, test))]
            tab_drag: None,
            reveal_after_frame: false,
            contents: Vec::new(),
            terminal_sidebar,
            renaming: None,
            broadcast_tabs: Vec::new(),
            search: None,
            focus_shell: false,
            focus_page: false,
            _subscriptions: subscriptions,
            panel_subscriptions: Vec::new(),
            panel_before_lock: None,
        }
    }

    pub fn top_tab(&self) -> TopTab {
        self.top_tab
    }

    pub fn section(&self) -> Section {
        self.section
    }

    pub fn sessions(&self) -> &SessionTabs {
        &self.sessions
    }

    pub fn hosts_screen(&self) -> &Entity<HostsScreen> {
        &self.hosts
    }

    pub fn sftp_screen(&self) -> &Entity<crate::sftp::SftpScreen> {
        &self.sftp
    }

    pub fn known_hosts_screen(&self) -> &Entity<crate::known_hosts::KnownHostsScreen> {
        &self.known_hosts
    }

    pub fn forwarding_screen(&self) -> &Entity<crate::forwarding::ForwardingScreen> {
        &self.forwarding
    }

    pub fn snippets_screen(&self) -> &Entity<crate::snippets::SnippetsScreen> {
        &self.snippets
    }

    pub fn trash_screen(&self) -> &Entity<crate::trash::TrashScreen> {
        &self.trash
    }

    pub fn logs_screen(&self) -> &Entity<crate::logs::LogsScreen> {
        &self.logs
    }

    pub fn keychain_screen(&self) -> &Entity<crate::keychain::KeychainScreen> {
        &self.keychain
    }

    pub fn toasts(&self) -> &Entity<Toasts> {
        &self.toasts
    }

    pub fn panel(&self) -> Option<&Panel> {
        self.panel.as_ref()
    }

    pub fn details_width(&self) -> Pixels {
        self.details_width
    }

    pub fn is_sidebar_visible(&self) -> bool {
        self.sidebar_visible
    }

    /// The shell's focus handle (the app menu dispatches its actions here).
    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    pub fn set_top_tab(&mut self, tab: TopTab, cx: &mut Context<Self>) {
        if let TopTab::Session(id) = tab
            && self.sessions.get(id).is_none()
        {
            return;
        }
        let previous = self.top_tab;
        if let TopTab::Session(id) = previous
            && previous != tab
        {
            self.recent.retain(|other| *other != id);
            self.recent.push(id);
        }
        self.switch_content(tab, cx);
        self.reveal_active_tab();
        // Into a session tab, or out of one whose terminal had the focus.
        let session = |tab: TopTab| matches!(tab, TopTab::Session(_));
        if previous != tab && (session(tab) || session(previous)) {
            self.focus_active_tab(cx);
        }
        cx.notify();
    }

    /// Scrolls the session tab strip so that the active session tab is
    /// fully in view on activation, click or resize. The wheel can still
    /// scroll the strip away from it. GPUI scrolls with the
    /// strip's bounds of the frame before, and the bar changes with the
    /// active tab (the terminal sidebar button), so the reveal runs once
    /// more after the next frame.
    fn reveal_active_tab(&mut self) {
        self.scroll_to_active_tab();
        self.reveal_after_frame = true;
    }

    fn scroll_to_active_tab(&self) {
        if let TopTab::Session(id) = self.top_tab
            && let Some(index) = self.sessions.tabs().iter().position(|tab| tab.id() == id)
        {
            self.tab_scroll.scroll_to_item(index);
        }
    }

    /// After a tab change: the keyboard focus goes into the session tab's
    /// active pane (its terminal, dialog or host picker; UI 4.1, 4.7), else
    /// back to the shell, so that the shortcuts keep working when the
    /// focused terminal is no longer shown.
    fn focus_active_tab(&mut self, cx: &mut Context<Self>) {
        self.focus_shell = false;
        self.focus_page = false;
        match self.top_tab {
            TopTab::Session(id) => match (self.group(id).cloned(), self.content(id)) {
                (Some(group), _) => group.update(cx, |group, cx| group.request_focus(cx)),
                (None, Some(TabContent::NewTab { .. } | TabContent::Rdp { .. })) => {
                    self.focus_page = true
                }
                (None, _) => self.focus_shell = true,
            },
            TopTab::Vaults | TopTab::Sftp => self.focus_shell = true,
        }
    }

    /// The panes of session tab `id` (SSH and local terminal tabs).
    pub fn group(&self, id: SessionId) -> Option<&Entity<PaneGroup>> {
        match self.content(id)? {
            TabContent::Panes { group, .. } => Some(group),
            TabContent::NewTab { .. }
            | TabContent::Sftp { .. }
            | TabContent::Rdp { .. }
            | TabContent::Placeholder => None,
        }
    }

    /// The session of tab `id`'s active pane; `None` while that pane
    /// chooses a host, and for tabs without panes.
    pub fn pane(&self, id: SessionId) -> Option<&Entity<SessionPane>> {
        match self.content(id)? {
            TabContent::Panes { active, .. } => active.as_ref(),
            TabContent::NewTab { .. }
            | TabContent::Sftp { .. }
            | TabContent::Rdp { .. }
            | TabContent::Placeholder => None,
        }
    }

    fn content(&self, id: SessionId) -> Option<&TabContent> {
        self.contents
            .iter()
            .find(|(tab, _)| *tab == id)
            .map(|(_, content)| content)
    }

    /// Every pane group of this window, in tab order.
    fn groups(&self) -> Vec<Entity<PaneGroup>> {
        self.sessions
            .tabs()
            .iter()
            .filter_map(|tab| self.group(tab.id()).cloned())
            .collect()
    }

    /// The terminal sidebar of this window (UI 4.2).
    pub fn terminal_sidebar(&self) -> &Entity<TerminalSidebar> {
        &self.terminal_sidebar
    }

    /// State dot: the RDP connection or the worst state of a tab's panes.
    pub fn tab_status(&self, id: SessionId, cx: &App) -> Option<PaneStatus> {
        if self.sleeping.contains(&id) {
            return None;
        }
        match self.content(id)? {
            TabContent::Panes { group, .. } => group.read(cx).worst_status(cx),
            TabContent::Rdp {
                view: Some((tab, _)),
                ..
            } => rdp_tabs::status(tab.read(cx)),
            _ => None,
        }
    }

    /// Whether tab `id` waits for the answer to a signature question
    /// (D68).
    pub fn tab_asks_signature(&self, id: SessionId, cx: &App) -> bool {
        self.group(id)
            .is_some_and(|group| group.read(cx).asks_signature(cx))
    }

    /// Brings tab `id` forward with its pane `pane` active (a click on a
    /// system notification, D68).
    fn show_pane_of(&mut self, pane: gpui::EntityId, cx: &mut Context<Self>) -> bool {
        for tab in self.sessions.tabs().to_vec() {
            let id = tab.id();
            let Some(group) = self.group(id).cloned() else {
                continue;
            };
            let found = group.read(cx).pane_ids().into_iter().find(|pane_id| {
                group
                    .read(cx)
                    .session(*pane_id)
                    .is_some_and(|session| session.entity_id() == pane)
            });
            if let Some(pane_id) = found {
                self.set_top_tab(TopTab::Session(id), cx);
                group.update(cx, |group, cx| group.activate(pane_id, cx));
                return true;
            }
        }
        false
    }

    /// Sessions that count for the exit confirmation (UI 4.6): connecting,
    /// connected, reconnecting, or dropped with automatic attempts ahead.
    pub fn active_sessions(&self, cx: &App) -> usize {
        let panes = self
            .groups()
            .iter()
            .flat_map(|group| group.read(cx).sessions().into_iter().cloned())
            .filter(|pane| {
                let pane = pane.read(cx);
                if !pane.is_started() {
                    return false;
                }
                match pane.phase() {
                    Phase::Connecting(_) | Phase::Running | Phase::Reconnecting(_) => true,
                    Phase::Dropped(_) => pane.reconnect_info().is_some(),
                    Phase::Failed(_) | Phase::Ended(_) | Phase::Closed => false,
                }
            })
            .count();
        panes
            + self
                .rdp_tabs()
                .filter(|tab| tab.read(cx).is_connected())
                .count()
    }

    /// Ends every session of this window (it closes).
    pub fn shutdown_sessions(&mut self, cx: &mut Context<Self>) {
        self.lock_rdp_tabs(cx);
        self.shutdown_sftp(cx);
        for group in self.groups() {
            group.update(cx, |group, cx| group.shutdown(cx));
        }
    }

    /// A section of the sidebar chosen by the user: leaving Snippets with
    /// changes not saved in its panel asks first (D68).
    pub fn go_to_section(&mut self, section: Section, window: &mut Window, cx: &mut Context<Self>) {
        let leaving_snippets = self.top_tab == TopTab::Vaults
            && self.section == Section::Snippets
            && section != Section::Snippets;
        if leaving_snippets && self.snippets.read(cx).has_unsaved_changes(cx) {
            let shell = cx.weak_entity();
            self.snippets.update(cx, |snippets, cx| {
                snippets.leave_screen(window, cx, move |_, cx| {
                    let _ = shell.update(cx, |shell, cx| shell.set_section(section, cx));
                })
            });
            return;
        }
        self.set_section(section, cx);
    }

    pub fn set_section(&mut self, section: Section, cx: &mut Context<Self>) {
        self.switch_content(TopTab::Vaults, cx);
        self.section = section;
        self.persist_layout(cx);
        if section != Section::Hosts {
            self.close_panel(cx);
        }
        cx.notify();
    }

    /// Sets the details panel width (clamped to 320-560 px).
    pub fn set_details_width(&mut self, width: Pixels, cx: &mut Context<Self>) {
        let width = details::clamp_width(width);
        if width != self.details_width {
            self.details_width = width;
            self.queue_layout(cx);
            cx.notify();
        }
    }

    pub fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.sidebar_visible = !self.sidebar_visible;
        self.persist_layout(cx);
        cx.notify();
    }

    /// Zoom In (`Some(true)`), Zoom Out, Actual Size (`None`) of the
    /// interface (UI 1.4, D96).
    pub fn zoom(&mut self, up: Option<bool>, cx: &mut Context<Self>) {
        let core = self.state.read(cx).core().cloned();
        crate::theme::zoom::change(core.as_deref(), up, cx);
    }

    /// Help and Settings share a single check across windows.
    pub fn check_for_updates(&mut self, cx: &mut Context<Self>) {
        if crate::updates::flow::status(cx).busy() {
            return;
        }
        self.toast(
            crate::language::label(crate::updates::strings::CHECKING),
            cx,
        );
        let core = self.state.read(cx).core().cloned();
        let shell = cx.weak_entity();
        crate::updates::flow::check_now(core, cx, move |result, cx| {
            let _ = shell.update(cx, |shell, cx| shell.update_checked(result, cx));
        });
    }

    /// The toast of Help > Check for updates.
    fn update_checked(
        &mut self,
        result: Result<crate::updates::Outcome, crate::updates::CheckError>,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(crate::updates::Outcome::Newer { version, .. }) => {
                self.push_toast(update_toast(&version), cx);
            }
            Ok(crate::updates::Outcome::UpToDate) => self.toast(
                crate::updates::strings::up_to_date(crate::updates::current_version()),
                cx,
            ),
            Err(error) => self.toast(crate::updates::strings::failed(error), cx),
        }
    }

    /// Shows a toast at the bottom of the main area.
    pub fn toast(&mut self, message: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.push_toast(Toast::new(message), cx);
    }

    /// Shows a toast (with an optional action button).
    pub fn push_toast(&mut self, toast: impl Into<Toast>, cx: &mut Context<Self>) {
        let toast = toast.into();
        self.toasts.update(cx, |toasts, cx| {
            toasts.push(toast, cx);
        });
    }

    /// Opens a session tab and makes it active. The first render starts
    /// terminal panes and creates the window-bound SFTP, RDP or new tab page.
    pub fn open_session(&mut self, request: SessionRequest, cx: &mut Context<Self>) -> SessionId {
        self.open_session_at(request, None, cx)
    }

    fn open_session_at(
        &mut self,
        mut request: SessionRequest,
        initial_folder: Option<String>,
        cx: &mut Context<Self>,
    ) -> SessionId {
        if let Some(target) = PaneTarget::from_request(&request, self.state.read(cx)) {
            return self.open_tab(TabSeed::Target(target), None, None, cx);
        }
        let content = match (request.kind(), request.host_id()) {
            (SessionKind::NewTab, _) => TabContent::NewTab { page: None },
            (SessionKind::Sftp, Some(host)) => TabContent::Sftp {
                host,
                initial_folder,
                screen: None,
            },
            (SessionKind::Rdp, prefill) => {
                // The editable destination is independent of the saved
                // SSH host. Don't associate the tab or its title with it.
                request = SessionRequest::new(SessionKind::Rdp);
                TabContent::Rdp {
                    prefill,
                    view: None,
                }
            }
            _ => TabContent::Placeholder,
        };
        let id = self.sessions.open(request);
        self.contents.push((id, content));
        self.after_open(id, cx);
        id
    }

    /// Opens a session tab for `seed` (a target, or the pane tree of
    /// Restore), right after tab `after` when given (Duplicate), with the
    /// title set with Rename when given (Restore).
    fn open_tab(
        &mut self,
        seed: TabSeed,
        after: Option<SessionId>,
        title: Option<String>,
        cx: &mut Context<Self>,
    ) -> SessionId {
        self.place_tab(seed, TabPlace::New(after), title, cx)
    }

    /// Opens `seed` in a new tab (`TabPlace::New`) or in place of the new
    /// tab page of tab `id` (`TabPlace::Replace`; UI 6: the session opens
    /// in the same tab).
    fn place_tab(
        &mut self,
        seed: TabSeed,
        place: TabPlace,
        title: Option<String>,
        cx: &mut Context<Self>,
    ) -> SessionId {
        let state = self.state.clone();
        let first = match &seed {
            TabSeed::Live(group) => group.read(cx).target(group.read(cx).active_pane(), cx),
            TabSeed::Target(target) => Some(target.clone()),
            TabSeed::Snapshot(layout) => layout.leaves().first().map(|target| (*target).clone()),
        };
        let group = match seed {
            TabSeed::Live(group) => group,
            TabSeed::Target(target) => cx.new(|cx| PaneGroup::open(state, &target, cx)),
            TabSeed::Snapshot(layout) => cx.new(|cx| PaneGroup::restore(state, &layout, cx)),
        };
        let mut request = SessionRequest::new(first.as_ref().map_or(SessionKind::Ssh, target_kind));
        if let Some(info) = group.read(cx).info(cx) {
            request = request.title(info.title().clone()).icon(info.icon());
        }
        if let Some(host) = first.as_ref().and_then(PaneTarget::host_id) {
            request = request.host(host);
        }
        let id = match place {
            TabPlace::New(Some(after)) => {
                let id = self.sessions.open_after(after, request);
                self.sessions.group_pinned(&self.pinned);
                id
            }
            TabPlace::New(None) => self.sessions.open(request),
            TabPlace::Replace(id) => {
                self.sessions.replace(id, request);
                self.contents.retain(|(tab, _)| *tab != id);
                id
            }
        };
        if let Some(title) = title {
            self.sessions.rename(id, Some(&title));
        }
        let active = group.read(cx).active_session().cloned();
        let subscriptions = [
            cx.subscribe(&group, move |this, group, event, cx| {
                this.on_group_event(id, &group, event, cx)
            }),
            cx.observe(&group, move |this, group, cx| {
                this.on_group_changed(id, &group, cx)
            }),
        ];
        self.contents.push((
            id,
            TabContent::Panes {
                group,
                active,
                _subscriptions: subscriptions,
            },
        ));
        match place {
            TabPlace::New(_) => self.after_open(id, cx),
            TabPlace::Replace(_) => {
                self.set_top_tab(TopTab::Session(id), cx);
                self.focus_active_tab(cx);
            }
        }
        id
    }

    /// A new tab becomes active, with its focus stop.
    fn after_open(&mut self, id: SessionId, cx: &mut Context<Self>) {
        self.session_focus
            .push((id, cx.focus_handle().tab_stop(true)));
        self.set_top_tab(TopTab::Session(id), cx);
    }

    /// Opens a session to `target` in a new tab (Duplicate, a new window);
    /// `after` puts it right after that tab.
    pub fn open_target(
        &mut self,
        target: PaneTarget,
        after: Option<SessionId>,
        cx: &mut Context<Self>,
    ) -> SessionId {
        self.open_tab(TabSeed::Target(target), after, None, cx)
    }

    /// A split tab for a snippet run (UI 9.4, D81): two hosts side by side,
    /// three in a row, four in a grid; each pane types the script once its
    /// session runs. Hosts removed since are left out.
    pub fn open_split_run(
        &mut self,
        title: String,
        hosts: &[Uuid],
        script: String,
        cx: &mut Context<Self>,
    ) -> Option<SessionId> {
        let targets: Vec<PaneTarget> = {
            let state = self.state.read(cx);
            hosts
                .iter()
                .filter_map(|id| {
                    state.host(*id).map(|host| PaneTarget::Host {
                        vault_id: host.vault_id,
                        record_id: *id,
                    })
                })
                .collect()
        };
        let layout = split_run_layout(targets)?;
        let id = self.open_snapshot(layout, Some(title), cx);
        let sessions: Vec<Entity<SessionPane>> = self
            .group(id)
            .map(|group| group.read(cx).sessions().into_iter().cloned().collect())
            .unwrap_or_default();
        for session in sessions {
            let script = script.clone();
            session.update(cx, |session, _| session.run_on_connect(script));
        }
        Some(id)
    }

    /// Opens a tab with the panes of a Restore snapshot and the title set
    /// with Rename, if any.
    pub fn open_snapshot(
        &mut self,
        layout: Layout<PaneTarget>,
        title: Option<String>,
        cx: &mut Context<Self>,
    ) -> SessionId {
        self.open_tab(TabSeed::Snapshot(layout), None, title, cx)
    }

    fn on_group_event(
        &mut self,
        id: SessionId,
        group: &Entity<PaneGroup>,
        event: &PaneGroupEvent,
        cx: &mut Context<Self>,
    ) {
        match event {
            // The last pane closed (UI 4.6, 4.7): the neighbor rule applies.
            PaneGroupEvent::Empty => self.close_session(id, cx),
            PaneGroupEvent::CommandFinished(status) => {
                if self.top_tab != TopTab::Session(id) {
                    self.command_results.insert(id, *status);
                    cx.notify();
                }
            }
            PaneGroupEvent::BackgroundOutput => {
                if self.top_tab != TopTab::Session(id) && self.unread_output.insert(id) {
                    cx.notify();
                }
            }
            PaneGroupEvent::BroadcastChanged => {
                if self.broadcast_tabs.contains(&id) {
                    self.link_broadcast(cx);
                    cx.notify();
                }
            }
            PaneGroupEvent::Changed => self.on_group_changed(id, group, cx),
            // A quick connect (UI 2.1) offers to save the host.
            PaneGroupEvent::Connected(PaneTarget::Quick(target)) => {
                self.offer_to_save(target.clone(), cx)
            }
            PaneGroupEvent::Connected(_) => {}
        }
    }

    /// The group changed (active pane, title, icon, state): the tab follows
    /// its active pane (UI 4.7).
    fn on_group_changed(
        &mut self,
        id: SessionId,
        group: &Entity<PaneGroup>,
        cx: &mut Context<Self>,
    ) {
        let (info, active, host) = {
            let group = group.read(cx);
            (
                group.info(cx),
                group.active_session().cloned(),
                group.active_target(cx).map(|target| target.host_id()),
            )
        };
        if let Some((_, TabContent::Panes { active: slot, .. })) =
            self.contents.iter_mut().find(|(tab, _)| *tab == id)
        {
            *slot = active;
        }
        if let Some(info) = info {
            self.sessions.retitle(id, info.title().clone(), info.icon());
        }
        // While the active pane chooses a host, the tab keeps the host of
        // the pane it shows.
        if let Some(host) = host {
            self.sessions.set_host(id, host);
        }
        cx.notify();
    }

    /// The unobtrusive offer to save the host after a successful quick
    /// connect (UI 2.1): "Save" creates it like the Hosts screen's "Save as
    /// host" and opens its panel.
    fn offer_to_save(&mut self, target: hosts::QuickTarget, cx: &mut Context<Self>) {
        let screen = self.hosts.downgrade();
        self.push_toast(
            Toast::new(crate::language::label(hosts::strings::SAVE_HOST_OFFER)).action_with_id(
                "toast-save-host",
                crate::language::label(hosts::strings::SAVE_HOST_ACTION),
                move |_, cx| {
                    let _ = screen.update(cx, |screen, cx| screen.save_quick_target(&target, cx));
                },
            ),
            cx,
        );
    }

    /// Closes a session tab and ends its sessions; when it was active, the
    /// neighbor of UI 4.6 becomes active (left, else right, else Vaults).
    pub fn close_session(&mut self, id: SessionId, cx: &mut Context<Self>) {
        let style = self.saved_tab_style(id, cx);
        self.unread_output.remove(&id);
        self.command_results.remove(&id);
        self.pinned.remove(&id);
        self.marked.remove(&id);
        self.sleeping.remove(&id);
        self.recent.retain(|other| *other != id);
        if let Some(layout) = self.group(id).and_then(|g| g.read(cx).snapshot(cx)) {
            let name = self
                .sessions
                .get(id)
                .and_then(|t| t.custom_title())
                .map(ToString::to_string);
            if self.recently_closed.len() >= 10 {
                self.recently_closed.remove(0);
            }
            self.recently_closed.push((layout, name, style));
        }
        let was_active = self.top_tab == TopTab::Session(id);
        if let Some(index) = self.contents.iter().position(|(tab, _)| *tab == id) {
            let (_, content) = self.contents.remove(index);
            if let TabContent::Panes { group, .. } = content {
                // Ends the sessions and lets go of them, so that nothing
                // keeps the core open if the group outlives its tab.
                group.update(cx, |group, cx| group.release(cx));
            } else if let TabContent::Sftp {
                screen: Some(screen),
                ..
            } = content
            {
                screen.update(cx, |screen, cx| screen.shutdown(cx));
            } else if let TabContent::Rdp {
                view: Some((tab, _)),
                ..
            } = content
            {
                tab.update(cx, |tab, cx| tab.lock(cx));
            }
        }
        if self
            .renaming
            .as_ref()
            .is_some_and(|rename| rename.tab == id)
        {
            self.take_rename(cx);
        }
        let next = self.sessions.close(id);
        self.session_focus.retain(|(session, _)| *session != id);
        if self.broadcast_tabs.contains(&id) {
            self.broadcast_tabs.retain(|tab| *tab != id);
            self.link_broadcast(cx);
        }
        if was_active {
            self.top_tab = next.map_or(TopTab::Vaults, TopTab::Session);
            self.reveal_active_tab();
            self.focus_active_tab(cx);
        }
        cx.notify();
    }

    fn transfers_for(&self, id: SessionId, cx: &App) -> usize {
        match self.content(id) {
            Some(TabContent::Sftp {
                screen: Some(screen),
                ..
            }) => screen.read(cx).transfers().read(cx).active(),
            _ => 0,
        }
    }

    pub(crate) fn transfers_active(&self, cx: &App) -> usize {
        self.sftp_screens()
            .map(|screen| screen.read(cx).transfers().read(cx).active())
            .sum()
    }

    fn request_tab_close(&mut self, id: SessionId, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.transfers_for(id, cx);
        if n == 0 {
            self.close_session(id, cx);
            return;
        }
        self.confirm_sftp_close(id, n, window, cx);
    }

    /// Ctrl+Shift+W (UI 4.7, 12.5): the active pane of a tab with splits,
    /// else the active tab.
    pub fn close_active(&mut self, cx: &mut Context<Self>) {
        let TopTab::Session(id) = self.top_tab else {
            return;
        };
        match self.group(id).cloned() {
            Some(group) if group.read(cx).has_splits() => {
                group.update(cx, |group, cx| {
                    group.close_active_pane(cx);
                });
            }
            _ => self.close_session(id, cx),
        }
    }

    /// Ctrl+Shift+B (UI 4.4): Broadcast input off, or on in the active tab
    /// of panes.
    fn toggle_broadcast(&mut self, cx: &mut Context<Self>) {
        if !self.broadcast_tabs.is_empty() {
            self.stop_broadcast(cx);
        } else if let TopTab::Session(id) = self.top_tab
            && self.group(id).is_some()
        {
            self.start_broadcast(vec![id], cx);
        }
        cx.notify();
    }

    /// Session tabs with panes (New Tab pages and SFTP left out).
    fn pane_tabs(&self) -> usize {
        self.sessions
            .tabs()
            .iter()
            .filter(|tab| self.group(tab.id()).is_some())
            .count()
    }

    /// Starts Broadcast input over `tabs` (D86): their panes whose sessions
    /// run take part; with fewer than two, a toast says so.
    fn start_broadcast(&mut self, tabs: Vec<SessionId>, cx: &mut Context<Self>) -> bool {
        // Refused before anything changes: a broadcast that runs goes on.
        let running: usize = tabs
            .iter()
            .filter_map(|id| self.group(*id))
            .map(|group| group.read(cx).running_panes(cx))
            .sum();
        if running < 2 {
            self.toast(crate::language::label(strings::BROADCAST_TOO_FEW), cx);
            return false;
        }
        self.stop_broadcast(cx);
        let mut joined = Vec::new();
        let mut members = 0;
        for id in tabs {
            if let Some(group) = self.group(id).cloned() {
                let count = group.update(cx, |group, cx| group.join_broadcast(cx));
                if count > 0 {
                    joined.push(id);
                    members += count;
                }
            }
        }
        if members < 2 {
            for id in joined {
                if let Some(group) = self.group(id).cloned() {
                    group.update(cx, |group, cx| group.set_broadcast(false, cx));
                }
            }
            self.toast(crate::language::label(strings::BROADCAST_TOO_FEW), cx);
            return false;
        }
        self.broadcast_tabs = joined;
        self.link_broadcast(cx);
        cx.notify();
        true
    }

    /// Points each tab's members at the members of the other tabs; fewer
    /// than two members left end Broadcast input.
    fn link_broadcast(&mut self, cx: &mut Context<Self>) {
        let groups: Vec<(SessionId, Entity<PaneGroup>)> = self
            .broadcast_tabs
            .iter()
            .filter_map(|id| Some((*id, self.group(*id)?.clone())))
            .filter(|(_, group)| group.read(cx).broadcasting())
            .collect();
        self.broadcast_tabs = groups.iter().map(|(id, _)| *id).collect();
        let terminals: Vec<Vec<gpui::WeakEntity<crate::terminal::TerminalView>>> = groups
            .iter()
            .map(|(_, group)| group.read(cx).broadcast_terminals(cx))
            .collect();
        if terminals.iter().map(Vec::len).sum::<usize>() < 2 {
            self.stop_broadcast(cx);
            return;
        }
        for (index, (_, group)) in groups.iter().enumerate() {
            let peers = terminals
                .iter()
                .enumerate()
                .filter(|(other, _)| *other != index)
                .flat_map(|(_, members)| members.iter().cloned())
                .collect();
            group.update(cx, |group, cx| group.set_broadcast_peers(peers, cx));
        }
    }

    /// Ends Broadcast input in every tab.
    fn stop_broadcast(&mut self, cx: &mut Context<Self>) {
        for id in std::mem::take(&mut self.broadcast_tabs) {
            if let Some(group) = self.group(id).cloned() {
                group.update(cx, |group, cx| group.set_broadcast(false, cx));
            }
        }
    }

    /// Removes the displayed workspace and offers Undo for 5 seconds (D90).
    fn remove_workspace(&mut self, item: &crate::state::WorkspaceItem, cx: &mut Context<Self>) {
        let name = item.name.to_string();
        let removed = self
            .state
            .update(cx, |state, cx| state.remove_workspace(item, cx));
        let deleted = match removed {
            Ok(result) => result.deleted,
            Err(error) => {
                tracing::warn!(code = error.code(), "workspace not removed");
                self.toast(
                    crate::language::label(crate::new_tab::strings::WORKSPACE_NOT_REMOVED),
                    cx,
                );
                return;
            }
        };
        let state = self.state.clone();
        self.push_toast(
            Toast::new(crate::new_tab::strings::workspace_removed(&name)).action_with_id(
                "toast-undo",
                crate::language::label(crate::hosts::strings::UNDO),
                move |_, cx| {
                    let deleted = deleted.clone();
                    if let Err(error) =
                        state.update(cx, |state, cx| state.restore_records(deleted, cx))
                    {
                        tracing::warn!(code = error.code(), "undo of the workspace removal failed");
                    }
                },
            ),
            cx,
        );
    }

    /// New Serial Connection (UI 1.4, 2.2; D88, D95): the dialog with the
    /// settings of the last Connect, then the port in a new tab; the
    /// settings are kept on this device for the next time.
    pub fn open_serial_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let core = self.state.read(cx).core().cloned();
        let last = core
            .as_ref()
            .and_then(|core| core.settings_get().ok())
            .and_then(|values| serial_dialog::saved(&values));
        let shell = cx.entity().downgrade();
        serial_dialog::open(last, window, cx, move |config, _, cx| {
            let kept = core.as_ref().map(|core| {
                core.settings_set(shellpp_core::service::dto::SettingsSetInput {
                    values: serial_dialog::settings_of(&config),
                    reset: Vec::new(),
                })
            });
            let _ = shell.update(cx, |shell, cx| {
                shell.open_tab(TabSeed::Target(PaneTarget::Serial(config)), None, None, cx);
                if let Some(Err(error)) = kept {
                    tracing::warn!(code = error.code(), "the serial settings were not kept");
                    shell.toast(crate::language::label(strings::SERIAL_NOT_KEPT), cx);
                }
            });
        });
    }

    fn open_broadcast_dialog(
        &mut self,
        id: SessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tabs: Vec<(SessionId, SharedString, bool)> = self
            .sessions
            .tabs()
            .iter()
            .filter(|tab| self.group(tab.id()).is_some())
            .map(|tab| {
                let ticked = tab.id() == id || self.broadcast_tabs.contains(&tab.id());
                (tab.id(), tab.title().clone(), ticked)
            })
            .collect();
        let shell = cx.entity().downgrade();
        broadcast_dialog::open(tabs, window, cx, move |chosen, _, cx| {
            shell
                .update(cx, |shell, cx| shell.start_broadcast(chosen, cx))
                .unwrap_or(true)
        });
    }

    /// The top-bar tabs in order: Vaults, SFTP, then the session tabs.
    fn tab_order(&self) -> Vec<TopTab> {
        [TopTab::Vaults, TopTab::Sftp]
            .into_iter()
            .chain(
                self.sessions
                    .tabs()
                    .iter()
                    .map(|tab| TopTab::Session(tab.id())),
            )
            .collect()
    }

    /// Moves to the next (`step` 1) or previous (`step` -1) tab, wrapping.
    pub fn cycle_tab(&mut self, step: isize, cx: &mut Context<Self>) {
        let order = self.tab_order();
        let current = order
            .iter()
            .position(|tab| *tab == self.top_tab)
            .unwrap_or(0) as isize;
        let next = (current + step).rem_euclid(order.len() as isize) as usize;
        self.set_top_tab(order[next], cx);
    }

    /// Ctrl+N: tab N (1 = Vaults, 2 = SFTP, 3.. = session tabs).
    pub fn activate_tab(&mut self, number: usize, cx: &mut Context<Self>) {
        if let Some(tab) = number
            .checked_sub(1)
            .and_then(|index| self.tab_order().get(index).copied())
        {
            self.set_top_tab(tab, cx);
        }
    }

    fn has_unsaved_drafts(&self, cx: &App) -> bool {
        self.snippets.read(cx).has_unsaved_changes(cx) || self.forwarding.read(cx).dirty_form(cx)
    }

    /// Exit checks every window, including editors outside the shell focus
    /// path. Autosaved panel edits are flushed as part of shutdown.
    pub fn request_exit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.exit_confirmation.upgrade().is_some() {
            window.activate_window();
            return;
        }
        let sessions = all_shells(cx)
            .iter()
            .filter(|shell| shell.entity_id() != cx.entity_id())
            .map(|shell| shell.read(cx).active_sessions(cx))
            .sum::<usize>()
            + self.active_sessions(cx);
        let transfers = all_shells(cx)
            .iter()
            .filter(|s| s.entity_id() != cx.entity_id())
            .map(|s| s.read(cx).transfers_active(cx))
            .sum::<usize>()
            + self.transfers_active(cx);
        let drafts = self.has_unsaved_drafts(cx)
            || crate::sftp::has_unsaved_edits(cx)
            || all_shells(cx).iter().any(|other| {
                other.entity_id() != cx.entity_id() && other.read(cx).has_unsaved_drafts(cx)
            });
        if sessions == 0 && transfers == 0 && !drafts {
            self.flush_panel(cx);
            self.shutdown_sessions(cx);
            let me = cx.entity_id();
            for shell in all_shells(cx) {
                if shell.entity_id() != me {
                    shell.update(cx, |shell, cx| shell.shutdown_sessions(cx));
                }
            }
            cx.quit();
        } else {
            #[cfg(target_os = "macos")]
            if !window.is_window_active() {
                window.activate_window();
            }
            self.exit_confirmation = confirm_exit(sessions, transfers, drafts, window, cx);
        }
    }

    /// Opens the host panel for `record_id`, or an empty one for a new host
    /// (focus in Address, UI 3).
    pub fn open_host_panel(
        &mut self,
        record_id: Option<Uuid>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.switch_content(TopTab::Vaults, cx);
        if let (Some(Panel::Host(panel)), Some(id)) = (&self.panel, record_id)
            && panel.read(cx).record_id() == Some(id)
        {
            cx.notify();
            return;
        }
        self.flush_panel(cx);
        let state = self.state.clone();
        let panel = cx.new(|cx| HostPanel::new(state, record_id, window, cx));
        let search_has_address = self.search_has_address;
        panel.update(cx, |panel, cx| {
            panel.set_search_has_address(search_has_address, cx);
        });
        self.panel_subscriptions = vec![
            cx.subscribe_in(&panel, window, Self::on_panel_event),
            cx.subscribe_in(&panel, window, Self::on_panel_request),
        ];
        self.panel = Some(Panel::Host(panel));
        cx.notify();
    }

    /// Opens the group panel (UI 3.4).
    pub fn open_group_panel(
        &mut self,
        record_id: Option<Uuid>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.switch_content(TopTab::Vaults, cx);
        self.flush_panel(cx);
        let state = self.state.clone();
        let panel = cx.new(|cx| GroupPanel::new(state, record_id, window, cx));
        self.panel_subscriptions = vec![
            cx.subscribe_in(&panel, window, Self::on_panel_event),
            cx.subscribe_in(&panel, window, Self::on_panel_request),
        ];
        self.panel = Some(Panel::Group(panel));
        cx.notify();
    }

    /// Locks the app now (Lock, Ctrl+Shift+L; UI 13.3). Pending panel edits
    /// of every window are saved before the keys go. Does nothing while
    /// locked.
    pub fn lock_app(&mut self, cx: &mut Context<Self>) {
        if !self.state.read(cx).is_unlocked() {
            return;
        }
        // The open tabs are saved for Restore while the keys are there
        // (this shell's tabs from here, the others' through their
        // entities).
        restore::save_from(self, cx);
        // This shell is being updated: its own panel here, the others'
        // through their entities.
        self.suspend_panel(cx);
        let me = cx.entity_id();
        for shell in all_shells(cx) {
            if shell.entity_id() != me {
                shell.update(cx, |shell, cx| shell.suspend_panel(cx));
            }
        }
        if let Err(error) = self.state.update(cx, |state, cx| state.lock(cx)) {
            tracing::warn!(code = error.code(), "lock failed");
        }
    }

    /// On lock: closes the Ctrl+K search (it lists hosts) and the details
    /// panel (its record data goes with the keys; pending edits are saved
    /// first while they still can be) and remembers the panel's record for
    /// [`Shell::resume_panel`]. Without an open panel it keeps what an
    /// earlier call remembered.
    /// The host the details panel shows (tests).
    #[cfg(test)]
    pub fn panel_host(&self, cx: &App) -> Option<Uuid> {
        match &self.panel {
            Some(Panel::Host(panel)) => panel.read(cx).record_id(),
            _ => None,
        }
    }

    pub fn suspend_panel(&mut self, cx: &mut Context<Self>) {
        self.lock_rdp_tabs(cx);
        self.hide_tab_switcher(cx);
        self.close_search(cx);
        let target = match &self.panel {
            Some(Panel::Host(panel)) => panel.read(cx).record_id().map(PanelTarget::Host),
            Some(Panel::Group(panel)) => panel.read(cx).record_id().map(PanelTarget::Group),
            Some(Panel::Rdp { id, .. }) => Some(PanelTarget::Rdp(*id)),
            None => return,
        };
        self.panel_before_lock = target;
        self.close_panel(cx);
    }

    /// After unlock: reopens the panel [`Shell::suspend_panel`] closed when
    /// its record still exists; the top-bar tab stays as it was (UI 13.3)
    /// and gets the focus back (a session tab: its terminal or dialog).
    pub fn resume_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_active_tab(cx);
        let tab = self.top_tab;
        match self.panel_before_lock.take() {
            Some(PanelTarget::Host(id)) if self.state.read(cx).host(id).is_some() => {
                self.open_host_panel(Some(id), window, cx);
            }
            Some(PanelTarget::Group(id)) if self.state.read(cx).group(id).is_some() => {
                self.open_group_panel(Some(id), window, cx);
            }
            Some(PanelTarget::Rdp(id)) if self.hosts.read(cx).profile(id).is_some() => {
                self.open_rdp_panel(id, cx);
            }
            _ => return,
        }
        self.top_tab = tab;
        cx.notify();
    }

    /// Closes the details panel; pending edits are saved first.
    pub fn close_panel(&mut self, cx: &mut Context<Self>) {
        self.flush_panel(cx);
        self.panel = None;
        self.panel_subscriptions.clear();
        cx.notify();
    }

    /// Saves the details panel's pending edit now (the autosave waits
    /// 500 ms): before it closes or changes, before the window closes and
    /// before the app quits.
    pub(crate) fn flush_panel(&mut self, cx: &mut Context<Self>) {
        match &self.panel {
            Some(Panel::Host(panel)) => panel.update(cx, |panel, cx| panel.flush(cx)),
            Some(Panel::Group(panel)) => panel.update(cx, |panel, cx| panel.flush(cx)),
            Some(Panel::Rdp { .. }) | None => {}
        }
    }

    fn on_hosts_event(
        &mut self,
        _: &Entity<HostsScreen>,
        event: &HostsEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            HostsEvent::OpenHost(id) if self.hosts.read(cx).profile(*id).is_some() => {
                self.open_rdp_panel(*id, cx);
            }
            HostsEvent::OpenHost(id) => self.open_host_panel(Some(*id), window, cx),
            HostsEvent::NewHost => self.open_host_panel(None, window, cx),
            HostsEvent::EditGroup(id) => self.open_group_panel(Some(*id), window, cx),
            HostsEvent::NewGroup => self.open_group_panel(None, window, cx),
            HostsEvent::Toast(message) => self.toast(message.clone(), cx),
        }
    }

    fn on_hosts_request(
        &mut self,
        _: &Entity<HostsScreen>,
        request: &HostsRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match request {
            HostsRequest::DismissRecordPanel => {
                let saved = match &self.panel {
                    Some(Panel::Host(panel)) => panel.read(cx).record_id().is_some(),
                    Some(Panel::Group(panel)) => panel.read(cx).record_id().is_some(),
                    Some(Panel::Rdp { .. }) => true,
                    None => false,
                };
                if saved && self.state.read(cx).selection().len() > 1 {
                    self.close_panel(cx);
                }
            }
            HostsRequest::OpenRdpProfile { id, new_window } => {
                self.open_desktop(*id, *new_window, window, cx);
            }
            HostsRequest::EditRdpProfile(id) => {
                if let Some(profile) = self.hosts.read(cx).profile(*id).cloned() {
                    self.open_rdp_profile(profile, false, window, cx);
                }
            }
            // The Serial button asks for the port first (D88).
            HostsRequest::OpenSession(request) if request.kind == hosts::SessionKind::Serial => {
                self.open_serial_dialog(window, cx);
            }
            HostsRequest::OpenSession(request) => {
                let kind = match request.kind {
                    hosts::SessionKind::Ssh => SessionKind::Ssh,
                    hosts::SessionKind::Sftp => SessionKind::Sftp,
                    hosts::SessionKind::Rdp => SessionKind::Rdp,
                    hosts::SessionKind::Terminal => SessionKind::Local,
                    hosts::SessionKind::Serial => SessionKind::Serial,
                    hosts::SessionKind::Telnet => SessionKind::Telnet,
                };
                let mut session = SessionRequest::new(kind).title(request.title.clone());
                if let Some(host) = request.host {
                    session = session.host(host);
                }
                // The search bar's quick connect (UI 2.1).
                if let Some(target) = request.target.clone() {
                    session = session.quick(target);
                }
                // Alt held (UI 2.4): in a new window.
                if request.new_window {
                    windows::open_in_new_window(
                        self.state.clone(),
                        window,
                        cx,
                        move |shell, _, cx| {
                            shell.open_session(session, cx);
                        },
                    );
                } else {
                    self.open_session(session, cx);
                }
            }
            HostsRequest::Rename(id) => {
                if self.state.read(cx).group(*id).is_some() {
                    self.open_group_panel(Some(*id), window, cx);
                    if let Some(Panel::Group(panel)) = &self.panel {
                        panel.update(cx, |panel, cx| panel.select_name(window, cx));
                    }
                } else {
                    self.open_host_panel(Some(*id), window, cx);
                    if let Some(Panel::Host(panel)) = &self.panel {
                        panel.update(cx, |panel, cx| panel.select_label(window, cx));
                    }
                }
            }
            HostsRequest::EditHost(id) => {
                self.open_host_panel(Some(*id), window, cx);
                if let Some(Panel::Host(panel)) = &self.panel {
                    panel.update(cx, |panel, cx| panel.focus_address(window, cx));
                }
            }
            HostsRequest::ToastWithAction { message, action } => {
                let run = action.run.clone();
                self.push_toast(
                    Toast::new(message.clone()).action_with_id(
                        action.id.clone(),
                        action.label.clone(),
                        move |window, cx| run(window, cx),
                    ),
                    cx,
                );
            }
            HostsRequest::SearchAddressChanged(has_address) => {
                self.search_has_address = *has_address;
                if let Some(Panel::Host(panel)) = &self.panel {
                    let has_address = *has_address;
                    panel.update(cx, |panel, cx| {
                        panel.set_search_has_address(has_address, cx)
                    });
                } else if matches!(self.panel, Some(Panel::Rdp { .. })) {
                    cx.notify();
                }
            }
        }
    }

    fn on_panel_event(
        &mut self,
        _: &Entity<impl Render>,
        event: &PanelEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            PanelEvent::Close => self.close_panel(cx),
            PanelEvent::Toast(message) => self.toast(message.clone(), cx),
        }
    }

    fn on_panel_request(
        &mut self,
        _: &Entity<impl Render>,
        request: &PanelRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match request {
            PanelRequest::Connect(id) => {
                let host = self.state.read(cx).host(*id).cloned();

                // The host's primary protocol (D87).
                let kind = if host.as_ref().is_some_and(|host| host.primary_telnet()) {
                    SessionKind::Telnet
                } else {
                    SessionKind::Ssh
                };
                let mut session = SessionRequest::new(kind).host(*id);
                if let Some(host) = host {
                    session = session.title(host.title().to_owned());
                }
                // Alt + Connect (UI 2.4): in a new window. The click (or the
                // menu item) is still being handled, so the window's
                // modifiers are the ones it came with.
                if window.modifiers().alt {
                    windows::open_in_new_window(
                        self.state.clone(),
                        window,
                        cx,
                        move |shell, _, cx| {
                            shell.open_session(session, cx);
                        },
                    );
                } else {
                    self.open_session(session, cx);
                }
            }
            PanelRequest::OpenHost(id) => self.open_host_panel(Some(*id), window, cx),
            PanelRequest::OpenGroup(id) => self.open_group_panel(Some(*id), window, cx),
            PanelRequest::Removed(ids) => {
                let state = self.state.clone();
                let ids = ids.clone();
                self.push_toast(
                    Toast::new(i18n::panels::REMOVED_ONE).action_with_id(
                        "toast-undo",
                        i18n::notifications::UNDO,
                        move |_, cx| {
                            let ids = ids.clone();
                            let restored =
                                state.update(cx, |state, cx| state.restore_records(ids, cx));
                            if let Err(error) = restored {
                                tracing::warn!(code = error.code(), "undo of remove failed");
                            }
                        },
                    ),
                    cx,
                );
            }
        }
    }

    fn rdp_fullscreen(&self, cx: &App) -> bool {
        if let TopTab::Session(id) = self.top_tab
            && let Some(TabContent::Rdp {
                view: Some((tab, _)),
                ..
            }) = self.content(id)
        {
            tab.read(cx).is_fullscreen()
        } else {
            false
        }
    }

    /// Keep the full width for the vault and file manager. Narrow session
    /// windows also fall back to the top strip without losing the preference.
    fn vertical_strip(&self, window: &Window, cx: &App) -> bool {
        self.vertical_tabs
            && matches!(self.top_tab, TopTab::Session(_))
            && !self.rdp_fullscreen(cx)
            && metrics::unscaled(window.viewport_size().width, cx) >= px(1024.)
    }

    fn tab_color(
        &self,
        tab: &SessionTab,
        cx: &App,
    ) -> Option<shellpp_core::service::dto::TagColor> {
        self.marked.get(&tab.id()).copied().or_else(|| {
            let color = self.state.read(cx).host(tab.host()?)?.color;
            (color != shellpp_core::service::dto::TagColor::Graphite).then_some(color)
        })
    }

    fn group_tabs_by_color(&mut self, cx: &mut Context<Self>) {
        let colors = self
            .sessions
            .tabs()
            .iter()
            .filter_map(|tab| self.tab_color(tab, cx).map(|color| (tab.id(), color)))
            .collect();
        self.sessions.group_colors(&self.pinned, &colors);
        self.reveal_active_tab();
        self.queue_layout(cx);
        cx.notify();
    }

    fn toggle_vertical_tabs(&mut self, cx: &mut Context<Self>) {
        self.vertical_tabs = !self.vertical_tabs;
        self.reveal_active_tab();
        self.queue_layout(cx);
        cx.notify();
    }

    // At 960 px and 150–200% zoom the persistent labels can leave just
    // the close icon of the active session visible.
    fn compact_tabs(&self) -> bool {
        !self.sessions.is_empty() && self.tab_viewport_width <= px(640.)
    }

    fn render_tab_strip(&self, vertical: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        // The tab being renamed shows its field in place of the title.
        let mut rename_field = self.renaming.as_ref().and_then(|rename| {
            let tab = self.sessions.get(rename.tab)?;
            Some((rename.tab, self.render_rename(tab, rename, cx)))
        });
        let session_tabs: Vec<AnyElement> = self
            .sessions
            .tabs()
            .iter()
            .map(|tab| {
                let id = tab.id();
                let close = title_bar::session_tab_close(tab, cx).on_click(cx.listener(
                    move |this, _: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        this.request_tab_close(id, window, cx);
                        this.focus_active_tab(cx);
                    },
                ));
                let focus = self
                    .session_focus
                    .iter()
                    .find(|(session, _)| *session == id)
                    .map(|(_, focus)| focus.clone())
                    .unwrap_or_else(|| self.focus.clone());
                let rename = rename_field
                    .take_if(|(tab, _)| *tab == id)
                    .map(|(_, field)| field);
                let shell = cx.weak_entity();
                let owner = cx.entity_id();
                let accent = cx.theme().warning;
                let preview = rename.is_none().then(|| shell.clone());
                title_bar::session_tab(
                    tab,
                    self.tab_marks(tab, cx),
                    rename,
                    &focus,
                    self.top_tab == TopTab::Session(id),
                    close,
                    cx,
                )
                .when(self.compact_tabs(), |tab| {
                    tab.gap(metrics::SPACE_1).px(metrics::SPACE_2)
                })
                .when_some(preview, |tab, shell| {
                    tab.tooltip(move |window, cx| {
                        tab_overview::preview(shell.clone(), id).build(window, cx)
                    })
                })
                .when(vertical, |tab| tab.w_full().flex_none())
                .on_mouse_down(
                    gpui::MouseButton::Middle,
                    cx.listener(move |this, _: &gpui::MouseDownEvent, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        this.request_tab_close(id, window, cx);
                        this.focus_active_tab(cx);
                    }),
                )
                .on_drag(TabDrag(owner, id, tab.title().clone()), TabDrag::begin)
                .can_drop(move |data, _, _| {
                    data.downcast_ref::<TabDrag>()
                        .is_some_and(|d| d.0 != owner || d.1 != id)
                })
                .drag_over::<TabDrag>(move |style, _, _, _| {
                    let style = if vertical {
                        style.border_t_2()
                    } else {
                        style.border_l_2()
                    };
                    style.border_color(accent)
                })
                .on_drop(cx.listener(move |this, d: &TabDrag, window, cx| {
                    if d.0 == cx.entity_id() {
                        this.move_tab(d.1, id, cx);
                    } else if let Some(from) =
                        all_shells(cx).into_iter().find(|s| s.entity_id() == d.0)
                    {
                        this.accept_tab(from, d.1, Some(id), window, cx);
                    }
                }))
                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    this.set_top_tab(TopTab::Session(id), cx);
                    if event.click_count() == 2 {
                        this.start_rename(id, window, cx);
                        return;
                    }
                    // A click on the active tab gives its terminal the
                    // focus back.
                    this.focus_active_tab(cx);
                }))
                // Right click: the tab menu (UI 4.4).
                .context_menu(move |menu, window, cx| {
                    let Some(shell) = shell.upgrade() else {
                        return menu;
                    };
                    let facts = shell.read(cx).tab_facts(id, cx);
                    let handler: tab_menu::TabCommandHandler = {
                        let shell = shell.downgrade();
                        std::rc::Rc::new(move |command, window, cx| {
                            let _ = shell.update(cx, |shell, cx| {
                                shell.run_tab_command(id, command, window, cx)
                            });
                        })
                    };
                    let can_transfer = shell.read(cx).transferable(id, cx).is_some();
                    tab_menu::build(
                        menu,
                        tab_menu::entries(facts),
                        can_transfer,
                        handler,
                        window,
                        cx,
                    )
                })
                .into_any_element()
            })
            .collect();
        let strip = if vertical {
            v_flex()
                .id("vertical-session-tabs")
                .h_full()
                .min_h_0()
                .w(metrics::rpx(216.))
                .flex_none()
                .p(metrics::SPACE_2)
                .bg(cx.theme().title_bar)
                .border_r_1()
                .border_color(cx.theme().border)
                .overflow_y_scroll()
        } else {
            h_flex()
                .id("session-tabs")
                .min_w_0()
                .items_center()
                // GPUI maps a vertical wheel to the only scrollable axis,
                // including line deltas, and preserves native horizontal input.
                .overflow_x_scroll()
        };
        strip
            .test_support()
            .occlude()
            .gap(metrics::SPACE_1)
            .track_scroll(&self.tab_scroll)
            .on_drag_move(
                cx.listener(move |this, event: &DragMoveEvent<TabDrag>, _, cx| {
                    let p = event.event.position;
                    let b = event.bounds;
                    if !b.contains(&p) {
                        return;
                    }
                    let edge = metrics::scaled(28., cx);
                    let mut offset = this.tab_scroll.offset();
                    let max = this.tab_scroll.max_offset();
                    let (axis, pos, start, end, limit) = if vertical {
                        (&mut offset.y, p.y, b.top(), b.bottom(), max.y)
                    } else {
                        (&mut offset.x, p.x, b.left(), b.right(), max.x)
                    };
                    let before = *axis;
                    if pos < start + edge {
                        *axis += edge;
                    } else if pos > end - edge {
                        *axis -= edge;
                    }
                    *axis = (*axis).clamp(-limit, px(0.));
                    if *axis != before {
                        this.tab_scroll.set_offset(offset);
                        cx.notify();
                    }
                }),
            )
            .children(session_tabs)
    }

    fn render_title_bar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focus = self.focus.clone();
        let menu = title_bar::icon_button("app-menu", IconName::Menu, cx)
            .accessibility_label(i18n::top_bar::APP_MENU)
            .tooltip(i18n::top_bar::APP_MENU)
            .dropdown_menu(move |menu, window, cx| {
                app_menu::build(menu, focus.clone(), window, cx)
            });
        let vaults_active = self.top_tab == TopTab::Vaults;
        let compact = self.compact_tabs();
        let vaults = title_bar::vaults_tab(
            "tab-vaults",
            &self.vaults_focus,
            Lucide::Vault,
            crate::language::label(i18n::top_bar::VAULTS),
            vaults_active,
            compact,
            cx,
        )
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.set_top_tab(TopTab::Vaults, cx)));
        let vault_switcher = title_bar::vault_switcher_button(cx).dropdown_menu(|menu, _, _| {
            // Team vaults arrive with sync (later stage); Personal is the only one.
            menu.item(PopupMenuItem::new(i18n::top_bar::PERSONAL_VAULT).checked(true))
        });
        let sftp = title_bar::top_tab(
            "tab-sftp",
            &self.sftp_focus,
            Lucide::FolderOpen,
            i18n::top_bar::SFTP,
            self.top_tab == TopTab::Sftp,
            compact,
            cx,
        )
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.set_top_tab(TopTab::Sftp, cx)));
        // "+": the new tab page (UI 1.1, 6).
        let new_tab = title_bar::icon_button("tab-new", IconName::Plus, cx)
            .accessibility_label(i18n::top_bar::NEW_TAB)
            .tooltip(i18n::top_bar::NEW_TAB)
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.new_tab(window, cx);
            }));

        let owner = cx.weak_entity();
        let tabs_menu = title_bar::icon_button("tab-list", Lucide::ChevronDown, cx)
            .tooltip(crate::language::tr(
                "Tabs and restore",
                "Вкладки и восстановление",
            ))
            .dropdown_menu(move |mut menu, _, cx| {
                let Some(shell) = owner.upgrade() else {
                    return menu;
                };
                let view = shell.read(cx);
                let handler = owner.clone();
                menu = menu.item(
                    PopupMenuItem::new(crate::language::tr("Command palette", "Палитра команд"))
                        .on_click(move |_, window, cx| {
                            let _ = handler.update(cx, |v, cx| v.open_palette(window, cx));
                        }),
                );
                let toggle = owner.clone();
                let arrange = owner.clone();
                menu = menu
                    .item(
                        PopupMenuItem::new(palette::vertical_tabs_label())
                            .checked(view.vertical_tabs)
                            .on_click(move |_, _, cx| {
                                let _ = toggle.update(cx, |v, cx| v.toggle_vertical_tabs(cx));
                            }),
                    )
                    .item(
                        PopupMenuItem::new(palette::group_tabs_label())
                            .disabled(view.sessions.len() < 2)
                            .on_click(move |_, _, cx| {
                                let _ = arrange.update(cx, |v, cx| v.group_tabs_by_color(cx));
                            }),
                    );
                if restore::has_pending(cx) {
                    menu = menu.item(
                        PopupMenuItem::new(crate::language::tr(
                            "Cancel pending connections",
                            "Отменить ожидающие подключения",
                        ))
                        .on_click(move |_, _, cx| {
                            restore::cancel_pending(cx);
                        }),
                    );
                }
                for tab in view.sessions.tabs() {
                    let id = tab.id();
                    let handler = owner.clone();
                    menu = menu.item(
                        PopupMenuItem::new(view.tab_menu_label(tab, cx))
                            .checked(view.top_tab == TopTab::Session(id))
                            .on_click(move |_, _, cx| {
                                let _ = handler
                                    .update(cx, |v, cx| v.set_top_tab(TopTab::Session(id), cx));
                            }),
                    );
                }
                if !view.recently_closed.is_empty() {
                    menu = menu.separator();
                    for (index, (layout, name, _)) in view.recently_closed.iter().enumerate().rev()
                    {
                        let title = name.clone().unwrap_or_else(|| {
                            layout.leaves()[0]
                                .session(view.state.read(cx))
                                .0
                                .title()
                                .to_string()
                        });
                        let handler = owner.clone();
                        menu = menu.item(PopupMenuItem::new(format!("↶ {title}")).on_click(
                            move |_, window, cx| {
                                let _ = handler.update(cx, |v, cx| {
                                    if index < v.recently_closed.len() {
                                        let tab = v.recently_closed.remove(index);
                                        v.recently_closed.push(tab);
                                        v.run_tab_command(
                                            0,
                                            tab_menu::TabCommand::Reopen,
                                            window,
                                            cx,
                                        );
                                    }
                                });
                            },
                        ));
                    }
                }
                if restore::can_restore(cx) {
                    menu = menu.separator();
                    for (w, i, title, enabled) in restore::choices(view.state.read(cx), cx) {
                        let handler = owner.clone();
                        menu = menu.item(
                            PopupMenuItem::new(format!("↺ {title}"))
                                .disabled(!enabled)
                                .on_click(move |_, window, cx| {
                                    let _ = handler.update(cx, |v, cx| {
                                        restore::restore_one(v, w, i, window, cx)
                                    });
                                }),
                        );
                    }
                }
                menu
            });
        let unread = self.notifications.read(cx).unread();
        let list = self.notifications.clone();
        let mark_read = self.notifications.clone();
        let notifications = Popover::new("notifications-popover")
            .anchor(gpui::Anchor::TopRight)
            .trigger(title_bar::notifications_button(unread, cx))
            .on_open_change(move |open, _, cx| {
                if *open {
                    mark_read.update(cx, |list, cx| list.mark_all_read(cx));
                }
            })
            .w(metrics::rpx(320.))
            .p(metrics::SPACE_2)
            .rounded(metrics::RADIUS_OVERLAY)
            .shadow(theme::shadow_overlay(cx))
            .content(move |_, _, cx| render_notification_list(&list, cx));
        // The update button, only while a check of this run found an update
        // (UI 1.1, D100): it opens Settings > Updates, as the toast does.
        let update = crate::updates::found(cx).map(|(version, _)| {
            title_bar::icon_button("top-bar-update", Lucide::Download, cx)
                .accessibility_label(crate::updates::strings::update_button(&version))
                .tooltip(crate::updates::strings::update_button(&version))
                .on_click(|_: &ClickEvent, window, cx| {
                    window.dispatch_action(Box::new(OpenUpdates), cx);
                })
        });
        // The terminal sidebar button, on session tabs only (UI 1.1, 4.2).
        let sidebar_shown = self.terminal_sidebar.read(cx).is_visible();
        let terminal_sidebar = self.supports_terminal_sidebar().then(|| {
            title_bar::icon_button("top-bar-terminal-sidebar", IconName::PanelRight, cx)
                .accessibility_label(i18n::top_bar::TERMINAL_SIDEBAR)
                .tooltip(i18n::top_bar::TERMINAL_SIDEBAR)
                .selected(sidebar_shown)
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.toggle_terminal_sidebar(window, cx)
                }))
        });

        title_bar::bare_title_bar(cx).child(
            h_flex()
                .id("top-bar")
                .test_support()
                // Fills the kit's bar without sizing it: the bar keeps an
                // automatic minimum width (its content's min-content), so a
                // long tab strip in the flow would widen the bar past the
                // window instead of scrolling. The bar's own padding (12 px
                // in full screen) does not apply to an absolute child.
                .absolute()
                .inset_0()
                .when(window.is_fullscreen(), |bar| bar.left(metrics::SPACE_3))
                .gap(metrics::SPACE_2)
                .justify_between()
                .child(
                    h_flex()
                        .h_full()
                        .flex_1()
                        .min_w_0()
                        .gap(metrics::SPACE_1)
                        .items_center()
                        // Windows: interactive children occlude the drag area.
                        .child(div().occlude().child(menu))
                        .child(title_bar::vaults_pill(
                            vaults,
                            div().occlude().child(vault_switcher),
                            vaults_active,
                            cx,
                        ))
                        .child(sftp)
                        .when(!self.vertical_strip(window, cx), |bar| {
                            bar.child(self.render_tab_strip(false, cx))
                        })
                        .child(div().occlude().child(new_tab))
                        .child(div().occlude().child(tabs_menu)),
                )
                .child(
                    h_flex()
                        .h_full()
                        .flex_none()
                        .gap(metrics::SPACE_1)
                        .items_center()
                        .children(
                            self.recovery_button(cx)
                                .map(|button| div().occlude().child(button)),
                        )
                        .children(update.map(|button| div().occlude().child(button)))
                        .child(div().occlude().child(notifications))
                        .children(terminal_sidebar.map(|button| div().occlude().child(button))),
                ),
        )
    }

    fn render_toast_host(&self) -> impl IntoElement {
        // Bottom center of the content area, 16 px above its bottom edge
        // (audit decision 7); never over the details panel.
        div()
            .absolute()
            .left_0()
            .right_0()
            .bottom(metrics::SPACE_4)
            .flex()
            .justify_center()
            .child(self.toasts.clone())
    }

    fn render_main(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let content = match self.section {
            Section::Hosts => self.hosts.clone().into_any_element(),
            Section::KnownHosts => self.known_hosts.clone().into_any_element(),
            Section::Keychain => self.keychain.clone().into_any_element(),
            Section::PortForwarding => self.forwarding.clone().into_any_element(),
            Section::Snippets => self.snippets.clone().into_any_element(),
            Section::Logs => self.logs.clone().into_any_element(),
            Section::RecentlyDeleted => self.trash.clone().into_any_element(),
        };
        div()
            .id("main-area")
            .test_support()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .bg(cx.theme().colors.list)
            .child(content)
            .child(self.render_toast_host())
    }

    /// F6 cycles list → search → details. Without a form the list and its
    /// search field own the two-way cycle themselves.
    fn cycle_host_focus(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mods = event.keystroke.modifiers;
        if event.keystroke.key != "f6"
            || (mods.modified() && mods != gpui::Modifiers::shift())
            || self.top_tab != TopTab::Vaults
            || self.section != Section::Hosts
            || self.search.is_some()
            || window.has_active_dialog(cx)
        {
            return;
        }
        let Some(panel) = &self.panel else { return };
        let hosts = self.hosts.read(cx);
        let list = gpui::Focusable::focus_handle(hosts, cx);
        let search = hosts.search().clone();
        enum Region {
            List,
            Search,
            Details,
        }
        let from = if list.is_focused(window) {
            Region::List
        } else if hosts.search_focused(window, cx) {
            Region::Search
        } else if self.details_focus.contains_focused(window, cx) {
            Region::Details
        } else {
            return;
        };
        cx.stop_propagation();
        if event.is_held {
            return;
        }
        match (from, mods.shift) {
            (Region::Search, true) | (Region::Details, false) => list.focus(window, cx),
            (Region::List, false) | (Region::Details, true) => {
                search.update(cx, |input, cx| input.focus(window, cx));
            }
            (Region::List, true) | (Region::Search, false) => match panel {
                Panel::Host(panel) => {
                    panel.update(cx, |panel, cx| panel.focus_address(window, cx));
                }
                Panel::Group(panel) => {
                    panel.update(cx, |panel, cx| panel.focus_name(window, cx));
                }
                Panel::Rdp { connect, .. } => connect.focus(window, cx),
            },
        }
    }

    fn render_panel(&self, window: &Window, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let (panel, entity_id) = match self.panel.as_ref()? {
            Panel::Host(panel) => (panel.clone().into_any_element(), panel.entity_id()),
            Panel::Group(panel) => (panel.clone().into_any_element(), panel.entity_id()),
            Panel::Rdp { id, connect } => {
                (self.rdp_panel(*id, connect, cx)?, self.hosts.entity_id())
            }
        };
        let theme = cx.theme();
        let duration = motion::normal(cx);
        let body = div().size_full().child(panel);
        let body = if duration.is_zero() {
            body.into_any_element()
        } else {
            body.with_animation(
                ("panel-enter", entity_id.as_u64()),
                Animation::new(duration).with_easing(motion::ease_out),
                |body, delta| body.opacity(delta),
            )
            .into_any_element()
        };
        let handle_hover = theme.drag_border;
        // The main area keeps its minimum width (lead decision 4), next to
        // the sidebar as it is drawn (full or the strip of icons).
        let sidebar = if self.sidebar_visible {
            let viewport = metrics::unscaled(window.viewport_size().width, cx);
            sidebar::width(sidebar::is_collapsed(viewport, Some(self.details_width)))
        } else {
            px(0.)
        };
        let viewport = metrics::unscaled(window.viewport_size().width, cx);
        // Too narrow for the panel beside the main area (175 and 200 %, D100):
        // it covers the main area's right, with a shadow.
        let over = details::overlays(viewport);
        let width = if over {
            details::overlay_width(self.details_width, viewport - sidebar)
        } else {
            details::fitted_width(self.details_width, viewport, sidebar)
        };
        let container = div()
            .id("right-panel")
            .test_support()
            .track_focus(&self.details_focus)
            .relative();
        let container = if over {
            details::over_area(container, cx)
        } else {
            container
        };
        Some(
            container
                .w(metrics::rems_of(width))
                .flex_none()
                .h_full()
                .border_l_1()
                .border_color(theme.border)
                .bg(theme.colors.list)
                .on_drag_move(cx.listener(
                    |this, event: &DragMoveEvent<details::ResizeDetails>, _, cx| {
                        let width = details::width_for_drag(
                            metrics::unscaled(event.bounds.right(), cx),
                            metrics::unscaled(event.event.position.x, cx),
                        );
                        this.set_details_width(width, cx);
                    },
                ))
                .child(body)
                .child(
                    div()
                        .id("panel-resize")
                        .test_support()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(metrics::rpx(-3.))
                        .w(metrics::rpx(6.))
                        .cursor_col_resize()
                        .hover(move |style| style.bg(handle_hover.opacity(0.5)))
                        .on_drag(details::ResizeDetails, |_, _, _, cx| {
                            cx.new(|_| details::ResizePreview)
                        }),
                ),
        )
    }

    /// A session tab's panes or its standalone view, with the terminal
    /// sidebar on the right when supported and visible.
    fn render_session(
        &self,
        id: SessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let page = match self.content(id) {
            Some(TabContent::NewTab {
                page: Some((page, _)),
            }) => Some(page.clone().into_any_element()),
            Some(TabContent::Sftp {
                screen: Some(screen),
                ..
            }) => Some(screen.clone().into_any_element()),
            Some(TabContent::Rdp {
                view: Some((tab, _)),
                ..
            }) => Some(tab.clone().into_any_element()),
            _ => None,
        };
        let content = match (self.group(id), page) {
            (Some(_), _) if self.sleeping.contains(&id) => {
                use crate::hosts::controls::{ControlButton, ControlKind};
                div()
                    .size_full()
                    .flex()
                    .justify_center()
                    .items_center()
                    .child(
                        ControlButton::new("wake-tab", ControlKind::Accent)
                            .label(crate::language::tr("Start session", "Начать сеанс"))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.sleeping.remove(&id);
                                this.focus_active_tab(cx);
                                cx.notify();
                            })),
                    )
                    .into_any_element()
            }
            (Some(group), _) => group.clone().into_any_element(),
            (None, Some(page)) => page,
            (None, None) => {
                let title = self
                    .sessions
                    .get(id)
                    .map(|tab| tab.title().clone())
                    .unwrap_or_default();
                placeholder::placeholder("session-placeholder", title, cx).into_any_element()
            }
        };
        let sidebar =
            self.supports_terminal_sidebar() && self.terminal_sidebar.read(cx).is_visible();
        h_flex()
            .size_full()
            .when(self.vertical_strip(window, cx), |area| {
                area.child(self.render_tab_strip(true, cx))
            })
            .child(
                div()
                    .id("session-area")
                    .test_support()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .bg(cx.theme().colors.list)
                    .child(content)
                    .child(self.render_toast_host()),
            )
            .when(sidebar, |area| area.child(self.terminal_sidebar.clone()))
    }

    // -- New tab, search, new window --------------------------------------------

    /// "+", Ctrl+T and Ctrl+Shift+T (UI 6): a "New Tab" tab with the new tab
    /// page.
    pub fn new_tab(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> SessionId {
        self.open_session(SessionRequest::new(SessionKind::NewTab), cx)
    }

    /// Ctrl+K and Ctrl+Shift+K (UI 6): the search over open tabs and hosts,
    /// as an overlay over this window; Esc closes it. Again while open:
    /// nothing.
    pub fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_picker(false, window, cx);
    }

    fn open_picker(&mut self, commands_only: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.search.is_some() || !self.state.read(cx).is_unlocked() {
            return;
        }
        let tabs = self.open_tabs(None, window, cx);
        let state = self.state.clone();
        let tab = self.top_tab;
        let target = self.sidebar_target(cx);
        let rows = self.command_rows(commands_only, cx);
        let overlay = cx.new(|cx| {
            let mut overlay = SearchOverlay::new(state, tabs, window, cx);
            overlay.commands(rows, commands_only, window, cx);
            overlay
        });
        let subscription =
            cx.subscribe_in(&overlay, window, move |this, overlay, event, window, cx| {
                if this.search_overlay() != Some(overlay) {
                    return;
                }
                if matches!(event, NewTabEvent::Command(_) | NewTabEvent::RunSnippet(..)) {
                    // Never redirect an action to a different terminal if a
                    // tab or pane changed behind the overlay.
                    if this.top_tab != tab || this.sidebar_target(cx) != target {
                        this.close_search(cx);
                        this.focus_active_tab(cx);
                        return;
                    }
                    overlay.update(cx, |overlay, cx| overlay.restore_focus(window, cx));
                }
                this.on_new_tab_event(None, event, window, cx)
            });
        self.search = Some((overlay, subscription));
        cx.notify();
    }

    /// The search overlay, while open (tests).
    pub fn search_overlay(&self) -> Option<&Entity<SearchOverlay>> {
        self.search.as_ref().map(|(overlay, _)| overlay)
    }

    /// The new tab page of tab `id`, once rendered.
    pub fn new_tab_page(&self, id: SessionId) -> Option<&Entity<NewTabPage>> {
        match self.content(id)? {
            TabContent::NewTab {
                page: Some((page, _)),
            } => Some(page),
            _ => None,
        }
    }

    /// The open session tabs of every window for the search (UI 6), this
    /// window's first; `except` is left out (the page's own tab).
    fn open_tabs(&self, except: Option<SessionId>, window: &Window, cx: &App) -> Vec<OpenTab> {
        let own = window.window_handle();
        let mut tabs = self.own_open_tabs(own, except);
        for (handle, shell) in all_windows(cx) {
            if handle.window_id() != own.window_id() {
                tabs.extend(shell.read(cx).own_open_tabs(handle, None));
            }
        }
        tabs
    }

    /// This window's session tabs (not the new tab pages) as the search
    /// offers them.
    fn own_open_tabs(&self, handle: AnyWindowHandle, except: Option<SessionId>) -> Vec<OpenTab> {
        self.sessions
            .tabs()
            .iter()
            .filter(|tab| Some(tab.id()) != except && tab.kind() != SessionKind::NewTab)
            .map(|tab| {
                OpenTab::new(handle, tab.id(), tab.title().clone())
                    .icon(tab.icon())
                    .host(tab.host())
            })
            .collect()
    }

    /// Creates the SFTP session tabs that wait for the window: Local on the
    /// left, their host connecting on the right (UI 5.1).
    fn prepare_sftp_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let waiting: Vec<(SessionId, Uuid)> = self
            .contents
            .iter()
            .filter_map(|(id, content)| match content {
                TabContent::Sftp {
                    host, screen: None, ..
                } => Some((*id, *host)),
                _ => None,
            })
            .collect();
        for (id, host) in waiting {
            let state = self.state.clone();
            let Some(item) = state.read(cx).host(host).cloned() else {
                continue;
            };
            let title: SharedString = item
                .label
                .clone()
                .unwrap_or_else(|| item.address.clone())
                .into();
            let screen = cx.new(|cx| crate::sftp::SftpScreen::new(state, window, cx));
            let record = shellpp_core::service::dto::RecordRef {
                vault_id: item.vault_id,
                record_id: item.record_id,
            };
            if let Some((
                _,
                TabContent::Sftp {
                    screen: slot,
                    initial_folder,
                    ..
                },
            )) = self.contents.iter_mut().find(|(tab, _)| *tab == id)
            {
                let folder = initial_folder.take();
                screen.update(cx, |screen, cx| {
                    screen.open_host(record, title, folder, window, cx)
                });
                *slot = Some(screen);
            }
        }
    }

    /// Creates the new tab pages that wait for the window, and hands the
    /// active page and the search the open tabs and the Restore flag.
    fn prepare_new_tab_pages(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let waiting: Vec<SessionId> = self
            .contents
            .iter()
            .filter(|(_, content)| matches!(content, TabContent::NewTab { page: None }))
            .map(|(id, _)| *id)
            .collect();
        for id in waiting {
            let state = self.state.clone();
            let page = cx.new(|cx| NewTabPage::new(state, window, cx));
            let subscription = cx.subscribe_in(&page, window, move |this, _, event, window, cx| {
                this.on_new_tab_event(Some(id), event, window, cx)
            });
            if let Some((_, TabContent::NewTab { page: slot })) =
                self.contents.iter_mut().find(|(tab, _)| *tab == id)
            {
                *slot = Some((page, subscription));
            }
        }
        let restore = restore::can_restore(cx);
        if let TopTab::Session(id) = self.top_tab
            && let Some(page) = self.new_tab_page(id).cloned()
        {
            let tabs = self.open_tabs(Some(id), window, cx);
            let workspaces = self.workspace_names(cx);
            // A tab to a saved host or a local terminal (a quick connection
            // is not kept): cheap, no serialization per frame.
            let can_create = self.snapshot(cx).iter().any(|(layout, _, _)| {
                layout
                    .leaves()
                    .iter()
                    .all(|target| !matches!(target, PaneTarget::Quick(_)))
            });
            page.update(cx, |page, cx| {
                page.set_open_tabs(tabs, cx);
                page.set_restore_available(restore, cx);
                page.set_workspaces(workspaces, can_create, cx);
            });
            if std::mem::take(&mut self.focus_page) {
                window.defer(cx, move |window, cx| {
                    page.update(cx, |page, cx| page.focus_search(window, cx));
                });
            }
        }
        if let Some((overlay, _)) = &self.search {
            let overlay = overlay.clone();
            let tabs = self.open_tabs(None, window, cx);
            let workspaces = self.workspace_names(cx);
            overlay.update(cx, |overlay, cx| {
                overlay.set_open_tabs(tabs, cx);
                overlay.set_workspaces(workspaces, cx);
            });
        }
    }

    /// A choice on the new tab page of tab `page` (UI 6: the session opens
    /// in that tab), or in the search overlay (`page` is `None`: a new
    /// tab). `new_window`: in a new window instead (Alt, UI 2.4).
    fn on_new_tab_event(
        &mut self,
        page: Option<SessionId>,
        event: &NewTabEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (target, new_window) = match event {
            NewTabEvent::RunSnippet(id, source) => {
                self.close_search(cx);
                self.confirm_palette_snippet(*id, *source, window, cx);
                return;
            }
            NewTabEvent::Command(id) => {
                self.close_search(cx);
                self.execute_command(id, window, cx);
                return;
            }
            // The host's primary protocol (D87).
            NewTabEvent::OpenHost {
                host_id,
                new_window,
            } => (
                PaneTarget::primary(self.state.read(cx), *host_id),
                *new_window,
            ),
            NewTabEvent::QuickConnect { target, new_window } => {
                (Some(PaneTarget::Quick(target.clone())), *new_window)
            }
            NewTabEvent::OpenLocal {
                shell_id,
                new_window,
            } => (
                Some(PaneTarget::Local {
                    shell_id: shell_id.clone(),
                }),
                *new_window,
            ),
            NewTabEvent::ActivateTab {
                window: handle,
                tab,
            } => {
                self.close_search(cx);
                self.activate_open_tab(*handle, *tab, window, cx);
                return;
            }
            NewTabEvent::CreateWorkspace => {
                self.create_workspace(window, cx);
                return;
            }
            NewTabEvent::OpenWorkspace(id) => {
                self.close_search(cx);
                if let Some(view) = self.workspace(*id, cx) {
                    let shell = cx.weak_entity();
                    crate::new_tab::workspace_dialog::preview(
                        self.state.clone(),
                        view,
                        window,
                        cx,
                        move |tabs, dormant, new_window, window, cx| {
                            let _ = shell.update(cx, |shell, cx| {
                                if new_window {
                                    restore::workspace_in_new_window(
                                        shell.state.clone(),
                                        tabs,
                                        dormant,
                                        window,
                                        cx,
                                    );
                                    return;
                                }
                                let opened = restore::open_workspace(shell, tabs, dormant, cx);
                                if let Some(page) = page.filter(|_| opened > 0)
                                    && matches!(
                                        shell.content(page),
                                        Some(TabContent::NewTab { .. })
                                    )
                                {
                                    shell.close_session(page, cx);
                                }
                            });
                        },
                    );
                }
                return;
            }
            NewTabEvent::RenameWorkspace(id) => {
                if let Some(view) = self.workspace(*id, cx) {
                    self.edit_workspace(
                        crate::new_tab::workspace_dialog::Draft::Edit(view),
                        window,
                        cx,
                    );
                }
                return;
            }
            // Removed at once, with Undo for 5 s like other removals (UI
            // 2.4; D90): its hosts and open tabs stay.
            NewTabEvent::RemoveWorkspace(item) => {
                self.remove_workspace(item, cx);
                return;
            }
            NewTabEvent::Restore => {
                self.close_search(cx);
                let opened = restore::restore_previous_launch(self, window, cx);
                // The page served its purpose: the restored tabs replace it
                // [decision].
                if let Some(page) = page.filter(|_| opened > 0) {
                    self.close_session(page, cx);
                }
                return;
            }
            NewTabEvent::Dismissed => {
                if page.is_none() {
                    self.close_search(cx);
                }
                return;
            }
        };
        self.close_search(cx);
        let Some(target) = target else {
            return;
        };
        if new_window {
            windows::open_in_new_window(self.state.clone(), window, cx, move |shell, _, cx| {
                shell.open_target(target, None, cx);
            });
            return;
        }
        match page {
            Some(page) => {
                self.place_tab(TabSeed::Target(target), TabPlace::Replace(page), None, cx);
            }
            None => {
                self.open_target(target, None, cx);
            }
        }
    }

    /// The workspaces (UI 4.5) by name, for the new tab page and Ctrl+K:
    /// a short list of names from the core.
    fn workspace_names(&self, cx: &App) -> Vec<crate::state::WorkspaceItem> {
        self.state.read(cx).workspaces().as_ref().clone()
    }

    fn edit_workspace(
        &self,
        draft: crate::new_tab::workspace_dialog::Draft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shell = cx.weak_entity();
        crate::new_tab::workspace_dialog::edit(
            self.state.clone(),
            draft,
            window,
            cx,
            move |_, cx| {
                let _ = shell.update(cx, |shell, cx| {
                    shell.toast(
                        crate::language::label(crate::new_tab::strings::WORKSPACE_SAVED),
                        cx,
                    );
                });
            },
        );
    }

    /// A saved workspace of the personal vault.
    fn workspace(
        &self,
        id: Uuid,
        cx: &App,
    ) -> Option<shellpp_core::service::snippets::WorkspaceView> {
        let state = self.state.read(cx);
        let core = state.core()?;
        core.workspace_get(shellpp_core::service::dto::RecordRef {
            vault_id: state.vault_id()?,
            record_id: id,
        })
        .ok()
    }

    /// "Create a workspace" (UI 4.5, 6): this window's tabs to saved hosts
    /// and local terminals, under the name the dialog asks.
    fn create_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tabs = restore::workspace_tabs(self.snapshot(cx));
        if tabs.tabs.is_empty() {
            return;
        }
        self.edit_workspace(
            crate::new_tab::workspace_dialog::Draft::Capture(tabs),
            window,
            cx,
        );
    }

    /// Closes the search overlay.
    fn close_search(&mut self, cx: &mut Context<Self>) {
        if self.search.take().is_some() {
            cx.notify();
        }
    }

    /// Activates tab `tab` of window `handle`: this window's directly, another
    /// window's after this update, with that window brought to the front
    /// (UI 6).
    fn activate_open_tab(
        &mut self,
        handle: AnyWindowHandle,
        tab: SessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if handle.window_id() == window.window_handle().window_id() {
            self.set_top_tab(TopTab::Session(tab), cx);
            self.focus_active_tab(cx);
            return;
        }
        cx.defer(move |cx| windows::activate_tab_in(handle, tab, cx));
    }

    // -- Terminal sidebar ------------------------------------------------------------

    fn supports_terminal_sidebar(&self) -> bool {
        let TopTab::Session(id) = self.top_tab else {
            return false;
        };
        !matches!(self.content(id), Some(TabContent::Rdp { .. }))
    }

    /// The top bar button (UI 4.2): shows or hides the terminal sidebar of
    /// this window; only on a session tab.
    pub fn toggle_terminal_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.supports_terminal_sidebar() {
            return;
        }
        let visible = !self.terminal_sidebar.read(cx).is_visible();
        self.terminal_sidebar
            .update(cx, |sidebar, cx| sidebar.set_visible(visible, cx));
        self.sync_sidebar_target(window, cx);

        if !visible {
            // The focus may have been in the sidebar: back to the pane.
            self.focus_active_tab(cx);
        }
        cx.notify();
    }

    /// Ctrl+Shift+F (UI 4.2, 12.5): the sidebar opens on Tools with the
    /// search field focused; only on a session tab.
    pub fn find_in_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.supports_terminal_sidebar() {
            return;
        }
        self.sync_sidebar_target(window, cx);

        self.terminal_sidebar
            .update(cx, |sidebar, cx| sidebar.find_in_terminal(window, cx));
        cx.notify();
    }

    /// What the terminal sidebar acts on: the terminal of the active tab's
    /// active pane, its saved host and the tab; `None` on other tabs and
    /// while the active pane chooses a host.
    fn sidebar_target(&self, cx: &App) -> Option<SidebarTarget> {
        let TopTab::Session(id) = self.top_tab else {
            return None;
        };
        let group = self.group(id)?.read(cx);
        let terminal = group.active_terminal(cx)?;
        let host = group.active_target(cx).and_then(|target| target.host_id());
        Some(SidebarTarget::new(&terminal).host(host).session(Some(id)))
    }

    /// Hands the sidebar its target when it changed (a tab or pane became
    /// active, a session started its terminal).
    fn sync_sidebar_target(&self, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.sidebar_target(cx);
        if self.terminal_sidebar.read(cx).target() == target.as_ref() {
            return;
        }
        let sidebar = self.terminal_sidebar.clone();
        window.defer(cx, move |window, cx| {
            sidebar.update(cx, |sidebar, cx| sidebar.set_target(target, window, cx));
        });
    }

    // -- Tab menu (UI 4.4) ---------------------------------------------------------

    /// What the menu of tab `id` offers.
    fn tab_facts(&self, id: SessionId, cx: &App) -> tab_menu::TabFacts {
        let Some(group) = self.group(id) else {
            return tab_menu::TabFacts {
                pinned: self.pinned.contains(&id),
                marked: self.marked.contains_key(&id),
                reopen: !self.recently_closed.is_empty(),
                ..Default::default()
            };
        };
        let group = group.read(cx);
        let active = group.active_pane();
        // UI 4.4: Duplicate and the splits stay disabled while the active
        // pane has no session target (a pane still choosing a host); a
        // serial port is not duplicated (D88).
        let target = group.active_target(cx);
        let has_target = target.is_some();
        tab_menu::TabFacts {
            zoomed: group.zoomed(),
            pinned: self.pinned.contains(&id),
            marked: self.marked.contains_key(&id),
            reopen: !self.recently_closed.is_empty(),
            has_target,
            can_duplicate: target.is_some_and(|target| !target.is_serial()),
            can_split_down: has_target && group.can_split(active, Direction::Column),
            can_split_right: has_target && group.can_split(active, Direction::Row),
            has_splits: group.has_splits(),
            other_tabs: self.pane_tabs() > 1,
            broadcasting: self.broadcast_tabs.contains(&id),
        }
    }

    /// Runs a command of tab `id`'s menu.
    pub fn run_tab_command(
        &mut self,
        id: SessionId,
        command: tab_menu::TabCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use tab_menu::TabCommand;
        let group = self.group(id).cloned();
        match command {
            TabCommand::Zoom => {
                if let Some(group) = group {
                    group.update(cx, |group, cx| group.toggle_zoom(cx));
                }
            }
            TabCommand::Swap => {
                if let Some(group) = group {
                    group.update(cx, |group, cx| group.swap_next(cx));
                }
            }
            TabCommand::Equalize => {
                if let Some(group) = group {
                    group.update(cx, |group, cx| group.equalize(cx));
                }
            }
            TabCommand::Reopen => {
                if let Some((layout, title, style)) = self.recently_closed.pop()
                    && let Some(layout) = layout.filter_map(&mut |target| {
                        target
                            .host_id()
                            .is_none_or(|id| self.state.read(cx).host(id).is_some())
                            .then(|| target.clone())
                    })
                {
                    self.restore_tabs(vec![(layout, title, style)], false, cx);
                }
            }
            TabCommand::Pin => {
                if !self.pinned.remove(&id) {
                    self.pinned.insert(id);
                }
                self.sessions.group_pinned(&self.pinned);
                self.reveal_active_tab();
                cx.notify();
            }
            TabCommand::Color(color) => {
                self.marked.insert(id, color);
                cx.notify();
            }
            TabCommand::Detach => self.detach_tab(id, window, cx),
            TabCommand::MoveWindow(handle) => self.move_to_window(id, handle, window, cx),
            TabCommand::Extract => self.extract_pane(id, cx),
            TabCommand::Join => self.join_next(id, cx),
            TabCommand::Move(step) => {
                if let Some(anchor) = self
                    .sessions
                    .position(id)
                    .and_then(|i| i.checked_add_signed(step))
                    .and_then(|i| self.sessions.at(i))
                {
                    self.move_tab(id, anchor.id(), cx);
                }
            }
            TabCommand::Previous => {
                if let Some(other) = self
                    .recent
                    .iter()
                    .rev()
                    .copied()
                    .find(|other| *other != id && self.sessions.get(*other).is_some())
                {
                    self.set_top_tab(TopTab::Session(other), cx);
                }
            }
            TabCommand::Mark => {
                if self.marked.remove(&id).is_none() {
                    self.marked
                        .insert(id, shellpp_core::service::dto::TagColor::Amber);
                }
                cx.notify();
            }
            TabCommand::CloseOthers | TabCommand::CloseRight => {
                let Some(index) = self.sessions.position(id) else {
                    return;
                };
                let ids: Vec<_> = self
                    .sessions
                    .tabs()
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| *i > index || command == TabCommand::CloseOthers)
                    .map(|(_, t)| t.id())
                    .filter(|t| *t != id && !self.pinned.contains(t) && self.group(*t).is_some())
                    .collect();
                if ids.is_empty() {
                    return;
                }
                window.open_alert_dialog(cx, move |alert, _, _| {
                    let ids = ids.clone();
                    alert
                        .title(format!("Close {} terminal tabs?", ids.len()))
                        .description(
                            "All sessions in these tabs will disconnect. Pinned tabs stay open.",
                        )
                        .show_cancel(true)
                        .ok_text("Close terminals")
                        .ok_variant(ButtonVariant::Danger)
                        .on_ok(move |_, window, cx| {
                            let ids = ids.clone();
                            with_shell(window, cx, move |shell, _, cx| {
                                if shell.sessions.get(id).is_none() {
                                    return;
                                }
                                for other in ids {
                                    if !shell.pinned.contains(&other)
                                        && shell.group(other).is_some()
                                    {
                                        shell.close_session(other, cx);
                                    }
                                }
                                shell.set_top_tab(TopTab::Session(id), cx);
                            });
                            true
                        })
                });
            }
            TabCommand::Duplicate => {
                if let Some(target) = group
                    .and_then(|group| group.read(cx).active_target(cx))
                    .filter(|target| !target.is_serial())
                    .map(PaneTarget::for_duplicate)
                {
                    self.open_target(target, Some(id), cx);
                }
            }
            TabCommand::DuplicateInNewWindow => {
                if let Some(target) = group
                    .and_then(|group| group.read(cx).active_target(cx))
                    .filter(|target| !target.is_serial())
                    .map(PaneTarget::for_duplicate)
                {
                    windows::open_in_new_window(
                        self.state.clone(),
                        window,
                        cx,
                        move |shell, _, cx| {
                            shell.open_target(target, None, cx);
                        },
                    );
                }
            }
            TabCommand::Rename => self.start_rename(id, window, cx),
            TabCommand::SplitHorizontally | TabCommand::SplitVertically => {
                let direction = if command == TabCommand::SplitHorizontally {
                    Direction::Column
                } else {
                    Direction::Row
                };
                if let Some(group) = group {
                    self.set_top_tab(TopTab::Session(id), cx);
                    group.update(cx, |group, cx| {
                        group.split(direction, cx);
                    });
                }
            }
            TabCommand::BroadcastInput => {
                // Several tabs open: the list of tabs to broadcast to (D86).
                if self.broadcast_tabs.contains(&id) {
                    self.stop_broadcast(cx);
                } else if group.is_some() && self.pane_tabs() > 1 {
                    self.open_broadcast_dialog(id, window, cx);
                } else if group.is_some() {
                    self.start_broadcast(vec![id], cx);
                }
                cx.notify();
            }
            TabCommand::Close => {
                self.request_tab_close(id, window, cx);
                self.focus_active_tab(cx);
            }
        }
    }

    // -- Rename (UI 4.4) -------------------------------------------------------------

    /// Starts editing tab `id`'s title in place: the field holds the title
    /// on display, selected. Enter or leaving the field saves, Esc cancels,
    /// and an empty title brings back the host's.
    pub fn start_rename(&mut self, id: SessionId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(title) = self.sessions.get(id).map(|tab| tab.title().clone()) else {
            return;
        };
        self.take_rename(cx);
        // Into the tab without a focus request for its pane: the field takes
        // the focus, and a pane taking it back would end the edit.
        self.switch_content(TopTab::Session(id), cx);
        self.reveal_active_tab();
        self.focus_page = false;
        // At most the length Restore keeps, without control characters
        // (a pasted tab): sessions::MAX_TITLE_CHARS.
        let input =
            cx.new(|cx| InputState::new(window, cx).validate(|text, _| sessions::title_ok(text)));
        input.update(cx, |input, cx| {
            input.set_value(title, window, cx);
            input.select_all(window, cx);
            input.focus(window, cx);
        });
        let focus = gpui::Focusable::focus_handle(input.read(cx), cx);
        hold_focus(&focus, cx);
        let subscription = cx.subscribe_in(
            &input,
            window,
            move |this: &mut Self, _, event: &InputEvent, _, cx| match event {
                InputEvent::PressEnter { .. } => this.finish_rename(true, true, cx),
                // A click elsewhere saves and leaves the focus where it went.
                InputEvent::Blur => this.finish_rename(true, false, cx),
                InputEvent::Change | InputEvent::Focus => {}
            },
        );
        self.renaming = Some(Rename {
            tab: id,
            input,
            focus,
            _subscription: subscription,
        });
        cx.notify();
    }

    /// Ends the inline Rename: `save` keeps the field's text as the tab's
    /// title when it was changed (empty: the host's title again), else
    /// nothing changes; `refocus` moves the focus back into the tab's pane
    /// (Enter and Esc, not a click elsewhere).
    pub fn finish_rename(&mut self, save: bool, refocus: bool, cx: &mut Context<Self>) {
        let Some(rename) = self.take_rename(cx) else {
            return;
        };
        if save {
            let text = rename.input.read(cx).value().to_string();
            // The title on display, unchanged, stays the host's: the tab
            // keeps following the active pane (UI 4.7).
            let changed = self
                .sessions
                .get(rename.tab)
                .is_none_or(|tab| tab.title().as_ref() != text.trim());
            if changed {
                self.sessions.rename(rename.tab, Some(&text));
            }
        }
        if refocus {
            self.focus_active_tab(cx);
        }
        cx.notify();
    }

    /// Closes the Rename field without saving and lets the panes take the
    /// focus again.
    fn take_rename(&mut self, cx: &mut Context<Self>) -> Option<Rename> {
        let rename = self.renaming.take()?;
        release_focus(&rename.focus, cx);
        Some(rename)
    }

    /// The tab being renamed (tests).
    pub fn renaming(&self) -> Option<(SessionId, &Entity<InputState>)> {
        self.renaming
            .as_ref()
            .map(|rename| (rename.tab, &rename.input))
    }

    /// The Rename field in place of the tab title: Esc cancels.
    fn render_rename(
        &self,
        tab: &SessionTab,
        rename: &Rename,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .id(tab.rename_element_id())
            .test_support()
            .w_full()
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    this.finish_rename(false, true, cx);
                }
            }))
            .child(
                Input::new(&rename.input)
                    .appearance(false)
                    .px_0()
                    .text_size(metrics::FONT_SIZE_BODY),
            )
            .into_any_element()
    }

    fn move_tab(&mut self, id: SessionId, anchor: SessionId, cx: &mut Context<Self>) {
        if self.pinned.contains(&id) == self.pinned.contains(&anchor) {
            self.sessions.move_to(id, anchor);
            self.reveal_active_tab();
            cx.notify();
        }
    }
    fn tab_style(&self, id: SessionId) -> restore::TabStyle {
        restore::TabStyle {
            pinned: self.pinned.contains(&id),
            color: self.marked.get(&id).copied(),
            selected: self.top_tab == TopTab::Session(id),
            dormant: self.sleeping.contains(&id),
        }
    }
    fn saved_tab_style(&self, id: SessionId, cx: &App) -> restore::TabStyle {
        let mut style = self.tab_style(id);
        // A cancelled queue can contain just one leaf of a split. The saved
        // form has one launch policy per tab. Require a manual start for
        // the entire split on restart or when reopening the closed tab.
        style.dormant |= self.group(id).is_some_and(|group| {
            group
                .read(cx)
                .sessions()
                .iter()
                .any(|pane| restore::paused(pane.entity_id(), cx))
        });
        style
    }
    fn restore_tabs(
        &mut self,
        tabs: restore::WindowSnapshot,
        dormant: bool,
        cx: &mut Context<Self>,
    ) {
        self.restore_reviewed_tabs(tabs, dormant, None, cx);
    }
    fn restore_reviewed_tabs(
        &mut self,
        tabs: restore::WindowSnapshot,
        dormant: bool,
        review: Option<&std::rc::Rc<restore::Review>>,
        cx: &mut Context<Self>,
    ) {
        self.restore_ordered(
            tabs,
            |shell, tab, cx| Some(shell.restore_terminal(tab, dormant, review, cx)),
            cx,
        );
    }

    fn restore_terminal(
        &mut self,
        (layout, title, style): restore::TabSnapshot,
        dormant: bool,
        review: Option<&std::rc::Rc<restore::Review>>,
        cx: &mut Context<Self>,
    ) -> (SessionId, restore::TabStyle) {
        let id = self.open_snapshot(layout, title, cx);
        if dormant || style.dormant {
            self.sleeping.insert(id);
        } else if let Some(group) = self.group(id) {
            restore::enqueue(group, review, cx);
        }
        (id, style)
    }

    /// Named workspaces and local mixed windows share the same ordering
    /// and selection rules, but only terminals enter the connection queue.
    fn restore_ordered<T>(
        &mut self,
        tabs: Vec<T>,
        mut open: impl FnMut(&mut Self, T, &mut Context<Self>) -> Option<(SessionId, restore::TabStyle)>,
        cx: &mut Context<Self>,
    ) -> usize {
        let mut selected = None;
        let mut count = 0;
        for tab in tabs {
            let Some((id, style)) = open(self, tab, cx) else {
                continue;
            };
            count += 1;
            if style.pinned {
                self.pinned.insert(id);
            }
            if let Some(color) = style.color {
                self.marked.insert(id, color);
            }
            if style.selected {
                selected = Some(id);
            }
        }
        self.sessions.group_pinned(&self.pinned);
        if let Some(id) = selected {
            self.set_top_tab(TopTab::Session(id), cx);
        }
        self.reveal_active_tab();
        count
    }
    /// Only restorable pane trees enter a named workspace. Local RDP
    /// references are captured separately for last-session restore.
    pub fn snapshot(&self, cx: &App) -> restore::WindowSnapshot {
        self.sessions
            .tabs()
            .iter()
            .filter_map(|tab| {
                let layout = self.group(tab.id())?.read(cx).snapshot(cx)?;
                Some((
                    layout,
                    tab.custom_title().map(|title| title.to_string()),
                    self.saved_tab_style(tab.id(), cx),
                ))
            })
            .collect()
    }
}

/// `user@host:port` as known before connecting (the port only when it is
/// not 22, IPv6 in brackets with a port), for the connection screen.
pub fn display_address(username: Option<&str>, host: &str, port: Option<u16>) -> String {
    let host = match port {
        Some(port) if port != 22 && host.contains(':') => format!("[{host}]:{port}"),
        Some(port) if port != 22 => format!("{host}:{port}"),
        _ => host.to_owned(),
    };
    match username.filter(|user| !user.is_empty()) {
        Some(user) => format!("{user}@{host}"),
        None => host,
    }
}

/// Where [`Shell::place_tab`] puts a session.
#[derive(Clone, Copy)]
enum TabPlace {
    /// A new tab, right after this one when given.
    New(Option<SessionId>),
    /// In place of this tab's new tab page.
    Replace(SessionId),
}

/// What a new session tab opens with.
enum TabSeed {
    /// One pane connecting to a target.
    Target(PaneTarget),
    /// The panes of a Restore snapshot.
    Snapshot(Layout<PaneTarget>),
    Live(Entity<PaneGroup>),
}

/// The kind of a tab whose (first) pane connects to `target`.
fn target_kind(target: &PaneTarget) -> SessionKind {
    match target {
        PaneTarget::Local { .. } | PaneTarget::LocalIn(_) => SessionKind::Local,
        PaneTarget::Telnet { .. } => SessionKind::Telnet,
        PaneTarget::Serial(_) => SessionKind::Serial,
        PaneTarget::Host { .. } | PaneTarget::Tmux { .. } | PaneTarget::Quick(_) => {
            SessionKind::Ssh
        }
    }
}

/// Whether the window of `shell` may close now: with active sessions it
/// asks first (UI 1.4, 4.6: [`confirm_close_window`] closes it on Close
/// Window); otherwise the pending edit is saved, the last window saves the
/// tabs for Restore, and it may go.
fn window_may_close(shell: &Entity<Shell>, window: &mut Window, cx: &mut App) -> bool {
    let sessions = shell.read(cx).active_sessions(cx);
    let transfers = shell.read(cx).transfers_active(cx);
    if sessions == 0 && transfers == 0 {
        windows::before_close(shell, cx);
        return true;
    }
    confirm_close_window(sessions, transfers, window, cx);
    false
}

/// Exercise the destructive close policy even on macOS, where the system
/// button minimizes instead. GPUI's headless backend cannot minimize.
#[cfg(test)]
fn simulate_window_close(handle: AnyWindowHandle, cx: &mut gpui::TestAppContext) -> bool {
    if cfg!(target_os = "macos") {
        cx.update_window(handle, |_, window, cx| {
            window_may_close(&shell_for(window, cx).unwrap(), window, cx)
        })
        .unwrap()
    } else {
        gpui::VisualTestContext::from_window(handle, cx).simulate_close()
    }
}

/// The close button of the window: the same as the system close
/// ([`window_may_close`]), for the buttons the top bar draws itself (Linux
/// client-side decorations call it instead of closing at once).
pub fn request_close_window(window: &mut Window, cx: &mut App) {
    let may_close = match shell_for(window, cx) {
        Some(shell) => window_may_close(&shell, window, cx),
        None => true,
    };
    if may_close {
        window.remove_window();
    }
}

/// Closing a window while its sessions are active (UI 1.4, 4.6): Close
/// Window ends them (and, for the last window, saves the tabs for Restore
/// first); Cancel keeps the window.
fn confirm_close_window(sessions: usize, transfers: usize, window: &mut Window, cx: &mut App) {
    window.open_alert_dialog(cx, move |alert, _, cx| {
        let theme = cx.theme();
        alert
            .title(
                div()
                    .text_size(metrics::FONT_SIZE_TITLE)
                    .font_weight(metrics::FONT_WEIGHT_SEMIBOLD)
                    .child(crate::language::label(strings::CLOSE_WINDOW_TITLE)),
            )
            .description(if transfers==0{strings::close_window_body(sessions)}else{format!("Open sessions: {sessions}. Unfinished transfers: {transfers}. Closing will interrupt them.")})
            .show_cancel(true)
            .cancel_text(crate::language::label(strings::CLOSE_WINDOW_CANCEL))
            .ok_text(crate::language::label(strings::CLOSE_WINDOW_OK))
            .ok_variant(ButtonVariant::Danger)
            .bg(theme.popover)
            .rounded(metrics::RADIUS_OVERLAY)
            .shadow(theme::shadow_modal(cx))
            .on_ok(move |_, window, cx| {
                if let Some(shell) = shell_for(window, cx) {
                    windows::before_close(&shell, cx);
                }
                window.remove_window();
                true
            })
    });
}

/// The exit confirmation (UI 1.4, 4.6): Exit ends the sessions of every
/// window and quits (the open tabs are saved for Restore on the way out,
/// `crate::app::run`).
fn confirm_exit(
    sessions: usize,
    transfers: usize,
    drafts: bool,
    window: &mut Window,
    cx: &mut App,
) -> std::rc::Weak<()> {
    let visible = std::rc::Rc::new(());
    let confirmation = std::rc::Rc::downgrade(&visible);
    window.open_alert_dialog(cx, move |alert, _, cx| {
        let _visible = &visible;
        let theme = cx.theme();
        alert
            .title(
                div()
                    .text_size(metrics::FONT_SIZE_TITLE)
                    .font_weight(metrics::FONT_WEIGHT_SEMIBOLD)
                    .child(crate::language::label(i18n::exit::TITLE)),
            )
            .description(i18n::exit::warning(sessions, transfers, drafts))
            .show_cancel(true)
            .cancel_text(crate::language::label(i18n::exit::CANCEL))
            .ok_text(crate::language::label(i18n::exit::EXIT))
            .ok_variant(ButtonVariant::Danger)
            .bg(theme.popover)
            .rounded(metrics::RADIUS_OVERLAY)
            .shadow(theme::shadow_modal(cx))
            .on_ok(move |_, window, cx| {
                // Pending panel edits are saved before the windows go; the
                // sessions of every window end.
                if let Some(shell) = shell_for(window, cx) {
                    shell.update(cx, |shell, cx| shell.flush_panel(cx));
                }
                for shell in all_shells(cx) {
                    shell.update(cx, |shell, cx| shell.shutdown_sessions(cx));
                }
                cx.quit();
                true
            })
    });
    confirmation
}

fn render_notification_list(list: &Entity<Notifications>, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let entries = list.read(cx).entries();
    v_flex()
        .id("notifications-list")
        .test_support()
        .gap(metrics::SPACE_1)
        .child(
            div()
                .px(metrics::SPACE_2)
                .py(metrics::SPACE_1)
                .text_size(metrics::FONT_SIZE_BODY)
                .font_weight(metrics::FONT_WEIGHT_SEMIBOLD)
                .text_color(theme.popover_foreground)
                .child(i18n::notifications::TITLE),
        )
        .when(entries.is_empty(), |list| {
            list.child(
                div()
                    .id("notifications-empty")
                    .test_support()
                    .px(metrics::SPACE_2)
                    .py(metrics::SPACE_2)
                    .text_size(metrics::FONT_SIZE_BODY)
                    .text_color(theme.muted_foreground)
                    .child(i18n::notifications::EMPTY),
            )
        })
        .children(entries.iter().map(|entry| {
            div()
                .id(entry.element_id())
                .test_support()
                .px(metrics::SPACE_2)
                .py(metrics::SPACE_2)
                .rounded(metrics::RADIUS_CONTROL)
                .text_size(metrics::FONT_SIZE_BODY)
                .text_color(theme.popover_foreground)
                .child(entry.message().clone())
        }))
        .into_any_element()
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The terminal sidebar acts on the active pane's session (UI 4.2).
        self.sync_sidebar_target(window, cx);
        if self.top_tab == TopTab::Vaults && self.section == Section::Hosts {
            let mut live = std::collections::HashMap::new();
            for tab in self.sessions.tabs() {
                if let Some(group) = self.group(tab.id()) {
                    let group = group.read(cx);
                    for id in group.pane_ids() {
                        if group.session(id).is_some_and(|s| {
                            matches!(s.read(cx).phase(), crate::session_ui::Phase::Running)
                        }) && let Some(host) =
                            group.target(id, cx).and_then(|target| target.host_id())
                        {
                            *live.entry(host).or_default() += 1usize;
                        }
                    }
                }
            }
            self.hosts
                .update(cx, |screen, cx| screen.set_live_hosts(live, cx));
        }
        // A private key shown in the Keychain is hidden again once the
        // window shows anything else (UI 7.3).
        let keychain_shown = self.top_tab == TopTab::Vaults && self.section == Section::Keychain;
        self.keychain
            .update(cx, |screen, cx| screen.set_shown(keychain_shown, cx));
        // New tab pages need the window; the active one and the search
        // get the open tabs and the Restore flag.
        self.prepare_new_tab_pages(window, cx);
        self.prepare_sftp_tabs(window, cx);
        self.prepare_rdp_tab(window, cx);
        // Sessions need the window to start: the panes of tabs in the
        // background connect all the same.
        if let TopTab::Session(id) = self.top_tab {
            self.unread_output.remove(&id);
            self.command_results.remove(&id);
        }
        for tab in self.sessions.tabs() {
            let id = tab.id();
            if self.sleeping.contains(&id) {
                continue;
            }
            if let Some(group) = self.group(id) {
                let watch =
                    self.top_tab != TopTab::Session(id) && !self.unread_output.contains(&id);
                group.update(cx, |group, cx| {
                    group.start_pending(window, cx);
                    group.watch_output(watch, self.top_tab == TopTab::Session(id), cx);
                });
            }
        }
        if self.focus_shell && !window.has_active_dialog(cx) {
            self.focus_shell = false;
            let focus = self.focus.clone();
            window.defer(cx, move |window, cx| window.focus(&focus, cx));
        }
        let width = metrics::unscaled(window.viewport_size().width, cx);
        if self.tab_viewport_width != width {
            self.tab_viewport_width = width;
            self.reveal_active_tab();
        }
        if std::mem::take(&mut self.reveal_after_frame) {
            // This frame lays the bar out anew; the next one scrolls with it.
            let shell = cx.weak_entity();
            window.on_next_frame(move |_, cx| {
                let _ = shell.update(cx, |shell, cx| {
                    shell.scroll_to_active_tab();
                    cx.notify();
                });
            });
        }
        // A panel over the main area (175 and 200 % in a narrow window, D100)
        // closes with Esc, unless something inside took the key first.
        let panel_over = self.panel.is_some()
            && details::overlays(metrics::unscaled(window.viewport_size().width, cx));
        let rdp_fullscreen = self.rdp_fullscreen(cx);
        let body = match self.top_tab {
            TopTab::Vaults => h_flex()
                .relative()
                .size_full()
                .when(self.sidebar_visible, |body| {
                    body.child(sidebar::sidebar(
                        self.section,
                        &self.nav_focus,
                        // The strip of icons below a 600 px main area.
                        sidebar::is_collapsed(
                            metrics::unscaled(window.viewport_size().width, cx),
                            self.panel.as_ref().map(|_| self.details_width).or_else(|| {
                                // Known Hosts and the Keychain draw their own
                                // details panel.
                                match self.section {
                                    Section::KnownHosts => {
                                        self.known_hosts.read(cx).open_panel_width()
                                    }
                                    Section::Keychain => self.keychain.read(cx).open_panel_width(),
                                    Section::PortForwarding => {
                                        self.forwarding.read(cx).open_panel_width()
                                    }
                                    Section::Snippets => self.snippets.read(cx).open_panel_width(),
                                    Section::Logs => self.logs.read(cx).open_panel_width(),
                                    Section::RecentlyDeleted => {
                                        self.trash.read(cx).open_panel_width()
                                    }
                                    _ => None,
                                }
                            }),
                        ),
                        {
                            let shell = cx.weak_entity();
                            move |section, window, cx| {
                                let _ = shell.update(cx, |shell, cx| {
                                    shell.go_to_section(section, window, cx)
                                });
                            }
                        },
                        cx,
                    ))
                })
                .child(self.render_main(cx))
                .children(self.render_panel(window, cx))
                .into_any_element(),
            TopTab::Sftp => v_flex()
                .id("sftp-area")
                .test_support()
                .relative()
                .size_full()
                .bg(cx.theme().colors.list)
                .children(self.background_transfers_button(cx))
                .child(div().flex_1().min_h_0().child(self.sftp.clone()))
                .child(self.render_toast_host())
                .into_any_element(),
            TopTab::Session(id) => self.render_session(id, window, cx).into_any_element(),
        };
        let shell = v_flex().id("shell");
        #[cfg(any(windows, test))]
        let shell = shell.on_mouse_up_out(gpui::MouseButton::Left, cx.listener(Self::release_tab));
        shell
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .size_full()
            .when(self.panel.is_some(), |shell| {
                shell.capture_key_down(cx.listener(Self::cycle_host_focus))
            })
            .on_modifiers_changed(cx.listener(
                |this, event: &gpui::ModifiersChangedEvent, _, cx| {
                    if !event.control {
                        this.hide_tab_switcher(cx);
                    }
                },
            ))
            .when(self.tab_switcher.is_visible(), |shell| {
                shell.capture_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                    if event.keystroke.key == "escape" {
                        this.hide_tab_switcher(cx);
                        cx.stop_propagation();
                    }
                }))
            })
            // A panel over the main area (D100) closes with Esc wherever the
            // focus is in the window (a top-bar tab too), unless a control
            // inside took the key first.
            .when(
                panel_over && matches!(self.top_tab, TopTab::Vaults),
                |shell| {
                    shell.on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                        if event.keystroke.key == "escape"
                            && !event.keystroke.modifiers.modified()
                            && this.panel.is_some()
                        {
                            cx.stop_propagation();
                            this.close_panel(cx);
                        }
                    }))
                },
            )
            // A click in the shell while the focus is elsewhere (or nowhere)
            // brings it back, so the shell's shortcuts keep working; the
            // clicked control may then take the focus itself.
            .capture_any_mouse_down(cx.listener(|this, event, window, cx| {
                this.hide_tab_switcher(cx);
                if this.top_tab == TopTab::Vaults
                    && this.section == Section::Hosts
                    && let Some(Panel::Rdp { id, .. }) = &this.panel
                {
                    this.hosts
                        .update(cx, |screen, cx| screen.profile_mouse_down(*id, event, cx));
                }
                if !this.focus.contains_focused(window, cx) {
                    window.focus(&this.focus, cx);
                }
            }))
            .on_action(
                cx.listener(|this, _: &ShowVaults, _, cx| this.set_top_tab(TopTab::Vaults, cx)),
            )
            .on_action(cx.listener(|this, _: &actions::ShowHosts, window, cx| {
                this.set_top_tab(TopTab::Vaults, cx);
                this.go_to_section(Section::Hosts, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ShowSftp, _, cx| this.set_top_tab(TopTab::Sftp, cx)))
            .on_action(
                cx.listener(|this, action: &ActivateTab, _, cx| this.activate_tab(action.0, cx)),
            )
            .on_action(cx.listener(|this, _: &OpenShortcuts, window, cx| {
                crate::settings::open_section(
                    this.state.clone(),
                    crate::settings::Section::Shortcuts,
                    window,
                    cx,
                )
            }))
            .on_action(cx.listener(|this, _: &OpenSettings, window, cx| {
                crate::settings::open(this.state.clone(), window, cx)
            }))
            .on_action(cx.listener(|this, _: &NewLocalTerminal, _, cx| {
                this.open_session(SessionRequest::new(SessionKind::Local), cx);
            }))
            .on_action(cx.listener(|this, _: &NewSerialConnection, window, cx| {
                this.open_serial_dialog(window, cx);
            }))
            .on_action(cx.listener(|this, _: &NewRdpConnection, _, cx| {
                this.open_session(SessionRequest::new(SessionKind::Rdp), cx);
            }))
            // "+", Ctrl+T outside a terminal, Ctrl+Shift+T (UI 6).
            .on_action(cx.listener(|this, _: &NewTab, window, cx| {
                this.new_tab(window, cx);
            }))
            // Ctrl+K outside a terminal, Ctrl+Shift+K (UI 6).
            .on_action(
                cx.listener(|this, _: &CommandPalette, window, cx| this.open_palette(window, cx)),
            )
            .on_action(cx.listener(|this, _: &ReopenTab, window, cx| {
                this.execute_command("reopen", window, cx)
            }))
            .on_action(cx.listener(|this, _: &RecentTab, window, cx| {
                this.execute_command("recent", window, cx)
            }))
            .on_action(cx.listener(|this, _: &MoveTabLeft, window, cx| {
                this.execute_command("move_left", window, cx)
            }))
            .on_action(cx.listener(|this, _: &MoveTabRight, window, cx| {
                this.execute_command("move_right", window, cx)
            }))
            .on_action(cx.listener(|this, _: &OpenSearch, window, cx| this.open_search(window, cx)))
            // The interface zoom (UI 1.4, D96): every window, kept for the
            // next launch.
            .on_action(cx.listener(|this, _: &ZoomIn, _, cx| this.zoom(Some(true), cx)))
            .on_action(cx.listener(|this, _: &ZoomOut, _, cx| this.zoom(Some(false), cx)))
            .on_action(cx.listener(|this, _: &ActualSize, _, cx| this.zoom(None, cx)))
            .on_action(cx.listener(|_, _: &ToggleFullScreen, window, _| window.toggle_fullscreen()))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| this.toggle_sidebar(cx)))
            .on_action(cx.listener(|this, _: &NewWindow, window, cx| {
                windows::open_in_new_window(this.state.clone(), window, cx, |_, _, _| {});
            }))
            .on_action(cx.listener(|this, action: &NextTab, window, cx| {
                this.cycle_with_switcher(1, action, window, cx);
            }))
            .on_action(cx.listener(|this, action: &PreviousTab, window, cx| {
                this.cycle_with_switcher(-1, action, window, cx);
            }))
            .on_action(cx.listener(|this, _: &RenameTab, window, cx| {
                if let TopTab::Session(id) = this.top_tab {
                    this.run_tab_command(id, tab_menu::TabCommand::Rename, window, cx);
                } else {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &DuplicateSession, window, cx| {
                if let TopTab::Session(id) = this.top_tab
                    && !this.sleeping.contains(&id)
                    && this.tab_facts(id, cx).can_duplicate
                {
                    this.run_tab_command(id, tab_menu::TabCommand::Duplicate, window, cx);
                } else {
                    cx.propagate();
                }
            }))
            // The focus goes to the next active pane or tab.
            .on_action(cx.listener(|this, _: &CloseTab, window, cx| {
                if let TopTab::Session(id) = this.top_tab
                    && this.transfers_for(id, cx) > 0
                {
                    this.request_tab_close(id, window, cx);
                } else {
                    this.close_active(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleBroadcast, _, cx| this.toggle_broadcast(cx)))
            .on_action(cx.listener(|_, _: &OpenDocumentation, _, cx| {
                cx.open_url(&format!("{}#readme", env!("CARGO_PKG_REPOSITORY")));
            }))
            .on_action(cx.listener(|_, _: &ReportIssue, _, cx| {
                cx.open_url(&format!("{}/issues", env!("CARGO_PKG_REPOSITORY")));
            }))
            .on_action(cx.listener(|this, _: &ImportData, window, cx| {
                crate::data_transfer::open_import(this.state.clone(), window, cx);
            }))
            .on_action(cx.listener(|this, _: &ExportData, window, cx| {
                crate::data_transfer::open_export(this.state.clone(), window, cx);
            }))
            // Manual update check and signed desktop packages.
            .on_action(cx.listener(|this, _: &CheckForUpdates, _, cx| this.check_for_updates(cx)))
            .on_action(cx.listener(|this, _: &OpenUpdates, window, cx| {
                crate::settings::open_section(
                    this.state.clone(),
                    crate::settings::Section::Updates,
                    window,
                    cx,
                );
            }))
            .on_action(
                cx.listener(|this, _: &About, _, cx| this.toast(i18n::menu::about_text(), cx)),
            )
            .on_action(cx.listener(|this, _: &LockApp, _, cx| this.lock_app(cx)))
            .on_action(cx.listener(|this, _: &Exit, window, cx| this.request_exit(window, cx)))
            .on_action(cx.listener(|this, _: &ToggleTerminalSidebar, window, cx| {
                this.toggle_terminal_sidebar(window, cx)
            }))
            .on_action(cx.listener(|this, _: &FindInTerminal, window, cx| {
                if this.supports_terminal_sidebar() {
                    this.find_in_terminal(window, cx);
                } else {
                    // Cmd+F is also the focused list's local search key.
                    cx.propagate();
                }
            }))
            .when(!rdp_fullscreen, |root| {
                root.child(self.render_title_bar(window, cx))
            })
            .child(div().flex_1().min_h_0().child(body))
            .children(self.render_tab_switcher(window, cx))
            .children(self.search.as_ref().map(|(overlay, _)| overlay.clone()))
    }
}

#[cfg(test)]
mod tabs_tests;
#[cfg(test)]
mod tests;
