//! The transfer queue of the SFTP tab (UI 5.6, 5.7; D46): the runner on
//! top of `shellpp_ssh::transfer_queue` and its panel at the bottom of the
//! tab.
//!
//! - A transfer copies one entry of a panel into the folder the other panel
//!   shows: upload, download, between two hosts (files), or a local copy.
//!   Folders go with everything inside (`transfer::upload_tree`,
//!   `download_tree`; links by D56, and what was left out is counted on the
//!   row).
//! - At most `sftp.parallel_transfers` run at once (3 by default).
//! - A name that exists in the target folder follows `sftp.name_conflict`;
//!   "ask" shows the conflict dialog (Replace, Skip, Keep both, "Apply to
//!   all").
//! - Uploads and downloads of individual files may resume from their
//!   private `.part`. Trees verify completed children on resume.
//! - Progress is read four times a second from the transfer's counter.
//!
//! A remote transfer runs on the session runtime of its panel's SFTP
//! session; a local copy on a background thread. Nothing here logs names or
//! paths.

mod recovery;
use recovery::{Dispatcher, Ticket};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use crate::language::tr;
use gpui::prelude::*;
use gpui::{
    App, ClickEvent, Context, Entity, EventEmitter, FontWeight, IntoElement, SharedString,
    Subscription, Task, Window, div,
};
use gpui_kit::TestSupportExt as _;
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu};
use gpui_kit::component::scroll::Scrollbar;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, VirtualListScrollHandle, WindowExt as _,
    h_flex, v_flex, v_virtual_list,
};
use shellpp_ssh::sftp::options::CopyOptions;
use shellpp_ssh::transfer_queue::{
    ConflictChoice, ConflictOutcome, ConflictPolicy, DEFAULT_PARALLEL, Direction, PARALLEL_RANGE,
    State, TransferId, TransferQueue, renamed,
};
use shellpp_ssh::{Sftp, SftpError};

use super::listing::{self, Entry};
use super::panel::{self, Side};
use super::strings;
use crate::hosts::controls::{ControlButton, ControlKind, ICON_SIZE};
use crate::sessions::SessionHandle;
use crate::state::{AppState, AppStateEvent};
use crate::theme::metrics;

/// How often running transfers report their progress to the panel.
const TICK: Duration = Duration::from_millis(250);
/// Height of a row of the queue.
pub(crate) const ROW_HEIGHT: gpui::Rems = metrics::rpx(40.);
/// Rows shown before the queue scrolls.
const VISIBLE_ROWS: f32 = 5.;

#[derive(Clone, Copy)]
struct QueueDrag {
    owner: gpui::EntityId,
    id: TransferId,
}

#[derive(Clone, Copy)]
enum GroupAction {
    Pause,
    Resume,
    Retry,
}

impl GroupAction {
    fn applies(self, state: &State) -> bool {
        matches!(
            (self, state),
            (Self::Pause, State::Running | State::Queued)
                | (Self::Resume, State::Paused)
                | (Self::Retry, State::Failed(_))
        )
    }
}

/// One side of a transfer: a local folder, or a folder of a host.
#[derive(Clone)]
pub enum Place {
    Local(PathBuf),
    /// A folder of a host; its channel is taken when a transfer starts, so a
    /// Retry after Reconnect uses the new one.
    Remote {
        handle: SessionHandle,
        dir: String,
    },
}

impl std::fmt::Debug for Place {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Place::Local(_) => f.write_str("Place::Local"),
            Place::Remote { .. } => f.write_str("Place::Remote"),
        }
    }
}

impl std::fmt::Debug for Transfers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Transfers")
            .field("transfers", &self.queue.transfers().len())
            .field("running", &self.running.len())
            .finish_non_exhaustive()
    }
}

impl Place {
    fn location(&self) -> String {
        let text = match self {
            Place::Local(dir) => dir.to_string_lossy().into_owned(),
            Place::Remote { handle, dir } => {
                let view = handle.view();
                let address = crate::shell::display_address(
                    view.username.as_deref(),
                    view.address.as_deref().unwrap_or(&view.title),
                    view.port,
                );
                format!("{address} · {dir}")
            }
        };
        super::display_name(&text)
    }

    fn is_remote(&self) -> bool {
        matches!(self, Place::Remote { .. })
    }

    /// `name` inside this folder; `None` when its host is not connected.
    fn child(&self, name: &str) -> Option<Spot> {
        Some(match self {
            Place::Local(dir) => Spot::Local(dir.join(name)),
            Place::Remote { handle, dir } => Spot::Remote(
                handle.sftp()?,
                panel::join(dir, name, listing::PathStyle::Posix),
            ),
        })
    }
    /// The runtime that runs this side's requests.
    fn handle(&self) -> Option<&SessionHandle> {
        match self {
            Place::Local(_) => None,
            Place::Remote { handle, .. } => Some(handle),
        }
    }
}

/// One file or folder of a transfer.
#[derive(Clone)]
enum Spot {
    Local(PathBuf),
    Remote(Arc<Sftp>, String),
}

pub(super) enum Destination {
    Folder(Place),
    MissingOnly(Place),
    Duplicate,
}

/// What a queued transfer does.
struct Job {
    /// A comparison never grants permission to replace, even after retry.
    missing_only: bool,
    // A duplicate or server-to-server comparison belongs to the exact
    // channels the user saw. Never keep transports alive for a row.
    original_channels: Option<[std::sync::Weak<Sftp>; 2]>,
    destination_channel: Option<std::sync::Weak<Sftp>>,
    route: String,
    ticket: Option<Ticket>,
    checked: bool,
    fresh: bool,
    named: bool,
    options: CopyOptions,
    entry: Entry,
    from: Place,
    to: Place,
    /// The side the target folder shows (to list it again when done).
    to_side: Side,
    /// The name in the target folder (a "Keep both" answer changes it).
    name: String,
    /// The answer to a name conflict, once given.
    choice: Option<ConflictChoice>,
    /// Continue from the `.part` (Resume, Retry).
    resume: bool,
    /// What a folder transfer left out (D56): each path with its reason.
    skipped: Vec<String>,
    /// The size and date of the file the target folder already holds (the
    /// conflict dialog).
    existing: Option<(u64, Option<u64>)>,
}

/// A running transfer.
struct Running {
    /// Shared with the worker, including a detached final rename.
    options: CopyOptions,
    // No sample until the worker has checked the partial file. Counting
    // that check as a zero-byte sample inflates speed and breaks the ETA.
    done: Arc<OnceLock<AtomicU64>>,
    abort: Option<tokio::task::AbortHandle>,
    /// Pause or Cancel of a local copy (it checks between chunks).
    stop: Arc<AtomicBool>,
    _task: Task<()>,
}

/// What the queue tells the tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransfersEvent {
    /// A transfer into the folder of `side` ended: list it again.
    Finished(Side),
}

/// The queue of one SFTP tab.
pub struct Transfers {
    state: Entity<AppState>,
    panels: [gpui::WeakEntity<panel::FilePanel>; 2],
    dispatcher: Entity<Dispatcher>,
    shared: Vec<recovery::Row>,
    queue: TransferQueue,
    jobs: HashMap<TransferId, Job>,
    running: HashMap<TransferId, Running>,
    collapsed: bool,
    /// Jobs still run, but a decision must wait for the user to reopen this tab.
    parked: bool,
    scroll: VirtualListScrollHandle,
    bandwidth: Arc<AtomicU64>,
    parallel_override: Option<usize>,
    /// The conflict dialog is open for this transfer.
    asking: Option<TransferId>,
    ticker: Option<Task<()>>,
    /// Asks the waiting conflict again after an unlock (run 8, C5).
    unlock: Option<Subscription>,
}

impl EventEmitter<TransfersEvent> for Transfers {}

/// The direction of a copy from `from` to `to`.
fn direction(from: &Place, to: &Place) -> Direction {
    match (from.is_remote(), to.is_remote()) {
        (false, true) => Direction::Upload,
        (true, false) => Direction::Download,
        (true, true) => Direction::RemoteToRemote,
        // A local copy is shown as a download (both ends are here).
        (false, false) => Direction::Download,
    }
}

impl Transfers {
    pub fn new(
        state: Entity<AppState>,
        panels: [gpui::WeakEntity<panel::FilePanel>; 2],
        cx: &mut Context<Self>,
    ) -> Self {
        let dispatcher = Dispatcher::shared(&state, cx);
        let owner = cx.entity_id();
        let shared = dispatcher.read(cx).other_rows(owner);
        cx.observe(&dispatcher, move |this: &mut Self, dispatcher, cx| {
            this.shared = dispatcher.read(cx).other_rows(owner);
            cx.notify();
        })
        .detach();
        cx.subscribe(&state, |this: &mut Self, state, event, cx| {
            if matches!(event, AppStateEvent::LockChanged(_)) && !state.read(cx).is_unlocked() {
                this.interrupt(cx);
            }
        })
        .detach();
        let manager = dispatcher.downgrade();
        cx.on_release(move |this, cx| {
            for id in this.running.keys().copied().collect::<Vec<_>>() {
                this.stop(id);
            }
            let _ = manager.update(cx, |m, cx| m.detach(owner, cx));
        })
        .detach();
        let (parallel, policy) = settings(&state, cx);
        Self {
            state,
            panels,
            dispatcher,
            shared,
            queue: TransferQueue::new(parallel, policy),
            jobs: HashMap::new(),
            running: HashMap::new(),
            collapsed: false,
            parked: false,
            scroll: VirtualListScrollHandle::new(),
            bandwidth: Arc::default(),
            parallel_override: None,
            asking: None,
            ticker: None,
            unlock: None,
        }
    }

