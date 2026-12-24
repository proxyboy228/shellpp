//! A background tab still belongs to this window. Its panels own the remote
//! connections and its queue owns the workers and journal leases.
use super::*;
use crate::language::tr;
use crate::sftp::{SftpScreen, display_name};
use gpui_kit::component::button::{Button, ButtonVariants as _};

pub(super) struct BackgroundTab {
    tab: SessionTab,
    host: Uuid,
    screen: Entity<SftpScreen>,
    style: restore::TabStyle,
}

impl Shell {
    pub(super) fn sftp_screens(&self) -> impl Iterator<Item = &Entity<SftpScreen>> {
        std::iter::once(&self.sftp)
            .chain(
                self.contents
                    .iter()
                    .filter_map(|(_, content)| match content {
                        TabContent::Sftp { screen, .. } => screen.as_ref(),
                        _ => None,
                    }),
            )
            .chain(self.background_sftp.iter().map(|tab| &tab.screen))
    }

    pub(super) fn shutdown_sftp(&mut self, cx: &mut Context<Self>) {
        for screen in self.sftp_screens() {
            screen.update(cx, |screen, cx| screen.shutdown(cx));
        }
        self.background_sftp.clear();
    }

    fn background_tab(&mut self, id: SessionId, cx: &mut Context<Self>) {
        if !self.state.read(cx).is_unlocked() {
            return;
        }
        let Some(tab) = self.sessions.get(id).cloned() else {
            return;
        };
        let style = self.tab_style(id);
        let Some((_, TabContent::Sftp { host, screen })) =
            self.contents.iter_mut().find(|(key, _)| *key == id)
        else {
            return;
        };
        // Move the screen before close_session so it will not be shut down.
        let Some(screen) = screen.take() else {
            return;
        };
        let queue = screen.read(cx).transfers().clone();
        queue.update(cx, |queue, cx| queue.park(cx));
        self.background_sftp.push(BackgroundTab {
            tab,
            host: *host,
            screen,
            style,
        });
        self.close_session(id, cx);
    }

    fn reopen_background(&mut self, id: SessionId, window: &mut Window, cx: &mut Context<Self>) {
        if !self.state.read(cx).is_unlocked() {
            return;
        }
        let Some(index) = self.background_sftp.iter().position(|t| t.tab.id() == id) else {
            return;
        };
        let BackgroundTab {
            tab,
            host,
            screen,
            style,
        } = self.background_sftp.remove(index);
        let new_id = self.sessions.open(
            SessionRequest::new(SessionKind::Sftp)
                .host(host)
                .icon(tab.icon())
                .title(tab.host_title().clone()),
        );
        if let Some(title) = tab.custom_title() {
            self.sessions.rename(new_id, Some(title));
        }
        if style.pinned {
            self.pinned.insert(new_id);
            self.sessions.group_pinned(&self.pinned);
        }
        if let Some(color) = style.color {
            self.marked.insert(new_id, color);
        }
        let queue = screen.read(cx).transfers().clone();
        self.contents.push((
            new_id,
            TabContent::Sftp {
                host,
                screen: Some(screen),
            },
        ));
        self.after_open(new_id, cx);
        queue.update(cx, |queue, cx| queue.reopen(window, cx));
    }

