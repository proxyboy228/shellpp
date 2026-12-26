//! A background tab still belongs to this window. Its panels own the remote
//! connections and its queue owns the workers and journal leases.
use super::*;
use crate::language::tr;
use crate::sftp::queue::{ROW_HEIGHT, Transfers};
use crate::sftp::{SftpScreen, display_name};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{VirtualListScrollHandle, scroll::Scrollbar, v_virtual_list};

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
        let Some((_, TabContent::Sftp { host, screen, .. })) =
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
                initial_folder: None,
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
        if !self.state.read(cx).is_unlocked() {
            return None;
        }
        let count = self.transfer_groups(cx).len();
        (count > 0).then(|| {
            Button::new("sftp-background")
                .ghost()
                .label(format!("{} ({count})…", center_title()))
                .on_click(|_, window, cx| Self::open_transfer_center(window, cx))
        })
    }

    fn transfer_groups(&self, cx: &App) -> Vec<Group> {
        let mut groups = Vec::new();
        let mut include = |screen: &Entity<SftpScreen>, title: &str, id: String, parked: bool| {
            let queue = screen.read(cx).transfers();
            if parked || !queue.read(cx).transfers().is_empty() {
                groups.push(Group {
                    queue: queue.downgrade(),
                    title: display_name(title),
                    id: id.into(),
                    parked,
                });
            }
        };
        include(&self.sftp, "SFTP", "sftp-center-main".into(), false);
        for tab in self.sessions.tabs() {
            if let Some(TabContent::Sftp {
                screen: Some(screen),
                ..
            }) = self.content(tab.id())
            {
                include(
                    screen,
                    tab.title(),
                    format!("sftp-center-open-{}", tab.id()),
                    false,
                );
            }
        }
        for entry in &self.background_sftp {
            include(
                &entry.screen,
                entry.tab.title(),
                format!("sftp-reopen-{}", entry.tab.id()),
                true,
            );
        }
        groups
    }

    pub(crate) fn focus_transfer_queue(owner: gpui::EntityId, window: &mut Window, cx: &mut App) {
        with_shell(window, cx, move |shell, window, cx| {
            if !shell.state.read(cx).is_unlocked() {
                return;
            }
            let matches =
                |screen: &Entity<SftpScreen>| screen.read(cx).transfers().entity_id() == owner;
            if let Some(entry) = shell
                .background_sftp
                .iter()
                .find(|entry| matches(&entry.screen))
            {
                shell.reopen_background(entry.tab.id(), window, cx);
                return;
            }
            let tab = if matches(&shell.sftp) {
                TopTab::Sftp
            } else if let Some((id, _)) = shell.contents.iter().find(|(_, content)| {
                matches!(content, TabContent::Sftp {screen: Some(screen), ..} if matches(screen))
            }) {
                TopTab::Session(*id)
            } else {
                return;
            };
            let queue = shell
                .sftp_screens()
                .find(|s| matches(s))
                .map(|screen| screen.read(cx).transfers().clone());
            if let Some(queue) = queue {
                queue.update(cx, |q, cx| q.set_collapsed(false, cx));
            }
            shell.set_top_tab(tab, cx);
        });
    }

    pub(crate) fn open_transfer_center(window: &mut Window, cx: &mut App) {
        let Some(shell) = shell_for(window, cx) else {
            return;
        };
        let shell = shell.read(cx);
        if !shell.state.read(cx).is_unlocked() {
            return;
        }
        let groups = shell.transfer_groups(cx);
        let state = shell.state.clone();
        let main = shell.sftp.read(cx).transfers().downgrade();
        let center = cx.new(|cx| {
            for group in &groups {
                if let Some(queue) = group.queue.upgrade() {
                    cx.observe(&queue, |_: &mut TransferCenter, _, cx| cx.notify())
                        .detach();
                }
            }
            TransferCenter {
                groups,
                state,
                main,
                scroll: VirtualListScrollHandle::new(),
            }
        });
        window.open_dialog(cx, move |dialog, window, cx| {
            dialog
                .w(metrics::scaled(960., cx).min(window.viewport_size().width * 0.94))
                .title(center_title())
                .child(center.clone())
        });
    }
}

