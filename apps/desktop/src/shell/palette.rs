//! Searchable application actions. Only stable action ids enter device history.
use super::*;
use crate::language::tr;
use crate::new_tab::model::{Choice, Row};
use shellpp_core::service::dto::TagColor;
use tab_menu::TabCommand;

fn history(core: &shellpp_core::Core) -> Vec<String> {
    core.device_preference("command_history")
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default()
}
impl Shell {
    pub(super) fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search.is_some() {
            return;
        }
        let Some(core) = self.state.read(cx).core().cloned() else {
            return;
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
            ("show_sftp", "Open SFTP"),
            ("session_recovery", recovery::command()),
            ("open_search", "Find hosts and tabs"),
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
                cmds.extend([
                    ("duplicate", "Duplicate session"),
                    ("split_right", "Split right"),
                    ("split_down", "Split down"),
                    ("broadcast", "Toggle broadcast input"),
                ]);
            }
        }
        if self.top_tab == TopTab::Vaults
            && self.section == Section::Hosts
            && !self.hosts.read(cx).selected_hosts(cx).is_empty()
        {
            cmds.extend([
                (
                    "selected_connect",
                    tr("Connect selected hosts", "Подключить выбранные хосты"),
                ),
                (
                    "selected_sftp",
                    tr(
                        "Open selected hosts in SFTP",
                        "Открыть выбранные хосты в SFTP",
                    ),
                ),
            ]);
        }
        let source = self
            .sidebar_target(cx)
            .and_then(|t| t.terminal())
            .map(|t| t.entity_id());
        if source.is_some_and(|id| self.terminal_actions(id, cx).reconnect) {
            cmds.push(("reconnect", tr("Reconnect session", "Переподключиться")));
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
        if let Some(source) = source.filter(|source| self.snippet_connection(*source, cx).is_some())
        {
            let tab = self.terminal_sidebar.read(cx).snippets().clone();
            tab.update(cx, |v, cx| v.reload(cx));
            rows.extend(tab.read(cx).snippets().iter().map(|snippet| {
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
            }));
        }
        self.open_search(window, cx);
        if let Some((overlay, _)) = &self.search {
            overlay.update(cx, |v, cx| v.commands(rows, cx));
        }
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
            "broadcast" => TabCommand::BroadcastInput,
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
                    "reconnect" => {
                        if let Some(terminal) = self.sidebar_target(cx).and_then(|t| t.terminal()) {
                            self.terminal_action(
                                terminal.entity_id(),
                                crate::terminal::view::actions::Action::Reconnect,
                                window,
                                cx,
                            );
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