    pub fn transfers(&self) -> &[shellpp_ssh::transfer_queue::Transfer] {
        self.queue.transfers()
    }

    /// Stop this owner now, even when a test or a pending UI callback still
    /// holds the entity. Unlike Clear all, leave durable tickets interrupted.
    pub(super) fn shutdown(&mut self, cx: &mut Context<Self>) {
        self.ticker = None;
        self.unlock = None;
        self.asking = None;
        let mut uncertain = Vec::new();
        for id in self.running.keys().copied().collect::<Vec<_>>() {
            if !self.stop(id)
                && let Some(ticket) = self.jobs.get(&id).and_then(|job| job.ticket.clone())
            {
                uncertain.push((ticket, Some(Self::unconfirmed().to_owned())));
            }
        }
        self.jobs.clear();
        self.queue = TransferQueue::new(self.queue.parallel(), ConflictPolicy::Ask);
        let owner = cx.entity_id();
        self.dispatcher.update(cx, |m, cx| {
            // These warnings only release leases. No journal entry is removed.
            if !uncertain.is_empty() {
                m.sync(&self.state, owner, &uncertain, cx);
            }
            m.detach(owner, cx);
        });
        cx.notify();
    }

    pub fn is_empty(&self) -> bool {
        self.queue.transfers().is_empty() && self.shared.is_empty()
    }

    /// Transfers that run or wait to run (a failed one waits for Retry and
    /// is not counted).
    pub fn active(&self) -> usize {
        self.queue
            .transfers()
            .iter()
            .filter(|transfer| {
                transfer.state.is_open() && !matches!(transfer.state, State::Failed(_))
            })
            .count()
    }

    pub(super) fn using_session(&self, session: crate::sessions::SessionId) -> Vec<TransferId> {
        self.transfers()
            .iter()
            .filter_map(|row| {
                if !row.state.is_open() || matches!(row.state, State::Failed(_)) {
                    return None;
                }
                let job = self.jobs.get(&row.id)?;
                [&job.from, &job.to]
                    .iter()
                    .any(|place| place.handle().is_some_and(|handle| handle.id() == session))
                    .then_some(row.id)
            })
            .collect()
    }

    /// Disconnecting interrupts the jobs on one connection. Hand journalled
    /// rows back for manual recovery and preserve unrelated jobs.
    pub(super) fn disconnect(
        &mut self,
        jobs: &[TransferId],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for &id in jobs {
            if self.asking == Some(id) {
                self.asking = None;
            }
            if self.stop_requested(id, window, cx) {
                if self.jobs.get(&id).is_some_and(|job| job.ticket.is_some()) {
                    self.queue
                        .fail(id, tr("Panel disconnected", "Панель отключена"));
                } else {
                    self.queue.cancel(id);
                }
            }
        }
        self.pump(window, cx);
        cx.notify();
    }

    /// Queues a copy of `entries` from `from` into `to`.
    pub fn add(
        &mut self,
        entries: Vec<Entry>,
        from: Place,
        to: Place,
        to_side: Side,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.enqueue(entries, from, Destination::Folder(to), to_side, window, cx);
    }

    pub(super) fn duplicate(
        &mut self,
        entry: Entry,
        place: Place,
        side: Side,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.enqueue(vec![entry], place, Destination::Duplicate, side, window, cx);
    }

    pub(super) fn enqueue(
        &mut self,
        entries: Vec<Entry>,
        from: Place,
        destination: Destination,
        to_side: Side,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A duplicate must choose a free sibling even under Always replace.
        let missing_only = matches!(destination, Destination::MissingOnly(_));
        let (to, choice) = match destination {
            Destination::Duplicate => (from.clone(), Some(ConflictChoice::Rename)),
            Destination::Folder(to) | Destination::MissingOnly(to) => (to, None),
        };
        let original_channels =
            if (choice.is_some() || missing_only) && from.is_remote() && to.is_remote() {
                let pin = |index: usize| {
                    self.panels[index]
                        .upgrade()
                        .and_then(|panel| panel.read(cx).sftp())
                        .map(|s| Arc::downgrade(&s))
                        .unwrap_or_default()
                };
                let target = usize::from(to_side == Side::Right);
                Some([
                    pin(if missing_only { 1 - target } else { target }),
                    pin(target),
                ])
            } else {
                None
            };
        let (parallel, _) = settings(&self.state, cx);
        self.queue
            .set_parallel(self.parallel_override.unwrap_or(parallel));
        // A new operation: an "apply to all" of the last one ends here.
        self.queue.forget_for_all();
        let mut batch = Vec::new();
        for entry in entries {
            // Only one plain name goes into a path (never a separator, "."
            // or ".."), whatever a listing held.
            if !super::panel::valid_name(&entry.name)
                || (missing_only && entry.kind != listing::Kind::File)
            {
                continue;
            }
            let direction = direction(&from, &to);
            let total = (!entry.is_folder_like()).then_some(entry.size);
            let id = self.queue.add(&entry.name, direction, total);
            // A name this system's files cannot have gets the suggestion of
            // D46 (Windows: reserved names and characters).
            let name = match (&to, cfg!(windows)) {
                (Place::Local(_), true) => shellpp_ssh::local_names::windows_safe_name(&entry.name)
                    .unwrap_or_else(|| entry.name.clone()),
                _ => entry.name.clone(),
            };
            let mut job = Job {
                missing_only,
                route: format!("{} → {}", from.location(), to.location()),
                destination_channel: None,
                original_channels: original_channels.clone(),
                ticket: None,
                checked: false,
                fresh: false,
                named: false,
                options: {
                    let queued = CopyOptions::queued(self.bandwidth.clone());
                    if choice.is_some() || missing_only {
                        queued.duplicate_file()
                    } else {
                        queued
                    }
                },
                name,
                entry,
                from: from.clone(),
                to: to.clone(),
                to_side,
                choice,
                resume: false,
                skipped: Vec::new(),
                existing: None,
            };
            if job.from.is_remote() != job.to.is_remote()
                && matches!(job.entry.kind, listing::Kind::File | listing::Kind::Folder)
            {
                let Some(ticket) = Ticket::for_job(&job) else {
                    self.queue.remove_stopped(id);
                    recovery::warning(window, cx);
                    continue;
                };
                job.ticket = Some(ticket.clone());
                batch.push((id, ticket));
            }
            self.jobs.insert(id, job);
        }
        let owner = cx.entity_id();
        if !batch.is_empty()
            && !self.dispatcher.update(cx, |m, cx| {
                m.register(
                    &self.state,
                    owner,
                    &batch.iter().map(|(_, t)| t.clone()).collect::<Vec<_>>(),
                    cx,
                )
            })
        {
            for (id, _) in batch {
                self.jobs.remove(&id);
                self.queue.remove_stopped(id);
            }
            recovery::warning(window, cx);
        }
        self.collapsed = false;
        self.pump(window, cx);
        cx.notify();
    }