fn center_title() -> &'static str {
    tr("Transfers in this window", "Передачи в этом окне")
}

struct Group {
    queue: WeakEntity<Transfers>,
    title: String,
    id: SharedString,
    parked: bool,
}

/// A projection of the existing queues. Workers, permissions, conflict
/// prompts and journal leases stay with each tab, even while parked.
struct TransferCenter {
    groups: Vec<Group>,
    state: Entity<AppState>,
    main: WeakEntity<Transfers>,
    scroll: VirtualListScrollHandle,
}

impl TransferCenter {
    fn row(&self, mut index: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.state.read(cx).is_unlocked() {
            return None;
        }
        for group in &self.groups {
            let Some(queue) = group.queue.upgrade() else {
                continue;
            };
            let count = queue.read(cx).transfers().len();
            if index > count {
                index -= count + 1;
                continue;
            }
            return queue.update(cx, |queue, cx| {
                if index > 0 {
                    return queue
                        .transfers()
                        .get(index - 1)
                        .map(|t| queue.render_row(t, true, cx));
                }
                let owner = cx.entity_id();
                let name = if group.parked {
                    format!("{} · {}", group.title, tr("Background", "В фоне"))
                } else {
                    group.title.clone()
                };
                let detail = queue.background_status();
                let label = format!("{name} · {detail}");
                Some(
                    h_flex()
                        .w_full()
                        .h(theme::list_height(ROW_HEIGHT, cx))
                        .bg(cx.theme().muted)
                        .gap(metrics::SPACE_2)
                        .px(metrics::SPACE_2)
                        .child(
                            Button::new(group.id.clone())
                                .ghost()
                                .flex_1()
                                .min_w_0()
                                .accessibility_label(label.clone())
                                .tooltip(format!(
                                    "{} · {label}",
                                    tr("Open tab", "Перейти во вкладку")
                                ))
                                .child(div().flex_1().min_w_0().truncate().child(name))
                                .child(div().truncate().child(detail))
                                .on_click(move |_, window, cx| {
                                    window.close_dialog(cx);
                                    Shell::focus_transfer_queue(owner, window, cx);
                                }),
                        )
                        .child(queue.group_controls(cx))
                        .into_any_element(),
                )
            });
        }
        None
    }
}

impl Render for TransferCenter {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.state.read(cx).is_unlocked() {
            return div().into_any_element();
        }
        let count = self
            .groups
            .iter()
            .filter_map(|group| group.queue.upgrade())
            .map(|queue| 1 + queue.read(cx).transfers().len())
            .sum::<usize>();
        let interrupted = self
            .main
            .upgrade()
            .map(|queue| (queue.entity_id(), queue.read(cx).interrupted_count()))
            .filter(|(_, count)| *count > 0);
        let item = metrics::to_px(theme::list_height(ROW_HEIGHT, cx), cx);
        let rows = v_virtual_list(
            cx.entity(),
            "sftp-center-list",
            std::rc::Rc::new(vec![gpui::size(px(1.), item); count]),
            |this, range, _, cx| {
                range
                    .filter_map(|index| this.row(index, cx))
                    .collect::<Vec<_>>()
            },
        )
        .track_scroll(&self.scroll)
        .size_full();
        v_flex()
            .id("sftp-background-list")
            .test_support()
            .gap(metrics::SPACE_2)
            .when_some(interrupted, |view, (owner, interrupted)| {
                view.child(
                    Button::new("sftp-center-interrupted")
                        .label(format!(
                            "{} ({interrupted})",
                            tr(
                                "Review interrupted transfers",
                                "Открыть прерванные передачи"
                            )
                        ))
                        .on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            Shell::focus_transfer_queue(owner, window, cx);
                        }),
                )
            })
            .when(count > 0, |view| {
                view.child(
                    v_flex()
                        .relative()
                        .h((item * count as f32).min(window.viewport_size().height * 0.58))
                        .child(rows)
                        .child(Scrollbar::vertical(&self.scroll)),
                )
            })
            .into_any_element()
    }
}
