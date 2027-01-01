//! Each tab owns its RDP connection, optional SSH tunnel and event consumer.
//! Cancellation and lock drop all three together.
mod clipboard;
mod display;
mod form;
mod pending;
mod reconnect;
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
use gpui_kit::base::ElementExt as _;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use shellpp_rdp::{CertificateReason, Connection, Event, Failure, Input};

use crate::hosts::controls::{ControlButton, ControlKind};
use crate::language::tr;
use crate::panels::widgets;
use crate::session_ui::dialog;
use crate::state::AppState;
use crate::theme::{self, metrics};
use form::Form;
pub(crate) use form::{Profile, read_profiles};
use screen::Screen;

#[cfg(feature = "screenshots")]
pub(crate) use clipboard::files::preview_files;

pub(crate) struct TitleChanged(pub String);

/// A local or synced edit changed a desktop or its local credential.
pub(crate) struct ProfilesChanged;
impl EventEmitter<ProfilesChanged> for AppState {}

pub(crate) fn favorite_profiles(
    state: &mut AppState,
    snapshot: &[Profile],
    ids: &std::collections::HashSet<uuid::Uuid>,
    enabled: bool,
    cx: &mut Context<AppState>,
) -> Result<(), ()> {
    let mut current = read_profiles(state)?;
    if current != snapshot || ids.is_empty() {
        return Err(());
    }
    let mut count = 0;
    for profile in current.iter_mut().filter(|p| ids.contains(&p.id)) {
        profile.set_favorite(enabled);
        count += 1;
    }
    if count != ids.len() {
        return Err(());
    }
    form::write_profiles(state, snapshot, &current, None)?;
    state.reload_rdp_profiles(cx);
    Ok(())
}

/// The confirmation applies to the exact snapshot shown in Hosts. Never
/// overwrite a profile edited in another window while the dialog was open.
pub(crate) fn remove_profiles(
    state: &mut AppState,
    snapshot: &[Profile],
    ids: &std::collections::HashSet<uuid::Uuid>,
    cx: &mut Context<AppState>,
) -> Result<(), ()> {
    let mut current = read_profiles(state)?;
    if current != snapshot {
        return Err(());
    }
    current.retain(|p| !ids.contains(&p.id));
    if snapshot.len() - current.len() != ids.len() {
        return Err(());
    }
    form::write_profiles(state, snapshot, &current, None)?;
    state.reload_rdp_profiles(cx);
    Ok(())
}

pub(crate) struct RdpTab {
    form: Form,
    fullscreen: Option<display::Fullscreen>,
    focus: FocusHandle,
    pending_scroll: gpui::ScrollHandle,
    generation: u64,
    attempt: Option<Attempt>,
    retry_wait: Option<reconnect::Waiting>,
    failure: Option<Failure>,
    #[cfg(any(test, feature = "screenshots"))]
    preview_certificate: bool,
}

struct Attempt {
    target: trust::Target,
    endpoint: SharedString,
    gateway: Option<SharedString>,
    tunnel: Option<tunnel::Tunnel>,
    clipboard: Clipboard,
    clipboard_images: bool,
    clipboard_files: bool,
    files_ready: bool,
    connection: Connection,
    reconnect: Option<reconnect::Policy>,
    password_offer: Option<form::PasswordOffer>,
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

pub(crate) fn endpoint(host: &str, port: u16) -> String {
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
        reason: CertificateReason,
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
        match &self.attempt {
            Some(Attempt {
                stage: Stage::Online { screen, .. },
                password_offer,
                ..
            }) => password_offer
                .as_ref()
                .map_or_else(|| screen.focus_handle(cx), |offer| offer.focus.clone()),
            Some(_) => self.focus.clone(),
            None if self.retry_wait.is_some() => self.focus.clone(),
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
        cx.on_release(|tab, cx| tab.leave_fullscreen(cx)).detach();
        Self {
            form: Form::new(state, host.unwrap_or_default(), window, cx),
            fullscreen: None,
            focus: cx.focus_handle(),
            pending_scroll: gpui::ScrollHandle::new(),
            generation: 0,
            attempt: None,
            retry_wait: None,
            failure: None,
            #[cfg(any(test, feature = "screenshots"))]
            preview_certificate: false,
        }
    }

    pub(crate) fn from_profile(
        state: Entity<AppState>,
        profile: Profile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // Matching by address would lose the user's choice of account or gateway.
        let mut tab = Self::new(state, None, window, cx);
        tab.form.load_profile(profile, window, cx);
        tab
    }

    /// Only an explicit Hosts activation can start a saved connection.
    /// Address suggestions, profile editing and workspace restore never do.
    pub(crate) fn connect_saved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.form.offers_password(cx) {
            self.connect(window, cx);
        }
    }