    /// Starts what the queue lets start.
    fn pump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // An offline endpoint fails before spawning a task. Keep filling
        // free slots instead of leaving later items queued indefinitely.
        loop {
            let next = self.queue.start_next();
            if next.is_empty() {
                break;
            }
            for id in next {
                self.start(id, window, cx);
            }
        }
        self.update_dispatcher(window, cx);
        if self.ticker.is_none() && !self.running.is_empty() {
            self.ticker = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(TICK).await;
                    let alive = this
                        .update(cx, |this, cx| {
                            let now = Instant::now();
                            for (id, running) in &this.running {
                                if let Some(done) = running.done.get() {
                                    this.queue.progress(*id, done.load(Ordering::Relaxed), now);
                                }
                            }
                            cx.notify();
                            !this.running.is_empty()
                        })
                        .unwrap_or(false);
                    if !alive {
                        let _ = this.update(cx, |this, _| this.ticker = None);
                        break;
                    }
                }
            }));
        }
    }

    /// Checks the target name, then copies.
    fn start(&mut self, id: TransferId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(job) = self.jobs.get_mut(&id) else {
            return;
        };
        let (Some(target), Some(source)) =
            (job.to.child(&job.name), job.from.child(&job.entry.name))
        else {
            self.queue
                .fail(id, crate::language::label(strings::NOT_CONNECTED));
            cx.notify();
            return;
        };
        if let Some([from, to]) = &job.original_channels
            && !matches!((&source,&target),(Spot::Remote(a,_),Spot::Remote(b,_)) if from.ptr_eq(&Arc::downgrade(a)) && to.ptr_eq(&Arc::downgrade(b)))
        {
            self.queue.fail(
                id,
                tr(
                    "Connection changed. Start a new copy.",
                    "Подключение изменилось. Начните копирование заново.",
                ),
            );
            cx.notify();
            return;
        }
        if let Some(ticket) = &job.ticket
            && !job
                .from
                .handle()
                .or_else(|| job.to.handle())
                .is_some_and(|handle| ticket.matches(self.state.read(cx), handle, &source, &target))
        {
            self.queue
                .fail(id, tr("Host or key changed", "Хост или ключ изменился"));
            return;
        }
        job.destination_channel = match &target {
            Spot::Remote(sftp, _) => Some(Arc::downgrade(sftp)),
            Spot::Local(_) => None,
        };
        let folder = job.entry.is_folder_like();
        let missing_only = job.missing_only;
        let choice = job.choice;
        let resume = job.resume;
        let expected = job.existing;
        let mut options = job
            .options
            .new_attempt()
            .replace(!missing_only && choice == Some(ConflictChoice::Replace));
        if options.may_replace()
            && !folder
            && let Some(stamp) = expected
        {
            options = options.expected(stamp);
        }
        let initial =
            (job.entry.kind == listing::Kind::File).then_some((job.entry.size, job.entry.modified));
        let recovering_folder = job.ticket.is_some() && folder && resume;
        // A paused or restored row may never have reached its first
        // conflict check. Only a fresh Merge answer admits an existing
        // directory. Without one, create the destination exclusively.
        if recovering_folder && choice == Some(ConflictChoice::Replace) {
            options = options.resume_tree();
        }
        let check = job.ticket.is_some() && !folder && !job.checked;
        let identity = job.ticket.as_ref().and_then(|t| t.identity);
        let fresh = job.fresh;
        let named = job.named;
        if let Some(identity) = identity {
            options = options.source_identity(identity);
        }
        options.reset();
        if !folder && !matches!((&source, &target), (Spot::Local(_), Spot::Local(_))) {
            options.add_file(job.entry.size);
        }
        let done = Arc::new(OnceLock::new());
        let counter = done.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let taken_place = job.to.clone();
        // Where the work runs: the target's session, else the source's, else
        // a background thread.
        let handle = job.to.handle().or_else(|| job.from.handle()).cloned();
        // Language is thread-local to the UI. Resolve messages before
        // crossing over to the SFTP runtime or local worker.
        let changed_source = tr(
            "Source changed. Start a new transfer.",
            "Источник изменился. Начните новую передачу.",
        );
        let changed_target = tr(
            "Target changed. Retry to confirm.",
            "Файл назначения изменился. Повторите передачу для подтверждения.",
        );
        let occupied = tr(
            "Target exists or could not be checked. Nothing replaced.",
            "Файл назначения уже есть или недоступен для проверки. Замены не было.",
        );
        let interrupted = tr(
            "Transfer interrupted. Retry to continue.",
            "Передача прервана. Нажмите «Повторить».",
        );
        let attempt = options.clone();
        let work = async move {
            // A comparison applies only to a still-missing name. Bypass
            // Always replace and Apply to all, including on recovered jobs.
            if missing_only
                && (choice != Some(ConflictChoice::Rename) || named)
                && !absent(&target).await
            {
                return Outcome::Failed(occupied.to_owned());
            }
            if check {
                return recovery::prepare(
                    &source,
                    if fresh { None } else { initial },
                    identity,
                    &options,
                    changed_source,
                )
                .await;
            }
            if (resume || missing_only)
                && let Some(stamp) = initial
                && existing(&source).await != Some(stamp)
            {
                return Outcome::Failed(changed_source.to_owned());
            }
            // A name that exists, unless already answered.
            if !missing_only
                && choice.is_none()
                && let Some(existing) = existing(&target).await
            {
                return Outcome::Conflict(existing);
            }
            if choice == Some(ConflictChoice::Replace) && existing(&target).await != expected {
                return Outcome::Failed(changed_target.to_owned());
            }
            if choice == Some(ConflictChoice::Rename) && !named {
                return match free_name(&taken_place, &target).await {
                    Some(name) => Outcome::Named(name),
                    None => {
                        Outcome::Failed(crate::language::label(strings::LIST_FAILED).to_owned())
                    }
                };
            }
            let mut progress = move |bytes: u64| {
                counter
                    .get_or_init(|| AtomicU64::new(bytes))
                    .store(bytes, Ordering::Relaxed);
            };
            copy(
                &source,
                &target,
                folder,
                resume,
                &options,
                &stopped,
                &mut progress,
            )
            .await
        };
        let (task, abort): (Task<Outcome>, Option<tokio::task::AbortHandle>) = match handle {
            Some(handle) => {
                let join = handle.spawn(work);
                let abort = join.abort_handle();
                (
                    cx.background_spawn(async move {
                        join.await
                            .unwrap_or_else(|_| Outcome::Failed(interrupted.into()))
                    }),
                    Some(abort),
                )
            }
            None => {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build();
                (
                    cx.background_spawn(async move {
                        match runtime {
                            Ok(runtime) => runtime.block_on(work),
                            Err(error) => Outcome::Failed(error.to_string()),
                        }
                    }),
                    None,
                )
            }
        };
        let running = cx.spawn_in(window, async move |this, cx| {
            let outcome = task.await;
            let _ = this.update_in(cx, |this, window, cx| this.ended(id, outcome, window, cx));
        });
        self.running.insert(
            id,
            Running {
                options: attempt,
                done,
                abort,
                stop,
                _task: running,
            },
        );
    }

    fn ended(
        &mut self,
        id: TransferId,
        outcome: Outcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(running) = self.running.remove(&id) else {
            return;
        };
        if let Some(done) = running.done.get() {
            self.queue
                .progress(id, done.load(Ordering::Relaxed), Instant::now());
        }
        let side = self.jobs.get(&id).map(|job| job.to_side);
        match outcome {
            Outcome::Named(name) => {
                if let Some(job) = self.jobs.get_mut(&id) {
                    job.name.clone_from(&name);
                    job.named = true;
                    let owner = cx.entity_id();
                    if let Some(ticket) = &mut job.ticket {
                        ticket.target = name;
                        if !self
                            .dispatcher
                            .update(cx, |m, cx| m.prepared(&self.state, ticket, owner, cx))
                        {
                            self.queue.fail(id, recovery::failure());
                            self.pump(window, cx);
                            cx.notify();
                            return;
                        }
                    }
                    self.start(id, window, cx);
                }
            }
            Outcome::Prepared(size, modified, hash) => {
                if let Some(job) = self.jobs.get_mut(&id)
                    && let Some(ticket) = &mut job.ticket
                {
                    ticket.prepare(size, modified, hash);
                    job.entry.size = size;
                    job.entry.modified = modified;
                    job.checked = true;
                    job.fresh = false;
                    let owner = cx.entity_id();
                    if self
                        .dispatcher
                        .update(cx, |m, cx| m.prepared(&self.state, ticket, owner, cx))
                    {
                        self.start(id, window, cx);
                    } else {
                        self.queue.fail(id, recovery::failure());
                    }
                }
            }
            Outcome::Done { skipped } => {
                if let Some(job) = self.jobs.get_mut(&id) {
                    job.skipped = skipped;
                }
                self.queue.finish(id);
                if let Some(side) = side {
                    cx.emit(TransfersEvent::Finished(side));
                }
            }
            Outcome::Failed(reason) => self.queue.fail(id, &reason),
            // Paused or cancelled: the state is already set.
            Outcome::Stopped => {}
            Outcome::Conflict(existing) => match self.queue.conflict(id) {
                ConflictOutcome::Decided(ConflictChoice::Skip) => {}
                ConflictOutcome::Decided(choice) => {
                    // The policy answered: the transfer still holds its
                    // slot and runs again with the answer.
                    if let Some(job) = self.jobs.get_mut(&id) {
                        job.choice = Some(choice);
                        job.existing = Some(existing);
                    }
                    self.start(id, window, cx);
                }
                ConflictOutcome::Ask => {
                    if let Some(job) = self.jobs.get_mut(&id) {
                        job.existing = Some(existing);
                    }
                    self.ask_conflict(id, window, cx)
                }
            },
        }
        self.pump(window, cx);
        cx.notify();
    }

    /// The answer of the conflict dialog.
    pub fn answer(
        &mut self,
        id: TransferId,
        choice: ConflictChoice,
        for_all: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.parked || self.asking != Some(id) || !self.state.read(cx).is_unlocked() {
            return;
        }
        self.asking = None;
        if self
            .queue
            .get(id)
            .is_none_or(|t| t.state != State::Conflict)
        {
            self.ask_next_conflict(window, cx);
            return;
        }
        if let Some(job) = self.jobs.get_mut(&id) {
            job.choice = Some(choice);
        }
        self.queue.answer_conflict(id, choice, for_all);
        for (other, choice) in self.queue.decided_by_all() {
            if let Some(job) = self.jobs.get_mut(&other) {
                job.choice = Some(choice);
            }
        }
        self.ask_next_conflict(window, cx);
        self.pump(window, cx);
        cx.notify();
    }

    /// The conflict dialog of the next waiting transfer, if any.
    fn ask_next_conflict(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(next) = self
            .queue
            .transfers()
            .iter()
            .find(|transfer| transfer.state == State::Conflict)
            .map(|transfer| transfer.id)
        {
            self.ask_conflict(next, window, cx);
        }
    }

    /// False means publication may have begun, even when abort succeeds.
    fn stop(&mut self, id: TransferId) -> bool {
        if let Some(running) = self.running.remove(&id) {
            let before_publication = running.options.stop_before_publication();
            running.stop.store(true, Ordering::Relaxed);
            if let Some(done) = running.done.get() {
                self.queue
                    .progress(id, done.load(Ordering::Relaxed), Instant::now());
            }
            if let Some(abort) = running.abort {
                abort.abort();
            }
            return before_publication;
        }
        true
    }

    fn unconfirmed() -> &'static str {
        tr(
            "The final rename may still complete. Check the destination before retrying.",
            "Итоговое переименование ещё может завершиться. Проверьте файл назначения перед повтором.",
        )
    }

    fn stop_requested(
        &mut self,
        id: TransferId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.stop(id) {
            return true;
        }
        // A failed row is handed back to the dispatcher as Interrupted.
        // Keep its scratch/backup identifier until the user can check it.
        self.queue.fail(id, Self::unconfirmed());
        crate::shell::show_toast(Self::unconfirmed(), window, cx);
        false
    }

    pub fn pause(&mut self, id: TransferId, window: &mut Window, cx: &mut Context<Self>) {
        if !self.state.read(cx).is_unlocked() {
            return;
        }
        if self.stop_requested(id, window, cx) {
            self.queue.pause(id);
        }
        // The slot it held goes to the next queued transfer.
        self.pump(window, cx);
        cx.notify();
    }

    /// Resume a paused transfer, or Retry a failed one.
    pub fn resume(&mut self, id: TransferId, window: &mut Window, cx: &mut Context<Self>) {
        if !self.state.read(cx).is_unlocked() {
            return;
        }
        self.requeue(id);
        self.pump(window, cx);
        cx.notify();
    }

    fn requeue(&mut self, id: TransferId) {
        if self
            .queue
            .get(id)
            .is_none_or(|t| !matches!(t.state, State::Paused | State::Failed(_)))
        {
            return;
        }
        if let Some(job) = self.jobs.get_mut(&id) {
            job.resume = true;
            job.checked = false;
            if job.choice == Some(ConflictChoice::Replace) || job.named {
                // A previously selected name is now the actual target.
                // Check it afresh before reopening a directory or file.
                job.choice = None;
                job.named = false;
                job.existing = None;
            }
        }
        self.queue.resume(id);
    }

    /// Do not release slots to queued work halfway through a group action.
    fn change_group(&mut self, action: GroupAction, window: &mut Window, cx: &mut Context<Self>) {
        if !self.state.read(cx).is_unlocked() {
            return;
        }
        let ids = self
            .transfers()
            .iter()
            .filter(|row| action.applies(&row.state))
            .map(|row| row.id)
            .collect::<Vec<_>>();
        for id in ids {
            match action {
                GroupAction::Pause => {
                    if self.stop_requested(id, window, cx) {
                        self.queue.pause(id);
                    }
                }
                GroupAction::Resume | GroupAction::Retry => self.requeue(id),
            }
        }
        self.pump(window, cx);
        cx.notify();
    }

    pub fn cancel(&mut self, id: TransferId, window: &mut Window, cx: &mut Context<Self>) {
        if !self.state.read(cx).is_unlocked() {
            return;
        }
        if self.stop_requested(id, window, cx) {
            self.queue.cancel(id);
        }
        self.pump(window, cx);
        cx.notify();
    }

    /// Cancels every open transfer and empties the queue (the screenshot
    /// run starts each state from an empty queue).
    pub fn clear_all(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<TransferId> = self.queue.transfers().iter().map(|t| t.id).collect();
        let mut tickets = Vec::new();
        for id in ids {
            let before_publication = self.stop(id);
            if let Some(ticket) = self.jobs.get(&id).and_then(|job| job.ticket.clone()) {
                let warning = (!before_publication).then(|| Self::unconfirmed().to_owned());
                tickets.push((ticket, warning));
            }
            self.queue.cancel(id);
        }
        self.asking = None;
        let owner = cx.entity_id();
        if !tickets.is_empty()
            && !self
                .dispatcher
                .update(cx, |m, cx| m.sync(&self.state, owner, &tickets, cx))
        {
            return;
        }
        self.clear_finished(cx);
    }

    pub fn clear_finished(&mut self, cx: &mut Context<Self>) {
        self.queue.clear_finished();
        let kept: HashSet<TransferId> = self.queue.transfers().iter().map(|t| t.id).collect();
        self.jobs.retain(|id, _| kept.contains(id));
        cx.notify();
    }

    pub fn set_collapsed(&mut self, collapsed: bool, cx: &mut Context<Self>) {
        self.collapsed = collapsed;
        cx.notify();
    }

    pub(crate) fn park(&mut self, cx: &mut Context<Self>) {
        self.parked = true;
        self.asking = None;
        cx.notify();
    }

    pub(crate) fn reopen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.parked = false;
        self.set_collapsed(false, cx);
        // Consult the current queue. A conflict may have been cancelled or
        // returned to the interrupted journal during a lock.
        self.ask_next_conflict(window, cx);
    }

    /// The conflict dialog (UI 5.7) for `id`.
    fn ask_conflict(&mut self, id: TransferId, window: &mut Window, cx: &mut Context<Self>) {
        if self.parked {
            return;
        }
        // Nothing opens over the lock screen (security.md 8; run 8, C5):
        // the transfer waits, and the unlock asks again. A lock also closes
        // a dialog that was open, so the unlock asks that one again too.
        if self.unlock.is_none() {
            self.unlock = Some(cx.subscribe_in(
                &self.state,
                window,
                |this: &mut Self, state, event: &AppStateEvent, window, cx| {
                    if matches!(event, AppStateEvent::LockChanged(_))
                        && state.read(cx).is_unlocked()
                    {
                        this.asking = None;
                        this.ask_next_conflict(window, cx);
                    }
                },
            ));
        }
        if self.asking.is_some() || !self.state.read(cx).is_unlocked() {
            return;
        }
        let Some(job) = self.jobs.get(&id) else {
            return;
        };
        self.asking = Some(id);
        let allow_all = !job.resume;
        let merge = job.resume && job.ticket.is_some() && job.entry.is_folder_like();
        let name: SharedString = super::display_name(&job.name).into();
        let destination = format!(
            "{} · {}",
            tr("Destination", "Назначение"),
            job.to.location()
        );
        let copied = format!(
            "{}, {}",
            job.entry.size_text(),
            panel::date_text(job.entry.modified)
        );
        let here = job.existing.map(|(size, modified)| {
            format!(
                "{}, {}",
                listing::human_size(size),
                panel::date_text(modified)
            )
        });
        // The dates' tooltips: their full UTC times (D71).
        let copied_utc = panel::date_tooltip(job.entry.modified);
        let here_utc = job
            .existing
            .and_then(|(_, modified)| panel::date_tooltip(modified));
        let runner = cx.entity().downgrade();
        let all = Arc::new(std::sync::atomic::AtomicBool::new(false));
        window.open_dialog(cx, move |dialog, _, cx| {
            let answer = |choice: ConflictChoice| {
                let runner = runner.clone();
                let all = all.clone();
                move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                    window.close_dialog(cx);
                    let for_all = all.load(Ordering::Relaxed);
                    let _ = runner.update(cx, |runner, cx| {
                        runner.answer(id, choice, for_all, window, cx)
                    });
                }
            };
            let toggle = all.clone();
            let checked = all.load(Ordering::Relaxed);
            // An answer is needed: Escape and a click outside do not close it
            // (Skip is the way out).
            dialog
                .keyboard(false)
                .overlay_closable(false)
                .w(metrics::scaled(440., cx))
                .bg(cx.theme().popover)
                .rounded(metrics::RADIUS_OVERLAY)
                .close_button(false)
                .title(
                    div()
                        .text_size(metrics::FONT_SIZE_TITLE)
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(crate::language::label(strings::CONFLICT_TITLE)),
                )
                .child(
                    v_flex()
                        .id("sftp-conflict")
                        .test_support()
                        .gap(metrics::SPACE_2)
                        .child(
                            div()
                                .id("sftp-conflict-destination")
                                .test_support()
                                .truncate()
                                .text_size(metrics::FONT_SIZE_DENSE)
                                .child(destination.clone())
                                .tooltip({
                                    let destination = destination.clone();
                                    move |window, cx| {
                                        gpui_kit::component::tooltip::Tooltip::new(destination.clone()).build(window, cx)
                                    }
                                }),
                        )
                        .child(
                            div()
                                .font_family(crate::terminal::fonts::JETBRAINS_MONO)
                                .text_size(metrics::FONT_SIZE_BODY)
                                .child(name.clone()),
                        )
                        .when_some(here.clone(), |this, here| {
                            this.child(
                                div()
                                    .id("sftp-conflict-here")
                                    .text_size(metrics::FONT_SIZE_DENSE)
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!(
                                        "{}: {here}",
                                        crate::language::label(strings::CONFLICT_HERE)
                                    ))
                                    .when_some(here_utc.clone(), |this, utc| {
                                        this.tooltip(crate::dates::utc_tooltip(utc))
                                    }),
                            )
                        })
                        .child(
                            div()
                                .id("sftp-conflict-copied")
                                .text_size(metrics::FONT_SIZE_DENSE)
                                .text_color(cx.theme().muted_foreground)
                                .child(format!(
                                    "{}: {copied}",
                                    crate::language::label(strings::CONFLICT_COPIED)
                                ))
                                .when_some(copied_utc.clone(), |this, utc| {
                                    this.tooltip(crate::dates::utc_tooltip(utc))
                                }),
                        )
                        .when(merge, |this| {
                            this.child(tr(
                                "Merge into this folder? Identical files are skipped. A different file stops the transfer.",
                                "Объединить с этой папкой? Одинаковые файлы будут пропущены. При расхождении передача остановится.",
                            ))
                        })
                        .when(allow_all, |this| {
                            this.child(
                                Checkbox::new("sftp-conflict-all")
                                    .checked(checked)
                                    .label(crate::language::label(strings::CONFLICT_ALL))
                                    .on_click(move |checked: &bool, window, _| {
                                        toggle.store(*checked, Ordering::Relaxed);
                                        window.refresh();
                                    }),
                            )
                        }),
                )
                .footer(
                    h_flex()
                        .w_full()
                        .justify_end()
                        .gap(metrics::SPACE_2)
                        .child(
                            ControlButton::new("sftp-conflict-skip", ControlKind::Neutral)
                                .label(crate::language::label(strings::CONFLICT_SKIP))
                                .on_click(answer(ConflictChoice::Skip)),
                        )
                        .child(
                            ControlButton::new("sftp-conflict-rename", ControlKind::Neutral)
                                .label(crate::language::label(strings::CONFLICT_RENAME))
                                .on_click(answer(ConflictChoice::Rename)),
                        )
                        .child(
                            ControlButton::new("sftp-conflict-replace", ControlKind::Accent)
                                .label(if merge { tr("Merge", "Объединить") } else { crate::language::label(strings::CONFLICT_REPLACE) })
                                .on_click(answer(ConflictChoice::Replace)),
                        ),
                )
        });
    }
}

