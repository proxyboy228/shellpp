//! RDP profile editor and per-connection permissions.

use super::*;
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Icon, IconName, Sizable as _};
use shellpp_rdp::Config;
mod profiles;
use profiles::Page;
pub(super) use profiles::PasswordOffer;
pub(super) use profiles::write as write_profiles;
pub(crate) use profiles::{Profile, read as read_profiles};

/// Keep the actions in reach when large text makes the fields taller than the tab.
fn form_panel<const N: usize>(
    id: &'static str,
    body: impl IntoElement,
    buttons: [gpui::AnyElement; N],
    window: &Window,
    cx: &App,
) -> gpui::Div {
    // Let the focus ring extend past the fields inside the scroll clip.
    let outset = metrics::FOCUS_RING_OFFSET + metrics::FOCUS_RING_WIDTH;
    let compact = compact_panel(window, cx);
    panel(window, cx)
        .max_h_full()
        .gap(if compact {
            metrics::SPACE_1
        } else {
            metrics::SPACE_3
        })
        .child(
            div()
                .id(id)
                .test_support()
                .min_h_0()
                .mx(-outset)
                .px(outset)
                .overflow_y_scroll()
                .child(body),
        )
        .when(N > 0, |view| {
            view.child(footer(buttons, cx).when(compact, |row| row.pt(metrics::SPACE_1)))
        })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Host,
    Port,
    Username,
    Domain,
    Password,
}

impl Field {
    fn label(self) -> &'static str {
        match self {
            Self::Host => tr("Host or IP address", "Имя хоста или IP-адрес"),
            Self::Port => tr("Port", "Порт"),
            Self::Username => tr("Username", "Имя пользователя"),
            Self::Domain => tr("Domain (optional)", "Домен (необязательно)"),
            Self::Password => tr("Password", "Пароль"),
        }
    }

    fn error(self) -> &'static str {
        match self {
            Self::Host => tr(
                "Enter a host without a scheme or port.",
                "Укажите адрес без схемы и порта.",
            ),
            Self::Port => tr("Use 1–65535.", "От 1 до 65535."),
            Self::Username => tr("Enter a username.", "Укажите имя пользователя."),
            Self::Domain => tr(
                "Specify the domain only once.",
                "Укажите домен только один раз.",
            ),
            Self::Password => tr("Enter a password.", "Введите пароль."),
        }
    }
}

struct Entry {
    input: Entity<InputState>,
    _subscription: Subscription,
}

impl Entry {
    fn new(field: Field, value: String, window: &mut Window, cx: &mut Context<RdpTab>) -> Self {
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(value)
                .masked(field == Field::Password)
        });
        let subscription = cx.subscribe_in(
            &input,
            window,
            move |tab, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => tab.connect(window, cx),
                InputEvent::Change => {
                    if tab.form.invalid == Some(field) {
                        tab.form.invalid = None;
                        cx.notify();
                    }
                    if field != Field::Password && tab.failure.take().is_some() {
                        cx.notify();
                    }
                    if matches!(field, Field::Username | Field::Domain) {
                        cx.notify();
                    }
                    if matches!(field, Field::Host | Field::Port) {
                        tab.form.destination_changed(window, cx);
                        cx.notify();
                    }
                }
                _ => {}
            },
        );
        Self {
            input,
            _subscription: subscription,
        }
    }

    fn text(&self, cx: &App) -> String {
        self.input.read(cx).value().trim().to_owned()
    }
}

pub(super) struct Form {
    pub(super) display: display::Display,
    profile: Option<Profile>,
    page: Option<Page>,
    pub(super) route: route::Route,
    host: Entry,
    port: Entry,
    username: Entry,
    domain: Entry,
    password: Option<Entry>,
    allow_tls_only: bool,
    clipboard: bool,
    clipboard_images: bool,
    clipboard_files: bool,
    invalid: Option<Field>,
}

