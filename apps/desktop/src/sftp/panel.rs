//! One file panel of the SFTP tab (UI 5.2, 5.3, 5.5; stage 4): the empty
//! state with its host selection, the local file system, or a saved host's
//! files over an SFTP session of the session layer
//! (`SessionManager::open_sftp`: the same route, prompts and host key
//! dialogs as a terminal tab, shown inside the panel).
//!
//! The rows come from [`super::listing`] (sorted, filtered, hidden files,
//! "..", breadcrumbs, back and forward); the panel owns the selection
//! (click, Ctrl/Cmd+click, Shift+click, by name) and the file operations of
//! its source: a remote request runs on the session runtime
//! ([`SessionHandle::spawn`]), a local one on a background thread. A result
//! that arrives after the panel moved on (another folder, another source) is
//! dropped by its generation. Nothing here logs file names or paths.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use gpui::prelude::*;
use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    IntoElement, KeyDownEvent, Pixels, SharedString, Size, Subscription, Task, Window, div, px,
    size,
};
use gpui_kit::TestSupportExt as _;
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::input::{Escape, MoveDown, MovePageDown, MovePageUp, MoveUp};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu};
use gpui_kit::component::scroll::Scrollbar;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, VirtualListScrollHandle, h_flex, v_flex,
    v_virtual_list,
};
use shellpp_core::service::dto::{RecordRef, SessionTarget};
use shellpp_ssh::Sftp;

use super::listing::{self, Column, Entry, History, Kind, PathStyle, Sort};
use super::local;
mod area;
mod compare;
mod operations;
mod preview;
mod search;
mod tabs;
use super::places::Places;
use super::strings;
use crate::hosts::controls::{ControlButton, ControlKind, ICON_SIZE};
use crate::panels::{menus, widgets};
use crate::session_ui::host_key::{self, AnswersHostKey};
use crate::session_ui::model::{HostKeyAsk, HostKeyReply, PromptReply as FormReply};
use crate::session_ui::prompt::PromptForm;
use crate::session_ui::{bridge, model};
use crate::sessions::{
    self, HostKeyChoice, PromptKind, PromptReply, SessionHandle, SessionState, SessionView,
};
use crate::state::AppState;
use crate::state::selection::SelectMode;
use crate::theme::metrics;

/// Height of a row (a remote file's permissions sit under its name).
pub const ROW_HEIGHT: gpui::Rems = metrics::rpx(40.);
/// Widths of the fixed columns.
// Allow for a localized date and a 12-hour time including AM/PM.
const MODIFIED_COLUMN: gpui::Rems = metrics::rpx(180.);
const SIZE_COLUMN: gpui::Rems = metrics::rpx(80.);
const KIND_COLUMN: gpui::Rems = metrics::rpx(80.);
/// The filter field of the header.
// File panels share the viewport equally. Reserve room for the name
// before adding metadata, using one layout for headings and virtual rows.
#[derive(Clone, Copy)]
pub(super) struct Columns {
    pub size: bool,
    pub modified: bool,
    pub kind: bool,
}

impl Columns {
    fn for_width(width: f32) -> Self {
        Self {
            size: width >= 270.,
            modified: width >= 440.,
            kind: width >= 520.,
        }
    }

    pub(super) fn of(window: &Window) -> Self {
        Self::for_width((window.viewport_size().width / metrics::zoom_of(window)).as_f32() * 0.5)
    }
}

const FILTER_WIDTH: gpui::Rems = metrics::rpx(160.);
/// The host selection list.
const PICKER_WIDTH: gpui::Rems = metrics::rpx(360.);
const PICKER_HEIGHT: gpui::Rems = metrics::rpx(320.);

/// Which panel: the ids of its elements start with its side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

impl Side {
    fn name(self) -> &'static str {
        match self {
            Side::Left => "left",
            Side::Right => "right",
        }
    }
}

/// What a panel asks of the SFTP tab.
#[derive(Clone, Debug)]
pub enum PanelEvent {
    /// The folder, the source or the selection changed.
    Changed,
    /// Ask the queue before dropping this panel's connection.
    ChangeSource(SourceChange),
    Link(bool),
    Compare,
    /// A successful step into a real child folder, or up one level.
    Step(Option<String>),
    /// "Copy to target directory": these entries of the current folder.
    Copy(Vec<Entry>),
    /// Create a new copy alongside this regular file, without replacing anything.
    Duplicate {
        generation: u64,
        entry: Entry,
    },
    /// A double click on a file, or Open (UI 5.4).
    Open(Entry),
    /// Open with…: the program is chosen first.
    OpenWith(Entry),
}

#[derive(Clone, Copy, Debug)]
pub enum SourceChange {
    Close,
    Local,
    ChooseHost,
}

/// A connected (or connecting) host.
pub struct Remote {
    pub host: RecordRef,
    initial_folder: Option<String>,
    pub title: SharedString,
    handle: SessionHandle,
    view: SessionView,
    ask: Option<Ask>,
    _events: Task<()>,
}

impl std::fmt::Debug for Remote {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Remote")
            .field("host", &self.host)
            .field("state", &self.view.state)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for Source {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Source::Empty => f.write_str("Empty"),
            Source::Local => f.write_str("Local"),
            Source::Remote(remote) => remote.fmt(f),
        }
    }
}

impl std::fmt::Debug for FilePanel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FilePanel")
            .field("side", &self.side)
            .field("source", &self.source)
            .field("rows", &self.rows.len())
            .field("load", &self.load)
            .finish_non_exhaustive()
    }
}

/// A remote panel that goes (another source, a closed tab) ends its
/// session.
impl Drop for Remote {
    fn drop(&mut self) {
        self.handle.close();
    }
}

/// The question of a connecting session, inside the panel.
enum Ask {
    /// A text prompt; its form is made at the next frame (it needs the
    /// window).
    Prompt {
        id: u64,
        prompt: model::Prompt,
        form: Option<Entity<PromptForm>>,
    },
    HostKey {
        id: u64,
        ask: HostKeyAsk,
        focus: FocusHandle,
        focus_pending: bool,
    },
}

/// What the panel shows.
pub enum Source {
    /// The empty state with "Choose host…" (UI 5.2).
    Empty,
    Local,
    Remote(Box<Remote>),
}

/// The state of the folder listing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Load {
    Idle,
    Loading,
    Failed(SharedString),
}

/// The host selection of the empty panel.
struct Picker {
    search: Entity<InputState>,
    scroll: VirtualListScrollHandle,
    current: Option<RecordRef>,
    _subscription: Subscription,
}