/// `sftp.parallel_transfers` and `sftp.name_conflict`.
fn settings(state: &Entity<AppState>, cx: &App) -> (usize, ConflictPolicy) {
    let values = state
        .read(cx)
        .core()
        .and_then(|core| core.settings_get().ok());
    let parallel = values
        .as_ref()
        .and_then(|values| values.get("sftp.parallel_transfers"))
        .and_then(serde_json::Value::as_u64)
        .map(|value| (value as usize).clamp(*PARALLEL_RANGE.start(), *PARALLEL_RANGE.end()))
        .unwrap_or(DEFAULT_PARALLEL);
    let policy = values
        .as_ref()
        .and_then(|values| values.get("sftp.name_conflict"))
        .and_then(serde_json::Value::as_str)
        .map(ConflictPolicy::from_setting)
        .unwrap_or(ConflictPolicy::Ask);
    (parallel, policy)
}

/// How a transfer ended.
enum Outcome {
    Prepared(u64, Option<u64>, [u8; 32]),
    Named(String),
    /// `skipped`: what a folder transfer left out, each path with its reason.
    Done {
        skipped: Vec<String>,
    },
    Failed(String),
    /// The target name exists (its size and date) and nothing was answered
    /// yet.
    Conflict((u64, Option<u64>)),
    /// Paused or cancelled (the task was aborted).
    Stopped,
}

