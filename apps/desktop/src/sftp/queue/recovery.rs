//! The dispatcher owns recoverable queue entries across all windows.
//! A tab leases a row only while it can drive the transfer on its channel.
//! Dropping the tab interrupts the worker. No reconnect is scheduled.
use super::*;
use gpui::{EntityId, Global, WeakEntity};
use serde::{Deserialize, Serialize};
use shellpp_core::service::dto::RecordRef;
use uuid::Uuid;

const KEY: &str = "sftp_recovery_v1";
const RETENTION: u64 = 7 * 86400;
const MAX_BYTES: usize = 64 * 1024;

fn now() -> u64 {
    std::time::UNIX_EPOCH
        .elapsed()
        .unwrap_or_default()
        .as_secs()
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Peer {
    host: RecordRef,
    address: String,
    port: u16,
    username: String,
    fingerprint: String,
}

impl Peer {
    fn connected(handle: &SessionHandle, sftp: &Arc<Sftp>) -> Option<Self> {
        let view = handle.view();
        // Pin the channel too. A reconnect between the two reads may
        // change the username, address or presented key.
        if !Arc::ptr_eq(sftp, &handle.sftp()?) {
            return None;
        }
        Some(Self {
            host: view.host?,
            address: view.address?,
            port: view.port?,
            username: view.username?,
            fingerprint: sftp.server_fingerprint()?,
        })
    }

    fn available(&self, state: &AppState) -> bool {
        state.is_unlocked()
            && state.vault_id() == Some(self.host.vault_id)
            && state.host(self.host.record_id).is_some_and(|host| {
                host.vault_id == self.host.vault_id
                    && host.address == self.address
                    && host.port.unwrap_or(22) == self.port
            })
    }
}

/// No content, credentials, progress estimates or conflict decisions.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Ticket {
    id: Uuid,
    created: u64,
    peer: Peer,
    upload: bool,
    folder: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    missing_only: bool,
    local: PathBuf,
    remote: String,
    name: String,
    pub(super) target: String,
    size: u64,
    modified: Option<u64>,
    pub(super) identity: Option<[u8; 32]>,
}

impl Ticket {
    pub(super) fn for_job(job: &Job) -> Option<Self> {
        let (upload, local, handle, remote) = match (&job.from, &job.to) {
            (Place::Local(local), Place::Remote { handle, dir }) => (true, local, handle, dir),
            (Place::Remote { handle, dir }, Place::Local(local)) => (false, local, handle, dir),
            _ => return None,
        };
        let row = Self {
            id: Uuid::from_u128(job.options.scratch_id()?),
            created: now(),
            peer: Peer::connected(handle, &handle.sftp()?)?,
            upload,
            folder: job.entry.is_folder_like(),
            missing_only: job.missing_only,
            local: local.clone(),
            remote: remote.clone(),
            name: job.entry.name.clone(),
            target: job.name.clone(),
            size: job.entry.size,
            modified: job.entry.modified,
            identity: None,
        };
        row.valid(row.created).then_some(row)
    }

    fn valid(&self, time: u64) -> bool {
        time.checked_sub(self.created)
            .is_some_and(|age| age < RETENTION)
            && self.local.is_absolute()
            && !(self.missing_only && self.folder)
            && self.local.to_str().is_some()
            && self.remote.starts_with('/')
            && !self.remote.contains('\0')
            && panel::valid_name(&self.name)
            && panel::valid_name(&self.target)
            && !self.peer.fingerprint.is_empty()
            && (!cfg!(windows)
                || shellpp_ssh::local_names::windows_safe_name(if self.upload {
                    &self.name
                } else {
                    &self.target
                })
                .is_none())
    }

    pub(super) fn matches(
        &self,
        state: &AppState,
        handle: &SessionHandle,
        source: &Spot,
        target: &Spot,
    ) -> bool {
        let remote = if self.upload { target } else { source };
        let Spot::Remote(sftp, _) = remote else {
            return false;
        };
        self.peer.available(state) && Peer::connected(handle, sftp).as_ref() == Some(&self.peer)
    }

    pub(super) fn prepare(&mut self, size: u64, modified: Option<u64>, hash: [u8; 32]) {
        self.size = size;
        self.modified = modified;
        self.identity = Some(hash);
    }

