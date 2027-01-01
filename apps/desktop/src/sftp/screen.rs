//! The SFTP tab (UI 5.1): two panels of equal width, the local file system
//! on the left and an empty panel on the right by default, and the transfer
//! queue at the bottom once the first transfer is added (UI 5.6).
//!
//! Copying goes from one panel into the folder the other one shows: "Copy
//! to target directory" (UI 5.4) or a drag from one panel onto the other
//! (UI 5.3). A transfer that ends lists its target folder again.

use std::path::PathBuf;

use gpui::prelude::*;
use gpui::{
    App, Context, Entity, ExternalPaths, FocusHandle, Focusable, IntoElement, SharedString,
    Subscription, Window, div,
};
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::{
    ActiveTheme as _, WindowExt as _, button::ButtonVariant, h_flex, v_flex,
};
use shellpp_core::service::dto::RecordRef;

use super::listing::Entry;
use super::open::Opened;
use super::panel::{FilePanel, PanelEvent, Side, Source, SourceChange};
use super::queue::{Place, Transfers, TransfersEvent};
use super::{DragLabel, DraggedFiles};
use crate::language::tr;
use crate::session_ui::dialog;
use crate::state::AppState;
use crate::theme::metrics;

/// The SFTP tab.
pub struct SftpScreen {
    state: Entity<AppState>,
    left: Entity<FilePanel>,
    right: Entity<FilePanel>,
    /// Keep a second connection from displacing a visible trust decision.
    expanded: Option<Side>,
    transfers: Entity<Transfers>,
    /// Remote files open in local programs (UI 5.4).
    opened: Vec<Opened>,
    watch: Option<gpui::Task<()>>,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl std::fmt::Debug for SftpScreen {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SftpScreen").finish_non_exhaustive()
    }
}

impl Focusable for SftpScreen {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl SftpScreen {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let left = cx.new(|cx| FilePanel::new(Side::Left, state.clone(), true, window, cx));
        let right = cx.new(|cx| FilePanel::new(Side::Right, state.clone(), false, window, cx));
        let transfers =
            cx.new(|cx| Transfers::new(state.clone(), [left.downgrade(), right.downgrade()], cx));
        cx.observe(&transfers, |_, _, cx| cx.notify()).detach();
        let subscriptions = vec![
            cx.subscribe_in(&left, window, |this, _, event, window, cx| {
                this.on_panel(Side::Left, event, window, cx)
            }),
            cx.subscribe_in(&right, window, |this, _, event, window, cx| {
                this.on_panel(Side::Right, event, window, cx)
            }),
            cx.subscribe(
                &transfers,
                |this, _, event: &TransfersEvent, cx| match event {
                    TransfersEvent::Finished(side) => {
                        this.panel(*side).update(cx, |panel, cx| panel.refresh(cx))
                    }
                },
            ),
        ];
        Self {
            state,
            left,
            right,
            expanded: None,
            transfers,
            opened: Vec::new(),
            watch: None,
            focus: cx.focus_handle(),
            _subscriptions: subscriptions,
        }
    }

    pub fn panel(&self, side: Side) -> &Entity<FilePanel> {
        match side {
            Side::Left => &self.left,
            Side::Right => &self.right,
        }
    }

    pub fn transfers(&self) -> &Entity<Transfers> {
        &self.transfers
    }

    pub(crate) fn shutdown(&mut self, cx: &mut Context<Self>) {
        self.watch = None;
        self._subscriptions.clear();
        self.transfers.update(cx, |queue, cx| queue.shutdown(cx));
        for panel in [&self.left, &self.right] {
            panel.update(cx, |panel, cx| panel.close(cx));
        }
    }

    fn other(side: Side) -> Side {
        match side {
            Side::Left => Side::Right,
            Side::Right => Side::Left,
        }
    }

    /// Connect → with SFTP (UI 2.4): `host` in the right panel.
    pub fn open_host(
        &mut self,
        host: RecordRef,
        title: SharedString,
        folder: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.right.update(cx, |panel, cx| {
            panel.connect_at(host, title, folder, window, cx)
        });
    }

    fn link(&self, enabled: bool, window: &mut Window, cx: &mut Context<Self>) {
        let both = [&self.left, &self.right];
        let available = enabled
            && both.iter().all(|p| {
                let p = p.read(cx);
                p.is_ready() && !p.path().is_empty() && *p.load() == super::panel::Load::Idle
            });
        if enabled && !available {
            crate::shell::show_toast(
                crate::language::tr(
                    "Open a folder in each panel first",
                    "Сначала откройте папку в каждой панели",
                ),
                window,
                cx,
            );
        }
        for panel in both {
            panel.update(cx, |p, cx| {
                p.linked = available;
                cx.notify();
            });
        }
    }