    /// Also covers a pending connection, which must be cancelled on lock.
    pub(crate) fn is_connected(&self) -> bool {
        self.attempt.is_some() || self.retry_wait.is_some()
    }

    pub(crate) fn is_online(&self) -> bool {
        self.attempt
            .as_ref()
            .is_some_and(|attempt| matches!(attempt.stage, Stage::Online { .. }))
    }

    pub(crate) fn deactivate(&mut self, cx: &mut Context<Self>) {
        if self.is_fullscreen() {
            self.leave_fullscreen(cx);
            cx.notify();
        }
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

    fn drop_attempt(&mut self, cx: &mut Context<Self>) {
        self.deactivate(cx);
        self.form.display.reset_screen();
        self.pending_scroll.set_offset(Default::default());
        self.attempt = None;
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        let connected = self.is_connected();
        self.drop_attempt(cx);
        self.retry_wait = None;
        if connected {
            cx.emit(TitleChanged(self.form.tab_title()));
        }
    }

    fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_connected() {
            return;
        }
        self.failure = None;
        // take_config consumes the masked input, so record the source first.
        let saved = self.form.uses_saved_password(cx);
        let Some(config) = self.form.take_config(window, cx) else {
            cx.notify();
            return;
        };
        self.start(config, saved.then(reconnect::Policy::default), window, cx);
    }

    fn start(
        &mut self,
        mut config: shellpp_rdp::Config,
        reconnect: Option<reconnect::Policy>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let endpoint = endpoint(&config.host, config.port);
        let clipboard_images = config.clipboard && config.clipboard_images;
        let clipboard_files = config.clipboard && config.clipboard_files;
        let clipboard = if config.clipboard {
            Clipboard::Waiting
        } else {
            Clipboard::Off
        };
        let route = self.form.route.resolve(cx);
        let password_offer = self.form.password_offer(&config, reconnect.is_some(), cx);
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
        let focus = self.retry_wait.take().is_none() || self.focus.contains_focused(window, cx);
        cx.emit(TitleChanged(format!("RDP · {endpoint}")));
        self.attempt = Some(Attempt {
            target,
            endpoint: endpoint.into(),
            gateway,
            tunnel,
            clipboard,
            clipboard_images,
            clipboard_files,
            files_ready: false,
            connection,
            reconnect,
            password_offer,
            _events: task,
            stage: Stage::Connecting,
        });
        if focus {
            window.focus(&self.focus_handle(cx), cx);
        }
        cx.notify();
    }