impl Form {
    pub(super) fn new(
        state: Entity<AppState>,
        host: String,
        window: &mut Window,
        cx: &mut Context<RdpTab>,
    ) -> Self {
        let mut form = Self {
            display: display::Display::default(),
            profile: None,
            page: None,
            route: route::Route::new(state, cx),
            host: Entry::new(Field::Host, host, window, cx),
            port: Entry::new(Field::Port, "3389".into(), window, cx),
            username: Entry::new(Field::Username, String::new(), window, cx),
            domain: Entry::new(Field::Domain, String::new(), window, cx),
            password: Some(Entry::new(Field::Password, String::new(), window, cx)),
            allow_tls_only: false,
            clipboard: false,
            clipboard_images: false,
            clipboard_files: false,
            invalid: None,
        };
        form.prefill(window, cx);
        form
    }

    pub(super) fn tab_title(&self) -> String {
        self.profile
            .as_ref()
            .map(|profile| profile.name.clone())
            .unwrap_or_else(|| "RDP".into())
    }

    pub(super) fn lock(&mut self) {
        // Lock can arrive without a Window. Discard both the masked editor
        // (including its undo history) and its Enter subscription.
        self.password = None;
        // A pending host choice must survive lock. Dropping it would expose
        // the prefilled address with a direct route on unlock.
        if self.page.as_ref().is_some_and(|page| page.host.is_none()) {
            self.page = None;
        } else if let Some(page) = &mut self.page {
            page.deleting = None;
        }
        self.route.close();
        self.reset_options();
        self.invalid = None;
    }

    /// Permissions belong to this endpoint and route alone.
    pub(super) fn reset_options(&mut self) {
        self.allow_tls_only = false;
        self.clipboard = false;
        self.clipboard_images = false;
        self.clipboard_files = false;
    }

    pub(super) fn destination_changed(&mut self, window: &mut Window, cx: &mut Context<RdpTab>) {
        self.reset_options();
        if self.password.is_some() {
            // Replace the editor as well as its undo history.
            self.password = Some(Entry::new(Field::Password, String::new(), window, cx));
        }
    }

    pub(super) fn focus_handle(&self, cx: &App) -> FocusHandle {
        if let Some(page) = &self.page {
            page.input.focus_handle(cx)
        } else if let Some(search) = self.route.search_focus(cx) {
            search
        } else if self.host.text(cx).is_empty() {
            self.host.input.focus_handle(cx)
        } else if let Some(password) = &self.password
            && !self.username.text(cx).is_empty()
        {
            password.input.focus_handle(cx)
        } else {
            self.username.input.focus_handle(cx)
        }
    }

    fn input(&self, field: Field) -> &Entity<InputState> {
        let entry = match field {
            Field::Host => &self.host,
            Field::Port => &self.port,
            Field::Username => &self.username,
            Field::Domain => &self.domain,
            Field::Password => self.password.as_ref().expect("visible RDP form"),
        };
        &entry.input
    }

    fn details(&self, cx: &App) -> Result<profiles::Details, Field> {
        let host = self.host.text(cx);
        let host = match host.strip_prefix('[').and_then(|v| v.strip_suffix(']')) {
            Some(ip) if ip.parse::<std::net::Ipv6Addr>().is_ok() => ip.to_owned(),
            _ => host,
        };
        if host.is_empty()
            || host.contains(['/', '@', '[', ']'])
            || host.contains(char::is_whitespace)
            || (host.contains(':') && host.parse::<std::net::Ipv6Addr>().is_err())
        {
            return Err(Field::Host);
        }
        let port = self
            .port
            .text(cx)
            .parse::<u16>()
            .ok()
            .filter(|p| *p != 0)
            .ok_or(Field::Port)?;
        let username = self.username.text(cx);
        if username.is_empty() || username.contains(char::is_control) {
            return Err(Field::Username);
        }
        let domain = self.domain.text(cx);
        if !domain.is_empty() && username.contains('\\') {
            return Err(Field::Domain);
        }
        Ok(profiles::Details {
            host,
            port,
            username,
            domain,
        })
    }

