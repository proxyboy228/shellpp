//! Each tab owns its RDP connection, optional SSH tunnel and event consumer.
//! Cancellation and lock drop all three together.
mod clipboard;
mod form;
mod route;
mod screen;
#[cfg(test)]
mod tests;
pub(crate) mod trust;
mod tunnel;

use gpui::prelude::*;
use gpui::{
    App, ClickEvent, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, Render,
    SharedString, Subscription, Task, Window, div,
};
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use shellpp_rdp::{Connection, Event, Failure, Input};

use crate::hosts::controls::{ControlButton, ControlKind};
use crate::language::tr;
use crate::panels::widgets;
use crate::session_ui::dialog;
use crate::state::AppState;
use crate::theme::metrics;
use form::Form;
use screen::Screen;

pub(crate) struct TitleChanged(pub String);

pub(crate) struct RdpTab {
    form: Form,
    focus: FocusHandle,
    generation: u64,
    attempt: Option<Attempt>,
    failure: Option<Failure>,
}

struct Attempt {
    target: trust::Target,
    endpoint: SharedString,
    gateway: Option<SharedString>,
    tunnel: Option<tunnel::Tunnel>,
    clipboard: Clipboard,
    connection: Connection,
    _events: Task<()>,
    stage: Stage,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Clipboard {
    Off,
    Waiting,
    Ready,
    Unavailable,
}

fn endpoint(host: &str, port: u16) -> String {
    if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

impl Attempt {
    fn ssh_view(&self, cx: &App) -> Option<Entity<tunnel::TunnelView>> {
        if matches!(self.stage, Stage::Connecting) {
            self.tunnel.as_ref()?.pending(cx)
        } else {
            None
        }
    }

    fn route(&self) -> SharedString {
        match &self.gateway {
            Some(gateway) => format!("{gateway} → {}", self.endpoint).into(),
            None => self.endpoint.clone(),
        }
    }

    fn route_label(&self) -> impl IntoElement + use<> {
        let route = self.route();
        div()
            .id("rdp-route-caption")
            .test_support()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis_middle()
            .text_size(metrics::FONT_SIZE_DENSE)
            .child(route.clone())
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(route.clone()).build(window, cx)
            })
    }
}

enum Stage {
    Connecting,
    Certificate {
        sha256: [u8; 32],
        no_san: bool,
    },
    Authenticating,
    Online {
        screen: Entity<Screen>,
        _release: Subscription,
    },
}

impl EventEmitter<TitleChanged> for RdpTab {}

impl Focusable for RdpTab {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        if let Some(view) = self.attempt.as_ref().and_then(|a| a.ssh_view(cx)) {
            return view.focus_handle(cx);
        }
        match self.attempt.as_ref().map(|a| &a.stage) {
            Some(Stage::Online { screen, .. }) => screen.focus_handle(cx),
            Some(_) => self.focus.clone(),
            None => self.form.focus_handle(cx),
        }
    }
}