fn reason(error: SftpError) -> String {
    error.to_string()
}

async fn absent(spot: &Spot) -> bool {
    match spot {
        Spot::Local(path) => tokio::fs::symlink_metadata(path)
            .await
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound),
        Spot::Remote(sftp, path) => matches!(sftp.stat(path).await, Err(SftpError::NotFound)),
    }
}

/// The size and modification time of `spot` when it exists.
async fn existing(spot: &Spot) -> Option<(u64, Option<u64>)> {
    match spot {
        Spot::Local(path) => {
            let meta = tokio::fs::symlink_metadata(path).await.ok()?;
            let modified = meta
                .modified()
                .ok()
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|since| since.as_secs());
            Some((meta.len(), modified))
        }
        Spot::Remote(sftp, path) => sftp
            .stat(path)
            .await
            .ok()
            .map(|entry| (entry.size, entry.modified)),
    }
}

/// A free name next to `target` (`report (2).txt`, …) for "Keep both".
async fn free_name(place: &Place, target: &Spot) -> Option<String> {
    let (taken, name): (Vec<String>, String) = match (place, target) {
        (Place::Local(dir), Spot::Local(path)) => {
            let mut names = Vec::new();
            let mut read = tokio::fs::read_dir(dir).await.ok()?;
            while let Ok(Some(entry)) = read.next_entry().await {
                names.push(entry.file_name().to_string_lossy().into_owned());
            }
            (names, path.file_name()?.to_string_lossy().into_owned())
        }
        (Place::Remote { dir, .. }, Spot::Remote(sftp, path)) => {
            let names = sftp
                .list(dir)
                .await
                .ok()?
                .into_iter()
                .map(|entry| entry.name)
                .collect();
            (names, path.rsplit('/').next()?.to_owned())
        }
        _ => return None,
    };
    let free = renamed(&name, |candidate| {
        taken.iter().any(|name| name == candidate)
    });
    Some(free)
}

/// Copies `source` to `target` (a folder with everything inside).
async fn copy(
    source: &Spot,
    target: &Spot,
    folder: bool,
    resume: bool,
    options: &CopyOptions,
    stop: &AtomicBool,
    progress: &mut (dyn FnMut(u64) + Send),
) -> Outcome {
    use shellpp_ssh::transfer;
    let skipped = |summary: transfer::TreeSummary| -> Vec<String> {
        summary
            .skipped
            .into_iter()
            .map(|skipped| {
                format!(
                    "{} ({})",
                    super::display_name(&skipped.path),
                    strings::skip_reason(skipped.reason)
                )
            })
            .collect()
    };
    let result: Result<Vec<String>, String> = match (source, target) {
        (Spot::Local(from), Spot::Remote(sftp, to)) => {
            if folder {
                transfer::upload_tree_with(sftp, from, to, options, progress)
                    .await
                    .map(skipped)
                    .map_err(reason)
            } else {
                sftp.upload_with(from, to, resume, options, progress)
                    .await
                    .map(|_| Vec::new())
                    .map_err(reason)
            }
        }
        (Spot::Remote(sftp, from), Spot::Local(to)) => {
            if folder {
                transfer::download_tree_with(sftp, from, to, options, progress)
                    .await
                    .map(skipped)
                    .map_err(reason)
            } else {
                sftp.download_with(from, to, resume, options, progress)
                    .await
                    .map(|_| Vec::new())
                    .map_err(reason)
            }
        }
        (Spot::Remote(from_sftp, from), Spot::Remote(to_sftp, to)) => {
            if folder {
                Err(crate::language::label(strings::BETWEEN_HOSTS_FOLDERS).to_owned())
            } else {
                transfer::copy_between_with(
                    from_sftp,
                    from,
                    to_sftp,
                    to,
                    &options.child(),
                    progress,
                )
                .await
                .map(|_| Vec::new())
                .map_err(reason)
            }
        }
        (Spot::Local(from), Spot::Local(to)) => match same_or_inside(from, to) {
            Some(reason) => Err(reason.to_owned()),
            None => {
                let mut done = 0;
                local_copy(from, to, options, stop, &mut done, progress).map(|_| Vec::new())
            }
        },
    };
    match result {
        Ok(skipped) => {
            if !folder && !matches!((source, target), (Spot::Local(_), Spot::Local(_))) {
                options.completed_file();
            }
            Outcome::Done { skipped }
        }
        Err(_) if stop.load(Ordering::Relaxed) => Outcome::Stopped,
        Err(reason) => Outcome::Failed(reason),
    }
}

/// A local copy onto itself would empty the file, and a folder into itself
/// would grow without end: both are refused.
fn same_or_inside(from: &Path, to: &Path) -> Option<&'static str> {
    let from = std::fs::canonicalize(from).ok()?;
    let to_parent = to
        .parent()
        .and_then(|parent| std::fs::canonicalize(parent).ok())?;
    let to = to_parent.join(to.file_name()?);
    if to == from {
        Some(crate::language::label(strings::SAME_FILE))
    } else if to.starts_with(&from) {
        Some(crate::language::label(strings::INTO_ITSELF))
    } else {
        None
    }
}

