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
        actions.snapshot = matches!(pane.phase(), Phase::Running)
            && matches!(
                group.active_target(cx),
                Some(PaneTarget::Host { .. } | PaneTarget::Quick(_))
            );
        actions.reconnect = matches!(pane.phase(), Phase::Dropped(_) | Phase::Ended(_));
        actions.duplicate = facts.can_duplicate;
        actions.split = facts.can_split_right;
        actions.sftp = matches!(group.active_target(cx), Some(PaneTarget::Host { .. }));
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
            Action::Reconnect if flags.reconnect => pane.update(cx, |pane, cx| pane.reconnect(cx)),
            Action::Duplicate if flags.duplicate => {
                self.run_tab_command(id, TabCommand::Duplicate, window, cx)
            }
            Action::Split if flags.split => {
                self.run_tab_command(id, TabCommand::SplitVertically, window, cx)
            }
            Action::Sftp if flags.sftp => {
                if let Some(PaneTarget::Host { record_id, .. }) = group.read(cx).active_target(cx)
                    && let Some(host) = self.state.read(cx).host(record_id)
                {
                    let request = SessionRequest::new(SessionKind::Sftp)
                        .host(record_id)
                        .title(host.title().to_owned());
                    self.open_session(request, cx);
                }
            }
            Action::Settings => crate::settings::open_terminal(self.state.clone(), window, cx),
            Action::LinuxSnapshot if flags.snapshot => {
                let Some(task) = pane.read(cx).linux_snapshot() else {
                    super::show_toast(
                        tr(
                            "Request pending or unavailable",
                            "Запрос уже выполняется или недоступен",
                        ),
                        window,
                        cx,
                    );
                    return;
                };
                let generation = pane.read(cx).ssh_stats().1;
                let pane = pane.downgrade();
                cx.spawn_in(window, async move |this, cx| {
                    let result = task.await.ok().flatten();
                    let _ = this.update_in(cx, |shell,window,cx| {
                        if !shell.terminal_actions(source,cx).snapshot || pane.upgrade().is_none_or(|p| p.read(cx).ssh_stats().1 != generation) { return; }
                        let Some(stats) = result else {
                            super::show_toast(tr("Linux metrics unavailable. Check /proc and permission to open an SSH exec channel.", "Показатели Linux недоступны. Проверьте /proc и разрешение на канал SSH exec."),window,cx);
                            return;
                        };
                        let [one,five,fifteen] = stats.load;
                        let rows = vec![
                            format!("{}   {} {} {} {}", tr("Uptime","Время работы"),stats.uptime_seconds/3600,tr("h","ч"),stats.uptime_seconds/60%60,tr("min","мин")),
                            format!("{}   {one:.2}  /  {five:.2}  /  {fifteen:.2}",tr("Load (1, 5, 15 min)", "Нагрузка (1, 5, 15 мин)")),
                            format!("{}   {} / {} MiB",tr("RAM available","Доступно ОЗУ"),stats.memory_available_kib/1024,stats.memory_total_kib/1024),
                            format!("{}   {} / {} MiB",tr("Disk / used","Занято на диске /"),stats.root_used_kib/1024,stats.root_total_kib/1024),
                        ];
                        window.open_alert_dialog(cx,move |dialog,_,_|dialog.title(tr("Linux metrics","Показатели Linux")).description(v_flex().gap(metrics::SPACE_2).children(rows.clone())));
                    });
                }).detach();
            }
            Action::Info => {
                let pane = pane.read(cx);
                let Some(terminal) = pane.terminal() else {
                    return;
                };
                let view = terminal.read(cx);
                let target = PaneTarget::from_open(pane.request());
                let (protocol, user) = match &target {
                    PaneTarget::Host { record_id, .. } => (
                        "SSH",
                        self.state
                            .read(cx)
                            .host(*record_id)
                            .and_then(|host| host.username.clone()),
                    ),
                    PaneTarget::Quick(quick) => ("SSH", quick.username.clone()),
                    PaneTarget::Local { .. } => (tr("Local", "Локальный"), None),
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