/// One file panel.
pub struct FilePanel {
    side: Side,
    state: Entity<AppState>,
    source: Source,
    style: PathStyle,
    folders: tabs::FolderTabs,
    bookmark: Option<String>,
    home: String,
    pub(super) linked: bool,
    pending_step: Option<Option<String>>,
    /// The folder's entries as listed.
    entries: Vec<Entry>,
    /// What the table shows: sorted, filtered, hidden files left out.
    rows: Vec<Entry>,
    sort: Sort,
    filter: Entity<InputState>,
    show_hidden: bool,
    selected: BTreeSet<String>,
    pub(super) selecting: bool,
    area: Option<area::Area>,
    anchor: Option<String>,
    /// The row the arrow keys move from: the last one clicked or reached.
    cursor: Option<String>,
    /// Select a search result only in the directory that was requested.
    reveal: Option<String>,
    load: Load,
    /// Counts the listings: a late result of an older one is dropped.
    generation: u64,
    listing: Option<Task<()>>,
    scroll: VirtualListScrollHandle,
    row_sizes: Rc<Vec<Size<Pixels>>>,
    focus: FocusHandle,
    picker: Option<Picker>,
    /// The drive selection is open (Windows).
    drives_open: bool,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<PanelEvent> for FilePanel {}

impl Focusable for FilePanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl AnswersHostKey for FilePanel {
    fn answer_host_key(&mut self, reply: HostKeyReply, cx: &mut Context<Self>) {
        let Source::Remote(remote) = &mut self.source else {
            return;
        };
        let Some(Ask::HostKey { id, .. }) = remote.ask.take() else {
            return;
        };
        let choice = match reply {
            HostKeyReply::AcceptAndSave => HostKeyChoice::AcceptAndSave,
            HostKeyReply::ConnectOnce => HostKeyChoice::ConnectOnce,
            HostKeyReply::Replace => HostKeyChoice::Replace,
            HostKeyReply::Cancel => HostKeyChoice::Cancel,
        };
        if let Err(error) = remote.handle.reply(id, PromptReply::HostKey(choice)) {
            tracing::debug!(%error, "host key answer not taken");
        }
        cx.emit(PanelEvent::Changed);
        cx.notify();
    }
}

/// The local folder a local panel opens first: the user's home folder,
/// else the first drive.
pub fn local_start() -> PathBuf {
    let home = if cfg!(windows) {
        std::env::var_os("USERPROFILE")
    } else {
        std::env::var_os("HOME")
    };
    home.map(PathBuf::from)
        .filter(|path| path.is_dir())
        .or_else(|| local::drives().into_iter().next())
        .unwrap_or_else(|| PathBuf::from("/"))
}

/// The path style of the local file system.
fn local_style() -> PathStyle {
    if cfg!(windows) {
        PathStyle::Windows
    } else {
        PathStyle::Posix
    }
}

/// A modification time in local time and the locale's format (D68; the
/// format of Known Hosts); "—" when the server gave none.
pub fn date_text(modified: Option<u64>) -> String {
    match modified.and_then(|seconds| UNIX_EPOCH.checked_add(Duration::from_secs(seconds))) {
        Some(moment) => crate::dates::date_time(moment),
        None => "—".to_owned(),
    }
}

/// The tooltip of a modification time: its full time in UTC.
pub fn date_tooltip(modified: Option<u64>) -> Option<String> {
    modified
        .and_then(|seconds| UNIX_EPOCH.checked_add(Duration::from_secs(seconds)))
        .map(crate::dates::utc_text)
}

/// Whether `name` can be a new name in a folder (no separator, not `.` or
/// `..`, not blank).
pub fn valid_name(name: &str) -> bool {
    let name = name.trim();
    !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\\', '\0'])
}

/// `sftp.show_hidden` (UI 12.6): the starting choice of a panel and of each
/// source it opens; the panel's own toggle changes it until then.
fn hidden_setting(state: &Entity<AppState>, cx: &App) -> bool {
    state
        .read(cx)
        .core()
        .and_then(|core| core.settings_get().ok())
        .and_then(|values| values.get("sftp.show_hidden").and_then(|v| v.as_bool()))
        .unwrap_or(false)
}

impl FilePanel {
    pub fn new(
        side: Side,
        state: Entity<AppState>,
        local: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let filter = cx.new(|cx| {
            InputState::new(window, cx).placeholder(crate::language::label(strings::FILTER))
        });
        let subscriptions =
            vec![
                cx.subscribe(&filter, |this: &mut Self, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.rebuild(cx);
                    }
                }),
            ];
        let show_hidden = hidden_setting(&state, cx);
        let mut panel = Self {
            side,
            state,
            source: Source::Empty,
            style: PathStyle::Posix,
            folders: tabs::FolderTabs::new(""),
            bookmark: None,
            home: String::new(),
            linked: false,
            pending_step: None,
            entries: Vec::new(),
            rows: Vec::new(),
            sort: Sort::default(),
            filter,
            show_hidden,
            selected: BTreeSet::new(),
            selecting: false,
            area: None,
            anchor: None,
            cursor: None,
            reveal: None,
            load: Load::Idle,
            generation: 0,
            listing: None,
            scroll: VirtualListScrollHandle::new(),
            row_sizes: Rc::new(Vec::new()),
            // The file list is one tab stop; the arrows move inside it.
            focus: cx.focus_handle().tab_stop(true),
            picker: None,
            drives_open: false,
            _subscriptions: subscriptions,
        };
        if local {
            panel.open_local(local_start(), cx);
        }
        panel
    }

    // -- Readers ---------------------------------------------------------------

    pub fn side(&self) -> Side {
        self.side
    }

    pub fn source(&self) -> &Source {
        &self.source
    }

    pub fn is_local(&self) -> bool {
        matches!(self.source, Source::Local)
    }

    /// The SFTP channel of a connected remote panel.
    pub fn sftp(&self) -> Option<Arc<Sftp>> {
        match &self.source {
            Source::Remote(remote) if remote.view.state == SessionState::Connected => {
                remote.handle.sftp_for(remote.view.login)
            }
            _ => None,
        }
    }

    /// The session of a remote panel (its runtime runs the transfers).
    pub fn handle(&self) -> Option<&SessionHandle> {
        match &self.source {
            Source::Remote(remote) => Some(&remote.handle),
            _ => None,
        }
    }

    /// Whether the panel can list files now (local, or a connected host).
    pub fn is_ready(&self) -> bool {
        match &self.source {
            Source::Local => true,
            Source::Remote(remote) => remote.view.state == SessionState::Connected,
            Source::Empty => false,
        }
    }

    /// The current folder ("" until a host's home folder is known).
    pub fn path(&self) -> &str {
        self.folders.active().current()
    }

    pub(super) fn generation(&self) -> u64 {
        self.generation
    }

    pub fn style(&self) -> PathStyle {
        self.style
    }

    pub fn rows(&self) -> &[Entry] {
        &self.rows
    }

    pub fn load(&self) -> &Load {
        &self.load
    }

    pub fn sort(&self) -> Sort {
        self.sort
    }

    pub fn show_hidden(&self) -> bool {
        self.show_hidden
    }

    /// The selected entries, in the order of the table.
    pub fn selection(&self) -> Vec<Entry> {
        self.rows
            .iter()
            .filter(|entry| self.selected.contains(&entry.name))
            .cloned()
            .collect()
    }

    /// The path of `name` in the current folder.
    pub fn child_path(&self, name: &str) -> String {
        join(self.path(), name, self.style)
    }

    /// `sftp.confirm_delete` (UI 12.6, on by default): Delete asks first.
    pub fn confirm_delete(&self, cx: &App) -> bool {
        self.state
            .read(cx)
            .core()
            .and_then(|core| core.settings_get().ok())
            .and_then(|values| values.get("sftp.confirm_delete").and_then(|v| v.as_bool()))
            .unwrap_or(true)
    }

    /// The title of the source (the header).
    pub fn title(&self) -> SharedString {
        match &self.source {
            Source::Empty => SharedString::default(),
            Source::Local => crate::language::label(strings::LOCAL).into(),
            Source::Remote(remote) => remote.title.clone(),
        }
    }

    fn id(&self, part: &str) -> SharedString {
        format!("sftp-{}-{part}", self.side.name()).into()
    }

    // -- Sources -----------------------------------------------------------------

    /// Shows the local file system at `start`.
    pub fn open_local(&mut self, start: PathBuf, cx: &mut Context<Self>) {
        self.unlink(cx);
        self.close_remote();
        self.show_hidden = hidden_setting(&self.state, cx);
        self.source = Source::Local;
        self.picker = None;
        self.style = local_style();
        let start = start.to_string_lossy().into_owned();
        self.restore_preferences(cx);
        self.home = local_start().to_string_lossy().into_owned();
        self.folders = tabs::FolderTabs::new(&start);
        if self.home == start {
            self.restore_folder(cx);
        }
        self.enter_folder(cx);
    }

    /// Connects `host` (a saved host) and shows its home folder once the
    /// session is connected.
    pub fn connect(
        &mut self,
        host: RecordRef,
        title: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.connect_at(host, title, None, window, cx);
    }

    pub(super) fn connect_at(
        &mut self,
        host: RecordRef,
        title: SharedString,
        initial_folder: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(manager) = sessions::ui::manager(cx) else {
            tracing::warn!("the session layer is not installed");
            return;
        };
        let opened = manager.open_sftp(SessionTarget::Host {
            vault_id: host.vault_id,
            record_id: host.record_id,
        });
        self.show_hidden = hidden_setting(&self.state, cx);
        let opened = match opened {
            Ok(opened) => opened,
            Err(error) => {
                crate::shell::show_toast(bridge::failure_of(error).text(), window, cx);
                return;
            }
        };
        self.unlink(cx);
        self.close_remote();
        self.picker = None;
        let view = opened.handle.view();
        let events =
            sessions::ui::forward_events(opened.events, cx, |this: &mut Self, view, cx| {
                this.apply_view(view, cx)
            });
        self.source = Source::Remote(Box::new(Remote {
            host,
            initial_folder,
            title,
            handle: opened.handle,
            view,
            ask: None,
            _events: events,
        }));
        self.style = PathStyle::Posix;
        self.restore_preferences(cx);
        self.home.clear();
        self.folders = tabs::FolderTabs::new("");
        self.generation += 1;
        self.listing = None;
        self.entries.clear();
        self.selected.clear();
        self.load = Load::Idle;
        self.rebuild(cx);
        cx.emit(PanelEvent::Changed);
    }

    /// Close (UI 5.5): the connection ends and the panel is empty again.
    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.unlink(cx);
        self.close_remote();
        self.source = Source::Empty;
        self.picker = None;
        self.bookmark = None;
        self.home.clear();
        self.folders = tabs::FolderTabs::new("");
        self.entries.clear();
        self.selected.clear();
        self.load = Load::Idle;
        self.generation += 1;
        self.listing = None;
        self.rebuild(cx);
        cx.emit(PanelEvent::Changed);
    }

    fn close_remote(&mut self) {
        if let Source::Remote(remote) = &self.source {
            remote.handle.close();
        }
    }

    /// Reconnect or Retry of a dropped or failed host.
    pub fn reconnect(&mut self, cx: &mut Context<Self>) {
        if let Source::Remote(remote) = &self.source {
            remote.handle.reconnect();
        }
        cx.notify();
    }

    /// A view of the panel's SFTP session.
    fn apply_view(&mut self, view: SessionView, cx: &mut Context<Self>) {
        let Source::Remote(remote) = &mut self.source else {
            return;
        };
        if view.state == SessionState::Closed {
            self.unlink(cx);
            self.source = Source::Empty;
            self.bookmark = None;
            self.home.clear();
            self.folders = tabs::FolderTabs::new("");
            self.entries.clear();
            self.selected.clear();
            self.load = Load::Idle;
            self.rebuild(cx);
            cx.emit(PanelEvent::Changed);
            return;
        }
        let shown = remote.ask.as_ref().map(|ask| match ask {
            Ask::Prompt { id, .. } | Ask::HostKey { id, .. } => *id,
        });
        match &view.prompt {
            None => remote.ask = None,
            Some(prompt) if Some(prompt.id) == shown => {}
            Some(prompt) => {
                remote.ask = Some(match &prompt.kind {
                    PromptKind::HostKeyUnknown { key } => Ask::HostKey {
                        id: prompt.id,
                        ask: HostKeyAsk::Unknown(bridge::host_key_of(key)),
                        focus: cx.focus_handle(),
                        focus_pending: true,
                    },
                    PromptKind::HostKeyChanged {
                        key,
                        old_key_type,
                        old_fingerprint,
                    } => Ask::HostKey {
                        id: prompt.id,
                        ask: HostKeyAsk::Changed {
                            key: bridge::host_key_of(key),
                            old_key_type: old_key_type.clone(),
                            old_fingerprint: old_fingerprint.clone(),
                        },
                        focus: cx.focus_handle(),
                        focus_pending: true,
                    },
                    kind => Ask::Prompt {
                        id: prompt.id,
                        prompt: bridge::prompt_of(kind),
                        form: None,
                    },
                });
            }
        }
        let connected = view.state == SessionState::Connected;
        let was_connected = remote.view.state == SessionState::Connected;
        let login_changed = remote.view.login != view.login;
        remote.view = view;
        // A dropped event may be coalesced with the following Connected.
        // Invalidate the previous listing before opening any new channel.
        if login_changed || connected != was_connected {
            self.generation += 1;
            self.listing = None;
            self.pending_step = None;
            self.reveal = None;
            self.load = Load::Idle;
            self.entries.clear();
            self.selected.clear();
            self.rebuild(cx);
            if connected {
                self.open_home(cx);
            }
        }
        cx.notify();
        cx.emit(PanelEvent::Changed);
    }

    /// A connected host: its home folder (or the folder it showed before a
    /// reconnect).
    fn open_home(&mut self, cx: &mut Context<Self>) {
        if !self.path().is_empty() {
            self.list(cx);
            return;
        }
        let Some(sftp) = self.sftp() else {
            return;
        };
        let Some(handle) = self.handle().cloned() else {
            return;
        };
        self.generation += 1;
        let generation = self.generation;
        self.load = Load::Loading;
        let work = handle.spawn(async move { sftp.canonicalize(".").await });
        self.listing = Some(cx.spawn(async move |this, cx| {
            let home = work.await;
            let _ = this.update(cx, |this, cx| {
                if generation != this.generation {
                    return;
                }
                match home {
                    Ok(Ok(home)) => {
                        this.folders = tabs::FolderTabs::new(&home);
                        this.home = home;
                        // Keep Home and Back useful if the shell sees a different
                        // filesystem (chroot) or the requested directory is gone.
                        if let Source::Remote(remote) = &mut this.source
                            && let Some(path) = remote.initial_folder.take()
                        {
                            this.folders.active_mut().go(&path);
                        } else {
                            this.restore_folder(cx);
                        }
                        this.list(cx);
                    }
                    Ok(Err(error)) => this.failed(error.to_string(), cx),
                    Err(_) => {
                        this.failed(crate::language::label(strings::LIST_FAILED).to_owned(), cx)
                    }
                }
            });
        }));
        cx.notify();
    }

    // -- Listing -----------------------------------------------------------------

    /// Lists the current folder again.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.list(cx);
    }

    fn list(&mut self, cx: &mut Context<Self>) {
        self.reveal = None;
        self.generation += 1;
        let generation = self.generation;
        let path = self.path().to_owned();
        self.load = Load::Loading;
        match &self.source {
            Source::Empty => {
                self.load = Load::Idle;
            }
            Source::Local => {
                let work = cx.background_spawn(async move {
                    local::list(Path::new(&path)).map_err(|error| error.to_string())
                });
                self.listing = Some(cx.spawn(async move |this, cx| {
                    let listed = work.await;
                    let _ = this.update(cx, |this, cx| this.listed(generation, listed, cx));
                }));
            }
            Source::Remote(remote) => {
                let Some(sftp) = remote.handle.sftp_for(remote.view.login) else {
                    self.load = Load::Idle;
                    cx.notify();
                    return;
                };
                let work = remote.handle.spawn(async move {
                    sftp.list(&path)
                        .await
                        .map(|entries| {
                            entries
                                .iter()
                                // A name a server should never send (a
                                // separator, "." or ".."): it would lead
                                // every operation outside this folder.
                                .filter(|entry| {
                                    valid_name(&entry.name)
                                        && entry.name == entry.name.trim()
                                        && !entry.name.chars().any(char::is_control)
                                })
                                .map(local::from_remote)
                                .collect::<Vec<_>>()
                        })
                        .map_err(|error| error.to_string())
                });
                self.listing = Some(cx.spawn(async move |this, cx| {
                    let listed = work.await.unwrap_or_else(|_| {
                        Err(crate::language::label(strings::LIST_FAILED).to_owned())
                    });
                    let _ = this.update(cx, |this, cx| this.listed(generation, listed, cx));
                }));
            }
        }
        cx.notify();
    }

    fn listed(
        &mut self,
        generation: u64,
        listed: Result<Vec<Entry>, String>,
        cx: &mut Context<Self>,
    ) {
        if generation != self.generation {
            return;
        }
        self.listing = None;
        let step = self.pending_step.take();
        match listed {
            Ok(entries) => {
                if let Some((core, scope)) = self.place_store(cx) {
                    let mut places = Places::load(&core, &scope, self.style);
                    places.visit(&core, &scope, self.path(), self.style);
                    self.bookmark = places.pins.into_iter().next();
                }
                if self.linked
                    && let Some(step) = step
                {
                    cx.emit(PanelEvent::Step(step));
                }
                self.entries = entries;
                self.load = Load::Idle;
                let names: BTreeSet<String> = self
                    .entries
                    .iter()
                    .map(|entry| entry.name.clone())
                    .collect();
                self.selected.retain(|name| names.contains(name));
            }
            Err(reason) => self.failed(reason, cx),
        }
        self.rebuild(cx);
        if let Some(name) = self.reveal.take()
            && let Some(index) = self.rows.iter().position(|row| row.name == name)
        {
            self.click(&name, SelectMode::Replace, cx);
            let parent = usize::from(listing::parent(self.path(), self.style).is_some());
            self.scroll
                .scroll_to_item(index + parent, gpui::ScrollStrategy::Nearest);
        }
        cx.emit(PanelEvent::Changed);
    }

    fn failed(&mut self, reason: String, cx: &mut Context<Self>) {
        self.unlink(cx);
        self.entries.clear();
        self.selected.clear();
        self.load = Load::Failed(
            strings::failed(crate::language::label(strings::LIST_FAILED), &reason).into(),
        );
        self.rebuild(cx);
    }

    /// The table's rows from the entries: filter, hidden files, sort.
    fn rebuild(&mut self, cx: &mut Context<Self>) {
        self.area = None;
        self.selecting = false;
        let filter = self.filter.read(cx).value().to_string();
        let shown: Vec<Entry> = listing::visible(&self.entries, &filter, self.show_hidden)
            .into_iter()
            .cloned()
            .collect();
        self.rows = listing::sorted(&shown, self.sort);
        let parent = usize::from(listing::parent(self.path(), self.style).is_some());
        self.row_sizes = Rc::new(vec![
            size(
                px(1.),
                metrics::at_100(crate::theme::list_height(ROW_HEIGHT, cx))
            );
            self.rows.len() + parent
        ]);
        cx.notify();
    }

    // -- Navigation --------------------------------------------------------------

    fn place_store(&self, cx: &App) -> Option<(Arc<shellpp_core::Core>, String)> {
        let scope = match &self.source {
            Source::Empty => return None,
            Source::Local => "local".to_owned(),
            Source::Remote(remote) => format!("{}:{}", remote.host.vault_id, remote.host.record_id),
        };
        Some((self.state.read(cx).core()?.clone(), scope))
    }

    pub(super) fn places(&self, cx: &App) -> Places {
        self.place_store(cx)
            .map(|(core, scope)| Places::load(&core, &scope, self.style))
            .unwrap_or_default()
    }

    fn restore_preferences(&mut self, cx: &App) {
        let places = self.places(cx);
        self.sort = places.sort;
        self.bookmark = places.pins.into_iter().next();
    }

    fn restore_folder(&mut self, cx: &App) {
        let places = self.places(cx);
        if places.restore
            && let Some(path) = places.recent.first()
        {
            self.folders.active_mut().go(path);
        }
    }

    pub(super) fn go_home(&mut self, cx: &mut Context<Self>) {
        if !self.home.is_empty() {
            self.go(&self.home.clone(), cx);
        }
    }

    pub(super) fn toggle_pin(
        &mut self,
        path: &str,
        label: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((core, scope)) = self.place_store(cx) else {
            return;
        };
        let mut places = Places::load(&core, &scope, self.style);
        if !places.toggle(&core, &scope, path, label, self.style) {
            crate::shell::show_toast(
                crate::language::tr(
                    "Could not update bookmarks (up to 24 per host)",
                    "Не удалось обновить закладки (до 24 на хост)",
                ),
                window,
                cx,
            );
            return;
        }
        self.bookmark = places.pins.into_iter().next();
        cx.notify();
    }

    pub(super) fn history_setting(
        &mut self,
        remember: bool,
        restore: bool,
        clear: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((core, scope)) = self.place_store(cx) else {
            return;
        };
        let mut places = Places::load(&core, &scope, self.style);
        places.restore = restore && remember;
        places.remember = remember;
        if ((!remember || clear) && !Places::clear(&core, &scope))
            || !places.save_preferences(&core, &scope)
        {
            crate::shell::show_toast(
                crate::language::tr(
                    "Could not update folder history",
                    "Не удалось обновить историю папок",
                ),
                window,
                cx,
            );
        }
        cx.notify();
    }

    /// Opens `path` (a folder of this source).
    pub fn go(&mut self, path: &str, cx: &mut Context<Self>) {
        self.unlink(cx);
        self.navigate(path, cx);
    }

    fn unlink(&mut self, cx: &mut Context<Self>) {
        self.pending_step = None;
        if self.linked {
            self.linked = false;
            cx.emit(PanelEvent::Link(false));
        }
    }

    /// The peer follows only a child it already listed as a real directory.
    /// No path sent by the other panel is interpreted as an absolute path.
    pub(super) fn follow(&mut self, step: Option<&str>, cx: &mut Context<Self>) -> bool {
        if !self.linked || !self.is_ready() || self.load != Load::Idle {
            return false;
        }
        let path = match step {
            Some(name)
                if valid_name(name)
                    && self
                        .entries
                        .iter()
                        .any(|entry| entry.name == name && entry.kind == Kind::Folder) =>
            {
                self.child_path(name)
            }
            None => match listing::parent(self.path(), self.style) {
                Some(parent) => parent,
                None => return false,
            },
            _ => return false,
        };
        self.navigate(&path, cx);
        true
    }

    fn navigate(&mut self, path: &str, cx: &mut Context<Self>) {
        if !self.is_ready() {
            return;
        }
        self.folders.active_mut().go(path);
        self.enter_folder(cx);
    }

    // Never leave rows from the previous directory actionable under the
    // new path while a listing is in flight.
    fn enter_folder(&mut self, cx: &mut Context<Self>) {
        self.selected.clear();
        self.anchor = None;
        self.cursor = None;
        self.entries.clear();
        self.rebuild(cx);
        self.scroll.scroll_to_item(0, gpui::ScrollStrategy::Top);
        self.list(cx);
    }

    pub fn back(&mut self, cx: &mut Context<Self>) {
        if self.folders.active_mut().back().is_some() {
            self.unlink(cx);
            self.enter_folder(cx);
        }
    }

    pub fn forward(&mut self, cx: &mut Context<Self>) {
        if self.folders.active_mut().forward().is_some() {
            self.unlink(cx);
            self.enter_folder(cx);
        }
    }

    /// The ".." row.
    pub fn up(&mut self, cx: &mut Context<Self>) {
        if let Some(parent) = listing::parent(self.path(), self.style) {
            self.pending_step = self.linked.then_some(None);
            self.navigate(&parent, cx);
        }
    }

    /// A double click or Open on `entry`: a folder opens, a file is opened
    /// by the tab (UI 5.4).
    pub fn open_entry(&mut self, entry: &Entry, cx: &mut Context<Self>) {
        if entry.is_folder_like() {
            let path = self.child_path(&entry.name);
            if entry.kind != Kind::Folder {
                self.unlink(cx);
            }
            self.pending_step = self.linked.then(|| Some(entry.name.clone()));
            self.navigate(&path, cx);
        } else {
            cx.emit(PanelEvent::Open(entry.clone()));
        }
    }

    pub fn set_sort(&mut self, column: Column, cx: &mut Context<Self>) {
        self.sort = self.sort.clicked(column);
        if let Some((core, scope)) = self.place_store(cx) {
            let mut places = Places::load(&core, &scope, self.style);
            places.sort = self.sort;
            places.save_preferences(&core, &scope);
        }
        self.rebuild(cx);
    }

    pub fn set_show_hidden(&mut self, show: bool, cx: &mut Context<Self>) {
        self.show_hidden = show;
        let names: BTreeSet<String> = listing::visible(&self.entries, "", show)
            .into_iter()
            .map(|entry| entry.name.clone())
            .collect();
        self.selected.retain(|name| names.contains(name));
        self.rebuild(cx);
        cx.emit(PanelEvent::Changed);
    }

    // -- Selection ----------------------------------------------------------------

    /// A click on the row of `name`.
    pub fn click(&mut self, name: &str, mode: SelectMode, cx: &mut Context<Self>) {
        match mode {
            SelectMode::Replace => {
                self.selected.clear();
                self.selected.insert(name.to_owned());
                self.anchor = Some(name.to_owned());
            }
            SelectMode::Toggle => {
                if !self.selected.remove(name) {
                    self.selected.insert(name.to_owned());
                }
                self.anchor = Some(name.to_owned());
            }
            SelectMode::Range => {
                let position = |wanted: &str| self.rows.iter().position(|row| row.name == wanted);
                match (self.anchor.as_deref().and_then(position), position(name)) {
                    (Some(from), Some(to)) => {
                        let (from, to) = (from.min(to), from.max(to));
                        self.selected = self.rows[from..=to]
                            .iter()
                            .map(|row| row.name.clone())
                            .collect();
                    }
                    _ => {
                        self.selected.clear();
                        self.selected.insert(name.to_owned());
                        self.anchor = Some(name.to_owned());
                    }
                }
            }
        }
        self.cursor = Some(name.to_owned());
        cx.notify();
        cx.emit(PanelEvent::Changed);
    }

    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        self.selected = self.rows.iter().map(|row| row.name.clone()).collect();
        cx.notify();
        cx.emit(PanelEvent::Changed);
    }

    /// The arrow keys (design-system 6): the row below or above the cursor
    /// becomes the selection; with Shift the selection reaches it from the
    /// anchor.
    pub fn move_cursor(&mut self, down: bool, extend: bool, cx: &mut Context<Self>) {
        if self.rows.is_empty() {
            return;
        }
        let position = |wanted: Option<&str>| {
            wanted.and_then(|wanted| self.rows.iter().position(|row| row.name == wanted))
        };
        let last = self.rows.len() - 1;
        let next = match position(self.cursor.as_deref()).or(position(self.anchor.as_deref())) {
            Some(at) if down => (at + 1).min(last),
            Some(at) => at.saturating_sub(1),
            None if down => 0,
            None => last,
        };
        let name = self.rows[next].name.clone();
        let mode = if extend {
            SelectMode::Range
        } else {
            SelectMode::Replace
        };
        self.click(&name, mode, cx);
        let parent = usize::from(listing::parent(self.path(), self.style).is_some());
        self.scroll
            .scroll_to_item(next + parent, gpui::ScrollStrategy::Nearest);
    }

    /// Keys on the focused file list: the arrows, Enter opens the selected
    /// folder or file, Backspace goes up a folder, Ctrl+A selects all.
    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Not while typing in the path or the filter field.
        if !self.focus.is_focused(window) {
            return;
        }
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        match keystroke.key.as_str() {
            "escape" if self.selecting => {
                cx.stop_propagation();
                self.end_area(cx);
            }
            "up" | "down" if !modifiers.control && !modifiers.alt && !modifiers.platform => {
                cx.stop_propagation();
                self.move_cursor(keystroke.key == "down", modifiers.shift, cx);
            }
            "enter" if !modifiers.modified() => {
                if let [entry] = self.selection().as_slice() {
                    cx.stop_propagation();
                    self.open_entry(entry, cx);
                }
            }
            "f" if modifiers.secondary() && !modifiers.shift && !modifiers.alt => {
                cx.stop_propagation();
                self.filter.update(cx, |field, cx| field.focus(window, cx));
            }
            "f" if modifiers.secondary() && modifiers.shift && !modifiers.alt => {
                cx.stop_propagation();
                let panel = cx.entity();
                window.defer(cx, move |window, cx| Self::find_files(&panel, window, cx));
            }
            "l" if modifiers.secondary() && !modifiers.shift && !modifiers.alt => {
                cx.stop_propagation();
                let panel = cx.entity();
                window.defer(cx, move |window, cx| {
                    super::navigation::open_path(&panel, window, cx)
                });
            }
            "left" if modifiers.alt => {
                cx.stop_propagation();
                self.back(cx);
            }
            "right" if modifiers.alt => {
                cx.stop_propagation();
                self.forward(cx);
            }
            "home" if modifiers.alt => {
                cx.stop_propagation();
                self.go_home(cx);
            }
            "up" if modifiers.alt => {
                cx.stop_propagation();
                self.up(cx);
            }
            "f5" if !modifiers.modified() => {
                cx.stop_propagation();
                self.refresh(cx);
            }
            "f3" if modifiers == gpui::Modifiers::shift() => {
                cx.stop_propagation();
                cx.emit(PanelEvent::Compare);
            }
            "f3" if !modifiers.modified() => {
                if let [entry] = self.selection().as_slice()
                    && Self::is_previewable(entry)
                {
                    cx.stop_propagation();
                    let panel = cx.entity();
                    let entry = entry.clone();
                    let generation = self.generation;
                    window.defer(cx, move |window, cx| {
                        Self::preview(&panel, generation, &entry, window, cx)
                    });
                }
            }
            "f4" if !modifiers.modified() && !self.is_local() => {
                if let [entry] = self.selection().as_slice()
                    && entry.kind == Kind::File
                {
                    cx.stop_propagation();
                    let panel = cx.entity();
                    let name = entry.name.clone();
                    window.defer(cx, move |window, cx| {
                        super::editor::open(&panel, &name, window, cx)
                    });
                }
            }
            "backspace" if !modifiers.modified() => {
                cx.stop_propagation();
                self.up(cx);
            }
            "a" if modifiers.secondary() && !modifiers.shift && !modifiers.alt => {
                cx.stop_propagation();
                self.select_all(cx);
            }
            _ => {}
        }
    }

    pub fn is_selected(&self, name: &str) -> bool {
        self.selected.contains(name)
    }

    // -- Host selection (UI 5.2) ------------------------------------------------

    pub fn open_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let search = cx.new(|cx| {
            InputState::new(window, cx).placeholder(crate::language::label(strings::PICKER_SEARCH))
        });
        let subscription = cx.subscribe_in(
            &search,
            window,
            |this: &mut Self, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    if let Some(picker) = &mut this.picker {
                        picker.current = None;
                        picker.scroll.scroll_to_item(0, gpui::ScrollStrategy::Top);
                        cx.notify();
                    }
                }
                InputEvent::PressEnter {
                    secondary: false,
                    shift: false,
                } => {
                    let Some(picker) = &this.picker else { return };
                    let current = picker.current;
                    if let Some((host, title)) = this
                        .picker_hosts(cx)
                        .into_iter()
                        .find(|(host, _)| current.is_none_or(|selected| selected == *host))
                    {
                        this.connect(host, title, window, cx);
                    }
                }
                _ => {}
            },
        );
        search.update(cx, |input, cx| input.focus(window, cx));
        self.picker = Some(Picker {
            search,
            scroll: VirtualListScrollHandle::new(),
            current: None,
            _subscription: subscription,
        });
        cx.notify();
    }

    pub fn close_picker(&mut self, cx: &mut Context<Self>) {
        self.picker = None;
        cx.notify();
    }

    pub fn is_picking(&self) -> bool {
        self.picker.is_some()
    }

    fn move_picker(&mut self, down: bool, page: bool, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let hosts = self.picker_hosts(cx);
        let Some(picker) = &mut self.picker else {
            return;
        };
        let Some(last) = hosts.len().checked_sub(1) else {
            return;
        };
        let current = hosts
            .iter()
            .position(|(id, _)| Some(*id) == picker.current)
            .unwrap_or(0);
        let count = if page {
            let height = metrics::scaled(metrics::at_100(metrics::HEIGHT_NAV_ITEM).as_f32(), cx);
            ((picker.scroll.bounds().size.height / height).floor() as usize).max(1)
        } else {
            1
        };
        let next = if down {
            current.saturating_add(count).min(last)
        } else {
            current.saturating_sub(count)
        };
        picker.current = Some(hosts[next].0);
        picker
            .scroll
            .scroll_to_item(next, gpui::ScrollStrategy::Nearest);
        cx.notify();
    }

    /// The saved hosts the picker lists for its search: (host, title).
    pub fn picker_hosts(&self, cx: &App) -> Vec<(RecordRef, SharedString)> {
        let text = self
            .picker
            .as_ref()
            .map(|picker| picker.search.read(cx).value().trim().to_lowercase())
            .unwrap_or_default();
        self.state
            .read(cx)
            .hosts()
            .iter()
            .filter(|host| {
                text.is_empty()
                    || host.address.to_lowercase().contains(&text)
                    || host
                        .label
                        .as_deref()
                        .is_some_and(|label| label.to_lowercase().contains(&text))
            })
            .map(|host| {
                (
                    RecordRef {
                        vault_id: host.vault_id,
                        record_id: host.record_id,
                    },
                    SharedString::from(host.label.clone().unwrap_or_else(|| host.address.clone())),
                )
            })
            .collect()
    }

    // -- File operations (UI 5.4, 5.5) ------------------------------------------

    /// Runs `remote` on the session runtime or `local` on a background
    /// thread, then lists the folder again; a failure shows a toast.
    fn operate(
        &mut self,
        failure: &'static str,
        local: impl FnOnce() -> Result<(), String> + Send + 'static,
        remote: impl FnOnce(Arc<Sftp>) -> futures::future::BoxFuture<'static, Result<(), String>>
        + Send
        + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let task: Task<Result<(), String>> = match &self.source {
            Source::Local => cx.background_spawn(async move { local() }),
            Source::Remote(remote_source) => {
                let Some(sftp) = remote_source.handle.sftp() else {
                    return;
                };
                let work = remote_source.handle.spawn(remote(sftp));
                cx.background_spawn(async move {
                    work.await.unwrap_or_else(|_| {
                        Err(crate::language::label(strings::LIST_FAILED).to_owned())
                    })
                })
            }
            Source::Empty => return,
        };
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if let Err(reason) = result {
                    crate::shell::show_toast(strings::failed(failure, &reason), window, cx);
                }
                this.refresh(cx);
            });
        })
        .detach();
    }

    fn valid_target(&self, name: &str) -> bool {
        valid_name(name)
            && super::display_name(name) == name
            && !(self.is_local()
                && cfg!(windows)
                && shellpp_ssh::local_names::windows_safe_name(name.trim()).is_some())
    }

    /// Exclusive creation on both sides. A concurrent file is never truncated.
    pub fn new_file(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.valid_target(name) {
            return;
        }
        let path = self.child_path(name.trim());
        let remote_path = path.clone();
        self.operate(
            crate::language::label(strings::CREATE_FAILED),
            move || {
                std::fs::OpenOptions::new()
                    .create_new(true)
                    .write(true)
                    .open(&path)
                    .map(drop)
                    .map_err(|error| error.to_string())
            },
            move |sftp| {
                Box::pin(async move {
                    sftp.create_empty(&remote_path)
                        .await
                        .map_err(|error| error.to_string())
                })
            },
            window,
            cx,
        );
    }

    /// New Folder: `name` in the current folder.
    pub fn new_folder(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.valid_target(name) {
            return;
        }
        let path = self.child_path(name.trim());
        let remote_path = path.clone();
        self.operate(
            crate::language::label(strings::CREATE_FAILED),
            move || std::fs::create_dir(&path).map_err(|error| error.to_string()),
            move |sftp| {
                Box::pin(async move {
                    sftp.create_dir(&remote_path)
                        .await
                        .map_err(|error| error.to_string())
                })
            },
            window,
            cx,
        );
    }

    /// Rename: `from` to `to` in the current folder.
    pub fn rename(&mut self, from: &str, to: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.valid_target(to) || from == to.trim() {
            return;
        }
        let old = self.child_path(from);
        let new = self.child_path(to.trim());
        let (remote_old, remote_new) = (old.clone(), new.clone());
        if self.entries.iter().any(|entry| entry.name == to.trim()) {
            crate::shell::show_toast(
                strings::failed(
                    crate::language::label(strings::RENAME_FAILED),
                    crate::language::label(strings::NAME_TAKEN),
                ),
                window,
                cx,
            );
            return;
        }
        self.selected.remove(from);
        self.operate(
            crate::language::label(strings::RENAME_FAILED),
            move || {
                #[cfg(windows)]
                {
                    rename_without_replace(&old, &new)
                }
                #[cfg(not(windows))]
                {
                    // Not over an item that appeared meanwhile.
                    if std::fs::symlink_metadata(&new).is_ok() {
                        return Err(crate::language::label(strings::NAME_TAKEN).to_owned());
                    }
                    std::fs::rename(&old, &new).map_err(|error| error.to_string())
                }
            },
            move |sftp| {
                Box::pin(async move {
                    sftp.rename(&remote_old, &remote_new)
                        .await
                        .map_err(|error| error.to_string())
                })
            },
            window,
            cx,
        );
    }

    /// Delete: the entries, folders with everything inside.
    pub fn delete(&mut self, entries: Vec<Entry>, window: &mut Window, cx: &mut Context<Self>) {
        let targets: Vec<(String, bool)> = entries
            .iter()
            .map(|entry| {
                (
                    self.child_path(&entry.name),
                    matches!(entry.kind, Kind::Folder),
                )
            })
            .collect();
        let remote_targets = targets.clone();
        for entry in &entries {
            self.selected.remove(&entry.name);
        }
        self.operate(
            crate::language::label(strings::DELETE_FAILED),
            move || {
                for (path, folder) in &targets {
                    // A link (to a folder too) is removed itself, never what
                    // it points to.
                    let result = if *folder {
                        std::fs::remove_dir_all(path)
                    } else {
                        std::fs::remove_file(path).or_else(|error| {
                            // A Windows link to a folder is a directory entry.
                            std::fs::remove_dir(path).map_err(|_| error)
                        })
                    };
                    result.map_err(|error| error.to_string())?;
                }
                Ok(())
            },
            move |sftp| {
                Box::pin(async move {
                    for (path, folder) in &remote_targets {
                        let result = if *folder {
                            sftp.remove_tree(path).await.map(drop)
                        } else {
                            sftp.remove_file(path).await
                        };
                        result.map_err(|error| error.to_string())?;
                    }
                    Ok(())
                })
            },
            window,
            cx,
        );
    }

    /// Edit Permissions (remote): `mode` on the entries, into folders with
    /// `recursive`.
    pub fn set_permissions(
        &mut self,
        entries: Vec<Entry>,
        mode: u32,
        recursive: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let targets: Vec<(String, bool)> = entries
            .iter()
            .map(|entry| {
                (
                    self.child_path(&entry.name),
                    recursive && matches!(entry.kind, Kind::Folder),
                )
            })
            .collect();
        let local_targets = targets.clone();
        self.operate(
            crate::language::label(strings::PERMISSIONS_FAILED),
            move || set_local_permissions(&local_targets, mode),
            move |sftp| {
                Box::pin(async move {
                    for (path, tree) in &targets {
                        let result = if *tree {
                            sftp.set_permissions_tree(path, mode).await.map(drop)
                        } else {
                            sftp.set_access_mode(path, mode).await
                        };
                        result.map_err(|error| error.to_string())?;
                    }
                    Ok(())
                })
            },
            window,
            cx,
        );
    }
}