    pub(super) fn uses_saved_password(&self, cx: &App) -> bool {
        self.password
            .as_ref()
            .is_some_and(|entry| entry.input.read(cx).text().len() == 0)
    }

    pub(super) fn saved_login(&self, cx: &App) -> bool {
        self.route.state.read(cx).is_unlocked()
            && self.uses_saved_password(cx)
            && self.offers_password(cx)
    }

    pub(super) fn retry_config(&self, window: &Window, cx: &App) -> Option<Config> {
        if !self.saved_login(cx) {
            return None;
        }
        // Re-read the exact saved revision without touching a password field
        // or moving focus if another tab is now active.
        self.config(window, cx).ok()
    }

    fn config(&self, window: &Window, cx: &App) -> Result<Config, Field> {
        let profiles::Details {
            host,
            port,
            username,
            domain,
        } = self.details(cx)?;
        let password = self.input(Field::Password).read(cx);
        let password = if password.text().len() == 0 {
            self.saved_password(cx).ok_or(Field::Password)?
        } else {
            crate::lock::secret_text(password)
        };
        let (width, height) = self.display.dimensions(window, cx);
        Ok(Config {
            host,
            port,
            username,
            domain: (!domain.is_empty()).then_some(domain),
            password,
            certificate_sha256: None,
            allow_tls_only: self.allow_tls_only,
            clipboard: self.clipboard,
            clipboard_images: self.clipboard && self.clipboard_images,
            clipboard_files: self.clipboard && self.clipboard_files,
            width,
            height,
        })
    }

    pub(super) fn take_config(
        &mut self,
        window: &mut Window,
        cx: &mut Context<RdpTab>,
    ) -> Option<Config> {
        self.password.as_ref()?;
        if self.page.is_some() || self.route.search_focus(cx).is_some() {
            return None;
        }
        match self.config(window, cx) {
            Ok(config) => {
                self.invalid = None;
                self.input(Field::Password)
                    .update(cx, |input, cx| input.set_value("", window, cx));
                Some(config)
            }
            Err(field) => {
                self.invalid = Some(field);
                self.input(field)
                    .update(cx, |input, cx| input.focus(window, cx));
                None
            }
        }
    }

