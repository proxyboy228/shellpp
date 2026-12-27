//! Remote Desktop views belong to a single window. A private SSH tunnel
//! never becomes a terminal pane, broadcast target or workspace snapshot.
use super::*;
use crate::hosts::controls::{ControlButton, ControlKind};
use crate::language::tr;
use crate::panels::widgets;
use crate::rdp::{RdpTab, TitleChanged};
use gpui::Focusable as _;

pub(super) fn status(tab: &RdpTab) -> Option<PaneStatus> {
    if tab.is_online() {
        Some(PaneStatus::Connected)
    } else {
        tab.is_connected().then_some(PaneStatus::Connecting)
    }
}

impl Shell {
    pub(super) fn open_rdp_panel(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.flush_panel(cx);
        self.panel_subscriptions.clear();
        self.panel = Some(Panel::Rdp {
            id,
            connect: cx.focus_handle().tab_stop(true),
        });
        cx.notify();
    }

    pub(super) fn rdp_panel(
        &self,
        id: Uuid,
        connect: &FocusHandle,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let profile = self.hosts.read(cx).profile(id)?;
        let d = &profile.details;
        let field =
            |label, value: String| widgets::field(label, div().w_full().child(value), None, cx);
        let route = match profile.gateway() {
            Some((address, port)) => format!("SSH · {}", crate::rdp::endpoint(address, port)),
            None => tr("Direct connection", "Прямое подключение").to_owned(),
        };
        let weak = self.hosts.downgrade();
        let favorite = profile.favorite();
        let header = DetailsHeader::new(tr("RDP host details", "Сведения о хосте RDP"))
            .menu(move |menu, window, cx| {
                let weak = weak.clone();
                hosts::menu::build_popup(
                    menu,
                    hosts::menu::profile_actions(1, true, favorite),
                    std::rc::Rc::new(move |command, window, cx| {
                        let _ = weak.update(cx, |screen, cx| {
                            screen.run_command(command, vec![id], window, cx)
                        });
                    }),
                    window,
                    cx,
                )
            })
            .on_collapse(cx.listener(|shell, _, window, cx| shell.close_rdp_panel(window, cx)));
        let connect = ControlButton::new(
            "rdp-details-connect",
            if self.search_has_address {
                ControlKind::Neutral
            } else {
                ControlKind::Accent
            },
        )
        .focus_handle(connect.clone())
        .icon(Lucide::Monitor)
        .label(if profile.saved_password() {
            tr("Connect", "Подключиться")
        } else {
            tr("Open RDP…", "Открыть RDP…")
        })
        .on_click(cx.listener(move |shell, event: &ClickEvent, window, cx| {
            shell.open_desktop(id, event.modifiers().alt, window, cx);
        }));
        let fields = widgets::block("rdp-details-fields", None, cx)
            .child(
                div()
                    .font_weight(metrics::FONT_WEIGHT_SEMIBOLD)
                    .child(profile.name.clone()),
            )
            .child(field(
                tr("Server", "Сервер"),
                crate::rdp::endpoint(&d.host, d.port),
            ))
            .child(field(tr("Username", "Пользователь"), d.username.clone()))
            .when(!d.domain.is_empty(), |block| {
                block.child(field(tr("Domain", "Домен"), d.domain.clone()))
            })
            .child(field(tr("Route", "Маршрут"), route))
            .when_some(
                profile
                    .group_id
                    .filter(|id| self.state.read(cx).group(*id).is_some()),
                |block, id| {
                    block.child(field(
                        tr("Group", "Группа"),
                        self.state.read(cx).group_path_label(id),
                    ))
                },
            )
            .when(!profile.tags.is_empty(), |block| {
                block.child(field(tr("Tags", "Теги"), profile.tags.join(", ")))
            });
        let hint = if profile.saved_password() {
            tr(
                "Password saved on this device. Edit the profile to change or forget it.",
                "Пароль сохранён на этом устройстве. В профиле его можно изменить или удалить.",
            )
        } else {
            tr(
                "Saved on this device. Open the profile to edit it or enter your password.",
                "Профиль сохранён на этом устройстве. Откройте его, чтобы изменить настройки или ввести пароль.",
            )
        };
        let body = v_flex()
            .id("rdp-details-body")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p(metrics::SPACE_4)
            .gap(metrics::SPACE_3)
            .child(fields)
            .child(widgets::caption(hint, cx));
        Some(
            v_flex()
                .id("rdp-details")
                .test_support()
                .size_full()
                .text_color(cx.theme().foreground)
                .text_size(metrics::FONT_SIZE_BODY)
                .on_key_down(cx.listener(|shell, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.key == "escape" {
                        cx.stop_propagation();
                        shell.close_rdp_panel(window, cx);
                    }
                }))
                .child(header)
                .child(body)
                .child(
                    h_flex()
                        .flex_none()
                        .flex_wrap()
                        .gap(metrics::SPACE_2)
                        .p(metrics::SPACE_4)
                        .justify_end()
                        .when(profile.saved_password(), |row| {
                            row.child(
                                ControlButton::new("rdp-details-edit", ControlKind::Ghost)
                                    .label(tr("Edit…", "Изменить…"))
                                    .on_click(cx.listener(
                                        move |shell, _: &ClickEvent, window, cx| {
                                            if let Some(profile) =
                                                shell.hosts.read(cx).profile(id).cloned()
                                            {
                                                shell.open_rdp_profile(profile, false, window, cx);
                                            }
                                        },
                                    )),
                            )
                        })
                        .child(connect),
                )
                .into_any_element(),
        )
    }

    pub(super) fn close_rdp_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_panel(cx);
        self.hosts.focus_handle(cx).focus(window, cx);
    }

    pub(super) fn open_desktop(
        &mut self,
        id: Uuid,
        new_window: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(profile) = self.hosts.read(cx).profile(id).cloned() else {
            return;
        };
        if new_window {
            windows::open_in_new_window(
                self.state.clone(),
                window,
                cx,
                move |shell, window, cx| {
                    shell.open_rdp_profile(profile, true, window, cx);
                },
            );
        } else {
            self.open_rdp_profile(profile, true, window, cx);
        }
    }

    pub(super) fn open_rdp_profile(
        &mut self,
        profile: crate::rdp::Profile,
        connect: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<SessionId> {
        if !self.state.read(cx).is_unlocked()
            || !crate::rdp::read_profiles(self.state.read(cx))
                .is_ok_and(|list| list.contains(&profile))
        {
            self.toast(tr("RDP profile unavailable", "Профиль RDP недоступен"), cx);
            return None;
        }
        let title = sessions::clean_title(&profile.name).unwrap_or_else(|| "RDP".into());
        let id = self
            .sessions
            .open(SessionRequest::new(SessionKind::Rdp).title(title));
        let tab = cx.new(|cx| RdpTab::from_profile(self.state.clone(), profile, window, cx));
        let view = Self::observe_rdp(id, tab.clone(), cx);
        self.contents.push((
            id,
            TabContent::Rdp {
                prefill: None,
                view: Some(view),
            },
        ));
        self.after_open(id, cx);
        if connect {
            tab.update(cx, |tab, cx| tab.connect_saved(window, cx));
        }
        Some(id)
    }

    pub(crate) fn rdp_tabs(&self) -> impl Iterator<Item = &Entity<RdpTab>> {
        self.contents
            .iter()
            .filter_map(|(_, content)| match content {
                TabContent::Rdp {
                    view: Some((tab, _)),
                    ..
                } => Some(tab),
                _ => None,
            })
    }

    pub(super) fn lock_rdp_tabs(&self, cx: &mut Context<Self>) {
        for tab in self.rdp_tabs() {
            tab.update(cx, |tab, cx| tab.lock(cx));
        }
    }

    /// Returning to Vaults via a panel and starting Rename can bypass the
    /// usual tab focus path. Release held remote keys on those paths too.
    pub(super) fn switch_content(&mut self, next: TopTab, cx: &mut Context<Self>) {
        if self.top_tab != next
            && let TopTab::Session(id) = self.top_tab
            && let Some(TabContent::Rdp {
                view: Some((tab, _)),
                ..
            }) = self.content(id)
        {
            tab.update(cx, |tab, cx| tab.deactivate(cx));
        }
        self.top_tab = next;
    }

    pub(super) fn prepare_rdp_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let TopTab::Session(id) = self.top_tab else {
            return;
        };
        let Some((_, TabContent::Rdp { prefill, view })) =
            self.contents.iter_mut().find(|(key, _)| *key == id)
        else {
            return;
        };
        if !self.state.read(cx).is_unlocked() {
            return;
        }
        let (tab, _) = view.get_or_insert_with(|| {
            let host = prefill.take().and_then(|host| {
                self.state
                    .read(cx)
                    .host(host)
                    .map(|host| host.address.clone())
            });
            let tab = cx.new(|cx| RdpTab::new(self.state.clone(), host, window, cx));
            Self::observe_rdp(id, tab, cx)
        });
        if self.focus_page && !window.has_active_dialog(cx) {
            self.focus_page = false;
            let shell = cx.weak_entity();
            let tab = tab.downgrade();
            window.defer(cx, move |window, cx| {
                let (Some(shell), Some(tab)) = (shell.upgrade(), tab.upgrade()) else {
                    return;
                };
                let shell = shell.read(cx);
                if shell.state.read(cx).is_unlocked()
                    && shell.top_tab == TopTab::Session(id)
                    && shell.renaming.is_none()
                    && shell.search.is_none()
                    && !window.has_active_dialog(cx)
                {
                    window.focus(&tab.read(cx).focus_handle(cx), cx);
                }
            });
        }
    }

    fn observe_rdp(
        id: SessionId,
        tab: Entity<RdpTab>,
        cx: &mut Context<Self>,
    ) -> (Entity<RdpTab>, [Subscription; 2]) {
        let title_changed = cx.subscribe(&tab, move |shell, _, event: &TitleChanged, cx| {
            let title = sessions::clean_title(&event.0)
                .unwrap_or_else(|| SessionKind::Rdp.default_title().to_owned());
            if shell
                .sessions
                .retitle(id, title.into(), SessionKind::Rdp.default_icon())
            {
                cx.notify();
            }
        });
        // Text edits and incoming frames do not change the tab strip.
        let snapshot = |tab: &RdpTab| (status(tab), tab.is_fullscreen());
        let mut last = snapshot(tab.read(cx));
        let status_changed = cx.observe(&tab, move |_, tab, cx| {
            let current = snapshot(tab.read(cx));
            if current != last {
                last = current;
                cx.notify();
            }
        });
        (tab, [title_changed, status_changed])
    }
}
