//! Terminal menus act on the pane that raised the menu, only while that
//! pane remains active. A stale menu must not control a different session.
use super::{
    App, Context, PaneTarget, Phase, SessionKind, SessionRequest, Shell, TopTab, Window, shell_for,
    tab_menu::TabCommand,
};
use crate::{
    language::tr,
    terminal::view::actions::{Action, Availability, Preferences},
    theme::metrics,
};
use gpui::{EntityId, ParentElement as _, Styled as _};
use gpui_kit::component::{WindowExt as _, v_flex};

/// Standalone terminal test windows have no shell or vault.
#[cfg(test)]
pub(crate) struct TestTerminalAccess(pub bool);
#[cfg(test)]
impl gpui::Global for TestTerminalAccess {}

impl Shell {
    /// Switch to an existing pane only. Selecting another session in the
    /// monitor never starts a new login or opts it into remote reads.
    pub(crate) fn visit_monitor_session(&mut self, pane: EntityId, cx: &mut Context<Self>) {
        if self.state.read(cx).is_unlocked() {
            self.show_pane_of(pane, cx);
        }
    }

    pub(crate) fn terminal_unlocked(window: &Window, cx: &App) -> bool {
        #[cfg(test)]
        if let Some(access) = cx.try_global::<TestTerminalAccess>() {
            return access.0;
        }
        shell_for(window, cx).is_some_and(|shell| shell.read(cx).state.read(cx).is_unlocked())
    }
    pub(crate) fn load_terminal_preferences(window: &Window, cx: &App) -> Option<Preferences> {
        let shell = shell_for(window, cx)?;
        let state = shell.read(cx).state.read(cx);
        let value = state.core()?.device_preference("terminal_actions").ok()??;
        serde_json::from_value(value).ok()
    }

    pub(crate) fn save_terminal_preferences(
        settings: Preferences,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(shell) = shell_for(window, cx) else {
            return;
        };
        let saved = shell.read(cx).state.read(cx).core().is_some_and(|core| {
            core.save_device_preference("terminal_actions", serde_json::json!(settings))
                .is_ok()
        });
        if !saved {
            super::show_toast(
                tr(
                    "Could not save terminal preferences",
                    "Не удалось сохранить настройки терминала",
                )
                .to_owned(),
                window,
                cx,
            );
        }
    }

    pub(crate) fn terminal_actions(&self, source: EntityId, cx: &App) -> Availability {
        let mut actions = Availability::default();
        let TopTab::Session(id) = self.top_tab else {
            return actions;
        };
        let Some(group) = self.group(id) else {
            return actions;
        };
        let group = group.read(cx);
        let Some(pane) = group.active_session() else {
            return actions;
        };
        let pane = pane.read(cx);
        if !self.state.read(cx).is_unlocked()
            || pane.terminal().is_none_or(|t| t.entity_id() != source)
        {
            return actions;
        }
        let facts = self.tab_facts(id, cx);
        actions.active = true;
        actions.live_ssh = matches!(pane.phase(), Phase::Running) && pane.request().is_ssh();
        actions.monitoring = pane.monitoring_linux();
        actions.reconnect = matches!(pane.phase(), Phase::Dropped(_) | Phase::Ended(_));
        actions.duplicate = facts.can_duplicate;
        actions.split = facts.can_split_right;
        actions.input_locked = pane.is_input_locked(cx);
        actions.saved_host = group
            .active_target(cx)
            .and_then(|target| target.ssh_host())
            .is_some();
        actions.sftp_here = actions.saved_host
            && matches!(pane.phase(), Phase::Running)
            && pane
                .terminal()
                .is_some_and(|t| t.read(cx).handle().remote_directory().is_some());
        actions
    }

