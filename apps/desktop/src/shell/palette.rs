//! Searchable application actions. Only stable action ids enter device history.
use super::*;
use crate::language::tr;
use crate::new_tab::model::{Choice, Row};
use shellpp_core::service::dto::TagColor;
use tab_menu::TabCommand;

pub(super) fn vertical_tabs_label() -> &'static str {
    tr("Vertical session tabs", "Вертикальные вкладки сессий")
}

pub(super) fn group_tabs_label() -> &'static str {
    tr("Group tabs by color", "Сгруппировать вкладки по цвету")
}

fn history(core: &shellpp_core::Core) -> Vec<String> {
    core.device_preference("command_history")
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default()
}
impl Shell {
    pub(super) fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_picker(true, window, cx);
    }

    pub(super) fn command_rows(&self, commands_only: bool, cx: &mut Context<Self>) -> Vec<Row> {
        let Some(core) = self.state.read(cx).core().cloned() else {
            return Vec::new();
        };
        let recent = history(&core);
        let settings = core
            .settings_get()
            .unwrap_or_default()
            .into_iter()
            .collect::<serde_json::Map<_, _>>();
        let preset = shortcuts::Preset::of(&settings);
        let overrides = settings
            .get("shortcuts.overrides")
            .and_then(|s| s.as_object())
            .cloned()
            .unwrap_or_default();
        let mut cmds = vec![
            ("new_tab", "New SSH connection"),
            ("new_local_terminal", "Open local terminal"),
            ("new_rdp", i18n::menu::NEW_RDP_CONNECTION),
            ("show_sftp", "Open SFTP"),
            ("session_recovery", recovery::command()),
            ("vertical_tabs", vertical_tabs_label()),
            ("hosts", "Hosts"),
            ("keys", "Keychain"),
            ("snippets", "Snippets"),
            ("logs", "Logs"),
            ("forward", "Port forwarding"),
            ("open_settings", "Settings"),
            ("lock", "Lock application"),
        ];
        cmds.extend(
            crate::settings::Section::ALL
                .into_iter()
                .filter(|s| s.is_shown())
                .map(|s| (s.nav_id(), s.label())),
        );
        cmds.extend(
            crate::settings::TARGETS
                .iter()
                .map(|&(id, _, en, ru)| (id, tr(en, ru))),
        );
        if commands_only {
            cmds.push(("open_search", "Find hosts and tabs"));
        }
        if self.sessions.len() > 1 {
            cmds.push(("group_tabs", group_tabs_label()));
        }
        if !self.recently_closed.is_empty() {
            cmds.push(("reopen", "Reopen closed tab"));
        }
        if !self.recent.is_empty() {
            cmds.push(("recent", "Previous active tab"));
        }
        if let TopTab::Session(id) = self.top_tab {
            cmds.extend([
                ("move_left", "Move tab left"),
                ("move_right", "Move tab right"),
                ("pin", "Pin or unpin tab"),
                ("rename", "Rename tab"),
                ("close_tab", "Close tab"),
            ]);
            if self.group(id).is_some() && !self.sleeping.contains(&id) {
                let facts = self.tab_facts(id, cx);
                if facts.can_duplicate {
                    cmds.push(("duplicate", "Duplicate session"));
                }
                if facts.can_split_right {
                    cmds.push(("split_right", "Split right"));
                }
                if facts.can_split_down {
                    cmds.push(("split_down", "Split down"));
                }
                if facts.has_splits || facts.other_tabs || facts.broadcasting {
                    cmds.push(("broadcast_input", "Toggle broadcast input"));
                }
                if facts.has_splits {
                    if !facts.broadcasting {
                        cmds.push((
                            "zoom_pane",
                            if facts.zoomed {
                                tr("Show all panes", "Показать все панели")
                            } else {
                                tr("Maximize active pane", "Развернуть активную панель")
                            },
                        ));
                    }
                    cmds.extend([
                        (
                            "next_pane",
                            tr("Focus next pane", "Перейти к следующей панели"),
                        ),
                        (
                            "swap_pane",
                            tr("Swap with next pane", "Поменять со следующей панелью"),
                        ),
                        ("equalize", tr("Equalize panes", "Выровнять панели")),
                    ]);
                    if self.transferable(id, cx).is_some() {
                        cmds.push((
                            "extract_pane",
                            tr("Move pane to tab", "Перенести панель во вкладку"),
                        ));
                    }
                }
            }
        }
        if self.top_tab == TopTab::Vaults
            && self.section == Section::Hosts
            && let hosts = self.hosts.read(cx)
            && let selected = hosts.selected_hosts(cx)
            && !selected.is_empty()
        {
            cmds.push((
                "selected_connect",
                tr("Connect selected hosts", "Подключить выбранные хосты"),
            ));
            if !hosts.includes_profile(&selected) {
                cmds.push((
                    "selected_sftp",
                    tr(
                        "Open selected hosts in SFTP",
                        "Открыть выбранные хосты в SFTP",
                    ),
                ));
            }
        }
        let source = self
            .sidebar_target(cx)
            .and_then(|t| t.terminal())
            .map(|t| t.entity_id());
        if let Some(source) = source {
            let flags = self.terminal_actions(source, cx);
            if flags.active {
                cmds.push((
                    "session_info",
                    tr("Session information", "Сведения о сессии"),
                ));
                cmds.push(("find", tr("Search in the terminal", "Поиск в терминале")));
            }
            if flags.live_ssh {
                cmds.push((
                    "linux_monitor",
                    if flags.monitoring {
                        tr("Close Linux monitor", "Закрыть мониторинг Linux")
                    } else {
                        tr("Open Linux monitor", "Открыть мониторинг Linux")
                    },
                ));
                cmds.push(if flags.input_locked {
                    (
                        "unlock_input",
                        tr("Unlock terminal input", "Разблокировать ввод"),
                    )
                } else {
                    (
                        "lock_input",
                        tr("Lock terminal input", "Заблокировать ввод"),
                    )
                });
            }
            if flags.saved_host {
                cmds.push((
                    "host_history",
                    tr(
                        "Search host command history",
                        "Искать в истории команд хоста",
                    ),
                ));
                cmds.push((
                    "tmux",
                    tr("Open tmux in new tab…", "Открыть tmux в новой вкладке…"),
                ));
                cmds.push((
                    "current_sftp",
                    tr("Open SFTP for current host", "Открыть SFTP текущего хоста"),
                ));
            }
            if flags.sftp_here {
                cmds.push((
                    "sftp_here",
                    tr("Open folder in SFTP", "Открыть папку в SFTP"),
                ));
            } else if flags.live_ssh && flags.saved_host {
                cmds.push((
                    "sftp_setup",
                    tr("Set up SFTP folders…", "Настроить переход в SFTP…"),
                ));
            }
            if flags.reconnect {
                cmds.push(("reconnect", tr("Reconnect session", "Переподключиться")));
            }
        }
        cmds.sort_by_key(|(id, _)| recent.iter().position(|v| v == id).unwrap_or(usize::MAX));
        let mut rows: Vec<Row> = cmds
            .into_iter()
            .map(|(id, name)| {
                let detail = shortcuts::SHORTCUTS
                    .iter()
                    .find(|s| s.id == id)
                    .and_then(|s| shortcuts::effective(s, &overrides, preset).pop())
                    .map(|key| shortcuts::display(&key).into());
                Row {
                    key: id.into(),
                    choice: Choice::Command(id),
                    icon: Lucide::LayoutDashboard,
                    color: TagColor::Ocean,
                    title: if id.starts_with("settings-nav-") {
                        format!("{} · {}", crate::language::label("Settings"), name).into()
                    } else {
                        crate::language::label(name).into()
                    },
                    detail,
                }
            })
            .collect();
        // The global picker never indexes script bodies, including the
        // fallback title of an unnamed snippet.
        if let Some(source) = source.filter(|source| self.snippet_connection(*source, cx).is_some())
        {
            let tab = self.terminal_sidebar.read(cx).snippets().clone();
            tab.update(cx, |v, cx| v.reload(cx));
            rows.extend(
                tab.read(cx)
                    .snippets()
                    .iter()
                    .filter(|snippet| commands_only || snippet.label.is_some())
                    .map(|snippet| {
                        let id = snippet.record.record_id;
                        Row {
                            key: format!("snippet-{id}").into(),
                            choice: Choice::RunSnippet(id, source),
                            icon: Lucide::LayoutDashboard,
                            color: TagColor::Ocean,
                            title: format!(
                                "{} · {}",
                                tr("Run snippet", "Выполнить сниппет"),
                                crate::snippets::card_title(snippet)
                            )
                            .into(),
                            detail: None,
                        }
                    }),
            );
        }
        rows
    }
    fn snippet_connection(&self, source: gpui::EntityId, cx: &App) -> Option<std::time::Instant> {
        let TopTab::Session(id) = self.top_tab else {
            return None;
        };
        let group = self.group(id)?.read(cx);
        let pane = group.active_session()?.read(cx);
        let active = pane.terminal()?;
        if !self.state.read(cx).is_unlocked()
            || !matches!(pane.phase(), Phase::Running)
            || active.entity_id() != source
            || active.read(cx).is_input_locked()
            || group.broadcasting()
            || !active.read(cx).broadcast_ids().is_empty()
            || self.terminal_sidebar.read(cx).target() != self.sidebar_target(cx).as_ref()
        {
            return None;
        }
        active.read(cx).live_connection()
    }

    pub(super) fn confirm_palette_snippet(
        &self,
        id: Uuid,
        source: gpui::EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(connection) = self.snippet_connection(source, cx) else {
            return;
        };
        let tab = self.terminal_sidebar.read(cx).snippets().clone();
        let Some(snippet) = tab
            .read(cx)
            .snippets()
            .iter()
            .find(|s| s.record.record_id == id)
        else {
            return;
        };
        let script = snippet.script.clone();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let script = script.clone();
            alert
                .title(tr("Run in this terminal?", "Выполнить в этом терминале?"))
                .description(script.clone())
                .show_cancel(true)
                .ok_text(tr("Run", "Выполнить"))
                .on_ok(move |_, window, cx| {
                    let script = script.clone();
                    with_shell(window, cx, move |shell, window, cx| {
                        if shell.snippet_connection(source, cx) != Some(connection) {
                            return;
                        }
                        let tab = shell.terminal_sidebar.read(cx).snippets().clone();
                        tab.update(cx, |tab, cx| {
                            tab.reload(cx);
                            if tab
                                .snippets()
                                .iter()
                                .any(|s| s.record.record_id == id && s.script == script)
                            {
                                tab.use_snippet(id, true, window, cx);
                            }
                        });
                    });
                    true
                })
        });
    }

    pub(super) fn execute_command(
        &mut self,
        name: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.state.read(cx).is_unlocked() {
            return;
        }
        if let Some(core) = self.state.read(cx).core().cloned() {
            let mut recent = history(&core);
            recent.retain(|v| v != name);
            recent.insert(0, name.into());
            recent.truncate(8);
            if core
                .save_device_preference("command_history", serde_json::json!(recent))
                .is_err()
            {
                tracing::warn!("command history unavailable");
            }
        }
        if let Some(&(_, section, _, _)) = crate::settings::TARGETS.iter().find(|t| t.0 == name) {
            crate::settings::open_target(self.state.clone(), section, Some(name), window, cx);
            return;
        }
        if let Some(section) = crate::settings::Section::ALL
            .into_iter()
            .find(|s| s.is_shown() && s.nav_id() == name)
        {
            crate::settings::open_section(self.state.clone(), section, window, cx);
            return;
        }
        let id = match self.top_tab {
            TopTab::Session(id) => id,
            _ => 0,
        };
        let command = match name {
            "reopen" => TabCommand::Reopen,
            "recent" => TabCommand::Previous,
            "move_left" => TabCommand::Move(-1),
            "move_right" => TabCommand::Move(1),
            "duplicate" => TabCommand::Duplicate,
            "split_right" => TabCommand::SplitVertically,
            "split_down" => TabCommand::SplitHorizontally,
            "broadcast_input" => TabCommand::BroadcastInput,
            "zoom_pane" => TabCommand::Zoom,
            "swap_pane" => TabCommand::Swap,
            "equalize" => TabCommand::Equalize,
            "extract_pane" => TabCommand::Extract,
            "close_tab" => TabCommand::Close,
            "pin" => TabCommand::Pin,
            "rename" => TabCommand::Rename,
            _ => {
                match name {
                    "selected_connect" | "selected_sftp"
                        if self.top_tab == TopTab::Vaults && self.section == Section::Hosts =>
                    {
                        let action = if name == "selected_sftp" {
                            hosts::MenuCommand::ConnectSftp
                        } else {
                            hosts::MenuCommand::QuickConnect
                        };
                        self.hosts.update(cx, |view, cx| {
                            let ids = view.selected_hosts(cx);
                            if !ids.is_empty() {
                                view.run_command(action, ids, window, cx);
                            }
                        });
                    }
                    "vertical_tabs" => self.toggle_vertical_tabs(cx),
                    "group_tabs" => self.group_tabs_by_color(cx),
                    "next_pane" => {
                        if let Some(group) = self.group(id) {
                            group.update(cx, |group, cx| group.focus_next(cx));
                        }
                    }
                    "host_history" => {
                        if let Some(target) = self.sidebar_target(cx)
                            && self.terminal_actions(target.terminal_id(), cx).saved_host
                        {
                            self.sync_sidebar_target(window, cx);
                            self.terminal_sidebar.update(cx, |sidebar, cx| {
                                sidebar.set_visible(true, cx);
                                sidebar.show_tab(crate::terminal_sidebar::SidebarTab::History, cx);
                                sidebar
                                    .history()
                                    .update(cx, |tab, cx| tab.focus_search(window, cx));
                            });
                            cx.notify();
                        }
                    }
                    "reconnect" | "current_sftp" | "sftp_here" | "sftp_setup" | "tmux"
                    | "lock_input" | "unlock_input" | "linux_monitor" | "session_info" | "find" => {
                        use crate::terminal::view::actions::Action;
                        if let Some(target) = self.sidebar_target(cx) {
                            let action = match name {
                                "reconnect" => Action::Reconnect,
                                "current_sftp" => Action::Sftp,
                                "sftp_here" => Action::SftpHere,
                                "sftp_setup" => Action::SftpSetup,
                                "tmux" => Action::Tmux,
                                "lock_input" => Action::LockInput,
                                "unlock_input" => Action::UnlockInput,
                                "linux_monitor" => Action::LinuxMonitor,
                                "session_info" => Action::Info,
                                _ => Action::Search,
                            };
                            self.terminal_action(target.terminal_id(), action, window, cx);
                        }
                    }
                    "new_tab" => {
                        self.new_tab(window, cx);
                    }
                    "show_sftp" => self.set_top_tab(TopTab::Sftp, cx),
                    "session_recovery" => {
                        // The search field disappears when its command runs.
                        // Give the dialog a live focus target for Escape.
                        window.focus(&self.focus, cx);
                        self.open_recovery(window, cx);
                    }
                    "new_local_terminal" => {
                        self.open_session(SessionRequest::new(SessionKind::Local), cx);
                    }
                    "new_rdp" => {
                        self.open_session(SessionRequest::new(SessionKind::Rdp), cx);
                    }
                    "open_search" => self.open_search(window, cx),
                    "open_settings" => crate::settings::open(self.state.clone(), window, cx),
                    "lock" => self.lock_app(cx),
                    _ => {
                        let section = match name {
                            "hosts" => Section::Hosts,
                            "keys" => Section::Keychain,
                            "logs" => Section::Logs,
                            "forward" => Section::PortForwarding,
                            "snippets" => Section::Snippets,
                            _ => return,
                        };
                        self.set_top_tab(TopTab::Vaults, cx);
                        self.go_to_section(section, window, cx);
                    }
                }
                return;
            }
        };
        self.run_tab_command(id, command, window, cx);
    }
}