    pub(super) fn render(
        &mut self,
        failure: Option<Failure>,
        window: &mut Window,
        cx: &mut Context<RdpTab>,
    ) -> impl IntoElement + use<> {
        self.password
            .get_or_insert_with(|| Entry::new(Field::Password, String::new(), window, cx));
        if let Some(page) = &self.page {
            return self.render_profiles(page, window, cx).into_any_element();
        }
        let route = self.route.render(window, cx);
        let field = |key: Field, id: &'static str| {
            let input = self.input(key);
            let invalid = self.invalid == Some(key);
            let label = if key == Field::Password && self.offers_password(cx) {
                tr("Password (saved)", "Пароль (сохранён)")
            } else {
                key.label()
            };
            let control = widgets::text_input_with(
                Input::new(input).aria_label(label),
                input,
                id,
                invalid,
                window,
                cx,
            );
            widgets::field(label, control, invalid.then(|| key.error()), cx)
        };
        let endpoint = h_flex()
            .items_start()
            .gap(metrics::SPACE_3)
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .child(field(Field::Host, "rdp-host")),
            )
            .child(
                div()
                    .w(metrics::rpx(100.))
                    .flex_none()
                    .child(field(Field::Port, "rdp-port")),
            );
        let account = h_flex()
            .items_start()
            .gap(metrics::SPACE_3)
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .child(field(Field::Username, "rdp-username")),
            )
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .child(field(Field::Domain, "rdp-domain")),
            );
        let password = field(Field::Password, "rdp-password");
        let password_and_resolution = h_flex()
            .items_start()
            .gap(metrics::SPACE_3)
            .child(div().min_w_0().flex_1().child(password))
            .child(
                div()
                    .flex_none()
                    .w(metrics::rpx(156.))
                    .child(widgets::field(
                        tr("Resolution", "Разрешение"),
                        self.display.picker(None, cx),
                        None,
                        cx,
                    )),
            );
        let label = if failure.is_some() {
            tr("Reconnect", "Переподключиться")
        } else {
            tr("Connect", "Подключиться")
        };
        let submit = dialog::button(
            "rdp-connect",
            label,
            dialog::Kind::Accent,
            self.route.search_focus(cx).is_none(),
            cx,
        )
        .on_click(cx.listener(|tab, _: &ClickEvent, window, cx| tab.connect(window, cx)));
        let save = neutral_button(
            "rdp-save-profile",
            if self.profile.is_some() {
                tr("Edit profile…", "Изменить профиль…")
            } else {
                tr("Save to Hosts…", "Сохранить в «Хосты»…")
            },
            cx,
        )
        .on_click(cx.listener(|tab, _: &ClickEvent, window, cx| tab.profiles(true, window, cx)));
        let title = self
            .profile
            .as_ref()
            .map(|p| p.name.as_str())
            .unwrap_or_else(|| tr("Remote desktop", "Удалённый рабочий стол"));
        let body = v_flex()
            .id("rdp-form")
            .test_support()
            .gap(
                if window.viewport_size().height <= metrics::to_px(metrics::rpx(640.), cx) {
                    metrics::SPACE_2
                } else {
                    metrics::SPACE_3
                },
            )
            .child(
                heading(title.to_owned(), cx).child(
                    ControlButton::new("rdp-profiles", ControlKind::Ghost)
                        .height(metrics::HEIGHT_TAB)
                        .icon(Lucide::List)
                        .label(tr("Saved desktops…", "Профили…"))
                        .on_click(cx.listener(|tab, _: &ClickEvent, window, cx| {
                            tab.profiles(false, window, cx)
                        })),
                ),
            )
            .child(route)
            .child(endpoint)
            .child(account)
            .child(password_and_resolution)
            .child(self.options(cx))
            .when_some(failure, |view, failure| {
                view.child(connection_message(failure, cx))
            });
        form_panel(
            "rdp-form-scroll",
            body,
            [save.into_any_element(), submit.into_any_element()],
            window,
            cx,
        )
        .into_any_element()
    }

    fn options(&self, cx: &Context<RdpTab>) -> impl IntoElement + use<> {
        let clipboard = Checkbox::new("rdp-clipboard")
            .label(tr("Share clipboard text", "Обмен текстом через буфер"))
            .text_size(metrics::FONT_SIZE_BODY)
            .checked(self.clipboard)
            .on_change(cx.listener(|tab, checked: &bool, _, cx| {
                tab.form.clipboard = *checked;
                if !checked {
                    tab.form.clipboard_images = false;
                    tab.form.clipboard_files = false;
                }
                cx.notify();
            }))
            .child(widgets::caption(clipboard_hint(), cx));
        let compatibility = Checkbox::new("rdp-allow-tls-only")
            .label(tr("Allow TLS without NLA", "Разрешить TLS без NLA"))
            .text_size(metrics::FONT_SIZE_BODY)
            .checked(self.allow_tls_only)
            .on_change(cx.listener(|tab, checked: &bool, _, cx| {
                tab.form.allow_tls_only = *checked;
                cx.notify();
            }))
            .child(
                widgets::caption(
                    tr(
                        "Only for older servers. Without NLA, the server receives your password over TLS.",
                        "Только для старых серверов. Без NLA сервер получит ваш пароль по TLS.",
                    ),
                    cx,
                )
                .when(self.allow_tls_only, |hint| hint.text_color(cx.theme().warning)),
            );
        v_flex()
            .gap(metrics::SPACE_3)
            .child(clipboard)
            .when(self.clipboard, |options| {
                options.child(
                    div().pl(metrics::SPACE_5).child(
                        Checkbox::new("rdp-clipboard-images")
                            .label(tr("Also share images", "Также передавать изображения"))
                            .text_size(metrics::FONT_SIZE_BODY)
                            .checked(self.clipboard_images)
                            .on_change(cx.listener(|tab, checked: &bool, _, cx| {
                                tab.form.clipboard_images = tab.form.clipboard && *checked;
                                cx.notify();
                            }))
                            .child(widgets::caption(tr(
                                "Copy and paste images up to 2 MP.",
                                "Копирование и вставка изображений до 2 Мп.",
                            ), cx)),
                    )
                ).child(
                    div().pl(metrics::SPACE_5).child(
                        Checkbox::new("rdp-clipboard-files")
                            .label(tr("Also share files", "Также передавать файлы"))
                            .text_size(metrics::FONT_SIZE_BODY)
                            .checked(self.clipboard_files)
                            .on_change(cx.listener(|tab, checked: &bool, _, cx| {
                                tab.form.clipboard_files = tab.form.clipboard && *checked;
                                cx.notify();
                            }))
                            .child(widgets::caption(tr(
                                "Confirm each send and choose where to save incoming files. Up to 16 files and 16 MiB in total.",
                                "Подтверждайте отправку и выбирайте папку для сохранения. До 16 файлов общим размером до 16 МиБ.",
                            ), cx)),
                    )
                )
            })
            .child(compatibility)
    }
}

