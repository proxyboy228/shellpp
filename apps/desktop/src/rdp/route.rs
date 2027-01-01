//! Pick a saved SSH gateway without copying its credentials into the RDP form.
use super::*;
use crate::panels::picker;
use crate::sessions::DirectGateway;
use crate::state::{AppStateEvent, HostItem};
use gpui_kit::base::Popup;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::scroll::{Scrollbar, ScrollbarMode};
use shellpp_core::service::dto::RecordRef;

fn ssh_gateway(host: &HostItem) -> DirectGateway {
    DirectGateway {
        id: RecordRef {
            vault_id: host.vault_id,
            record_id: host.record_id,
        },
        address: host.address.clone(),
        port: host.port.unwrap_or(22),
    }
}

struct Search {
    input: Entity<InputState>,
    scroll: gpui::ScrollHandle,
    _subscription: Subscription,
}

pub(super) struct Route {
    pub(super) state: Entity<AppState>,
    pub(super) selected: Option<DirectGateway>,
    search: Option<Search>,
    _updates: Subscription,
}

fn direct() -> &'static str {
    tr("Direct connection", "Прямое подключение")
}

fn matching<'a>(hosts: &'a [HostItem], query: &'a str) -> impl Iterator<Item = &'a HostItem> {
    hosts.iter().filter(|host| {
        !host.address.is_empty()
            && (picker::matches(query, host.title()) || picker::matches(query, &host.address))
    })
}

impl Route {
    pub(super) fn new(state: Entity<AppState>, cx: &mut Context<RdpTab>) -> Self {
        let mut generation = state.read(cx).records_generation();
        let updates = cx.subscribe(&state, move |tab, state, event: &AppStateEvent, cx| {
            if matches!(event, AppStateEvent::RecordsChanged)
                && state.read(cx).records_generation() != generation
            {
                generation = state.read(cx).records_generation();
                let route = &tab.form.route;
                if !tab.is_connected() && (route.search.is_some() || route.selected.is_some()) {
                    cx.notify();
                }
            }
        });
        Self {
            state,
            selected: None,
            search: None,
            _updates: updates,
        }
    }

    /// Only an explicit direct choice returns Ok(None). A missing or edited
    /// gateway must never turn into a local DNS lookup or a direct attempt.
    pub(super) fn resolve(
        &self,
        cx: &App,
    ) -> Result<Option<(DirectGateway, SharedString)>, Failure> {
        let state = self.state.read(cx);
        if !state.is_unlocked() {
            return Err(Failure::Closed);
        }
        let Some(gateway) = &self.selected else {
            return Ok(None);
        };
        let host = state.host(gateway.id.record_id).ok_or(Failure::Tunnel)?;
        let current = ssh_gateway(host);
        if current != *gateway {
            return Err(Failure::Tunnel);
        }
        let address = endpoint(&current.address, current.port);
        let title = match &host.label {
            Some(label) => format!("SSH · {label} · {address}"),
            None => format!("SSH · {address}"),
        };
        Ok(Some((current, title.into())))
    }

    pub(super) fn close(&mut self) {
        self.search = None;
    }

    pub(super) fn search_focus(&self, cx: &App) -> Option<FocusHandle> {
        self.search
            .as_ref()
            .map(|search| search.input.focus_handle(cx))
    }