impl RdpTab {
    pub(crate) fn new(
        state: Entity<AppState>,
        host: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            form: Form::new(state, host.unwrap_or_default(), window, cx),
            focus: cx.focus_handle(),
            generation: 0,
            attempt: None,
            failure: None,
        }
    }

    /// Also covers a pending connection, which must be cancelled on lock.
    pub(crate) fn is_connected(&self) -> bool {
        self.attempt.is_some()
    }

    pub(crate) fn is_online(&self) -> bool {
        self.attempt
            .as_ref()
            .is_some_and(|attempt| matches!(attempt.stage, Stage::Online { .. }))
    }

    pub(crate) fn deactivate(&mut self, cx: &mut Context<Self>) {
        if let Some(Stage::Online { screen, .. }) = self.attempt.as_ref().map(|a| &a.stage) {
            screen.update(cx, |screen, cx| screen.deactivate(cx));
        }
    }

    pub(crate) fn lock(&mut self, cx: &mut Context<Self>) {
        self.stop(cx);
        self.failure = None;
        self.form.lock();
        cx.notify();
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        self.deactivate(cx);
        if self.attempt.take().is_some() {
            cx.emit(TitleChanged("RDP".into()));
        }
    }

    fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.attempt.is_some() {
            return;
        }
        self.failure = None;
        let Some(mut config) = self.form.take_config(window, cx) else {
            cx.notify();
            return;
        };
        let endpoint = endpoint(&config.host, config.port);
        let clipboard = if config.clipboard {
            Clipboard::Waiting
        } else {
            Clipboard::Off
        };
        let route = self.form.route.resolve(cx);
        let start = route.and_then(|route| {
            // Validate before a gateway opens or a saved pin is selected.
            config.validate()?;
            let target =
                trust::Target::new(&config.host, config.port, route.as_ref().map(|r| &r.0));
            config.certificate_sha256 = target.lookup(self.form.route.state.read(cx))?;
            if let Some((gateway, title)) = route {
                let (tunnel, transport) = tunnel::start(
                    self.form.route.state.clone(),
                    gateway,
                    config.host.clone(),
                    config.port,
                    window,
                    cx,
                )?;
                let connection = Connection::start_over(config, transport)?;
                Ok((connection, Some(title), Some(tunnel), target))
            } else {
                Ok((Connection::start(config)?, None, None, target))
            }
        });
        let (connection, gateway, tunnel, target) = match start {
            Ok(started) => started,
            Err(error) => {
                self.finish(Some(error), window, cx);
                return;
            }
        };
        self.generation += 1;
        let generation = self.generation;
        let events = connection.events();
        let task = cx.spawn_in(window, async move |this, cx| {
            loop {
                let event = events.recv().await.unwrap_or(Event::Disconnected);
                let running = this.update_in(cx, |tab, window, cx| {
                    if generation != tab.generation || tab.attempt.is_none() {
                        return false;
                    }
                    tab.on_event(event, window, cx);
                    tab.attempt.is_some()
                });
                if !matches!(running, Ok(true)) {
                    break;
                }
            }
        });
        cx.emit(TitleChanged(format!("RDP · {endpoint}")));
        self.attempt = Some(Attempt {
            target,
            endpoint: endpoint.into(),
            gateway,
            tunnel,
            clipboard,
            connection,
            _events: task,
            stage: Stage::Connecting,
        });
        window.focus(&self.focus_handle(cx), cx);
        cx.notify();
    }

    fn on_event(&mut self, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        let Some(attempt) = &mut self.attempt else {
            return;
        };
        match event {
            Event::RecheckTrust { expected } => {
                if let Err(error) = attempt.connection.accept_certificate_if(|| {
                    attempt
                        .target
                        .recheck(self.form.route.state.read(cx), expected)
                }) {
                    return self.finish(Some(error), window, cx);
                }
            }
            Event::CheckingCertificate { sha256, no_san } => {
                attempt.stage = Stage::Certificate { sha256, no_san };
            }
            Event::Authenticating => attempt.stage = Stage::Authenticating,
            Event::Connected => {
                let input = attempt.connection.input();
                let screen = cx
                    .new(|cx| Screen::new(input, attempt.clipboard != Clipboard::Off, window, cx));
                let release = cx.subscribe_in(
                    &screen,
                    window,
                    |tab, view, _: &screen::ReleaseFocus, window, cx| {
                        if view.focus_handle(cx).is_focused(window) {
                            window.focus(&tab.focus, cx);
                        }
                    },
                );
                // A background connection must not take focus from another tab.
                if self.focus.contains_focused(window, cx) {
                    window.focus(&screen.focus_handle(cx), cx);
                }
                attempt.stage = Stage::Online {
                    screen,
                    _release: release,
                };
            }
            Event::FrameReady => {
                if let Some(frame) = attempt.connection.take_frame()
                    && let Stage::Online { screen, .. } = &attempt.stage
                {
                    screen.update(cx, |screen, cx| screen.frame(frame, cx));
                }
                return;
            }
            Event::ClipboardReady => {
                if attempt.clipboard != Clipboard::Off
                    && let Stage::Online { screen, .. } = &attempt.stage
                {
                    attempt.clipboard = Clipboard::Ready;
                    screen.update(cx, |screen, cx| screen.clipboard_ready(window, cx));
                }
            }
            Event::ClipboardText { gesture, text } => {
                if attempt.clipboard == Clipboard::Ready
                    && let Stage::Online { screen, .. } = &attempt.stage
                {
                    screen.update(cx, |screen, cx| {
                        screen.clipboard_text(gesture, text, window, cx)
                    });
                }
                return;
            }
            Event::ClipboardFailed { unavailable } => {
                if attempt.clipboard == Clipboard::Off {
                    return;
                }
                if unavailable {
                    attempt.clipboard = Clipboard::Unavailable;
                    if let Stage::Online { screen, .. } = &attempt.stage {
                        screen.update(cx, |screen, _| screen.clipboard_unavailable());
                    }
                }
                let message = if unavailable {
                    tr(
                        "RDP clipboard timed out. Reconnect to enable sharing again.",
                        "Сервер не ответил на запрос буфера. Для обмена подключитесь заново.",
                    )
                } else {
                    tr(
                        "Could not send clipboard text to the RDP server.",
                        "Не удалось передать текст из буфера на RDP-сервер.",
                    )
                };
                crate::shell::show_toast(message, window, cx);
            }
            Event::Disconnected => return self.finish(Some(Failure::Closed), window, cx),
            Event::Failed(error) => return self.finish(Some(error), window, cx),
        }
        cx.notify();
    }

    fn finish(&mut self, failure: Option<Failure>, window: &mut Window, cx: &mut Context<Self>) {
        let focused = self.focus.contains_focused(window, cx);
        self.stop(cx);
        self.failure = failure;
        if focused {
            window.focus(&self.focus_handle(cx), cx);
        }
        cx.notify();
    }

    fn accept_certificate(
        &mut self,
        generation: u64,
        remember: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(attempt) = &mut self.attempt
            && self.generation == generation
            && let Stage::Certificate { sha256, .. } = attempt.stage
        {
            if let Err(error) = attempt.connection.accept_certificate_if(|| {
                attempt
                    .target
                    .confirm(self.form.route.state.read(cx), sha256, remember)
            }) {
                self.finish(Some(error), window, cx);
                return;
            }
            attempt.stage = Stage::Authenticating;
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    fn pending(&self, attempt: &Attempt, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let generation = self.generation;
        let title = match attempt.stage {
            Stage::Certificate { .. } => {
                tr("Verify the RDP certificate", "Проверка сертификата RDP")
            }
            Stage::Authenticating => tr("Signing in…", "Вход в систему…"),
            _ => tr("Connecting…", "Подключение…"),
        };
        let mut content = v_flex()
            .id("rdp-pending")
            .test_support()
            .gap(metrics::SPACE_4)
            .child(dialog::title(title, cx))
            .child(dialog::key_row(
                "rdp-endpoint",
                tr("Server", "Сервер"),
                attempt.endpoint.clone(),
                false,
                cx,
            ))
            .when_some(attempt.gateway.clone(), |content, gateway| {
                content.child(dialog::key_row(
                    "rdp-gateway",
                    tr("Via", "Через"),
                    gateway,
                    false,
                    cx,
                ))
            });
        let mut buttons = vec![
            dialog::button(
                "rdp-cancel",
                tr("Cancel", "Отмена"),
                dialog::Kind::Neutral,
                true,
                cx,
            )
            .on_click(cx.listener(move |tab, _: &ClickEvent, window, cx| {
                if generation == tab.generation {
                    tab.finish(None, window, cx);
                }
            }))
            .into_any_element(),
        ];
        if let Stage::Certificate { sha256, no_san } = &attempt.stage {
            let fingerprint = shellpp_core::sync::fingerprint_text(sha256);
            let reason = if *no_san {
                tr(
                    "This server issued its own certificate without a DNS name or IP address in the SAN.",
                    "Сервер выдал себе сертификат без DNS-имени или IP-адреса в SAN.",
                )
            } else {
                tr(
                    "The certificate issuer is unknown.",
                    "Издатель сертификата неизвестен.",
                )
            };
            content = content
                .child(dialog::body(reason, cx))
                .child(dialog::body(tr(
                    "Compare the full SHA-256 with a trusted server console. Cancel if it differs or you cannot verify it.",
                    "Сверьте весь SHA-256 через доверенную консоль сервера. Если он отличается или проверить его нельзя, отмените подключение.",
                ), cx))
                .child(dialog::key_row(
                    "rdp-fingerprint",
                    tr("SHA-256 fingerprint", "Отпечаток SHA-256"),
                    fingerprint_lines(&fingerprint),
                    true,
                    cx,
                ));
            buttons.push(
                dialog::button(
                    "rdp-accept",
                    tr("Connect once", "Подключиться один раз"),
                    dialog::Kind::Neutral,
                    true,
                    cx,
                )
                .on_click(cx.listener(move |tab, _: &ClickEvent, window, cx| {
                    tab.accept_certificate(generation, false, window, cx);
                }))
                .into_any_element(),
            );
            buttons.push(
                dialog::button(
                    "rdp-remember",
                    tr("Trust and remember", "Доверять и запомнить"),
                    dialog::Kind::Neutral,
                    true,
                    cx,
                )
                .on_click(cx.listener(move |tab, _: &ClickEvent, window, cx| {
                    tab.accept_certificate(generation, true, window, cx);
                }))
                .into_any_element(),
            );
            content = content.child(widgets::caption(tr(
                "Remember on this device for this address, port and route. A different certificate will block sign-in.",
                "Запомнить на этом устройстве для этого адреса, порта и маршрута. При смене сертификата вход будет остановлен.",
            ),cx));
        }
        // No default Enter action for a certificate. Only the explicit button
        // may allow this attempt to continue.
        content.child(dialog::buttons(buttons))
    }

    fn clipboard_control(
        &self,
        state: Clipboard,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let generation = self.generation;
        match state {
            Clipboard::Off => None,
            Clipboard::Unavailable => Some(
                widgets::caption(tr("Clipboard unavailable", "Буфер недоступен"), cx)
                    .id("rdp-clipboard-unavailable")
                    .test_support()
                    .text_color(cx.theme().warning)
                    .into_any_element(),
            ),
            Clipboard::Waiting => Some(
                widgets::caption(tr("Clipboard not ready", "Буфер не готов"), cx)
                    .id("rdp-clipboard-waiting")
                    .test_support()
                    .into_any_element(),
            ),
            Clipboard::Ready => Some(
                ControlButton::new("rdp-send-text", ControlKind::Ghost)
                    .height(metrics::HEIGHT_TAB)
                    .icon(gpui_kit::component::IconName::Copy)
                    .label(tr("Send text", "Отправить текст"))
                    .tooltip(tr(
                        "Clipboard sharing is on. Send local text to the remote clipboard.",
                        "Обмен включён. Передать текст из локального буфера в удалённый.",
                    ))
                    .on_click(cx.listener(move |tab, _: &ClickEvent, window, cx| {
                        if let Some(attempt) = &tab.attempt
                            && tab.generation == generation
                            && attempt.clipboard == Clipboard::Ready
                            && let Stage::Online { screen, .. } = &attempt.stage
                            && window.is_window_active()
                            && !window.has_active_prompt()
                            && tab.focus.contains_focused(window, cx)
                            && tab.form.route.state.read(cx).is_unlocked()
                        {
                            window.focus(&screen.focus_handle(cx), cx);
                            if !screen.update(cx, |screen, cx| screen.share_clipboard(cx)) {
                                crate::shell::show_toast(
                                    tr(
                                        "Could not send clipboard text.",
                                        "Не удалось передать текст из буфера.",
                                    ),
                                    window,
                                    cx,
                                );
                            }
                        }
                    }))
                    .into_any_element(),
            ),
        }
    }

    fn desktop(
        &self,
        attempt: &Attempt,
        screen: Entity<Screen>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let generation = self.generation;
        let toolbar = h_flex()
            .id("rdp-toolbar")
            .test_support()
            .flex_none()
            .flex_wrap()
            .gap(metrics::SPACE_2)
            .px(metrics::SPACE_2)
            .py(metrics::SPACE_1)
            .child(attempt.route_label())
            .child(widgets::caption(
                tr(
                    "Ctrl+Alt+Home · Release keyboard",
                    "Ctrl+Alt+Home · Вернуть управление",
                ),
                cx,
            ))
            .children(self.clipboard_control(attempt.clipboard, cx))
            .child(
                ControlButton::new("rdp-secure-attention", ControlKind::Ghost)
                    .height(metrics::HEIGHT_TAB)
                    .label("Ctrl+Alt+Del")
                    .tooltip(tr(
                        "Send Ctrl+Alt+Del to the remote desktop",
                        "Отправить Ctrl+Alt+Del на удалённый рабочий стол",
                    ))
                    .on_click(cx.listener(move |tab, _: &ClickEvent, window, cx| {
                        if let Some(attempt) = &tab.attempt
                            && tab.generation == generation
                            && let Stage::Online { screen, .. } = &attempt.stage
                        {
                            screen.update(cx, |screen, cx| screen.deactivate(cx));
                            if !attempt.connection.input().send(Input::CtrlAltDel) {
                                crate::shell::show_toast(
                                    tr(
                                        "Could not send Ctrl+Alt+Del.",
                                        "Не удалось отправить Ctrl+Alt+Del.",
                                    ),
                                    window,
                                    cx,
                                );
                            }
                            window.focus(&screen.focus_handle(cx), cx);
                        }
                    })),
            )
            .child(
                ControlButton::new("rdp-disconnect", ControlKind::Neutral)
                    .height(metrics::HEIGHT_TAB)
                    .label(tr("Disconnect", "Отключить"))
                    .on_click(cx.listener(move |tab, _: &ClickEvent, window, cx| {
                        if tab.generation == generation {
                            tab.finish(None, window, cx);
                        }
                    })),
            );
        v_flex()
            .size_full()
            .child(toolbar)
            .child(div().relative().flex_1().min_h_0().min_w_0().child(screen))
    }
}

/// Keep all 32 bytes visible even with larger interface text.
fn fingerprint_lines(value: &str) -> String {
    value
        .split(':')
        .collect::<Vec<_>>()
        .chunks(8)
        .map(|row| row.join(":"))
        .collect::<Vec<_>>()
        .join("\n")
}

impl Render for RdpTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = div()
            .id("rdp-tab")
            .test_support()
            .size_full()
            .track_focus(&self.focus)
            .bg(cx.theme().colors.list)
            .text_color(cx.theme().foreground);
        let content = match &self.attempt {
            Some(
                attempt @ Attempt {
                    stage: Stage::Online { screen, .. },
                    ..
                },
            ) => {
                return root.child(self.desktop(attempt, screen.clone(), cx));
            }
            Some(attempt) => {
                if let Some(view) = attempt.ssh_view(cx) {
                    let generation = self.generation;
                    let toolbar = h_flex()
                        .id("rdp-tunnel-bar")
                        .test_support()
                        .flex_none()
                        .gap(metrics::SPACE_2)
                        .px(metrics::SPACE_2)
                        .py(metrics::SPACE_1)
                        .child(attempt.route_label())
                        .child(
                            ControlButton::new("rdp-cancel-tunnel", ControlKind::Neutral)
                                .height(metrics::HEIGHT_TAB)
                                .label(tr("Cancel", "Отмена"))
                                .on_click(cx.listener(move |tab, _: &ClickEvent, window, cx| {
                                    if tab.generation == generation {
                                        tab.finish(None, window, cx);
                                    }
                                })),
                        );
                    return root.child(
                        v_flex()
                            .size_full()
                            .child(toolbar)
                            .child(div().relative().flex_1().min_h_0().child(view)),
                    );
                }
                self.pending(attempt, cx).into_any_element()
            }
            None => self
                .form
                .render(self.failure, window, cx)
                .into_any_element(),
        };
        root.overflow_y_scroll()
            .when(self.attempt.is_some(), |root| {
                root.key_context(dialog::KEY_CONTEXT).on_action(cx.listener(
                    |tab, _: &dialog::Dismiss, window, cx| {
                        tab.finish(None, window, cx);
                    },
                ))
            })
            .child(
                div()
                    .min_h_full()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .p(metrics::SPACE_4)
                    .child(v_flex().w(dialog::CARD_WIDTH).max_w_full().child(content)),
            )
    }
}
