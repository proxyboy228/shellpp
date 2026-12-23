//! A live view of this window. Selecting a row only navigates to its pane
//! or queue. Retry, authentication and trust decisions stay there.
use super::*;
use crate::language::{russian_ui, tr};
use crate::session_ui::{HostKeyAsk, Prompt};
use crate::sessions::OpenRequest;
use crate::sftp::queue::Transfers;
use gpui::EntityId;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use shellpp_ssh::transfer_queue::State;

pub(super) fn command() -> &'static str {
    tr("Show session recovery…", "Восстановление сессий…")
}

fn is_ssh(pane: &SessionPane) -> bool {
    pane.is_started()
        && matches!(pane.request(), OpenRequest::Ssh(_))
        && !matches!(pane.phase(), Phase::Closed)
}

#[derive(Default)]
struct Recovery {
    interrupted: usize,
    restored: usize,
}

impl Recovery {
    fn summary(&self) -> String {
        let Self {
            restored,
            interrupted,
        } = self;
        if russian_ui() {
            format!("Восстановлено соединений SSH после обрыва — {restored} из {interrupted}")
        } else {
            format!("Interrupted SSH connections · {restored} of {interrupted} reconnected")
        }
    }
}

fn status(pane: &SessionPane) -> &'static str {
    if let Some(key) = pane.host_key() {
        return match key {
            HostKeyAsk::Unknown(_) => tr("Verify host key", "Проверьте ключ хоста"),
            HostKeyAsk::Changed { .. } => tr("Host key changed", "Ключ хоста изменился"),
        };
    }
    if pane.signature_asked().is_some() {
        return tr("Signature approval required", "Подтвердите подпись");
    }
    if let Some(prompt) = pane.prompt() {
        return match prompt {
            Prompt::Username => tr("Username required", "Нужен логин"),
            Prompt::Password { .. } => tr("Password required", "Нужен пароль"),
            Prompt::Passphrase { .. } => tr("Passphrase required", "Нужна парольная фраза"),
            Prompt::KeyboardInteractive { .. } => tr("Response required", "Нужен ответ"),
        };
    }
    match pane.phase() {
        Phase::Running if pane.has_interrupted() => tr("Reconnected", "Связь восстановлена"),
        Phase::Running => tr("Connected", "Подключено"),
        Phase::Dropped(_) if pane.reconnect_info().is_some() => {
            tr("Waiting to retry", "Ожидание повтора")
        }
        Phase::Dropped(_) => tr("Disconnected", "Нет соединения"),
        Phase::Connecting(_) if pane.has_interrupted() => tr("Reconnecting", "Переподключение"),
        Phase::Reconnecting(_) => tr("Reconnecting", "Переподключение"),
        Phase::Connecting(_) => tr("Connecting", "Подключение"),
        Phase::Failed(_) => tr("Connection failed", "Ошибка подключения"),
        Phase::Closed | Phase::Ended(_) => tr("Ended", "Завершено"),
    }
}

#[derive(Clone, Copy)]
enum Destination {
    Pane(EntityId),
    Transfers(TopTab),
}

impl Destination {
    fn button(self, title: String, detail: String) -> Button {
        let id = match self {
            Self::Pane(id) => format!("recovery-pane-{id}"),
            Self::Transfers(TopTab::Session(id)) => format!("recovery-sftp-{id}"),
            Self::Transfers(_) => "recovery-sftp".to_owned(),
        };
        let label = format!("{title} · {detail}");
        Button::new(SharedString::from(id))
            .ghost()
            .w_full()
            .h(metrics::HEIGHT_CONTROL)
            .accessibility_label(label.clone())
            .tooltip(label)
            .child(div().flex_1().min_w_0().truncate().child(title))
            .child(div().flex_none().child(detail))
            .on_click(move |_, window, cx| {
                window.close_dialog(cx);
                with_shell(window, cx, move |shell, _, cx| {
                    if !shell.state.read(cx).is_unlocked() {
                        return;
                    }
                    match self {
                        Self::Pane(id) => {
                            shell.show_pane_of(id, cx);
                        }
                        Self::Transfers(tab) => {
                            if let Some(queue) = shell.queue_for(tab, cx) {
                                queue.update(cx, |queue, cx| queue.set_collapsed(false, cx));
                                shell.set_top_tab(tab, cx);
                            }
                        }
                    }
                });
            })
    }
}

impl Shell {
    fn recovery(&self, cx: &App) -> Recovery {
        let mut recovery = Recovery::default();
        for (id, content) in &self.contents {
            if let TabContent::Panes { group, .. } = content
                && !self.sleeping.contains(id)
            {
                for session in group.read(cx).sessions() {
                    let pane = session.read(cx);
                    if is_ssh(pane) && pane.has_interrupted() {
                        recovery.interrupted += 1;
                        recovery.restored += usize::from(matches!(pane.phase(), Phase::Running));
                    }
                }
            }
        }
        recovery
    }