fn heading(title: impl Into<SharedString>, cx: &App) -> gpui::Div {
    let title = title.into();
    h_flex()
        .gap(metrics::SPACE_2)
        .child(
            Icon::new(Lucide::Monitor)
                .size(metrics::FONT_SIZE_TITLE)
                .flex_none()
                .text_color(cx.theme().muted_foreground),
        )
        .child(
            dialog::title(title.clone(), cx)
                .id("rdp-heading")
                .min_w_0()
                .flex_1()
                .truncate()
                .tooltip(move |window, cx| Tooltip::new(title.clone()).build(window, cx)),
        )
}

fn connection_message(failure: Failure, cx: &App) -> impl IntoElement + use<> {
    let is_error = failure != Failure::Closed;
    h_flex()
        .id("rdp-message")
        .test_support()
        .items_start()
        .gap(metrics::SPACE_2)
        .when(is_error, |row| {
            row.p(metrics::SPACE_3)
                .rounded(metrics::RADIUS_CONTROL)
                .bg(crate::theme::tokens(cx).danger_subtle.hsla())
                .child(
                    Icon::new(IconName::TriangleAlert)
                        .small()
                        .flex_none()
                        .text_color(cx.theme().danger),
                )
        })
        .child(
            dialog::body(message(failure), cx)
                .flex_1()
                .min_w_0()
                .when(is_error, |body| body.text_color(cx.theme().foreground)),
        )
}

fn clipboard_hint() -> &'static str {
    if cfg!(target_os = "macos") {
        tr(
            "Cmd+C copies text from the active remote desktop. Cmd+V and Send text share your local text with it. Up to 256 KiB.",
            "Cmd+C копирует текст с сервера. Cmd+V и «Отправить текст» передают ваш текст на активный сервер. До 256 КиБ.",
        )
    } else {
        tr(
            "Ctrl+C copies text from the active remote desktop. Ctrl+V and Send text share your local text with it. Up to 256 KiB.",
            "Ctrl+C копирует текст с сервера. Ctrl+V и «Отправить текст» передают ваш текст на активный сервер. До 256 КиБ.",
        )
    }
}

