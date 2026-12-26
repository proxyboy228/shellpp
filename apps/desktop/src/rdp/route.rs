//! Pick a saved SSH gateway without copying its credentials into the RDP form.
use super::*;
use crate::panels::picker;
use crate::sessions::DirectGateway;
use crate::state::{AppStateEvent, HostItem};
use gpui_kit::component::input::{InputEvent, InputState};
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
    _subscription: Subscription,
}

pub(super) struct Route {
    pub(super) state: Entity<AppState>,
    selected: Option<DirectGateway>,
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
        let mut controls = v_flex()
            .id("rdp-routes")
            .w_full()
            .gap(metrics::SPACE_1)
            .child(trigger);
        if let Some(search) = &self.search {
            let mut rows = v_flex()
                .id("rdp-gateways")
                .w_full()
                .max_h(widgets::PICKER_MAX_HEIGHT)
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
            controls =
                controls
                    .child(
                        widgets::dropdown_list("rdp-route-list", cx)
                            .child(widgets::text_input(
                                &search.input,
                                "rdp-route-search",
                                false,
                                window,
                                cx,
                            ))
                            .child(rows),
                    )
                    .key_context(dialog::KEY_CONTEXT)
                    .on_action(cx.listener(|tab, _: &dialog::Dismiss, window, cx| {
                        tab.toggle_routes(window, cx)
                    }))
                    .on_mouse_down_out(cx.listener(|tab, _, _, cx| {
                        tab.form.route.close();
                        cx.notify();
                    }));
        } else if self.selected.is_some() {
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
                    InputEvent::Change => cx.notify(),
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
            self.form.reset_options();
            self.failure = None;
        }
        self.form.route.close();
        window.focus(&self.focus_handle(cx), cx);
        cx.notify();
    }
}