/// Edit Permissions in a local panel (Unix; the item is hidden on
/// Windows): `mode` on each target, into folders when it says so.
fn set_local_permissions(targets: &[(String, bool)], mode: u32) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fn apply(path: &Path, mode: u32, tree: bool) -> std::io::Result<()> {
            let meta = std::fs::symlink_metadata(path)?;
            if !meta.is_dir() && !meta.is_file() {
                return Ok(());
            }
            let keep = meta.permissions().mode() & 0o7000;
            if tree {
                for entry in std::fs::read_dir(path)? {
                    let entry = entry?;
                    let kind = entry.file_type()?;
                    // Links are never followed.
                    if !kind.is_symlink() {
                        apply(&entry.path(), mode, kind.is_dir())?;
                    }
                }
            }
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(keep | (mode & 0o777)))
        }
        for (path, tree) in targets {
            apply(Path::new(path), mode, *tree).map_err(|error| error.to_string())?;
        }
        Ok(())
    }
    #[cfg(not(unix))]
    {
        let _ = (targets, mode);
        Ok(())
    }
}

/// `dir` and `name` joined in `style`.
pub fn join(dir: &str, name: &str, style: PathStyle) -> String {
    match style {
        PathStyle::Posix => shellpp_ssh::sftp::join(dir, name),
        PathStyle::Windows => Path::new(dir).join(name).to_string_lossy().into_owned(),
    }
}