    pub(super) fn confirm_sftp_close(
        &self,
        id: SessionId,
        n: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.sessions.get(id) else {
            return;
        };
        let name = display_name(tab.title());
        let keep = move |window: &mut Window, cx: &mut App| {
            with_shell(window, cx, move |shell, _, cx| shell.background_tab(id, cx));
        };
        window.open_dialog(cx, move |dialog, _, cx| {
            dialog
                .w(metrics::to_px(metrics::WIDTH_DETAILS_MAX, cx))
                .bg(cx.theme().popover)
                .rounded(metrics::RADIUS_OVERLAY)
                .close_button(false)
                .title(tr("Keep transfers in the background?", "Оставить передачи в фоне?"))
                .child(
                    v_flex()
                        .id("sftp-close-dialog")
                        .test_support()
                        .gap(metrics::SPACE_2)
                        .child(div().truncate().child(format!("{name} · {}", crate::sftp::strings::active_count(n))))
                        .child(tr(
                            "Reopen the queue from SFTP in this window. Stopping keeps unfinished files and folders between this device and a host in the shared queue for 7 days. Other transfers, including separately selected links, cannot be recovered.",
                            "Открыть очередь снова можно в разделе SFTP этого окна. При остановке незавершённые передачи файлов и папок между устройством и сервером останутся в общей очереди на 7 дней. Остальные передачи, включая отдельно выбранные ссылки, восстановить нельзя."
                        )),
                )
                .on_ok(move |_, window, cx| {
                    keep(window, cx);
                    true
                })
                .footer(
                    h_flex().w_full().flex_wrap().justify_end().gap(metrics::SPACE_2)
                        .child(Button::new("sftp-close-cancel").label(tr("Cancel", "Отмена"))
                            .on_click(|_, window, cx| window.close_dialog(cx)))
                        .child(Button::new("sftp-close-stop").danger()
                            .label(tr("Stop and close", "Остановить и закрыть"))
                            .on_click(move |_, window, cx| {
                                window.close_dialog(cx);
                                with_shell(window, cx, move |shell, _, cx| {
                                    if shell.state.read(cx).is_unlocked() {
                                        shell.close_session(id, cx);
                                    }
                                });
                            }))
                        .child(Button::new("sftp-close-keep").primary()
                            .label(tr("Keep in background", "Оставить в фоне"))
                            .on_click(move |_, window, cx| {
                                window.close_dialog(cx);
                                keep(window, cx);
                            })),
                )
        });
    }

    pub(super) fn background_transfers_button(&self, cx: &Context<Self>) -> Option<Button> {
        let count = self.background_sftp.len();
        if count == 0 || !self.state.read(cx).is_unlocked() {
            return None;
        }
        let owner = cx.weak_entity();
        let title = tr("Background transfers", "Фоновые передачи");
        Some(
            Button::new("sftp-background")
                .ghost()
                .label(format!("{title} ({count})…"))
                .on_click(move |_, window, cx| {
                    let owner = owner.clone();
                    window.open_dialog(cx, move |dialog, _, cx| {
                        let Some(owner) = owner.upgrade() else {
                            return dialog;
                        };
                        let shell = owner.read(cx);
                        if !shell.state.read(cx).is_unlocked() {
                            return dialog;
                        }
                        let rows = shell
                            .background_sftp
                            .iter()
                            .map(|entry| {
                                let id = entry.tab.id();
                                let name = display_name(entry.tab.title());
                                let queue = entry.screen.read(cx).transfers().read(cx);
                                let detail = queue.background_status();
                                let label = format!("{name} · {detail}");
                                Button::new(SharedString::from(format!("sftp-reopen-{id}")))
                                    .ghost()
                                    .w_full()
                                    .h(metrics::HEIGHT_CONTROL)
                                    .accessibility_label(label.clone())
                                    .tooltip(label)
                                    .child(div().flex_1().min_w_0().truncate().child(name))
                                    .child(div().flex_none().child(detail))
                                    .on_click(move |_, window, cx| {
                                        window.close_dialog(cx);
                                        with_shell(window, cx, move |shell, window, cx| {
                                            shell.reopen_background(id, window, cx)
                                        });
                                    })
                            })
                            .collect::<Vec<_>>();
                        dialog
                            .w(metrics::to_px(metrics::WIDTH_DETAILS_MAX, cx))
                            .title(title)
                            .child(
                                v_flex()
                                    .id("sftp-background-list")
                                    .max_h(metrics::HEIGHT_CONTROL * 8.)
                                    .overflow_y_scroll()
                                    .children(rows),
                            )
                    });
                }),
        )
    }
}