    fn places(&self, handle: SessionHandle) -> (Place, Place) {
        let local = Place::Local(self.local.clone());
        let remote = Place::Remote {
            handle,
            dir: self.remote.clone(),
        };
        if self.upload {
            (local, remote)
        } else {
            (remote, local)
        }
    }
}

#[derive(Clone)]
pub(super) struct Row {
    ticket: Ticket,
    owner: Option<EntityId>,
    error: Option<String>,
}

#[derive(Default)]
struct Registry(HashMap<EntityId, WeakEntity<Dispatcher>>);
impl Global for Registry {}

#[derive(Default)]
pub(super) struct Dispatcher {
    rows: Vec<Row>,
    pub(super) failed: bool,
}

impl Dispatcher {
    // Measure the actual serialized format, reserving the largest possible
    // SHA-256 array for each file still waiting for its initial read.
    fn fits(rows: &[Row]) -> bool {
        let tickets = rows
            .iter()
            .map(|row| {
                let mut ticket = row.ticket.clone();
                if !ticket.folder && ticket.identity.is_none() {
                    ticket.identity = Some([255; 32]);
                }
                ticket
            })
            .collect::<Vec<_>>();
        serde_json::to_vec(&tickets).is_ok_and(|bytes| bytes.len() <= MAX_BYTES)
    }

    pub(super) fn shared(state: &Entity<AppState>, cx: &mut App) -> Entity<Self> {
        let id = state.entity_id();
        if let Some(manager) = cx
            .default_global::<Registry>()
            .0
            .get(&id)
            .and_then(WeakEntity::upgrade)
        {
            return manager;
        }
        let manager = cx.new(|cx| {
            let mut queue = Self::default();
            queue.load(state.read(cx));
            cx.subscribe(state, |queue: &mut Self, state, event, cx| {
                if matches!(event, AppStateEvent::LockChanged(_)) {
                    queue.load(state.read(cx));
                    cx.notify();
                } else if matches!(event, AppStateEvent::RecordsChanged) {
                    cx.notify();
                }
            })
            .detach();
            queue
        });
        cx.default_global::<Registry>()
            .0
            .insert(id, manager.downgrade());
        manager
    }

    fn load(&mut self, state: &AppState) {
        self.rows.clear();
        self.failed = false;
        if !state.is_unlocked() {
            return;
        }
        let Some(core) = state.core() else {
            return;
        };
        let Ok(value) = core.device_preference(KEY) else {
            self.failed = true;
            return;
        };
        let Some(value) = value else {
            return;
        };
        let Ok(tickets) = serde_json::from_value::<Vec<Ticket>>(value) else {
            self.failed = true;
            return;
        };
        let mut ids = HashSet::new();
        let time = now();
        let count = tickets.len();
        self.rows = tickets
            .into_iter()
            .filter(|t| t.valid(time) && ids.insert(t.id))
            .map(|ticket| Row {
                ticket,
                owner: None,
                error: None,
            })
            .collect();
        if self.rows.len() != count {
            self.failed = !Self::write(state, &self.rows);
        }
    }

    fn write(state: &AppState, rows: &[Row]) -> bool {
        let Some(core) = state.core() else {
            return false;
        };
        let value = if rows.is_empty() {
            serde_json::Value::Null
        } else {
            let tickets: Vec<_> = rows.iter().map(|r| &r.ticket).collect();
            let Ok(value) = serde_json::to_value(tickets) else {
                return false;
            };
            value
        };
        core.save_device_preference(KEY, value).is_ok()
    }

    /// Commit before dispatch. Lack of space must not silently evict any
    /// previous operation or let an unjournalled worker begin writing.
    fn commit(&mut self, state: &Entity<AppState>, rows: Vec<Row>, cx: &mut Context<Self>) -> bool {
        if self.failed
            || (rows.len() >= self.rows.len() && !Self::fits(&rows))
            || !Self::write(state.read(cx), &rows)
        {
            return false;
        }
        self.rows = rows;
        cx.notify();
        true
    }