/// A local copy (both panels local): files, folders with everything
/// inside; a link to a folder is left out (D56). A file goes through
/// a private `.part`, published when complete. `stop` (Pause, Cancel) is checked
/// between chunks. `done` counts the bytes of the whole copy.
fn local_copy(
    from: &Path,
    to: &Path,
    options: &CopyOptions,
    stop: &AtomicBool,
    done: &mut u64,
    progress: &mut (dyn FnMut(u64) + Send),
) -> Result<(), String> {
    use std::io::{Read as _, Write as _};
    let io = |error: std::io::Error| error.to_string();
    if stop.load(Ordering::Relaxed) {
        return Err(crate::language::label(strings::CANCELLED).to_owned());
    }
    let meta = if options.is_duplicate() {
        let meta = std::fs::symlink_metadata(from).map_err(io)?;
        if !meta.is_file() {
            return Err(reason(SftpError::NotAFile));
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt as _;
            if meta.file_attributes() & 0x400 != 0 {
                return Err(reason(SftpError::NotAFile));
            }
        }
        meta
    } else {
        std::fs::metadata(from).map_err(io)?
    };
    if meta.is_dir() {
        if options.may_replace() {
            std::fs::create_dir_all(to).map_err(io)?;
        } else {
            std::fs::create_dir(to).map_err(io)?;
        }
        let destination = std::fs::symlink_metadata(to).map_err(io)?;
        if !destination.is_dir() {
            return Err(crate::language::label(strings::NAME_TAKEN).into());
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt as _;
            if destination.file_attributes() & 0x400 != 0 {
                return Err(crate::language::label(strings::NAME_TAKEN).into());
            }
        }
        for entry in std::fs::read_dir(from).map_err(io)? {
            let entry = entry.map_err(io)?;
            let kind = entry.file_type().map_err(io)?;
            if kind.is_symlink() && entry.path().is_dir() {
                continue;
            }
            local_copy(
                &entry.path(),
                &to.join(entry.file_name()),
                options,
                stop,
                done,
                progress,
            )?;
        }
        return Ok(());
    }
    if !meta.is_file() {
        return Err(crate::language::label(strings::NAME_INVALID).into());
    }
    options.add_file(meta.len());
    let part = options.child().local_part(to);
    let mut open = std::fs::OpenOptions::new();
    open.read(true);
    if options.is_duplicate() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            open.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt as _;
            open.custom_flags(
                windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT,
            );
        }
    }
    let mut source = open.open(from).map_err(io)?;
    let before = source.metadata().map_err(io)?;
    if !before.is_file() {
        return Err(reason(SftpError::NotAFile));
    }
    #[cfg(windows)]
    if options.is_duplicate() {
        use std::os::windows::fs::MetadataExt as _;
        if before.file_attributes() & 0x400 != 0 {
            return Err(reason(SftpError::NotAFile));
        }
    }
    let start_bytes = *done;
    let mut output = std::fs::OpenOptions::new();
    #[cfg(unix)]
    if options.is_duplicate() {
        use std::os::unix::fs::OpenOptionsExt as _;
        output.mode(0o600);
    }
    let created = output
        .create_new(true)
        .write(true)
        .open(&part)
        .map_err(io)?;
    // Local copies restart instead of resuming. Clean up only the exact
    // exclusive scratch file this attempt created, also on cancellation.
    struct Cleanup(Option<PathBuf>);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            if let Some(path) = &self.0 {
                let _ = std::fs::remove_file(path);
            }
        }
    }
    let mut cleanup = Cleanup(Some(part.clone()));
    let mut target = created;
    let mut buffer = vec![0u8; 256 * 1024];
    loop {
        if stop.load(Ordering::Relaxed) {
            return Err(crate::language::label(strings::CANCELLED).to_owned());
        }
        let started = Instant::now();
        let size = options.block_size(buffer.len());
        let read = source.read(&mut buffer[..size]).map_err(io)?;
        if read == 0 {
            break;
        }
        target.write_all(&buffer[..read]).map_err(io)?;
        let delay = options.delay(read, started);
        if !delay.is_zero() {
            std::thread::sleep(delay);
        }
        *done += read as u64;
        progress(*done);
    }
    target.flush().map_err(io)?;
    let after = source.metadata().map_err(io)?;
    if *done - start_bytes != before.len()
        || after.len() != before.len()
        || before.modified().ok() != after.modified().ok()
        || target.metadata().map_err(io)?.len() != before.len()
    {
        return Err(reason(SftpError::Changed));
    }
    drop(target);
    if stop.load(Ordering::Relaxed) {
        return Err(crate::language::label(strings::CANCELLED).to_owned());
    }
    if options.may_replace() {
        options.check_local(to).map_err(reason)?;
        std::fs::rename(&part, to).map_err(io)?;
        cleanup.0 = None;
    } else {
        std::fs::hard_link(&part, to).map_err(io)?;
    }
    options.completed_file();
    Ok(())
}

// -- Rendering ----------------------------------------------------------------------

fn direction_text(direction: Direction) -> &'static str {
    match direction {
        Direction::Upload => crate::language::label(strings::UPLOAD),
        Direction::Download => crate::language::label(strings::DOWNLOAD),
        Direction::RemoteToRemote => crate::language::label(strings::BETWEEN_HOSTS),
    }
}

fn state_text(state: &State) -> SharedString {
    match state {
        State::Queued => crate::language::label(strings::QUEUED).into(),
        State::Running => SharedString::default(),
        State::Conflict => crate::language::label(strings::CONFLICT_TITLE).into(),
        State::Paused => crate::language::label(strings::PAUSED).into(),
        State::Failed(reason) => super::display_name(reason).into(),
        State::Done => crate::language::label(strings::DONE).into(),
        State::Skipped => crate::language::label(strings::CONFLICT_SKIP).into(),
        State::Cancelled => crate::language::label(strings::CANCELLED).into(),
    }
}

fn eta(left: Duration) -> String {
    // Round up so an unfinished transfer never promises zero seconds.
    let seconds = left
        .as_secs()
        .saturating_add(u64::from(left.subsec_nanos() > 0));
    if seconds >= 3600 {
        format!(
            "{}:{:02}:{:02}",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        )
    } else {
        format!("{}:{:02}", seconds / 60, seconds % 60)
    }
}

fn speed_text(transfer: &shellpp_ssh::transfer_queue::Transfer) -> String {
    let Some(speed) = transfer.speed() else {
        return listing::human_size(transfer.done);
    };
    let avg = transfer.average_speed().unwrap_or(speed);
    let second = tr("s", "с");
    let speed = format!(
        "{}/{second} · Ø {}/{second}",
        listing::human_size(speed as u64),
        listing::human_size(avg as u64)
    );
    match transfer.time_left() {
        Some(left) => format!("{speed} · {} {}", tr("ETA", "осталось"), eta(left)),
        None => speed,
    }
}

impl Transfers {
    pub(crate) fn group_controls(&self, cx: &Context<Self>) -> gpui::Div {
        let owner = cx.entity_id().as_u64();
        let mut controls = h_flex().flex_none().gap(metrics::SPACE_1);
        for (action, suffix, title, icon) in [
            (
                GroupAction::Pause,
                "pause",
                tr("Pause all in this tab", "Приостановить все во вкладке"),
                Lucide::Pause,
            ),
            (
                GroupAction::Resume,
                "resume",
                tr(
                    "Resume paused in this tab",
                    "Продолжить приостановленные во вкладке",
                ),
                Lucide::Play,
            ),
            (
                GroupAction::Retry,
                "retry",
                tr("Retry failed in this tab", "Повторить неудачные во вкладке"),
                Lucide::RotateCw,
            ),
        ] {
            if self
                .transfers()
                .iter()
                .any(|row| action.applies(&row.state))
            {
                controls = controls.child(
                    ControlButton::new(
                        SharedString::from(format!("sftp-group-{owner}-{suffix}")),
                        ControlKind::Ghost,
                    )
                    .icon(icon)
                    .tooltip(title)
                    .height(metrics::rpx(28.))
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, window, cx| {
                            this.change_group(action, window, cx);
                        },
                    )),
                );
            }
        }
        controls
    }

    pub(crate) fn background_status(&self) -> String {
        let rows = self.transfers();
        let count = self.active();
        if rows.iter().any(|row| row.state == State::Conflict) {
            tr(
                "Needs attention · Name conflict",
                "Конфликт имён · Нужен ответ",
            )
            .to_owned()
        } else if count > 0 && rows.iter().filter(|row| row.state == State::Paused).count() == count
        {
            state_text(&State::Paused).to_string()
        } else if count > 0 {
            strings::active_count(count)
        } else if rows.iter().any(|row| matches!(row.state, State::Failed(_))) {
            tr("Failed", "Ошибка").to_owned()
        } else if rows.is_empty() {
            tr("Check shared queue", "Проверьте общую очередь").to_owned()
        } else {
            self.summary()
        }
    }

    fn summary(&self) -> String {
        let mut files = 0u64;
        let mut complete = 0u64;
        let mut done = 0u64;
        let mut total = 0u64;
        let mut unknown = false;
        for row in self.transfers() {
            if matches!(row.state, State::Skipped | State::Cancelled) {
                continue;
            }
            let Some(job) = self.jobs.get(&row.id) else {
                continue;
            };
            let (finished, count, bytes) = job.options.totals();
            if let Some(size) = row.total {
                files += 1;
                complete += u64::from(row.state == State::Done);
                total = total.saturating_add(size);
            } else {
                files = files.saturating_add(count);
                complete = complete.saturating_add(finished);
                total = total.saturating_add(bytes);
                unknown |= row.state != State::Done
                    && (count == 0
                        || matches!((&job.from, &job.to), (Place::Local(_), Place::Local(_))));
            }
            done = done.saturating_add(row.done);
        }
        let bytes = if unknown || total == 0 {
            listing::human_size(done)
        } else {
            format!(
                "{} / {} · {}%",
                listing::human_size(done),
                listing::human_size(total),
                (done as f64 / total as f64 * 100.).min(100.) as u64
            )
        };
        let mut summary = format!("{complete}/{files} {} · {bytes}", tr("files", "файлов"));
        let rate = self
            .transfers()
            .iter()
            .filter_map(|row| row.speed())
            .sum::<f64>();
        if rate > 0. {
            summary.push_str(&format!(
                " · {}/{}",
                listing::human_size(rate as u64),
                tr("s", "с")
            ));
        }
        summary
    }

    fn limits(&self, cx: &Context<Self>) -> impl IntoElement {
        let queue = cx.entity().downgrade();
        let bandwidth = self.bandwidth.load(Ordering::Relaxed);
        let parallel = self.queue.parallel();
        let label = if bandwidth == 0 {
            format!("{parallel}×")
        } else {
            format!(
                "{parallel}× · {}/{}",
                listing::human_size(bandwidth),
                tr("s", "с")
            )
        };
        ControlButton::new("sftp-queue-limits", ControlKind::Ghost)
            .label(SharedString::from(label))
            .trailing_icon(IconName::ChevronDown)
            .height(metrics::rpx(28.))
            .tooltip(tr(
                "Queue limits for this tab",
                "Ограничения очереди для этой вкладки",
            ))
            .dropdown_menu(move |menu: PopupMenu, window, cx| {
                let speed_queue = queue.clone();
                let parallel_queue = queue.clone();
                menu.submenu(
                    tr("Speed per transfer", "Скорость одной передачи"),
                    window,
                    cx,
                    move |mut menu, _, _| {
                        for (n, title) in [
                            (0, tr("Unlimited", "Без ограничения")),
                            (128, tr("128 KiB/s", "128 КиБ/с")),
                            (512, tr("512 KiB/s", "512 КиБ/с")),
                            (1024, tr("1 MiB/s", "1 МиБ/с")),
                            (5120, tr("5 MiB/s", "5 МиБ/с")),
                            (10240, tr("10 MiB/s", "10 МиБ/с")),
                        ] {
                            let queue = speed_queue.clone();
                            menu = menu.item(
                                crate::panels::menus::menu_item(
                                    title,
                                    false,
                                    false,
                                    move |_, cx| {
                                        let _ = queue.update(cx, |this, cx| {
                                            this.bandwidth.store(n * 1024, Ordering::Relaxed);
                                            cx.notify();
                                        });
                                    },
                                )
                                .checked(n * 1024 == bandwidth),
                            );
                        }
                        menu
                    },
                )
                .submenu(
                    tr("Parallel transfers", "Параллельные передачи"),
                    window,
                    cx,
                    move |mut menu, _, _| {
                        for n in PARALLEL_RANGE {
                            let queue = parallel_queue.clone();
                            menu = menu.item(
                                gpui_kit::component::menu::PopupMenuItem::new(n.to_string())
                                    .checked(n == parallel)
                                    .on_click(move |_, w, cx| {
                                        let _ = queue.update(cx, |this, cx| {
                                            this.parallel_override = Some(n);
                                            this.queue.set_parallel(n);
                                            this.pump(w, cx);
                                            cx.notify();
                                        });
                                    }),
                            );
                        }
                        menu
                    },
                )
            })
    }
}