    fn on_event(&mut self, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        let Some(attempt) = &mut self.attempt else {
            return;
        };
        match event {
            Event::RecheckTrust { expected } => {
                if let Err(error) = attempt.connection.accept_certificate_if(|| {
                    self.form.recheck_login(attempt.reconnect.is_some(), cx)?;
                    attempt
                        .target
                        .recheck(self.form.route.state.read(cx), expected)
                }) {
                    return self.finish(Some(error), window, cx);
                }
            }
            Event::CheckingCertificate { sha256, reason } => {
                self.pending_scroll.set_offset(Default::default());
                attempt.stage = Stage::Certificate { sha256, reason };
            }
            Event::Authenticating => attempt.stage = Stage::Authenticating,
            Event::Connected => {
                let input = attempt.connection.input();
                let screen = cx.new(|cx| {
                    Screen::new(
                        input,
                        attempt.clipboard != Clipboard::Off,
                        attempt.clipboard_images,
                        attempt.route(),
                        window,
                        cx,
                    )
                });
                let release = cx.subscribe_in(
                    &screen,
                    window,
                    |tab, view, _: &screen::ReleaseFocus, window, cx| {
                        if view.focus_handle(cx).is_focused(window) {
                            if tab.is_fullscreen() {
                                tab.leave_fullscreen(cx);
                                cx.notify();
                            }
                            window.focus(&tab.focus, cx);
                        }
                    },
                );
                attempt.stage = Stage::Online {
                    screen,
                    _release: release,
                };
                if attempt.password_offer.is_some() {
                    self.expire_password_offer(window, cx);
                }
                // A background connection must not take focus from another tab.
                if self.focus.contains_focused(window, cx) {
                    window.focus(&self.focus_handle(cx), cx);
                }
            }
            Event::FrameReady => {
                if let Some(frame) = attempt.connection.take_frame()
                    && let Stage::Online { screen, .. } = &attempt.stage
                {
                    if self.form.display.frame_size(frame.width, frame.height) {
                        cx.notify();
                    }
                    screen.update(cx, |screen, cx| screen.frame(frame, cx));
                }
                return;
            }
            Event::ClipboardReady { files } => {
                if attempt.clipboard != Clipboard::Off
                    && let Stage::Online { screen, .. } = &attempt.stage
                {
                    attempt.clipboard = Clipboard::Ready;
                    attempt.files_ready = files && attempt.clipboard_files;
                    screen.update(cx, |screen, cx| {
                        screen.clipboard_ready(attempt.files_ready, cx)
                    });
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
            Event::ClipboardImage { gesture, image } => {
                if attempt.clipboard_images
                    && attempt.clipboard == Clipboard::Ready
                    && let Stage::Online { screen, .. } = &attempt.stage
                {
                    screen.update(cx, |screen, cx| {
                        screen.clipboard_image(gesture, image, window, cx)
                    });
                }
                return;
            }
            Event::ClipboardFiles { gesture, files } => {
                if attempt.files_ready
                    && attempt.clipboard == Clipboard::Ready
                    && let Stage::Online { screen, .. } = &attempt.stage
                {
                    screen.update(cx, |screen, cx| {
                        screen.clipboard_files(gesture, files, window, cx)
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
                    attempt.files_ready = false;
                    if let Stage::Online { screen, .. } = &attempt.stage {
                        screen.update(cx, |screen, cx| screen.clipboard_unavailable(cx));
                    }
                }
                let message = if unavailable {
                    tr(
                        "RDP clipboard timed out. Reconnect to enable sharing again.",
                        "Сервер не ответил на запрос буфера. Для обмена подключитесь заново.",
                    )
                } else {
                    tr(
                        "RDP clipboard transfer failed. Check whether the server supports this format.",
                        "Не удалось передать данные через буфер RDP. Проверьте, поддерживает ли сервер этот формат.",
                    )
                };
                crate::shell::show_toast(message, window, cx);
            }
            Event::Disconnected => return self.finish(Some(Failure::Closed), window, cx),
            Event::Failed(error) => {
                if !self.schedule_retry(error, window, cx) {
                    self.finish(Some(error), window, cx);
                }
                return;
            }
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
                self.form.recheck_login(attempt.reconnect.is_some(), cx)?;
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
                            if !screen.update(cx, |screen, cx| screen.share_clipboard(window, cx)) {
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
        if let Some(offer) = &attempt.password_offer {
            return div()
                .relative()
                .size_full()
                .child(screen)
                .child(offer.dialog(generation, cx))
                .into_any_element();
        }
        let fullscreen = self.is_fullscreen();
        let surface = self.form.display.surface(screen.clone(), generation, cx);
        if fullscreen {
            return self.fullscreen_view(surface, cx).into_any_element();
        }
        let toolbar = session_bar(cx)
            .id("rdp-toolbar")
            .test_support()
            .flex_wrap()
            .child(attempt.route_label())
            .child(widgets::caption(
                tr(
                    "Ctrl+Alt+Home · Release keyboard",
                    "Ctrl+Alt+Home · Вернуть управление",
                ),
                cx,
            ))
            .children(self.clipboard_control(attempt.clipboard, cx))
            .when(
                attempt.files_ready && attempt.clipboard == Clipboard::Ready,
                |bar| {
                    bar.child(
                        ControlButton::new("rdp-send-files", ControlKind::Ghost)
                            .height(metrics::HEIGHT_TAB)
                            .label(tr("Paste files…", "Вставить файлы…"))
                            .tooltip(tr(
                                "Choose local files to paste into the remote desktop.",
                                "Выбрать локальные файлы для вставки на удалённом компьютере.",
                            ))
                            .on_click(cx.listener(move |tab, _: &ClickEvent, window, cx| {
                                if let Some(attempt) = &tab.attempt
                                    && tab.generation == generation
                                    && attempt.files_ready
                                    && attempt.clipboard == Clipboard::Ready
                                    && let Stage::Online { screen, .. } = &attempt.stage
                                    && window.is_window_active()
                                    && !window.has_active_prompt()
                                    && tab.focus.contains_focused(window, cx)
                                    && tab.form.route.state.read(cx).is_unlocked()
                                {
                                    window.focus(&screen.focus_handle(cx), cx);
                                    screen.update(cx, |screen, cx| screen.choose_files(window, cx));
                                }
                            })),
                    )
                },
            )
            .children(self.reconnect_control(attempt, cx))
            .child(self.form.display.picker(Some(generation), cx))
            .child(self.fullscreen_button(false, cx))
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
            .child(surface)
            .into_any_element()
    }
}

fn session_bar(cx: &App) -> gpui::Div {
    h_flex()
        .flex_none()
        .gap(metrics::SPACE_2)
        .px(metrics::SPACE_3)
        .py(metrics::SPACE_1)
        .bg(cx.theme().sidebar)
        .border_b_1()
        .border_color(cx.theme().border)
        .child(
            gpui_kit::component::Icon::new(gpui_kit::assets::IconName::Monitor)
                .size(metrics::FONT_SIZE_HEADING)
                .flex_none()
                .text_color(cx.theme().muted_foreground),
        )
}

/// At 960 × 600 and 150–200% zoom the tab has just 256–356 logical px
/// below the tab bar. Recover space from the frame, never from text or controls.
fn compact_panel(window: &Window, cx: &App) -> bool {
    window.viewport_size().height <= metrics::scaled(400., cx)
}

fn panel_insets(window: &Window, cx: &App) -> (gpui::Rems, gpui::Rems) {
    if compact_panel(window, cx) {
        (metrics::SPACE_1, metrics::SPACE_1)
    } else {
        (metrics::SPACE_4, metrics::SPACE_5)
    }
}

/// Keep the same content width as the route picker, inside the panel's
/// padding and the two one-pixel borders.
fn panel(window: &Window, cx: &App) -> gpui::Div {
    let (_, padding) = panel_insets(window, cx);
    v_flex()
        .w(metrics::to_px(dialog::CARD_WIDTH + padding * 2., cx) + gpui::px(2.))
        .max_w_full()
        .p(padding)
        .bg(cx.theme().popover)
        .text_color(cx.theme().popover_foreground)
        .border_1()
        .border_color(cx.theme().border)
        .rounded(metrics::RADIUS_OVERLAY)
        .shadow(theme::shadow_modal(cx))
}

/// On a popover the neutral fill and the panel can be the same color.
fn neutral_button(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    cx: &App,
) -> gpui_kit::component::button::Button {
    dialog::button(id, label, dialog::Kind::Neutral, true, cx)
        .border_1()
        .border_color(cx.theme().input)
}

fn footer(buttons: impl IntoIterator<Item = gpui::AnyElement>, cx: &App) -> gpui::Div {
    dialog::buttons(buttons)
        .flex_none()
        .border_t_1()
        .border_color(cx.theme().border)
        .pt(metrics::SPACE_4)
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
            .relative()
            .on_prepaint(self.form.display.observe_tab())
            .track_focus(&self.focus)
            .bg(cx.theme().colors.list)
            .text_color(cx.theme().foreground);
        let pending = match &self.attempt {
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
                    let toolbar = session_bar(cx)
                        .id("rdp-tunnel-bar")
                        .test_support()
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
                Some(self.pending(
                    &attempt.stage,
                    attempt.endpoint.clone(),
                    attempt.gateway.clone(),
                    window,
                    cx,
                ))
            }
            #[cfg(any(test, feature = "screenshots"))]
            None if self.preview_certificate => Some(self.preview_panel(window, cx)),
            None => self.retry_wait.as_ref().map(|wait| {
                self.pending(
                    &Stage::Connecting,
                    wait.endpoint.clone(),
                    wait.gateway.clone(),
                    window,
                    cx,
                )
            }),
        };
        let (margin, _) = panel_insets(window, cx);
        let root = root
            .bg(cx.theme().background)
            .flex()
            .items_center()
            .justify_center()
            .p(margin);
        if let Some(pending) = pending {
            return root
                .key_context(dialog::KEY_CONTEXT)
                .on_key_down(cx.listener(|tab, event, window, cx| {
                    dialog::scroll_body(&tab.pending_scroll, event, window, cx);
                }))
                .on_action(cx.listener(|tab, _: &dialog::Dismiss, window, cx| {
                    tab.cancel_pending(window, cx);
                }))
                .child(pending);
        }
        root.child(self.form.render(self.failure, window, cx))
    }
}