    pub(super) fn register(
        &mut self,
        state: &Entity<AppState>,
        owner: EntityId,
        jobs: &[Ticket],
        cx: &mut Context<Self>,
    ) -> bool {
        let mut rows = self.rows.clone();
        let time = now();
        rows.retain(|row| row.owner.is_some() || row.ticket.valid(time));
        rows.extend(jobs.iter().cloned().map(|ticket| Row {
            ticket,
            owner: Some(owner),
            error: None,
        }));
        self.commit(state, rows, cx)
    }

    pub(super) fn prepared(
        &mut self,
        state: &Entity<AppState>,
        ticket: &Ticket,
        owner: EntityId,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut rows = self.rows.clone();
        let Some(row) = rows
            .iter_mut()
            .find(|r| r.ticket.id == ticket.id && r.owner == Some(owner))
        else {
            return false;
        };
        row.ticket = ticket.clone();
        self.commit(state, rows, cx)
    }

    pub(super) fn other_rows(&self, owner: EntityId) -> Vec<Row> {
        self.rows
            .iter()
            .filter(|r| r.owner != Some(owner))
            .cloned()
            .collect()
    }

    pub(super) fn detach(&mut self, owner: EntityId, cx: &mut Context<Self>) {
        for row in &mut self.rows {
            if row.owner == Some(owner) {
                row.owner = None;
            }
        }
        cx.notify();
    }

    pub(super) fn sync(
        &mut self,
        state: &Entity<AppState>,
        owner: EntityId,
        stopped: &[(Ticket, Option<String>)],
        cx: &mut Context<Self>,
    ) -> bool {
        let mut rows = self.rows.clone();
        rows.retain_mut(|row| {
            if row.owner == Some(owner)
                && let Some((_, error)) = stopped.iter().find(|(t, _)| t.id == row.ticket.id)
            {
                if error.is_none() {
                    return false;
                }
                row.owner = None;
                row.error.clone_from(error);
            }
            true
        });
        if rows.len() == self.rows.len() {
            self.rows = rows;
            cx.notify();
            return true;
        }
        self.commit(state, rows, cx)
    }
}

pub(super) fn failure() -> &'static str {
    tr(
        "Could not save the transfer queue. Check space or remove interrupted rows.",
        "Не удалось сохранить очередь. Проверьте место или удалите прерванные передачи.",
    )
}
pub(super) fn warning(window: &mut Window, cx: &mut App) {
    crate::shell::show_toast(failure(), window, cx);
}

