//! A direct RDP connection belongs to this tab alone. The connection handle
//! and the task consuming its events are dropped together on cancel or lock.
mod form;
mod screen;
#[cfg(test)]
mod tests;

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
    endpoint: SharedString,
    connection: Connection,
    _events: Task<()>,
    stage: Stage,
}

enum Stage {
    Connecting,
    Certificate(String),
    Authenticating,
    Online {
        screen: Entity<Screen>,
        _release: Subscription,
    },
}

impl EventEmitter<TitleChanged> for RdpTab {}

impl Focusable for RdpTab {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self.attempt.as_ref().map(|a| &a.stage) {
            Some(Stage::Online { screen, .. }) => screen.focus_handle(cx),
            Some(_) => self.focus.clone(),
            None => self.form.focus_handle(cx),
        }
    }
}

impl RdpTab {
    pub(crate) fn new(host: Option<String>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            form: Form::new(host.unwrap_or_default(), window, cx),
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
        let Some(config) = self.form.take_config(window, cx) else {
            cx.notify();
            return;
        };
        let endpoint = if config.host.contains(':') {
            format!("[{}]:{}", config.host, config.port)
        } else {
            format!("{}:{}", config.host, config.port)
        };
        let connection = match Connection::start(config) {
            Ok(connection) => connection,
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
            endpoint: endpoint.into(),
            connection,
            _events: task,
            stage: Stage::Connecting,
        });
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn on_event(&mut self, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        let Some(attempt) = &mut self.attempt else {
            return;
        };
        match event {
            Event::CheckingCertificate { sha256 } => {
                attempt.stage = Stage::Certificate(sha256);
            }
            Event::Authenticating => attempt.stage = Stage::Authenticating,
            Event::Connected => {
                let input = attempt.connection.input();
                let screen = cx.new(|cx| Screen::new(input, window, cx));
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

    fn accept_once(&mut self, generation: u64, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(attempt) = &mut self.attempt
            && self.generation == generation
            && matches!(attempt.stage, Stage::Certificate(_))
        {
            if !attempt.connection.accept_certificate() {
                self.finish(Some(Failure::Closed), window, cx);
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
            Stage::Certificate(_) => tr("Verify the RDP certificate", "Проверка сертификата RDP"),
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
            ));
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
        if let Stage::Certificate(fingerprint) = &attempt.stage {
            content = content
                .child(dialog::body(tr(
                    "The certificate issuer is unknown. Check the SHA-256 fingerprint with the administrator over a trusted channel. Cancel if it differs or you cannot verify it.",
                    "Издатель сертификата неизвестен. Сверьте отпечаток SHA-256 с администратором по доверенному каналу. Если отпечаток отличается или проверить его нельзя, отмените подключение.",
                ), cx))
                .child(dialog::key_row(
                    "rdp-fingerprint",
                    tr("SHA-256 fingerprint", "Отпечаток SHA-256"),
                    fingerprint_lines(fingerprint),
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
                    tab.accept_once(generation, window, cx);
                }))
                .into_any_element(),
            );
        }
        // No default Enter action for a certificate. Only the explicit button
        // may allow this attempt to continue.
        content.child(dialog::buttons(buttons))
    }

    fn desktop(
        &self,
        endpoint: SharedString,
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
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(metrics::FONT_SIZE_DENSE)
                    .child(endpoint),
            )
            .child(widgets::caption(
                tr(
                    "Ctrl+Alt+Home · Release keyboard",
                    "Ctrl+Alt+Home · Вернуть управление",
                ),
                cx,
            ))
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
            Some(Attempt {
                stage: Stage::Online { screen, .. },
                endpoint,
                ..
            }) => {
                return root.child(self.desktop(endpoint.clone(), screen.clone(), cx));
            }
            Some(attempt) => self.pending(attempt, cx).into_any_element(),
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