    fn change_source(
        &self,
        side: Side,
        change: SourceChange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.state.read(cx).is_unlocked() {
            return;
        }
        let panel = self.panel(side);
        let apply =
            move |panel: &mut FilePanel, window: &mut Window, cx: &mut Context<FilePanel>| {
                match change {
                    SourceChange::Close => panel.close(cx),
                    SourceChange::Local => panel.open_local(super::panel::local_start(), cx),
                    SourceChange::ChooseHost => {
                        panel.close(cx);
                        panel.open_picker(window, cx);
                    }
                }
            };
        let Some((session, jobs)) = panel
            .read(cx)
            .handle()
            .map(|handle| {
                (
                    handle.id(),
                    self.transfers.read(cx).using_session(handle.id()),
                )
            })
            .filter(|(_, jobs)| !jobs.is_empty())
        else {
            panel.update(cx, |p, cx| apply(p, window, cx));
            return;
        };
        let name = super::display_name(&panel.read(cx).title());
        let owner = cx.weak_entity();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let owner = owner.clone();
            let jobs = jobs.clone();
            alert
                .title(div().id("sftp-disconnect-confirm").test_support().truncate()
                    .child(format!("{} · {name}", tr("Disconnect panel?", "Отключить панель?"))))
                .description(tr(
                    "Disconnecting stops {n} transfers using this connection. To keep them running, cancel and switch tabs.",
                    "Отключение остановит передачи через это соединение ({n}). Чтобы продолжить их в фоне, отмените действие и переключитесь на другую вкладку.",
                ).replace("{n}", &jobs.len().to_string()))
                .show_cancel(true)
                .ok_text(tr("Stop and disconnect", "Остановить и отключить"))
                .ok_variant(ButtonVariant::Danger)
                .on_ok(move |_, window, cx| {
                    let _ = owner.update(cx, |screen, cx| {
                        let panel = screen.panel(side);
                        if !screen.state.read(cx).is_unlocked()
                            || panel.read(cx).handle().is_none_or(|h| h.id() != session)
                        {
                            return;
                        }
                        let current = screen.transfers.read(cx).using_session(session);
                        if current.iter().any(|id| !jobs.contains(id)) {
                            return;
                        }
                        screen.transfers.update(cx, |queue, cx| queue.disconnect(&current, window, cx));
                        panel.update(cx, |p, cx| apply(p, window, cx));
                    });
                    true
                })
        });
    }

    fn on_panel(
        &mut self,
        side: Side,
        event: &PanelEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            PanelEvent::Changed => cx.notify(),
            PanelEvent::ChangeSource(change) => self.change_source(side, *change, window, cx),
            PanelEvent::Link(enabled) => self.link(*enabled, window, cx),
            PanelEvent::Compare => {
                FilePanel::compare_folders([&self.left, &self.right], cx.weak_entity(), window, cx)
            }
            PanelEvent::Step(step) => {
                if !self
                    .panel(Self::other(side))
                    .update(cx, |p, cx| p.follow(step.as_deref(), cx))
                {
                    self.link(false, window, cx);
                    crate::shell::show_toast(
                        crate::language::tr(
                            "Folders differ. Linked browsing stopped.",
                            "Папки различаются. Синхронная навигация отключена.",
                        ),
                        window,
                        cx,
                    );
                }
            }
            PanelEvent::Copy(entries) => self.copy(side, entries.clone(), window, cx),
            PanelEvent::Duplicate { generation, entry } => {
                let panel = self.panel(side).read(cx);
                if self.state.read(cx).is_unlocked()
                    && panel.generation() == *generation
                    && panel.rows().contains(entry)
                    && entry.kind == super::listing::Kind::File
                    && let Some(place) = self.place(side, cx)
                {
                    self.transfers.update(cx, |queue, cx| {
                        queue.duplicate(entry.clone(), place, side, window, cx)
                    });
                }
            }
            PanelEvent::Open(entry) => self.open(side, entry.clone(), None, window, cx),
            PanelEvent::OpenWith(entry) => {
                let entry = entry.clone();
                let chosen = super::open::choose_program(cx);
                cx.spawn_in(window, async move |this, cx| {
                    if let Some(program) = chosen.await {
                        let _ = this.update_in(cx, |this, window, cx| {
                            this.open(side, entry, Some(program), window, cx)
                        });
                    }
                })
                .detach();
            }
        }
    }

    /// The folder a panel shows, as a transfer place.
    fn place(&self, side: Side, cx: &App) -> Option<Place> {
        let panel = self.panel(side).read(cx);
        if panel.path().is_empty() {
            return None;
        }
        match panel.source() {
            Source::Local => Some(Place::Local(PathBuf::from(panel.path()))),
            Source::Remote(_) => {
                // Not connected: nothing to copy to or from.
                panel.sftp()?;
                Some(Place::Remote {
                    handle: panel.handle()?.clone(),
                    dir: panel.path().to_owned(),
                })
            }
            Source::Empty => None,
        }
    }

    /// Copies `entries` of the panel at `from` into the other panel's folder.
    pub fn copy(
        &mut self,
        from: Side,
        entries: Vec<Entry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.copy_to_other(from, entries, false, window, cx);
    }

    pub(super) fn copy_to_other(
        &mut self,
        from: Side,
        entries: Vec<Entry>,
        missing_only: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let to = Self::other(from);
        let (Some(source), Some(target)) = (self.place(from, cx), self.place(to, cx)) else {
            return;
        };
        if entries.is_empty() {
            return;
        }
        self.transfers.update(cx, |transfers, cx| {
            if missing_only {
                transfers.enqueue(
                    entries,
                    source,
                    super::queue::Destination::MissingOnly(target),
                    to,
                    window,
                    cx,
                );
            } else {
                transfers.add(entries, source, target, to, window, cx);
            }
        });
        cx.notify();
    }

    /// Open (UI 5.4): in `program` (Open with…), else in "Program for Open",
    /// else in the program the system assigns. A remote file is opened as a
    /// downloaded copy that is uploaded back when it is saved.
    pub fn open(
        &mut self,
        side: Side,
        entry: Entry,
        program: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A file the system would run: only after a confirmation naming its
        // type (security.md 11.4); Open with names its own program.
        if program.is_none()
            && let Some(extension) = super::runnable_extension(&entry.name)
        {
            let screen = cx.entity().downgrade();
            let name = entry.name.clone();
            let agreed = extension.clone();
            super::open::confirm_run(&name, &extension, window, cx, move |window, cx| {
                let _ = screen.update(cx, |screen, cx| {
                    let confirmed = Some(agreed.clone());
                    screen.open_confirmed(side, entry.clone(), None, confirmed, window, cx)
                });
            });
            return;
        }
        self.open_confirmed(side, entry, program, None, window, cx);
    }

    /// Open once it is clear to run: `confirmed` is the type the user
    /// agreed to run, if any.
    fn open_confirmed(
        &mut self,
        side: Side,
        entry: Entry,
        program: Option<PathBuf>,
        confirmed: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The system picks the program (Open, not Open with): the copy's own
        // name is checked too, below.
        let check_copy = program.is_none();
        let program = program.or_else(|| super::open::open_program(self.state.read(cx)));
        let panel = self.panel(side).read(cx);
        if panel.is_local() {
            let path = entry
                .local_path
                .clone()
                .unwrap_or_else(|| PathBuf::from(panel.child_path(&entry.name)));
            super::open::launch(&path, program.as_deref(), window, cx);
            return;
        }
        let (Some(handle), Some(sftp)) = (panel.handle().cloned(), panel.sftp()) else {
            return;
        };
        let Some(root) = self.state.read(cx).tmp_dir() else {
            return;
        };
        let remote = panel.child_path(&entry.name);
        let name = entry.name.clone();
        cx.spawn_in(window, async move |this, cx| {
            let copy = super::open::download(handle.clone(), sftp.clone(), remote, root).await;
            let _ = this.update_in(cx, |this, window, cx| match copy {
                Ok(copy) => {
                    super::open::mark_downloaded(copy.local_path());
                    // The copy is named after the file a link points to: a
                    // link listed as "notes.txt" can bring "run.cmd", so the
                    // copy's own type asks too (security.md 11.4).
                    let local_name = copy
                        .local_path()
                        .file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or_default()
                        .to_owned();
                    let runnable =
                        super::copy_needs_question(&local_name, check_copy, confirmed.as_deref());
                    let opened = Opened::new(copy, handle, name);
                    let path = opened.local_path().to_path_buf();
                    this.opened.push(opened);
                    if this.watch.is_none() {
                        let screen = cx.entity().downgrade();
                        let state = this.state.clone();
                        this.watch = Some(cx.spawn_in(window, async move |_, cx| {
                            super::open::watch(
                                screen,
                                state,
                                |this: &mut Self| &mut this.opened,
                                cx,
                            )
                            .await
                        }));
                    }
                    // Locked while it downloaded: nothing runs or asks over
                    // the lock screen; Open again opens the copy.
                    if !this.state.read(cx).is_unlocked() {
                        return;
                    }
                    let open = move |window: &mut Window, cx: &mut App| {
                        super::open::launch(&path, program.as_deref(), window, cx);
                        crate::shell::show_toast(
                            crate::language::label(super::strings::OPEN_NOT_ENCRYPTED),
                            window,
                            cx,
                        );
                    };
                    match runnable {
                        None => open(window, cx),
                        Some(extension) => {
                            super::open::confirm_run(&local_name, &extension, window, cx, open)
                        }
                    }
                }
                Err(reason) => crate::shell::show_toast(
                    super::strings::failed(
                        crate::language::label(super::strings::OPEN_FAILED),
                        &reason,
                    ),
                    window,
                    cx,
                ),
            });
        })
        .detach();
    }

    /// Files dropped on the panel at `side` from the system's file manager
    /// (UI 5.3, stage 4 item 4): copied into its folder, each from its own
    /// folder.
    fn dropped_paths(
        &mut self,
        side: Side,
        paths: &ExternalPaths,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = self.place(side, cx) else {
            return;
        };
        for path in paths.paths() {
            let (Some(entry), Some(parent)) = (super::local::entry_of(path), path.parent()) else {
                continue;
            };
            let source = Place::Local(parent.to_path_buf());
            self.transfers.update(cx, |transfers, cx| {
                transfers.add(vec![entry], source, target.clone(), side, window, cx)
            });
        }
        cx.notify();
    }

    /// Files dropped on the panel at `side` from the other one.
    fn dropped(
        &mut self,
        side: Side,
        dragged: &DraggedFiles,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if dragged.side == side {
            return;
        }
        if self.panel(dragged.side).read(cx).generation() != dragged.generation {
            crate::shell::show_toast(
                crate::language::tr(
                    "The file list changed. Drag again.",
                    "Список файлов изменился. Повторите перетаскивание.",
                ),
                window,
                cx,
            );
            return;
        }
        self.copy(dragged.side, dragged.entries.to_vec(), window, cx);
    }
}