pub(super) async fn prepare(
    source: &Spot,
    expected: Option<(u64, Option<u64>)>,
    identity: Option<[u8; 32]>,
    options: &CopyOptions,
    changed: &str,
) -> Outcome {
    use shellpp_ssh::transfer::{local_identity, remote_identity};
    let Some(stamp) = existing(source).await else {
        return Outcome::Failed(changed.to_owned());
    };
    if expected.is_some_and(|e| e != stamp) {
        return Outcome::Failed(changed.to_owned());
    }
    let hash = match source {
        Spot::Local(path) => {
            if !tokio::fs::symlink_metadata(path)
                .await
                .is_ok_and(|m| m.is_file())
            {
                return Outcome::Failed(changed.to_owned());
            }
            local_identity(path, stamp.0, options).await
        }
        Spot::Remote(sftp, path) => {
            if !sftp
                .stat(path)
                .await
                .is_ok_and(|m| m.kind == shellpp_ssh::sftp::EntryKind::File)
            {
                return Outcome::Failed(changed.to_owned());
            }
            remote_identity(sftp, path, stamp.0, options).await
        }
    };
    match hash {
        Err(e) => Outcome::Failed(reason(e)),
        Ok(hash) if identity.is_none_or(|h| h == hash) && existing(source).await == Some(stamp) => {
            Outcome::Prepared(stamp.0, stamp.1, hash)
        }
        _ => Outcome::Failed(changed.to_owned()),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Continue,
    Restart,
    Copy,
}

impl Transfers {
    pub(crate) fn interrupted_count(&self) -> usize {
        self.shared.iter().filter(|row| row.owner.is_none()).count()
    }

    pub(super) fn interrupt(&mut self, cx: &mut Context<Self>) {
        let ids = self
            .jobs
            .iter()
            .filter_map(|(id, job)| job.ticket.as_ref().map(|_| *id))
            .collect::<Vec<_>>();
        for id in ids {
            self.stop(id);
            self.queue.cancel(id);
            self.queue.remove_stopped(id);
            self.jobs.remove(&id);
            if self.asking == Some(id) {
                self.asking = None;
            }
        }
        self.shared.clear();
        cx.notify();
    }

    pub(super) fn update_dispatcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut stopped = Vec::new();
        let mut transferred = Vec::new();
        for row in self.queue.transfers() {
            if let Some(ticket) = self.jobs.get(&row.id).and_then(|job| job.ticket.clone()) {
                if let State::Failed(reason) = &row.state {
                    stopped.push((ticket, Some(reason.clone())));
                    transferred.push(row.id);
                } else if !row.state.is_open() {
                    stopped.push((ticket, None));
                }
            }
        }
        if stopped.is_empty() {
            return;
        }
        let owner = cx.entity_id();
        if !self
            .dispatcher
            .update(cx, |m, cx| m.sync(&self.state, owner, &stopped, cx))
        {
            warning(window, cx);
            return;
        }
        for id in transferred {
            self.queue.remove_stopped(id);
            self.jobs.remove(&id);
        }
        for row in self
            .queue
            .transfers()
            .iter()
            .filter(|row| !row.state.is_open())
        {
            if let Some(job) = self.jobs.get_mut(&row.id) {
                job.ticket = None;
            }
        }
    }

    fn remove_row(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        if !self.state.read(cx).is_unlocked() {
            return;
        }
        if !self.dispatcher.update(cx, |m, cx| {
            let mut rows = m.rows.clone();
            rows.retain(|row| row.ticket.id != id || row.owner.is_some());
            m.commit(&self.state, rows, cx)
        }) {
            warning(window, cx);
        }
    }

    fn open_peer(&self, ticket: &Ticket, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.state.read(cx);
        if !ticket.peer.available(state) {
            return;
        }
        let host = ticket.peer.host;
        let Some(record) = state.host(host.record_id) else {
            return;
        };
        let title: SharedString = record.title().to_owned().into();
        let empty = self
            .panels
            .iter()
            .rev()
            .filter_map(WeakEntity::upgrade)
            .find(|panel| matches!(panel.read(cx).source(), panel::Source::Empty));
        let Some(panel) = empty else {
            crate::shell::show_toast(
                tr(
                    "Close one file panel before connecting.",
                    "Перед подключением закройте одну файловую панель.",
                ),
                window,
                cx,
            );
            return;
        };
        panel.update(cx, |p, cx| p.connect(host, title, window, cx));
    }

    fn recover(
        &mut self,
        original: &Ticket,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !original.valid(now()) || !original.peer.available(self.state.read(cx)) {
            return;
        }
        let mut session = None;
        for (i, panel) in self.panels.iter().enumerate() {
            if let Some(panel) = panel.upgrade()
                && let Some(handle) = panel.read(cx).handle()
                && let Some(sftp) = handle.sftp()
                && Peer::connected(handle, &sftp).as_ref() == Some(&original.peer)
            {
                session = Some((handle.clone(), i == 0));
                break;
            }
        }
        let Some((handle, remote_left)) = session else {
            crate::shell::show_toast(
                tr(
                    "Connect to the original host with the same account and key first.",
                    "Подключитесь к исходному хосту с той же учётной записью и ключом.",
                ),
                window,
                cx,
            );
            return;
        };
        let mut ticket = original.clone();
        let resume = action == Action::Continue;
        if !resume {
            ticket.id = Uuid::new_v4();
            ticket.created = now();
            ticket.identity = None;
        }
        let owner = cx.entity_id();
        let claimed = self.dispatcher.update(cx, |m, cx| {
            let mut rows = m.rows.clone();
            let Some(row) = rows
                .iter_mut()
                .find(|row| row.owner.is_none() && row.ticket == *original)
            else {
                return false;
            };
            *row = Row {
                ticket: ticket.clone(),
                owner: Some(owner),
                error: None,
            };
            m.commit(&self.state, rows, cx)
        });
        if !claimed {
            warning(window, cx);
            return;
        }
        let (from, to) = ticket.places(handle);
        let id = self.queue.add(
            &ticket.name,
            direction(&from, &to),
            (!ticket.folder).then_some(ticket.size),
        );
        // No "apply to all" or automatic overwrite from a previous operation.
        self.queue.pause(id);
        self.queue.resume(id);
        let entry = Entry {
            name: ticket.name.clone(),
            size: ticket.size,
            modified: ticket.modified,
            kind: if ticket.folder {
                listing::Kind::Folder
            } else {
                listing::Kind::File
            },
            permissions: None,
            local_path: None,
            hidden: false,
        };
        self.jobs.insert(
            id,
            Job {
                missing_only: ticket.missing_only,
                original_channels: None,
                destination_channel: None,
                route: format!("{} → {}", from.location(), to.location()),
                options: {
                    let options = CopyOptions::recover(self.bandwidth.clone(), ticket.id.as_u128());
                    if ticket.missing_only {
                        options.duplicate_file()
                    } else {
                        options
                    }
                },
                name: ticket.target.clone(),
                entry,
                from,
                to,
                to_side: if ticket.upload == remote_left {
                    Side::Left
                } else {
                    Side::Right
                },
                choice: (action == Action::Copy).then_some(ConflictChoice::Rename),
                resume,
                checked: false,
                fresh: !resume,
                named: false,
                skipped: Vec::new(),
                existing: None,
                ticket: Some(ticket),
            },
        );
        self.pump(window, cx);
        cx.notify();
    }

    fn confirm(&self, ticket: &Ticket, window: &mut Window, cx: &mut Context<Self>) {
        if !ticket.peer.available(self.state.read(cx)) || !ticket.valid(now()) {
            return;
        }
        let ticket = ticket.clone();
        let transfer = cx.weak_entity();
        let local = ticket.local.join(if ticket.upload {
            &ticket.name
        } else {
            &ticket.target
        });
        let remote = shellpp_ssh::sftp::join(
            &ticket.remote,
            if ticket.upload {
                &ticket.target
            } else {
                &ticket.name
            },
        );
        let peer = &ticket.peer;
        let path = format!(
            "{}@{}:{} {}",
            peer.username, peer.address, peer.port, remote
        );
        let local = local.to_string_lossy();
        let route = if ticket.upload {
            format!("{local} → {path}")
        } else {
            format!("{path} → {local}")
        };
        let backup = (ticket.upload && !ticket.missing_only).then(|| {
            let pattern = CopyOptions::backup_pattern(ticket.id.as_u128(), ticket.folder);
            format!(
                "{} {pattern}",
                tr(
                    "If replacement was interrupted, check beside the target for",
                    "Если замена прервалась, проверьте резервную копию рядом с файлом назначения",
                )
            )
        });
        window.open_dialog(cx, move |dialog, _, cx| {
            let button = |action, id: &'static str, text: &'static str| {
                let transfer = transfer.clone();
                let ticket = ticket.clone();
                ControlButton::new(id, if action == Action::Continue {ControlKind::Accent} else {ControlKind::Neutral})
                    .label(text)
                    .on_click(move |_: &ClickEvent, window, cx| {
                        window.close_dialog(cx);
                        let _ = transfer.update(cx, |this, cx| this.recover(&ticket, action, window, cx));
                    })
            };
            dialog.w(metrics::scaled(560., cx))
                .title(tr("Resume transfer?", "Продолжить передачу?"))
                .child(v_flex().gap(metrics::SPACE_2)
                    .child(super::super::display_name(&route))
                    .when_some(backup.clone(), |view, backup| view.child(backup))
                    .child(tr("Continue verifies existing bytes. Starting over leaves the previous partial file on disk.", "Продолжение сверяет полученные данные. При новом запуске неполный файл останется на диске.")))
                .footer(h_flex().gap(metrics::SPACE_2)
                    .child(ControlButton::new("sftp-recovery-cancel", ControlKind::Ghost)
                        .label(tr("Cancel", "Отмена")).on_click(|_, window, cx| window.close_dialog(cx)))
                    .child(button(Action::Copy, "sftp-recovery-copy", tr("New name", "Новое имя")))
                    .child(button(Action::Restart, "sftp-recovery-restart", tr("Start over", "Заново")))
                    .child(button(Action::Continue, "sftp-recovery-resume", tr("Continue", "Продолжить"))))
        });
    }
}