impl Render for Transfers {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let active = self.active();
        let collapsed = self.collapsed;
        let header = h_flex()
            .id("sftp-queue-header")
            .test_support()
            .w_full()
            .h(metrics::rpx(32.))
            .px(metrics::SPACE_3)
            .gap(metrics::SPACE_2)
            .child(
                ControlButton::new("sftp-queue-toggle", ControlKind::Ghost)
                    .icon(if collapsed {
                        IconName::ChevronUp
                    } else {
                        IconName::ChevronDown
                    })
                    .height(metrics::rpx(28.))
                    .tooltip(crate::language::label(strings::QUEUE_TITLE))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.set_collapsed(!collapsed, cx)
                    })),
            )
            .child(
                ControlButton::new("sftp-transfer-center", ControlKind::Ghost)
                    .label(tr("All transfers…", "Все передачи…"))
                    .height(metrics::rpx(28.))
                    .on_click(|_, window, cx| {
                        crate::shell::Shell::open_transfer_center(window, cx)
                    }),
            )
            .child(
                div()
                    .id("sftp-queue-active")
                    .test_support()
                    .flex_1()
                    .text_size(metrics::FONT_SIZE_DENSE)
                    .text_color(theme.muted_foreground)
                    .truncate()
                    .child(format!(
                        "{} · {}",
                        strings::active_count(active),
                        self.summary()
                    )),
            )
            .child(self.limits(cx))
            .when(
                self.queue
                    .transfers()
                    .iter()
                    .any(|t| matches!(t.state, State::Failed(_))),
                |bar| {
                    bar.child(
                        ControlButton::new("sftp-retry-failed", ControlKind::Neutral)
                            .label(crate::language::label("Retry failed"))
                            .height(metrics::rpx(28.))
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.change_group(GroupAction::Retry, window, cx);
                            })),
                    )
                },
            )
            .child(
                ControlButton::new("sftp-queue-clear", ControlKind::Ghost)
                    .label(crate::language::label(strings::QUEUE_CLEAR))
                    .height(metrics::rpx(28.))
                    .disabled(self.queue.transfers().iter().all(|t| t.state.is_open()))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.clear_finished(cx))),
            );
        let count = self.queue.transfers().len() + self.shared.len();
        v_flex()
            .id("sftp-queue")
            .test_support()
            .w_full()
            .flex_none()
            .border_t_1()
            .border_color(theme.border)
            .bg(theme.background)
            .child(header)
            .when(!collapsed && (!self.shared.is_empty() || self.jobs.values().any(|j| j.ticket.is_some())), |view| {
                view.child(div().px(metrics::SPACE_3).text_size(metrics::FONT_SIZE_CAPTION).text_color(theme.muted_foreground)
                    .child(tr("Interrupted transfers stay here for 7 days. Removing a row leaves partial files on disk.",
                              "Прерванные передачи останутся здесь на 7 дней. При удалении строки частичные файлы сохраняются на диске.")))
            })
            .when(!collapsed && count > 0, |this| {
                let height = metrics::scaled(metrics::at_100(crate::theme::list_height(ROW_HEIGHT, cx)).as_f32(), cx);
                let rows = v_virtual_list(
                    cx.entity(),
                    "sftp-transfer-list",
                    Rc::new(vec![gpui::size(gpui::px(1.), height); count]),
                    |this, range, _, cx| {
                        range.filter_map(|index| {
                            if let Some(transfer) = this.transfers().get(index) {
                                Some(this.render_row(transfer, false, cx))
                            } else {
                                this.shared.get(index - this.transfers().len()).map(|row| row.render(this.state.read(cx), cx))
                            }
                        })
                            .collect::<Vec<_>>()
                    },
                )
                .track_scroll(&self.scroll)
                .size_full();
                this.child(
                    v_flex()
                        .id("sftp-queue-rows")
                        .test_support()
                        .relative()
                        .h(crate::theme::list_height(ROW_HEIGHT, cx) * (count as f32).min(VISIBLE_ROWS))
                        .child(rows)
                        .child(Scrollbar::vertical(&self.scroll)),
                )
            })
    }
}

impl Transfers {
    fn destination_panel(&self, job: &Job, cx: &App) -> Option<(Entity<panel::FilePanel>, String)> {
        let index = usize::from(job.to_side == Side::Right);
        let panel = self.panels[index].upgrade()?;
        let read = panel.read(cx);
        let path = match &job.to {
            Place::Local(path) if read.is_local() => path.to_str()?.to_owned(),
            Place::Remote { handle, dir }
                if read.is_ready()
                    && read.handle().is_some_and(|h| h.id() == handle.id())
                    && job
                        .destination_channel
                        .as_ref()?
                        .ptr_eq(&Arc::downgrade(&read.sftp()?)) =>
            {
                dir.clone()
            }
            _ => return None,
        };
        Some((panel, path))
    }

    fn show_destination(
        &self,
        id: TransferId,
        center: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.state.read(cx).is_unlocked()
            || !self.queue.get(id).is_some_and(|t| t.state == State::Done)
        {
            return;
        }
        let Some((panel, path)) = self
            .jobs
            .get(&id)
            .and_then(|job| self.destination_panel(job, cx))
        else {
            return;
        };
        let owner = cx.entity_id();
        panel.update(cx, |panel, cx| panel.go(&path, cx));
        if center {
            window.close_dialog(cx);
            crate::shell::Shell::focus_transfer_queue(owner, window, cx);
        }
    }