impl Render for SftpScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (drop_bg, border, background) = {
            let theme = cx.theme();
            (theme.drop_target, theme.border, theme.background)
        };
        let screen = v_flex()
            .id("sftp-screen")
            .test_support()
            .track_focus(&self.focus)
            .size_full()
            .bg(background);
        // A 960 px window at 200% leaves only 240 logical px per panel.
        // Give a trust prompt the entire tab, without closing either side
        // or interrupting transfers. Resume the split after the answer.
        let viewport = window.viewport_size();
        let compact = viewport.width
            < metrics::to_px(dialog::CARD_WIDTH * 2. + metrics::SPACE_4 * 4., cx)
            || viewport.height <= metrics::scaled(400., cx);
        self.expanded = if compact {
            [self.expanded, Some(Side::Left), Some(Side::Right)]
                .into_iter()
                .flatten()
                .find(|side| self.panel(*side).read(cx).checking_host_key())
        } else {
            None
        };
        if let Some(side) = self.expanded {
            return screen.child(self.panel(side).clone());
        }
        let side_of = |side: Side, panel: &Entity<FilePanel>, cx: &mut Context<Self>| {
            div()
                .id(SharedString::from(match side {
                    Side::Left => "sftp-left",
                    Side::Right => "sftp-right",
                }))
                .test_support()
                .flex_1()
                .min_w_0()
                .h_full()
                .drag_over::<DraggedFiles>(move |style, dragged, _, _| {
                    if dragged.side == side {
                        style
                    } else {
                        style.bg(drop_bg)
                    }
                })
                .on_drop(
                    cx.listener(move |this, dragged: &DraggedFiles, window, cx| {
                        this.dropped(side, dragged, window, cx)
                    }),
                )
                .drag_over::<ExternalPaths>(move |style, _, _, _| style.bg(drop_bg))
                .on_drop(cx.listener(move |this, paths: &ExternalPaths, window, cx| {
                    this.dropped_paths(side, paths, window, cx)
                }))
                .child(panel.clone())
        };
        let panels = h_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .items_stretch()
            .child(side_of(Side::Left, &self.left.clone(), cx))
            .child(div().w(gpui::px(1.)).h_full().bg(border))
            .child(side_of(Side::Right, &self.right.clone(), cx));
        let _ = DragLabel::default();
        screen
            .child(panels)
            .when(!self.transfers.read(cx).is_empty(), |this| {
                this.child(self.transfers.clone())
            })
    }
}