    pub(crate) fn terminal_action(
        &mut self,
        source: EntityId,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let TopTab::Session(id) = self.top_tab else {
            return;
        };
        let flags = self.terminal_actions(source, cx);
        if !flags.active {
            return;
        }
        let Some(group) = self.group(id).cloned() else {
            return;
        };
        let Some(pane) = group.read(cx).active_session().cloned() else {
            return;
        };
        match action {
            Action::Search => self.find_in_terminal(window, cx),
            Action::LockInput | Action::UnlockInput if flags.live_ssh => {
                let locked = action == Action::LockInput;
                if locked && group.read(cx).broadcasting() {
                    if self.broadcast_tabs.contains(&id) {
                        self.stop_broadcast(cx);
                    } else {
                        group.update(cx, |g, cx| g.set_broadcast(false, cx));
                    }
                }
                pane.update(cx, |p, cx| p.set_input_locked(locked, cx));
                cx.notify();
            }
            Action::Tmux if flags.saved_host => {
                if let Some(target) = group
                    .read(cx)
                    .active_target(cx)
                    .and_then(|target| target.ssh_host())
                {
                    super::tmux::open(
                        source,
                        target,
                        pane.read(cx).info().title().clone(),
                        window,
                        cx,
                    );
                }
            }
            Action::Reconnect if flags.reconnect => pane.update(cx, |pane, cx| pane.reconnect(cx)),
            Action::Duplicate if flags.duplicate => {
                self.run_tab_command(id, TabCommand::Duplicate, window, cx)
            }
            Action::Split if flags.split => {
                self.run_tab_command(id, TabCommand::SplitVertically, window, cx)
            }
            Action::SftpSetup if flags.live_ssh && flags.saved_host => {
                window.open_alert_dialog(cx, |dialog, _, _| {
                    dialog.title(tr("Open the terminal folder in SFTP", "Папка терминала в SFTP"))
                        .description(tr(
                            "The shell hasn't reported its folder via OSC 7. For Bash 5.1 or later, copy the script, review it and paste it at the remote shell prompt. It runs until you exit Bash. Shell++ does not run it for you.",
                            "Оболочка пока не сообщила папку через OSC 7. Для Bash 5.1 и новее скопируйте скрипт, проверьте его и вставьте в командную строку на сервере. Настройка действует до выхода из Bash. Shell++ сам скрипт не запускает.",
                        ))
                        .show_cancel(true)
                        .ok_text(tr("Copy Bash script", "Скопировать скрипт Bash"))
                        .on_ok(|_, _, cx| {
                            let script = include_str!("../../../../scripts/shellpp-osc7.bash");
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(script.trim_end().to_owned()));
                            true
                        })
                });
            }
            Action::Sftp | Action::SftpHere if flags.saved_host => {
                let folder = if action == Action::SftpHere {
                    if !flags.sftp_here {
                        return;
                    }
                    let Some(path) = pane
                        .read(cx)
                        .terminal()
                        .and_then(|t| t.read(cx).handle().remote_directory())
                    else {
                        return;
                    };
                    Some(path)
                } else {
                    None
                };
                if let Some(record_id) = group
                    .read(cx)
                    .active_target(cx)
                    .and_then(|target| target.host_id())
                    && let Some(host) = self.state.read(cx).host(record_id)
                {
                    let request = SessionRequest::new(SessionKind::Sftp)
                        .host(record_id)
                        .title(host.title().to_owned());
                    self.open_session_at(request, folder, cx);
                }
            }
            Action::Settings => crate::settings::open_terminal(self.state.clone(), window, cx),
            Action::LinuxMonitor if flags.live_ssh => {
                pane.update(cx, |pane, cx| pane.toggle_linux_monitor(window, cx))
            }
            Action::Info => {
                let pane = pane.read(cx);
                let Some(terminal) = pane.terminal() else {
                    return;
                };
                let view = terminal.read(cx);
                let target = PaneTarget::from_open(pane.request());
                let (protocol, user) = match &target {
                    PaneTarget::Host { record_id, .. }
                    | PaneTarget::Tmux {
                        host: shellpp_core::service::dto::RecordRef { record_id, .. },
                        ..
                    } => (
                        "SSH",
                        self.state
                            .read(cx)
                            .host(*record_id)
                            .and_then(|host| host.username.clone()),
                    ),
                    PaneTarget::Quick(quick) => ("SSH", quick.username.clone()),
                    PaneTarget::Local { .. } | PaneTarget::LocalIn(_) => {
                        (tr("Local", "Локальный"), None)
                    }
                    PaneTarget::Serial(_) => ("Serial", None),
                    PaneTarget::Telnet { record_id, .. } => (
                        "Telnet",
                        self.state.read(cx).host(*record_id).and_then(|h| {
                            h.data
                                .pointer("/telnet/username")?
                                .as_str()
                                .map(str::to_owned)
                        }),
                    ),
                };
                let status = match pane.phase() {
                    Phase::Running => tr("Connected", "Подключено"),
                    Phase::Reconnecting(_) => tr("Reconnecting", "Переподключение"),
                    Phase::Dropped(_) if pane.reconnect_info().is_some() => {
                        tr("Waiting to retry", "Ожидание повтора")
                    }
                    Phase::Dropped(_) => tr("Disconnected", "Нет соединения"),
                    Phase::Connecting(_) => tr("Connecting", "Подключение"),
                    _ => tr("Ended", "Завершено"),
                };
                let (received, sent) = view.handle().traffic();
                let (start, duration) = view.connection_times();
                let info = pane.info();
                let mut rows = vec![
                    format!("{protocol} · {status}"),
                    info.title().to_string(),
                    format!(
                        "{}   {}",
                        tr("Address", "Адрес"),
                        info.address().map_or("—", |s| s.as_ref())
                    ),
                    format!(
                        "{}   {}",
                        tr("Username", "Пользователь"),
                        user.as_deref().unwrap_or("—")
                    ),
                    format!(
                        "{}   {}",
                        tr("Connected at", "Подключение"),
                        start
                            .map(crate::dates::date_time)
                            .unwrap_or_else(|| "—".to_owned())
                    ),
                    format!(
                        "{}   {}s",
                        tr("Connection duration", "Длительность подключения"),
                        duration.as_secs()
                    ),
                    format!(
                        "{}   ↓ {received} B  ↑ {sent} B",
                        tr("Terminal data", "Данные терминала")
                    ),
                    tr(
                        "Totals cover this terminal, excluding secret input.",
                        "Всего для этого терминала, без скрытого ввода.",
                    )
                    .to_owned(),
                ];
                if protocol == "SSH" {
                    if let crate::sessions::OpenRequest::Tmux { session, .. } = pane.request() {
                        rows.push(format!("tmux   {}", session.name()));
                    }
                    let (rtt, reconnects) = pane.ssh_stats();
                    let latency = rtt
                        .map(|sample| {
                            format!("{:.1} {}", sample.as_secs_f64() * 1000.0, tr("ms", "мс"))
                        })
                        .unwrap_or_else(|| "—".to_owned());
                    rows.push(format!(
                        "{}   {latency}   ·   {}   {reconnects}",
                        tr("Last SSH RTT", "Последний RTT SSH"),
                        tr("Reconnects", "Переподключения")
                    ));
                    let timings = pane.ssh_timings();
                    if !timings.is_empty() {
                        rows.push(
                            tr(
                                "Last attempt, including prompts and jump hosts",
                                "Последняя попытка с учётом запросов и промежуточных хостов",
                            )
                            .to_owned(),
                        );
                        rows.extend(timings.into_iter().map(super::SessionPane::timing_text));
                    }
                }
                window.open_alert_dialog(cx, move |dialog, _, _| {
                    dialog
                        .title(tr("Session information", "Сведения о сессии"))
                        .description(v_flex().gap(metrics::SPACE_2).children(rows.clone()))
                });
            }
            _ => {}
        }
    }
}