impl Row {
    pub(super) fn render(&self, state: &AppState, cx: &Context<Transfers>) -> gpui::AnyElement {
        let ticket = &self.ticket;
        let id = ticket.id;

        let ready = ticket.valid(now()) && ticket.peer.available(state);
        let host = ticket.peer.address.clone();
        let text = if !ready {
            tr(
                "Host changed, removed or entry expired",
                "Хост изменён, удалён или запись устарела",
            )
        } else if self.owner.is_some() {
            tr("In another tab", "В другой вкладке")
        } else {
            tr("Interrupted", "Прервано")
        };
        let message = match &self.error {
            Some(error) => format!("{text} · {}", super::super::display_name(error)),
            None => text.to_owned(),
        };
        let open = ticket.clone();
        let confirm = ticket.clone();
        let icon = if ticket.upload {
            Lucide::Upload
        } else {
            Lucide::Download
        };
        h_flex()
            .id(SharedString::from(format!("sftp-recovery-{id}")))
            .test_support()
            .w_full()
            .h(crate::theme::list_height(ROW_HEIGHT, cx))
            .px(metrics::SPACE_3)
            .gap(metrics::SPACE_2)
            .child(Icon::new(icon).size(ICON_SIZE))
            .child(
                div()
                    .flex_1()
                    .truncate()
                    .child(super::super::display_name(&ticket.name)),
            )
            .child(
                div()
                    .flex_1()
                    .truncate()
                    .text_size(metrics::FONT_SIZE_CAPTION)
                    .id(SharedString::from(format!("sftp-recovery-status-{id}")))
                    .tooltip({
                        let message = message.clone();
                        move |w, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(message.clone()).build(w, cx)
                        }
                    })
                    .child(message),
            )
            .child(
                div()
                    .max_w(metrics::rpx(180.))
                    .truncate()
                    .child(super::super::display_name(&host)),
            )
            .child(
                ControlButton::new(
                    SharedString::from(format!("sftp-recovery-host-{id}")),
                    ControlKind::Ghost,
                )
                .label(tr("Connect", "Подключить"))
                .height(metrics::rpx(28.))
                .disabled(!ready)
                .on_click(cx.listener(move |this, _, w, cx| this.open_peer(&open, w, cx))),
            )
            .when(self.owner.is_none(), |row| {
                row.child(
                    ControlButton::new(
                        SharedString::from(format!("sftp-recovery-review-{id}")),
                        ControlKind::Neutral,
                    )
                    .label(tr("Resume…", "Продолжить…"))
                    .height(metrics::rpx(28.))
                    .disabled(!ready)
                    .on_click(cx.listener(move |this, _, w, cx| this.confirm(&confirm, w, cx))),
                )
                .child(
                    ControlButton::new(
                        SharedString::from(format!("sftp-recovery-remove-{id}")),
                        ControlKind::Ghost,
                    )
                    .icon(Lucide::X)
                    .height(metrics::rpx(28.))
                    .tooltip(tr("Forget transfer", "Удалить из очереди"))
                    .on_click(cx.listener(move |this, _, w, cx| this.remove_row(id, w, cx))),
                )
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    fn ticket(host: RecordRef) -> Ticket {
        Ticket {
            id: Uuid::new_v4(),
            created: now(),
            peer: Peer {
                host,
                address: "example.test".into(),
                port: 22,
                username: "test".into(),
                fingerprint: "SHA256:fixture".into(),
            },
            upload: true,
            folder: false,
            missing_only: false,
            local: std::env::temp_dir(),
            remote: "/tmp".into(),
            name: "file.bin".into(),
            target: "copy.bin".into(),
            size: 77,
            modified: Some(11),
            identity: Some([9; 32]),
        }
    }

    #[test]
    fn a_recovered_comparison_retains_its_no_replace_rule() {
        let mut row = ticket(RecordRef {
            vault_id: Uuid::new_v4(),
            record_id: Uuid::new_v4(),
        });
        let legacy = serde_json::to_value(&row).unwrap();
        assert!(legacy.get("missing_only").is_none());
        assert!(
            !serde_json::from_value::<Ticket>(legacy)
                .unwrap()
                .missing_only
        );
        row.missing_only = true;
        let bytes = serde_json::to_vec(&row).unwrap();
        let mut saved: Ticket = serde_json::from_slice(&bytes).unwrap();
        assert!(saved.missing_only && saved.valid(now()));
        saved.folder = true;
        assert!(!saved.valid(now()));
    }

    #[gpui_kit::test]
    fn recovery_is_shared_expires_and_never_restores_a_running_lease(cx: &mut TestAppContext) {
        use crate::testing::TestProfile;
        let profile = TestProfile::new();
        let state = cx.new(|cx| AppState::new(profile.into_unlocked(), cx));
        let host = state.update(cx, |state, cx| {
            let data = serde_json::json!({"address":"example.test"});
            state
                .save_host(None, data.as_object().unwrap().clone(), cx)
                .unwrap()
        });
        let ticket = ticket(RecordRef {
            vault_id: host.vault_id,
            record_id: host.record_id,
        });
        let id = state.entity_id();
        let manager = cx.update(|cx| Dispatcher::shared(&state, cx));
        let other = cx.update(|cx| Dispatcher::shared(&state, cx));
        assert_eq!(manager.entity_id(), other.entity_id());
        manager.update(cx, |m, cx| {
            assert!(ticket.peer.available(state.read(cx)));
            let mut wrong_host = ticket.peer.clone();
            wrong_host.host.record_id = Uuid::new_v4();
            assert!(!wrong_host.available(state.read(cx)));
            assert!(m.register(&state, id, std::slice::from_ref(&ticket), cx));
            assert!(m.other_rows(id).is_empty());
            let mut pending = ticket.clone();
            pending.id = Uuid::new_v4();
            pending.identity = None;
            let used = serde_json::to_vec(&[&ticket, &pending]).unwrap().len();
            pending.remote.push_str(&"x".repeat(MAX_BYTES - used));
            assert_eq!(
                serde_json::to_vec(&[&ticket, &pending]).unwrap().len(),
                MAX_BYTES
            );
            assert!(!m.register(&state, id, &[pending], cx));
            let mut oversized = ticket.clone();
            oversized.remote = format!("/{}", "x".repeat(65536));
            assert!(!m.register(&state, id, &[oversized], cx));
            assert_eq!(m.rows.len(), 1);
            // Stopping a worker after the publication boundary hands the
            // lease back with a warning and keeps the durable backup ID.
            let warning = Transfers::unconfirmed().to_owned();
            assert!(m.sync(&state, id, &[(ticket.clone(), Some(warning.clone()))], cx));
            assert!(m.rows[0].owner.is_none());
            assert_eq!(m.rows[0].error.as_ref(), Some(&warning));
            let mut reloaded = Dispatcher::default();
            reloaded.load(state.read(cx));
            assert_eq!(reloaded.other_rows(id).len(), 1);
            assert!(reloaded.rows[0].owner.is_none());
            assert!(reloaded.rows[0].ticket == ticket);
            let mut expired = ticket.clone();
            expired.id = Uuid::new_v4();
            expired.created -= RETENTION;
            assert!(m.register(&state, id, &[expired], cx));
            reloaded.load(state.read(cx));
            assert_eq!(reloaded.rows.len(), 1);
            state.update(cx, |state, cx| {
                state.delete_records(vec![host.record_id], cx).unwrap()
            });
            assert!(!ticket.peer.available(state.read(cx)));
            m.detach(id, cx);
            assert!(m.rows.iter().all(|r| r.owner.is_none()));
            assert!(m.commit(&state, Vec::new(), cx));
            assert!(
                state
                    .read(cx)
                    .core()
                    .unwrap()
                    .device_preference(KEY)
                    .unwrap()
                    .is_none()
            );
        });
    }

    #[test]
    fn altered_bytes_past_the_partial_with_same_length_fail_identity_check() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("source");
        std::fs::write(&path, b"abc123").unwrap();
        let source = Spot::Local(path.clone());
        let options = CopyOptions::queued(Arc::default());
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let Outcome::Prepared(size, _, identity) =
                prepare(&source, None, None, &options, "changed").await
            else {
                panic!("preparation failed");
            };
            assert_eq!(size, 6);
            std::fs::write(path, b"abc124").unwrap();
            assert!(matches!(
                prepare(&source, None, Some(identity), &options, "changed").await,
                Outcome::Failed(_)
            ));
        });
    }
}