    pub(crate) fn render_row(
        &self,
        transfer: &shellpp_ssh::transfer_queue::Transfer,
        center: bool,
        cx: &Context<Self>,
    ) -> gpui::AnyElement {
        let theme = cx.theme();
        let id = transfer.id;
        let state = transfer.state.clone();
        let skipped = self
            .jobs
            .get(&id)
            .map(|job| job.skipped.as_slice())
            .unwrap_or_default();
        let fraction = if state == State::Done {
            1.
        } else {
            transfer.fraction().unwrap_or(0.) as f32
        };
        let local_copy = self
            .jobs
            .get(&id)
            .is_some_and(|job| matches!((&job.from, &job.to), (Place::Local(_), Place::Local(_))));
        let owner = cx.entity_id();
        let row_id = if center {
            format!("sftp-center-{}-{id:?}", owner.as_u64())
        } else {
            format!("sftp-transfer-{id:?}")
        };
        let job = self.jobs.get(&id);
        let name = super::display_name(job.map_or(&transfer.name, |job| &job.name));
        let route = job.map(|job| job.route.clone()).unwrap_or_default();
        let direction = if local_copy {
            crate::language::label(strings::COPY_LOCAL)
        } else {
            direction_text(transfer.direction)
        };
        let route_label = format!("{direction} · {route}");
        let title = format!("{}\n{}", name, route_label);
        let drop_bg = theme.drop_target;
        let progress = if let Some(value) = transfer.fraction() {
            format!("{}%", (value * 100.) as u64)
        } else {
            let (done, count, _) = self
                .jobs
                .get(&id)
                .map(|job| job.options.totals())
                .unwrap_or_default();
            if count == 0 {
                "…".to_owned()
            } else {
                format!("{done}/{count}")
            }
        };
        let button = |suffix: &str, icon: Lucide, tooltip: &'static str| {
            ControlButton::new(
                SharedString::from(format!("{row_id}-{suffix}")),
                ControlKind::Ghost,
            )
            .icon(icon)
            .height(metrics::rpx(28.))
            .tooltip(tooltip)
        };
        h_flex()
            .id(SharedString::from(row_id.clone()))
            .test_support()
            .w_full()
            .h(crate::theme::list_height(ROW_HEIGHT, cx))
            .px(metrics::SPACE_3)
            .gap(metrics::SPACE_3)
            .when(state == State::Queued, |this| {
                let label = name.clone();
                this.on_drag(QueueDrag { owner, id }, move |_, _, _, cx| {
                    cx.new(|_| super::DragLabel::new(label.clone()))
                })
                .drag_over::<QueueDrag>(move |style, drag, _, _| {
                    if drag.owner == owner && drag.id != id {
                        style.bg(drop_bg)
                    } else {
                        style
                    }
                })
                .on_drop(cx.listener(move |this, drag: &QueueDrag, _, cx| {
                    if drag.owner == cx.entity_id() && this.state.read(cx).is_unlocked() {
                        this.queue.move_queued(drag.id, id);
                        cx.notify();
                    }
                }))
            })
            .child(
                Icon::new(match transfer.direction {
                    Direction::Upload => Lucide::Upload,
                    Direction::Download => Lucide::Download,
                    Direction::RemoteToRemote => Lucide::ArrowLeftRight,
                })
                .size(ICON_SIZE)
                .text_color(theme.muted_foreground),
            )
            .child(
                v_flex()
                    .id(SharedString::from(format!("{row_id}-route")))
                    .w(gpui::relative(0.35))
                    .min_w_0()
                    .tooltip(move |window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(title.clone()).build(window, cx)
                    })
                    .child(
                        div()
                            .truncate()
                            .text_size(metrics::FONT_SIZE_BODY)
                            .text_color(theme.foreground)
                            .child(name),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(metrics::FONT_SIZE_CAPTION)
                            .text_color(theme.muted_foreground)
                            .child(route_label),
                    ),
            )
            .child(
                div()
                    .text_size(metrics::FONT_SIZE_CAPTION)
                    .text_color(theme.muted_foreground)
                    .child(progress),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h(metrics::rpx(6.))
                    .rounded(metrics::rpx(3.))
                    .bg(theme.muted)
                    .child(
                        div()
                            .h_full()
                            .rounded(metrics::rpx(3.))
                            .w(gpui::relative(fraction))
                            .bg(match state {
                                State::Failed(_) => theme.danger,
                                _ => theme.primary,
                            }),
                    ),
            )
            .child(
                div()
                    .id(SharedString::from(format!("{row_id}-state")))
                    .test_support()
                    .w(metrics::rpx(284.))
                    .max_w(gpui::relative(0.34))
                    .min_w_0()
                    .truncate()
                    .text_size(metrics::FONT_SIZE_CAPTION)
                    .text_color(match state {
                        State::Failed(_) => theme.danger,
                        _ => theme.muted_foreground,
                    })
                    .when(matches!(state, State::Failed(_)), |this| {
                        let reason = super::display_name(&state_text(&state));
                        this.tooltip(move |window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(reason.clone())
                                .build(window, cx)
                        })
                    })
                    .child(if state == State::Running {
                        SharedString::from(speed_text(transfer))
                    } else if state == State::Done && !skipped.is_empty() {
                        strings::skipped(skipped.len()).into()
                    } else {
                        state_text(&state)
                    })
                    // What a folder transfer left out, by path (D56).
                    .when(!skipped.is_empty(), |this| {
                        let list = skipped.join("\n");
                        this.tooltip(move |window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(list.clone())
                                .build(window, cx)
                        })
                    }),
            )
            .child(
                h_flex()
                    .flex_none()
                    .w(metrics::rpx(90.))
                    .justify_end()
                    .gap(metrics::rpx(2.))
                    .when(state == State::Done, |this| {
                        let available = job
                            .and_then(|job| self.destination_panel(job, cx))
                            .is_some();
                        this.child(
                            button(
                                "destination",
                                Lucide::FolderOpen,
                                if available {
                                    tr("Show destination folder", "Открыть папку назначения")
                                } else {
                                    tr(
                                        "Destination panel disconnected",
                                        "Панель назначения отключена",
                                    )
                                },
                            )
                            .disabled(!available)
                            .on_click(cx.listener(
                                move |this, _: &ClickEvent, window, cx| {
                                    this.show_destination(id, center, window, cx)
                                },
                            )),
                        )
                    })
                    .when(state == State::Queued, |this| {
                        this.child(
                            button(
                                "priority",
                                Lucide::ArrowUp,
                                tr("Move to front", "В начало очереди"),
                            )
                            .on_click(cx.listener(
                                move |this, _: &ClickEvent, _, cx| {
                                    if !this.state.read(cx).is_unlocked() {
                                        return;
                                    }
                                    this.queue.prioritize(id);
                                    if let Some(index) =
                                        this.transfers().iter().position(|row| row.id == id)
                                    {
                                        this.scroll
                                            .scroll_to_item(index, gpui::ScrollStrategy::Nearest);
                                    }
                                    cx.notify();
                                },
                            )),
                        )
                    })
                    .when(matches!(state, State::Running | State::Queued), |this| {
                        this.child(
                            button(
                                "pause",
                                Lucide::Pause,
                                crate::language::label(strings::PAUSE),
                            )
                            .on_click(cx.listener(
                                move |this, _: &ClickEvent, window, cx| this.pause(id, window, cx),
                            )),
                        )
                    })
                    .when(state == State::Paused, |this| {
                        this.child(
                            button(
                                "resume",
                                Lucide::Play,
                                if job.is_some_and(|job| job.ticket.is_some()) {
                                    crate::language::label(strings::RESUME)
                                } else {
                                    tr(
                                        "Restart copy from the beginning",
                                        "Начать копирование заново",
                                    )
                                },
                            )
                            .on_click(cx.listener(
                                move |this, _: &ClickEvent, window, cx| this.resume(id, window, cx),
                            )),
                        )
                    })
                    .when(matches!(state, State::Failed(_)), |this| {
                        this.child(
                            button(
                                "retry",
                                Lucide::RotateCw,
                                crate::language::label(strings::RETRY),
                            )
                            .on_click(cx.listener(
                                move |this, _: &ClickEvent, window, cx| this.resume(id, window, cx),
                            )),
                        )
                    })
                    .when(state.is_open(), |this| {
                        this.child(
                            button("cancel", Lucide::X, crate::language::label(strings::CANCEL))
                                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    this.cancel(id, window, cx)
                                })),
                        )
                    }),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_estimates_are_compact_and_partial_seconds_round_up() {
        assert_eq!(eta(Duration::from_millis(1)), "0:01");
        assert_eq!(eta(Duration::from_secs(90)), "1:30");
        assert_eq!(eta(Duration::from_secs(3723)), "1:02:03");
    }

    #[test]
    fn duplicate_rechecks_type_and_creates_private_file() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source");
        let target = dir.path().join("target");
        let options = CopyOptions::queued(Arc::default())
            .duplicate_file()
            .replace(true);
        assert!(!options.may_replace());
        let copy = || {
            local_copy(
                &source,
                &target,
                &options,
                &AtomicBool::default(),
                &mut 0,
                &mut |_| {
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt as _;
                        for entry in std::fs::read_dir(dir.path()).unwrap().flatten() {
                            if entry.path() != source {
                                assert_eq!(
                                    entry.metadata().unwrap().permissions().mode() & 0o077,
                                    0
                                );
                            }
                        }
                    }
                },
            )
        };
        std::fs::create_dir(&source).unwrap();
        assert!(copy().is_err() && !target.exists());
        std::fs::remove_dir(&source).unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.path(), &source).unwrap();
            assert!(copy().is_err() && !target.exists());
            std::fs::remove_file(&source).unwrap();
        }
        std::fs::write(&source, b"private").unwrap();
        copy().unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"private");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            assert_eq!(
                std::fs::metadata(&target).unwrap().permissions().mode() & 0o077,
                0
            );
        }
    }

    #[test]
    fn interrupted_or_truncated_local_copy_preserves_the_original() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source");
        let target = dir.path().join("target");
        let options = CopyOptions::queued(Arc::default()).replace(true);
        std::fs::write(&target, b"original").unwrap();
        for cancel in [true, false] {
            std::fs::write(&source, vec![7; 512 * 1024]).unwrap();
            let stop = AtomicBool::default();
            let mut done = 0;
            let result = local_copy(&source, &target, &options, &stop, &mut done, &mut |_| {
                if cancel {
                    stop.store(true, Ordering::Relaxed);
                } else {
                    std::fs::write(&source, b"").unwrap();
                }
            });
            assert!(result.is_err());
            assert!(done > 0);
            assert_eq!(std::fs::read(&target).unwrap(), b"original");
            assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
        }
    }

    #[test]
    fn local_copy_observes_live_rate_changes_and_never_clobbers_a_late_target() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source");
        let target = dir.path().join("target");
        let limit = Arc::new(AtomicU64::new(128 * 1024));
        let options = CopyOptions::queued(limit.clone());
        std::fs::write(&source, vec![3; 64 * 1024]).unwrap();
        let mut reports = Vec::new();
        let mut done = 0;
        let result = local_copy(
            &source,
            &target,
            &options,
            &AtomicBool::default(),
            &mut done,
            &mut |bytes| {
                if reports.is_empty() {
                    limit.store(0, Ordering::Relaxed);
                    std::fs::write(&target, b"other").unwrap();
                }
                reports.push(bytes);
            },
        );
        assert!(result.is_err());
        assert_eq!(reports, [16 * 1024, 64 * 1024]);
        assert_eq!(std::fs::read(target).unwrap(), b"other");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
    }
}