    pub(super) fn recovery_button(&self, cx: &mut Context<Self>) -> Option<Button> {
        if !self.state.read(cx).is_unlocked() {
            return None;
        }
        let recovery = self.recovery(cx);
        (recovery.interrupted > 0).then(|| {
            let label = format!("{} · {}", command(), recovery.summary());
            Button::new("top-bar-recovery")
                .custom(theme::controls::ghost(cx))
                .h(metrics::HEIGHT_TAB)
                .icon(Lucide::RadioTower)
                .label(format!(
                    "SSH {}/{}",
                    recovery.restored, recovery.interrupted
                ))
                .accessibility_label(label.clone())
                .tooltip(label)
                .on_click(cx.listener(|shell, _, window, cx| shell.open_recovery(window, cx)))
        })
    }

    fn queue_for(&self, tab: TopTab, cx: &App) -> Option<Entity<Transfers>> {
        let screen = match tab {
            TopTab::Sftp => &self.sftp,
            TopTab::Session(id) => match self.content(id)? {
                TabContent::Sftp {
                    screen: Some(screen),
                    ..
                } => screen,
                _ => return None,
            },
            TopTab::Vaults => return None,
        };
        Some(screen.read(cx).transfers().clone())
    }

    fn transfer_buttons(&self, cx: &App) -> Vec<Button> {
        // The interrupted journal is shared by all SFTP tabs. A failed
        // transfer still in a local queue belongs to that tab alone.
        let mut buttons = Vec::new();
        let tabs = std::iter::once((TopTab::Sftp, None)).chain(
            self.sessions
                .tabs()
                .iter()
                .filter(|tab| tab.kind() == SessionKind::Sftp)
                .map(|tab| (TopTab::Session(tab.id()), Some(tab.title()))),
        );
        for (tab, name) in tabs {
            let Some(queue) = self.queue_for(tab, cx) else {
                continue;
            };
            let queue = queue.read(cx);
            let failed = queue
                .transfers()
                .iter()
                .filter(|row| matches!(row.state, State::Failed(_)))
                .count();
            let title = match name {
                Some(title) if failed > 0 => format!("SFTP · {title}"),
                None => "SFTP".to_owned(),
                _ => continue,
            };
            let mut details = Vec::new();
            if tab == TopTab::Sftp
                && let count @ 1.. = queue.interrupted_count()
            {
                details.push(format!("{} {count}", tr("Interrupted", "Прервано")));
            }
            if failed > 0 {
                details.push(format!("{} {failed}", tr("Failed", "С ошибкой")));
            }
            let detail = if details.is_empty() {
                tr("Open transfers", "Открыть передачи").to_owned()
            } else {
                details.join(" · ")
            };
            buttons.push(Destination::Transfers(tab).button(title, detail));
        }
        buttons
    }

    pub(super) fn open_recovery(&self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.state.read(cx).is_unlocked() || window.has_active_dialog(cx) {
            return;
        }
        let owner = cx.weak_entity();
        window.open_dialog(cx, move |dialog, _, cx| {
            let Some(owner) = owner.upgrade() else {
                return dialog;
            };
            let shell = owner.read(cx);
            if !shell.state.read(cx).is_unlocked() {
                return dialog;
            }
            let mut rows = Vec::new();
            for (tab_ix, tab) in shell.sessions.tabs().iter().enumerate() {
                let Some(group) = shell
                    .group(tab.id())
                    .filter(|_| !shell.sleeping.contains(&tab.id()))
                else {
                    continue;
                };
                let group = group.read(cx);
                for (pane_ix, id) in group.pane_ids().into_iter().enumerate() {
                    let Some(session) = group.session(id) else {
                        continue;
                    };
                    let pane = session.read(cx);
                    if !is_ssh(pane) {
                        continue;
                    }
                    let title = format!("{}.{}  {}", tab_ix + 1, pane_ix + 1, pane.info().title());
                    rows.push(
                        Destination::Pane(session.entity_id())
                            .button(title, status(pane).to_owned()),
                    );
                }
            }
            let recovery = shell.recovery(cx);
            let summary = if rows.is_empty() {
                tr(
                    "No SSH sessions in this window.",
                    "В этом окне нет SSH-сессий.",
                )
                .to_owned()
            } else if recovery.interrupted > 0 {
                recovery.summary()
            } else {
                tr("SSH sessions in this window", "SSH-сессии в этом окне").to_owned()
            };
            dialog
                .w(metrics::to_px(metrics::WIDTH_DETAILS_MAX, cx))
                .bg(cx.theme().popover)
                .rounded(metrics::RADIUS_OVERLAY)
                .title(tr("Session recovery", "Восстановление сессий"))
                .child(
                    v_flex()
                        .id("session-recovery")
                        .test_support()
                        .gap(metrics::SPACE_2)
                        .child(summary)
                        .children(rows)
                        .child(
                            v_flex()
                                .border_t_1()
                                .border_color(cx.theme().border)
                                .pt(metrics::SPACE_2)
                                .children(shell.transfer_buttons(cx)),
                        ),
                )
        });
    }
}