    pub(super) fn render(
        &self,
        window: &Window,
        cx: &mut Context<RdpTab>,
    ) -> impl IntoElement + use<> {
        let selected = self.resolve(cx);
        let title = match &selected {
            Ok(Some((_, title))) => title.clone(),
            Ok(None) => direct().into(),
            Err(_) => tr("SSH host unavailable", "SSH-хост недоступен").into(),
        };
        let trigger = widgets::select_trigger("rdp-route", None, title, self.search.is_some(), cx)
            .when(selected.is_err(), |trigger| {
                trigger.border_color(cx.theme().danger)
            })
            .on_click(cx.listener(|tab, _: &ClickEvent, window, cx| tab.toggle_routes(window, cx)));
        let mut popup = Popup::new("rdp-route-popup", trigger)
            .w_full()
            .offset(metrics::to_px(metrics::SPACE_1, cx));
        if let Some(search) = &self.search {
            let viewport = window.viewport_size();
            // Match the field inside the tab margin, dialog padding and two
            // one-pixel borders, even when the window narrows at high zoom.
            let (margin, padding) = panel_insets(window, cx);
            let inset = metrics::to_px(margin + padding, cx) + gpui::px(1.);
            let width = metrics::to_px(dialog::CARD_WIDTH, cx).min(viewport.width - inset * 2.);
            // Reserve room for the title, trigger, search and window margins.
            let max_rows = (viewport.height - inset - metrics::scaled(192., cx)).clamp(
                metrics::scaled(52., cx),
                metrics::to_px(widgets::PICKER_MAX_HEIGHT, cx),
            );
            let mut rows = v_flex()
                .id("rdp-gateways")
                .test_support()
                .w_full()
                .max_h(max_rows)
                .track_scroll(&search.scroll)
                .pr(metrics::SPACE_3)
                .overflow_y_scroll();
            let query = search.input.read(cx).value();
            if query.trim().is_empty() {
                rows = rows.child(
                    widgets::dropdown_item(
                        "rdp-direct",
                        None,
                        direct(),
                        None,
                        self.selected.is_none(),
                        cx,
                    )
                    .on_click(cx.listener(
                        |tab, _: &ClickEvent, window, cx| {
                            tab.choose_route(None, window, cx);
                        },
                    )),
                );
            }
            let hosts = self.state.read(cx).hosts();
            let mut matches = matching(&hosts, &query).peekable();
            if matches.peek().is_none() {
                rows = rows.child(div().p(metrics::SPACE_2).child(widgets::caption(
                    tr("No matching SSH hosts", "Подходящих SSH-хостов нет"),
                    cx,
                )));
            }
            for host in matches.by_ref().take(50) {
                let gateway = ssh_gateway(host);
                rows = rows.child(
                    widgets::dropdown_item(
                        format!("rdp-gateway-{}", host.record_id),
                        None,
                        host.title().to_owned(),
                        Some(format!("SSH · {}", endpoint(&gateway.address, gateway.port)).into()),
                        self.selected.as_ref() == Some(&gateway),
                        cx,
                    )
                    .on_click(cx.listener(
                        move |tab, _: &ClickEvent, window, cx| {
                            tab.choose_route(Some(gateway.clone()), window, cx);
                        },
                    )),
                );
            }
            if matches.next().is_some() {
                rows = rows.child(widgets::caption(
                    tr(
                        "Showing the first 50 hosts. Refine your search.",
                        "Показаны первые 50 хостов. Уточните поиск.",
                    ),
                    cx,
                ));
            }
            // The trigger handles its own click. Dismissing on mouse-down
            // there would re-open the menu on mouse-up.
            let bounds = std::rc::Rc::new(std::cell::Cell::new(gpui::Bounds::default()));
            let trigger_bounds = bounds.clone();
            popup =
                popup
                    .on_position(move |_, trigger| trigger_bounds.set(trigger))
                    .content(
                        widgets::dropdown_list("rdp-route-list", cx)
                            .test_support()
                            .w(width)
                            .shadow(crate::theme::shadow_overlay(cx))
                            .child(div().p(metrics::SPACE_1).child(widgets::text_input(
                                &search.input,
                                "rdp-route-search",
                                false,
                                window,
                                cx,
                            )))
                            .child(div().relative().w_full().child(rows).child(
                                Scrollbar::vertical(&search.scroll).mode(ScrollbarMode::Always),
                            ))
                            .key_context(dialog::KEY_CONTEXT)
                            .on_action(cx.listener(|tab, _: &dialog::Dismiss, window, cx| {
                                tab.toggle_routes(window, cx)
                            }))
                            .on_mouse_down_out(cx.listener(
                                move |tab, event: &gpui::MouseDownEvent, _, cx| {
                                    if !bounds.get().contains(&event.position) {
                                        tab.form.route.close();
                                        cx.notify();
                                    }
                                },
                            )),
                    );
        }
        let mut controls = v_flex()
            .id("rdp-routes")
            .w_full()
            .gap(metrics::SPACE_1)
            .child(popup);
        if self.selected.is_some() {
            controls = controls.child(widgets::caption(
                tr(
                    "SSH sign-in is separate. Enter the RDP address as seen by this SSH host.",
                    "Вход по SSH выполняется отдельно. Укажите адрес RDP, доступный с этого SSH-хоста.",
                ),
                cx,
            ).id("rdp-ssh-hint").test_support());
        }
        let error = selected
            .is_err()
            .then(|| tr("Select the SSH host again.", "Выберите SSH-хост заново."));
        widgets::field(tr("Connection", "Подключение"), controls, error, cx)
    }
}

impl RdpTab {
    fn toggle_routes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.form.route.search.is_some() {
            self.form.route.close();
            window.focus(&self.focus_handle(cx), cx);
        } else {
            let input = cx.new(|cx| {
                InputState::new(window, cx).placeholder(tr(
                    "Find an SSH host by name or address",
                    "Найти SSH-хост по имени или адресу",
                ))
            });
            let subscription = cx.subscribe_in(
                &input,
                window,
                |tab, input, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => {
                        if let Some(search) = &tab.form.route.search {
                            search.scroll.set_offset(Default::default());
                        }
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } if !input.read(cx).value().trim().is_empty() => {
                        let hosts = tab.form.route.state.read(cx).hosts();
                        let query = input.read(cx).value();
                        if let Some(host) = matching(&hosts, &query).next() {
                            tab.choose_route(Some(ssh_gateway(host)), window, cx);
                        }
                    }
                    _ => {}
                },
            );
            window.focus(&input.focus_handle(cx), cx);
            self.form.route.search = Some(Search {
                input,
                scroll: gpui::ScrollHandle::new(),
                _subscription: subscription,
            });
        }
        cx.notify();
    }

    fn choose_route(
        &mut self,
        gateway: Option<DirectGateway>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.form.route.search.is_none() || self.is_connected() {
            return;
        }
        if gateway != self.form.route.selected {
            self.form.route.selected = gateway;
            self.form.destination_changed(window, cx);
            self.failure = None;
        }
        self.form.route.close();
        window.focus(&self.focus_handle(cx), cx);
        cx.notify();
    }
}