// -- Rendering ----------------------------------------------------------------------

impl FilePanel {
    fn render_empty(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        if self.picker.is_some() {
            return self.render_picker(window, cx);
        }
        v_flex()
            .id(self.id("empty"))
            .test_support()
            .size_full()
            .items_center()
            .justify_center()
            .gap(metrics::SPACE_3)
            .px(metrics::SPACE_5)
            .child(
                Icon::new(Lucide::FolderOpen)
                    .size(metrics::rpx(32.))
                    .text_color(theme.muted_foreground),
            )
            .child(
                div()
                    .text_size(metrics::FONT_SIZE_HEADING)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.foreground)
                    .child(crate::language::label(strings::EMPTY_TITLE)),
            )
            .child(
                div()
                    .text_size(metrics::FONT_SIZE_BODY)
                    .text_color(theme.muted_foreground)
                    .child(crate::language::label(strings::EMPTY_TEXT)),
            )
            .child(
                ControlButton::new(self.id("choose-host"), ControlKind::Neutral)
                    .icon(Lucide::Server)
                    .label(crate::language::label(strings::CHOOSE_HOST))
                    .on_click(
                        cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.open_picker(window, cx)
                        }),
                    ),
            )
            .into_any_element()
    }

    fn render_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(picker) = &self.picker else {
            return div().into_any_element();
        };
        let search = picker.search.clone();
        let hosts = self.picker_hosts(cx);
        let empty = hosts.is_empty();
        let selected = picker
            .current
            .or_else(|| hosts.first().map(|(host, _)| *host));
        let none = self.state.read(cx).hosts().is_empty();
        let theme = cx.theme();
        let row_height = metrics::scaled(metrics::at_100(metrics::HEIGHT_NAV_ITEM).as_f32(), cx);
        let rows = v_virtual_list(
            cx.entity(),
            self.id("picker-rows"),
            Rc::new(vec![size(px(1.), row_height); hosts.len()]),
            move |this, range, _, cx| {
                let theme = cx.theme();
                range
                    .map(|index| {
                        let (host, title) = hosts[index].clone();
                        let picked = title.clone();
                        h_flex()
                            .id(SharedString::from(format!(
                                "sftp-{}-pick-{}",
                                this.side.name(),
                                host.record_id
                            )))
                            .test_support()
                            .h(metrics::HEIGHT_NAV_ITEM)
                            .px(metrics::SPACE_3)
                            .gap(metrics::SPACE_2)
                            .rounded(metrics::RADIUS_CONTROL)
                            .when(selected == Some(host), |row| row.bg(theme.list_active))
                            .when(selected != Some(host), |row| {
                                row.hover(|style| style.bg(theme.list_hover))
                            })
                            .child(
                                Icon::new(Lucide::Server)
                                    .size(ICON_SIZE)
                                    .text_color(theme.muted_foreground),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(metrics::FONT_SIZE_BODY)
                                    .text_color(theme.foreground)
                                    .child(title),
                            )
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.connect(host, picked.clone(), window, cx)
                            }))
                            .into_any_element()
                    })
                    .collect::<Vec<_>>()
            },
        )
        .track_scroll(&picker.scroll)
        .size_full();
        let list = v_flex()
            .id(self.id("picker-list"))
            .test_support()
            .relative()
            .flex_1()
            .min_h_0()
            .when(!empty, |this| {
                this.child(rows).child(Scrollbar::vertical(&picker.scroll))
            })
            .when(empty, |this| {
                this.child(
                    div()
                        .id(self.id("picker-none"))
                        .test_support()
                        .p(metrics::SPACE_3)
                        .text_size(metrics::FONT_SIZE_BODY)
                        .text_color(theme.muted_foreground)
                        .child(if none {
                            crate::language::label(strings::PICKER_NO_HOSTS)
                        } else {
                            crate::language::label(strings::PICKER_EMPTY)
                        }),
                )
            });
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .child(
                v_flex()
                    .id(self.id("picker"))
                    .test_support()
                    .capture_action(
                        cx.listener(|this, _: &MoveUp, _, cx| this.move_picker(false, false, cx)),
                    )
                    .capture_action(
                        cx.listener(|this, _: &MoveDown, _, cx| this.move_picker(true, false, cx)),
                    )
                    .capture_action(
                        cx.listener(|this, _: &MovePageUp, _, cx| {
                            this.move_picker(false, true, cx)
                        }),
                    )
                    .capture_action(
                        cx.listener(|this, _: &MovePageDown, _, cx| {
                            this.move_picker(true, true, cx)
                        }),
                    )
                    .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                        cx.stop_propagation();
                        this.close_picker(cx);
                        this.focus.focus(window, cx);
                    }))
                    .w(PICKER_WIDTH)
                    .h(PICKER_HEIGHT)
                    .max_w_full()
                    .max_h_full()
                    .p(metrics::SPACE_3)
                    .gap(metrics::SPACE_2)
                    .rounded(metrics::RADIUS_CARD)
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.popover)
                    .child(widgets::text_input(
                        &search,
                        self.id("picker-search"),
                        false,
                        window,
                        cx,
                    ))
                    .child(list)
                    .child(
                        h_flex().justify_end().child(
                            ControlButton::new(self.id("picker-cancel"), ControlKind::Neutral)
                                .label(crate::language::label(strings::CANCEL))
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.close_picker(cx);
                                    this.focus.focus(window, cx)
                                })),
                        ),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn checking_host_key(&self) -> bool {
        matches!(&self.source, Source::Remote(remote) if matches!(remote.ask, Some(Ask::HostKey { .. })))
    }

    /// The question a remote panel shows, to fill in its form.
    fn source_ask(&mut self) -> Option<&mut Ask> {
        match &mut self.source {
            Source::Remote(remote) => remote.ask.as_mut(),
            _ => None,
        }
    }

    /// The connection of a remote panel that is not connected: its step, a
    /// question, or the reason with Retry / Reconnect and Close.
    fn render_connection(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        use gpui_kit::component::WindowExt as _;

        let (handle, target) = match &self.source {
            Source::Remote(remote) => (remote.handle.clone(), remote.title.clone()),
            _ => return div().into_any_element(),
        };
        if let Some(Ask::HostKey {
            ask,
            focus,
            focus_pending,
            ..
        }) = self.source_ask()
            && !window.has_active_dialog(cx)
            && !crate::shell::pane_focus_held(window, cx)
            && std::mem::take(focus_pending)
        {
            // A second panel waiting behind the expanded one gets its own
            // focus request when its question is first drawn.
            let focus = focus.clone();
            let first_button = host_key::focuses_first_button(ask);
            window.defer(cx, move |window, cx| {
                window.focus(&focus, cx);
                if first_button {
                    window.focus_next(cx);
                }
            });
        }
        if let Some(Ask::Prompt { id, prompt, form }) = self.source_ask()
            && form.is_none()
        {
            let id = *id;
            let reply: crate::session_ui::prompt::ReplyHandler = Rc::new(move |reply, _, _| {
                let reply = match reply {
                    FormReply::Answer { value, keep } => PromptReply::Text { value, save: keep },
                    FormReply::Cancel => PromptReply::Cancel,
                    FormReply::Allow => PromptReply::Allow,
                };
                if let Err(error) = handle.reply(id, reply) {
                    tracing::debug!(%error, "answer not taken");
                }
            });
            let prompt = prompt.clone();
            let made = cx.new(|cx| PromptForm::new(prompt, target, reply, window, cx));
            made.update(cx, |form, cx| form.focus(window, cx));
            *form = Some(made);
        }
        let Source::Remote(remote) = &self.source else {
            return div().into_any_element();
        };
        let theme = cx.theme();
        match &remote.ask {
            Some(Ask::Prompt {
                form: Some(form), ..
            }) => {
                let form = form.clone();
                return v_flex()
                    .id(self.id("prompt"))
                    .test_support()
                    .size_full()
                    .items_center()
                    .justify_center()
                    .px(metrics::SPACE_4)
                    .child(form)
                    .into_any_element();
            }
            Some(Ask::Prompt { form: None, .. }) => return div().into_any_element(),
            Some(Ask::HostKey { ask, focus, .. }) => {
                let (ask, focus) = (ask.clone(), focus.clone());
                return v_flex()
                    .id(self.id("host-key"))
                    .test_support()
                    .size_full()
                    .relative()
                    .child(host_key::render(&ask, &focus, window, cx))
                    .into_any_element();
            }
            None => {}
        }
        let view = remote.view.clone();
        match view.state {
            SessionState::Connecting => v_flex()
                .id(self.id("connecting"))
                .test_support()
                .size_full()
                .items_center()
                .justify_center()
                .gap(metrics::SPACE_2)
                .child(
                    div()
                        .text_size(metrics::FONT_SIZE_HEADING)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.foreground)
                        .child(crate::language::label(strings::CONNECTING)),
                )
                .when_some(view.step, |this, step| {
                    this.child(
                        div()
                            .text_size(metrics::FONT_SIZE_BODY)
                            .text_color(theme.muted_foreground)
                            .child(bridge::step_of(step).label()),
                    )
                })
                .child(
                    ControlButton::new(self.id("connect-cancel"), ControlKind::Neutral)
                        .label(crate::language::label(strings::CANCEL))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            if let Some(handle) = this.handle() {
                                handle.cancel();
                            }
                            cx.notify();
                        })),
                )
                .into_any_element(),
            _ => {
                let reason = view
                    .error
                    .map(|error| bridge::failure_of(error).text())
                    .unwrap_or(model::Failure::Other.text());
                let retry = if view.state == SessionState::Dropped {
                    crate::language::label(strings::RECONNECT)
                } else {
                    crate::language::label(strings::RETRY)
                };
                v_flex()
                    .id(self.id("failure"))
                    .test_support()
                    .size_full()
                    .items_center()
                    .justify_center()
                    .gap(metrics::SPACE_3)
                    .px(metrics::SPACE_5)
                    .child(
                        div()
                            .id(self.id("failure-reason"))
                            .test_support()
                            .text_size(metrics::FONT_SIZE_BODY)
                            .text_color(theme.foreground)
                            .child(reason),
                    )
                    .child(
                        h_flex()
                            .gap(metrics::SPACE_2)
                            .child(
                                ControlButton::new(self.id("failure-close"), ControlKind::Neutral)
                                    .label(crate::language::label(strings::CLOSE))
                                    .on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                                        cx.emit(PanelEvent::ChangeSource(SourceChange::Close))
                                    })),
                            )
                            .child(
                                ControlButton::new(self.id("failure-retry"), ControlKind::Accent)
                                    .label(retry)
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.reconnect(cx)
                                    })),
                            ),
                    )
                    .into_any_element()
            }
        }
    }

    fn render_header(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let foreground = cx.theme().foreground;
        let icon = if self.is_local() {
            Lucide::Monitor
        } else {
            Lucide::Server
        };
        let panel = cx.entity().downgrade();
        let source = ControlButton::new(self.id("source"), ControlKind::Ghost)
            .icon(icon)
            .label(self.title())
            .trailing_icon(IconName::ChevronDown)
            .dropdown_menu(move |menu: PopupMenu, _, cx| {
                let local = panel.clone();
                let host = panel.clone();
                menu.min_w(metrics::scaled(200., cx))
                    .item(menus::menu_item(
                        crate::language::label(strings::SOURCE_LOCAL),
                        false,
                        false,
                        move |_, cx| {
                            let _ = local.update(cx, |_, cx| {
                                cx.emit(PanelEvent::ChangeSource(SourceChange::Local))
                            });
                        },
                    ))
                    .item(menus::menu_item(
                        crate::language::label(strings::SOURCE_HOST),
                        false,
                        false,
                        move |_, cx| {
                            let _ = host.update(cx, |_, cx| {
                                cx.emit(PanelEvent::ChangeSource(SourceChange::ChooseHost))
                            });
                        },
                    ))
            });
        h_flex()
            .id(self.id("header"))
            .test_support()
            .w_full()
            .flex_none()
            .h(metrics::HEIGHT_CONTROL)
            .gap(metrics::SPACE_2)
            .child(h_flex().flex_1().min_w_0().justify_start().child(source))
            .when(self.is_ready(), |this| {
                this.child(
                    div()
                        .w(FILTER_WIDTH)
                        .max_w(gpui::relative(0.36))
                        .flex_none()
                        .child(widgets::text_input(
                            &self.filter,
                            self.id("filter"),
                            false,
                            window,
                            cx,
                        )),
                )
                .child(self.render_actions(cx))
            })
            .text_color(foreground)
            .into_any_element()
    }

    /// The Actions menu (UI 5.5): the items of the context menu acting on
    /// the selection, then Show Hidden Files, Select All and Close.
    fn render_actions(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let panel = cx.entity().downgrade();
        ControlButton::new(self.id("actions"), ControlKind::Ghost)
            .icon(Lucide::Ellipsis)
            .tooltip(crate::language::label(strings::ACTIONS))
            .dropdown_menu(move |menu: PopupMenu, window, cx| {
                let Some(panel) = panel.upgrade() else {
                    return menu;
                };
                super::menu::panel_menu(menu, &panel, None, window, cx)
            })
    }

    fn render_nav(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let crumbs = listing::breadcrumbs(self.path(), self.style);
        let last = crumbs.len().saturating_sub(1);
        h_flex()
            .id(self.id("nav"))
            .test_support()
            .w_full()
            .flex_none()
            .gap(metrics::SPACE_1)
            .child(
                ControlButton::new(self.id("back"), ControlKind::Ghost)
                    .icon(Lucide::ArrowLeft)
                    .tooltip(crate::language::label(strings::BACK))
                    .disabled(!self.folders.active().can_back())
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.back(cx))),
            )
            .child(
                ControlButton::new(self.id("forward"), ControlKind::Ghost)
                    .icon(Lucide::ArrowRight)
                    .tooltip(crate::language::label(strings::FORWARD))
                    .disabled(!self.folders.active().can_forward())
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.forward(cx))),
            )
            .child(
                ControlButton::new(self.id("copy-path"), ControlKind::Ghost)
                    .icon(Lucide::Copy)
                    .tooltip(crate::language::label("Copy current path"))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                            this.path().to_owned(),
                        ));
                    })),
            )
            .child(
                ControlButton::new(self.id("bookmark"), ControlKind::Ghost)
                    .icon(if self.bookmark.is_none() {
                        Lucide::Star
                    } else {
                        Lucide::Bookmark
                    })
                    .tooltip(match self.bookmark.as_deref() {
                        None => "Bookmark this folder",
                        Some(path) if path == self.path() => "Remove bookmark",
                        _ => "Go to bookmarked folder",
                    })
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        match this.places(cx).pins.into_iter().next() {
                            Some(path) if path != this.path() => this.go(&path, cx),
                            _ => {
                                let current = this.path().to_owned();
                                this.toggle_pin(&current, None, window, cx);
                            }
                        }
                    })),
            )
            .child(
                h_flex()
                    .id(self.id("crumbs"))
                    .test_support()
                    .flex_1()
                    .min_w_0()
                    .overflow_x_hidden()
                    .gap(metrics::rpx(2.))
                    .children(crumbs.into_iter().enumerate().map(|(index, crumb)| {
                        let path = crumb.path.clone();
                        let drive = crumb.drive;
                        let panel = cx.entity().downgrade();
                        h_flex()
                            .flex_none()
                            .gap(metrics::rpx(2.))
                            .when(index > 0, |this| {
                                this.child(
                                    Icon::new(IconName::ChevronRight)
                                        .size(metrics::rpx(12.))
                                        .text_color(theme.muted_foreground),
                                )
                            })
                            .child(
                                div()
                                    .id(SharedString::from(format!(
                                        "sftp-{}-crumb-{index}",
                                        self.side.name()
                                    )))
                                    .test_support()
                                    .px(metrics::SPACE_1)
                                    .rounded(metrics::RADIUS_CONTROL)
                                    .text_size(metrics::FONT_SIZE_DENSE)
                                    .text_color(if index == last {
                                        theme.foreground
                                    } else {
                                        theme.muted_foreground
                                    })
                                    .hover(|style| style.bg(cx.theme().list_hover))
                                    .child(crumb.label.clone())
                                    .when(!drive, |this| {
                                        this.on_click(cx.listener(
                                            move |this, _: &ClickEvent, _, cx| this.go(&path, cx),
                                        ))
                                    })
                                    .when(drive, |this| {
                                        this.on_click(move |_, window, cx| {
                                            let _ = panel.update(cx, |panel, cx| {
                                                panel.open_drives(window, cx)
                                            });
                                        })
                                    }),
                            )
                    })),
            )
            .child(
                ControlButton::new(self.id("find-files"), ControlKind::Ghost)
                    .icon(IconName::Search)
                    .tooltip(crate::language::tr(
                        "Find files…   Ctrl+Shift+F",
                        "Найти файлы…   Ctrl+Shift+F",
                    ))
                    .on_click(cx.listener(|_, _: &ClickEvent, window, cx| {
                        let panel = cx.entity();
                        window.defer(cx, move |window, cx| Self::find_files(&panel, window, cx));
                    })),
            )
            .child(
                ControlButton::new(self.id("refresh"), ControlKind::Ghost)
                    .icon(Lucide::RefreshCw)
                    .tooltip(crate::language::label(strings::REFRESH))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.refresh(cx))),
            )
            .into_any_element()
    }

    /// The drive selection (Windows, D55): a click on the drive crumb shows
    /// the drives under the path bar.
    fn open_drives(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.drives_open = !self.drives_open;
        cx.notify();
    }

    /// The drives, under the path bar while the selection is open.
    fn render_drives(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.drives_open {
            return None;
        }
        let theme = cx.theme();
        let current = self.path().to_owned();
        Some(
            h_flex()
                .id(self.id("drives"))
                .test_support()
                .flex_wrap()
                .gap(metrics::SPACE_1)
                .children(local::drives().into_iter().map(|drive| {
                    let path = drive.to_string_lossy().into_owned();
                    let selected = current.starts_with(path.as_str());
                    let label = path.trim_end_matches(['\\', '/']).to_owned();
                    let target = path.clone();
                    div()
                        .id(SharedString::from(format!(
                            "sftp-{}-drive-{label}",
                            self.side.name()
                        )))
                        .test_support()
                        .px(metrics::SPACE_2)
                        .py(metrics::rpx(2.))
                        .rounded(metrics::RADIUS_CONTROL)
                        .border_1()
                        .border_color(theme.border)
                        .when(selected, |this| this.bg(cx.theme().list_active))
                        .hover(|style| style.bg(cx.theme().list_hover))
                        .text_size(metrics::FONT_SIZE_DENSE)
                        .child(label)
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.drives_open = false;
                            this.go(&target, cx);
                        }))
                }))
                .into_any_element(),
        )
    }

    fn render_columns(&self, cols: Columns, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let sort = self.sort;
        let header = |column: Column, label: &'static str, width: Option<gpui::Rems>| {
            let arrow = (sort.column == column).then(|| {
                Icon::new(if sort.descending {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronUp
                })
                .size(metrics::rpx(12.))
                .text_color(theme.muted_foreground)
            });
            let cell = h_flex()
                .id(SharedString::from(format!(
                    "sftp-{}-column-{}",
                    self.side.name(),
                    match column {
                        Column::Name => "name",
                        Column::Modified => "date-modified",
                        Column::Size => "size",
                        Column::Kind => "kind",
                    }
                )))
                .test_support()
                .gap(metrics::SPACE_1)
                .px(metrics::SPACE_2)
                .h_full()
                .text_size(metrics::FONT_SIZE_CAPTION)
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.muted_foreground)
                .hover(|style| style.text_color(cx.theme().foreground))
                .child(crate::language::label(label))
                .children(arrow)
                .on_click(
                    cx.listener(move |this, _: &ClickEvent, _, cx| this.set_sort(column, cx)),
                );
            match width {
                Some(width) => cell.flex_none().w(width),
                None => cell.flex_1().min_w_0(),
            }
        };
        h_flex()
            .id(self.id("columns"))
            .test_support()
            .w_full()
            .flex_none()
            .h(metrics::rpx(28.))
            .border_b_1()
            .border_color(theme.border)
            .child(header(Column::Name, strings::COLUMN_NAME, None))
            .when(cols.modified, |this| {
                this.child(header(
                    Column::Modified,
                    strings::COLUMN_MODIFIED,
                    Some(MODIFIED_COLUMN),
                ))
            })
            .when(cols.size, |this| {
                this.child(header(
                    Column::Size,
                    strings::COLUMN_SIZE,
                    Some(SIZE_COLUMN),
                ))
            })
            .when(cols.kind, |this| {
                this.child(header(
                    Column::Kind,
                    strings::COLUMN_KIND,
                    Some(KIND_COLUMN),
                ))
            })
            .into_any_element()
    }

    fn render_row(
        &mut self,
        index: usize,
        keyboard: bool,
        selection: Option<&Arc<[Entry]>>,
        cols: Columns,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let has_parent = listing::parent(self.path(), self.style).is_some();
        if has_parent && index == 0 {
            return self.render_parent_row(cx);
        }
        let Some(entry) = self.rows.get(index - usize::from(has_parent)).cloned() else {
            return div().into_any_element();
        };
        let theme = cx.theme();
        let selected = self.selected.contains(&entry.name);
        let icon = match entry.kind {
            Kind::Folder | Kind::Link { to_folder: true } => Lucide::Folder,
            Kind::Link { .. } => Lucide::FileSymlink,
            _ => Lucide::File,
        };
        let permissions = (!self.is_local())
            .then_some(entry.permissions)
            .flatten()
            .map(|mode| listing::mode_text(mode, entry.kind));
        let name = entry.name.clone();
        let opened = entry.clone();
        let menu_entry = entry.clone();
        let panel = cx.entity().downgrade();
        let row_id = SharedString::from(format!("sftp-{}-row-{}", self.side.name(), entry.name));
        // A drag takes the selection when it starts on a selected row.
        let dragged = super::DraggedFiles {
            side: self.side,
            generation: self.generation,
            entries: selection
                .filter(|_| selected)
                .cloned()
                .unwrap_or_else(|| Arc::from([entry.clone()])),
        };
        let label: SharedString = match dragged.entries.as_ref() {
            [one] => one.name.clone().into(),
            many => format!("{} items", many.len()).into(),
        };
        let muted = theme.muted_foreground;
        let ring = theme.ring;
        let cursor = keyboard && self.cursor.as_deref() == Some(entry.name.as_str());
        h_flex()
            .id(row_id)
            .test_support()
            .relative()
            .w_full()
            .h(crate::theme::list_height(ROW_HEIGHT, cx))
            .rounded(metrics::RADIUS_CONTROL)
            .when(cursor, |this| {
                this.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .rounded(metrics::RADIUS_CONTROL)
                        .border(metrics::FOCUS_RING_WIDTH)
                        .border_color(ring),
                )
            })
            .when(selected, |this| this.bg(cx.theme().list_active))
            .when(!selected, |this| {
                this.hover(|style| style.bg(cx.theme().list_hover))
            })
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(metrics::SPACE_2)
                    .px(metrics::SPACE_2)
                    .child(
                        Icon::new(icon)
                            .size(ICON_SIZE)
                            .text_color(if entry.is_folder_like() {
                                theme.primary
                            } else {
                                muted
                            }),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .text_size(metrics::FONT_SIZE_BODY)
                                    .text_color(theme.foreground)
                                    .child(super::display_name(&entry.name)),
                            )
                            .when_some(permissions, |this, permissions| {
                                this.child(
                                    div()
                                        .font_family(crate::terminal::fonts::JETBRAINS_MONO)
                                        .text_size(metrics::FONT_SIZE_CAPTION)
                                        .text_color(muted)
                                        .child(permissions),
                                )
                            }),
                    ),
            )
            .when(cols.modified, |this| {
                this.child(
                    cell(date_text(entry.modified), MODIFIED_COLUMN, muted)
                        .id(SharedString::from(format!(
                            "sftp-{}-modified-{}",
                            self.side.name(),
                            entry.name
                        )))
                        .when_some(date_tooltip(entry.modified), |this, utc| {
                            this.tooltip(crate::dates::utc_tooltip(utc))
                        }),
                )
            })
            .when(cols.size, |this| {
                this.child(cell(entry.size_text(), SIZE_COLUMN, muted))
            })
            .when(cols.kind, |this| {
                this.child(cell(entry.kind_text(), KIND_COLUMN, muted))
            })
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.focus.focus(window, cx);
                if event.click_count() >= 2
                    && !event.modifiers().shift
                    && !event.modifiers().secondary()
                {
                    this.open_entry(&opened, cx);
                    return;
                }
                let mode = if event.modifiers().shift {
                    SelectMode::Range
                } else if event.modifiers().secondary() {
                    SelectMode::Toggle
                } else {
                    SelectMode::Replace
                };
                this.click(&name, mode, cx);
            }))
            .on_drag(dragged, move |_: &super::DraggedFiles, _, _, cx| {
                cx.new(|_| super::DragLabel::new(label.clone()))
            })
            .context_menu(move |menu, window, cx| {
                let Some(panel) = panel.upgrade() else {
                    return menu;
                };
                panel.update(cx, |panel, cx| {
                    if !panel.is_selected(&menu_entry.name) {
                        panel.click(&menu_entry.name, SelectMode::Replace, cx);
                    }
                });
                super::menu::panel_menu(menu, &panel, Some(menu_entry.clone()), window, cx)
            })
            .into_any_element()
    }

    fn render_parent_row(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        h_flex()
            .id(self.id("parent"))
            .test_support()
            .w_full()
            .h(crate::theme::list_height(ROW_HEIGHT, cx))
            .px(metrics::SPACE_2)
            .gap(metrics::SPACE_2)
            .rounded(metrics::RADIUS_CONTROL)
            .hover(|style| style.bg(cx.theme().list_hover))
            .child(
                Icon::new(Lucide::CornerLeftUp)
                    .size(ICON_SIZE)
                    .text_color(theme.muted_foreground),
            )
            .child(
                div()
                    .text_size(metrics::FONT_SIZE_BODY)
                    .text_color(theme.foreground)
                    .child(crate::language::label(strings::PARENT_ROW)),
            )
            .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                if event.click_count() >= 2 {
                    this.up(cx);
                }
            }))
            .into_any_element()
    }

    fn render_table(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let row_height = metrics::at_100(crate::theme::list_height(ROW_HEIGHT, cx));
        if self
            .row_sizes
            .first()
            .is_some_and(|size| size.height != row_height)
        {
            self.area = None;
            self.row_sizes = Rc::new(vec![size(px(1.), row_height); self.row_sizes.len()]);
        }
        let theme = cx.theme();
        let hidden_only = self.load == Load::Idle
            && self.rows.is_empty()
            && !self.show_hidden
            && !self.entries.is_empty()
            && self.filter.read(cx).value().trim().is_empty();
        let empty_text = match &self.load {
            Load::Loading if self.rows.is_empty() => {
                Some(crate::language::label(strings::LOADING).into())
            }
            Load::Failed(reason) => Some(reason.clone()),
            _ if self.rows.is_empty() && self.entries.is_empty() => {
                Some(crate::language::label(strings::FOLDER_EMPTY).into())
            }
            _ if hidden_only => Some(
                format!(
                    "{} · {}",
                    crate::language::tr("Only hidden items", "Только скрытые объекты"),
                    self.entries.len()
                )
                .into(),
            ),
            _ if self.rows.is_empty() => {
                Some(crate::language::label(strings::NOTHING_MATCHES).into())
            }
            _ => None,
        };
        let list = v_virtual_list(
            cx.entity(),
            self.id("rows-list"),
            metrics::scaled_sizes(&self.row_sizes, cx),
            |this: &mut Self, range, window, cx| {
                // The keyboard cursor shows only while the keyboard is used.
                let keyboard = this.focus.is_focused(window) && window.last_input_was_keyboard();
                // One snapshot shared by all selected rows in this frame.
                // Dragging a large selection must not clone it per visible row.
                let selection: Option<Arc<[Entry]>> =
                    (!this.selecting && !this.selected.is_empty()).then(|| this.selection().into());
                let columns = Columns::of(window);
                range
                    .map(|row| this.render_row(row, keyboard, selection.as_ref(), columns, cx))
                    .collect::<Vec<_>>()
            },
        )
        .track_scroll(&self.scroll)
        .size_full();
        v_flex()
            .id(self.id("rows"))
            .test_support()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .on_mouse_down(gpui::MouseButton::Left, cx.listener(Self::start_area))
            .on_mouse_up(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, cx| this.end_area(cx)),
            )
            .child(list)
            .child(Scrollbar::vertical(&self.scroll))
            .when(self.selecting, |this| this.child(self.area_overlay(cx)))
            .when_some(empty_text, |this, text: SharedString| {
                this.child(
                    v_flex()
                        .id(self.id("note"))
                        .test_support()
                        .absolute()
                        .top(crate::theme::list_height(ROW_HEIGHT, cx) * 2.)
                        .left_0()
                        .right_0()
                        .items_center()
                        .gap(metrics::SPACE_2)
                        .px(metrics::SPACE_4)
                        .text_size(metrics::FONT_SIZE_BODY)
                        .text_color(theme.muted_foreground)
                        .child(text)
                        .when(hidden_only, |note| {
                            note.child(
                                ControlButton::new(self.id("reveal-hidden"), ControlKind::Neutral)
                                    .label(crate::language::label(strings::MENU_SHOW_HIDDEN))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.set_show_hidden(true, cx)
                                    })),
                            )
                        }),
                )
            })
            .into_any_element()
    }
}