fn message(failure: Failure) -> &'static str {
    match failure {
        Failure::InvalidAddress => tr(
            "Check the server address and credentials.",
            "Проверьте адрес сервера и данные для входа.",
        ),
        Failure::Network => tr(
            "Cannot reach the server. Check the address and port.",
            "Сервер недоступен. Проверьте адрес и порт.",
        ),
        Failure::Tunnel => tr(
            "SSH tunnel failed. Check the SSH host and its access to the RDP server. No direct connection was attempted.",
            "Не удалось открыть SSH-туннель. Проверьте SSH-хост и доступ к RDP-серверу с него. Прямого подключения не было.",
        ),
        Failure::Timeout => tr(
            "Connection timed out. Try again.",
            "Время подключения истекло. Повторите попытку.",
        ),
        Failure::TlsHandshake => tr(
            "TLS negotiation failed. Check the RDP port and the server’s TLS settings.",
            "Не удалось согласовать TLS. Проверьте порт RDP и настройки TLS на сервере.",
        ),
        Failure::CertificateName => tr(
            "The RDP certificate does not cover this address. Use the DNS name in the certificate or ask the administrator to add the address to its Subject Alternative Name (SAN).",
            "В сертификате RDP нет этого адреса. Укажите DNS-имя из сертификата или попросите администратора добавить адрес в поле Subject Alternative Name (SAN).",
        ),
        Failure::CertificatePinMismatch => tr(
            "The saved RDP certificate has changed. Sign-in stopped. Verify the change with the administrator before removing trust in Settings → Security.",
            "Сертификат RDP изменился. Вход остановлен. Уточните причину у администратора перед удалением доверия в Настройках → Безопасность.",
        ),
        Failure::CertificateStore => tr(
            "Could not read or save trusted RDP certificates. Sign-in stopped.",
            "Не удалось прочитать или сохранить доверенные сертификаты RDP. Вход остановлен.",
        ),
        Failure::CertificateTime => tr(
            "The RDP certificate is expired or not yet valid. Check your clock and the certificate dates.",
            "Срок действия сертификата RDP истёк или ещё не начался. Проверьте часы на компьютере и даты в сертификате.",
        ),
        Failure::CertificatePurpose => tr(
            "The RDP certificate is not valid for server authentication. Ask the administrator to check its intended use.",
            "Сертификат RDP не подходит для проверки подлинности сервера. Попросите администратора проверить назначение сертификата.",
        ),
        Failure::CertificateRevoked => tr(
            "The RDP certificate was revoked. Contact the administrator before reconnecting.",
            "Сертификат RDP отозван. Перед повторным подключением свяжитесь с администратором.",
        ),
        Failure::Certificate => tr(
            "The RDP certificate could not be verified. Ask the administrator to check the certificate and its chain.",
            "Не удалось проверить сертификат RDP. Попросите администратора проверить сертификат и цепочку доверия.",
        ),
        Failure::Authentication => tr(
            "Sign-in failed. Check the username, domain and password.",
            "Не удалось войти. Проверьте имя пользователя, домен и пароль.",
        ),
        Failure::Licensing => tr(
            "The RDP licensing exchange failed. Check the server version and licensing settings.",
            "Не удалось согласовать лицензирование RDP. Проверьте версию сервера и настройки лицензирования.",
        ),
        Failure::Protocol => tr(
            "RDP session failed. Check the RDP, TLS and NLA settings on the server.",
            "Ошибка сеанса RDP. Проверьте настройки RDP, TLS и NLA на сервере.",
        ),
        Failure::Closed => tr(
            "Session ended. You can reconnect.",
            "Сеанс завершён. Можно подключиться заново.",
        ),
        Failure::Unavailable => tr(
            "Could not start the RDP client. Try again.",
            "Не удалось запустить клиент RDP. Повторите попытку.",
        ),
    }
}

impl RdpTab {
    /// Only an unchanged, saved destination is eligible for local restore.
    /// Resolve the current profile by ID again on the next launch.
    pub(crate) fn restore_profile_id(&self, cx: &App) -> Option<uuid::Uuid> {
        let id = self.form.matching_account(cx)?.id;
        self.form
            .route
            .state
            .read(cx)
            .rdp_profiles()
            .iter()
            .any(|profile| profile.id == id)
            .then_some(id)
    }

    #[cfg(test)]
    pub(crate) fn host_value(&self, cx: &App) -> String {
        self.form.host.text(cx)
    }

    #[cfg(test)]
    pub(crate) fn password_is_empty(&self, cx: &App) -> bool {
        self.form
            .password
            .as_ref()
            .is_none_or(|entry| entry.input.read(cx).text().len() == 0)
    }
}