/// A fixed-width cell of a row.
fn cell(text: String, width: gpui::Rems, color: gpui::Hsla) -> gpui::Div {
    div()
        .flex_none()
        .w(width)
        .px(metrics::SPACE_2)
        .truncate()
        .text_size(metrics::FONT_SIZE_DENSE)
        .text_color(color)
        .child(text)
}

impl Render for FilePanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let background = cx.theme().background;
        let content = match &self.source {
            Source::Empty => self.render_empty(window, cx),
            Source::Remote(remote) if remote.view.state != SessionState::Connected => {
                self.render_connection(window, cx)
            }
            _ => v_flex()
                .size_full()
                .gap(metrics::SPACE_2)
                .children(self.render_folder_tabs(cx))
                .child(self.render_nav(cx))
                .children(self.render_drives(cx))
                .child(self.render_columns(Columns::of(window), cx))
                .child(self.render_table(cx))
                .into_any_element(),
        };
        v_flex()
            .id(self.id("panel"))
            .test_support()
            .key_context("SftpPanel")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key_down))
            .size_full()
            .min_w_0()
            .bg(background)
            .when(!self.checking_host_key(), |this| {
                this.p(metrics::SPACE_3)
                    .gap(metrics::SPACE_2)
                    .when(!matches!(self.source, Source::Empty), |this| {
                        this.child(self.render_header(window, cx))
                    })
            })
            .child(content)
    }
}

#[cfg(test)]
mod column_tests {
    use super::Columns;

    #[test]
    fn names_retain_room_at_every_zoom() {
        for window in [960., 1280., 1920.] {
            for zoom in crate::theme::zoom::STEPS {
                let width = window / zoom / 2.;
                let cols = Columns::for_width(width);
                let metadata = 80. * u8::from(cols.size) as f32
                    + 180. * u8::from(cols.modified) as f32
                    + 80. * u8::from(cols.kind) as f32;
                assert!(width - metadata - 25. >= 140.);
            }
        }
    }
}

// MoveFileW accepts a case-only rename and never replaces an existing destination.
#[cfg(windows)]
#[allow(unsafe_code)]
fn rename_without_replace(old: &str, new: &str) -> Result<(), String> {
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<_>>();
    if old.contains('\0') || new.contains('\0') {
        return Err(crate::language::label(strings::NAME_TAKEN).to_owned());
    }
    let (old, new) = (wide(old), wide(new));
    // SAFETY: both arrays are alive, zero terminated and read only for this call.
    if unsafe { windows_sys::Win32::Storage::FileSystem::MoveFileW(old.as_ptr(), new.as_ptr()) }
        == 0
    {
        return Err(std::io::Error::last_os_error().to_string());
    }
    Ok(())
}

#[cfg(all(test, windows))]
#[test]
fn local_case_rename_never_overwrites() {
    let dir = tempfile::tempdir().unwrap();
    let path = |name: &str| dir.path().join(name).to_str().unwrap().to_owned();
    let (a, b, c) = (path("Case.txt"), path("case.txt"), path("other.txt"));
    std::fs::write(&a, "source").unwrap();
    std::fs::write(&c, "keep").unwrap();
    rename_without_replace(&a, &b).unwrap();
    assert!(
        std::fs::read_dir(dir.path())
            .unwrap()
            .any(|e| e.unwrap().file_name() == "case.txt")
    );
    assert!(rename_without_replace(&b, &c).is_err());
    assert_eq!(std::fs::read_to_string(c).unwrap(), "keep");
}
