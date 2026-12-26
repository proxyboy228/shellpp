//! RDP connection details never enter the saved host or workspace models.

use super::*;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use shellpp_rdp::Config;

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
                    if matches!(field, Field::Host | Field::Port)
                        && (tab.form.allow_tls_only || tab.form.clipboard)
                    {
                        tab.form.reset_options();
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
    pub(super) route: route::Route,
    host: Entry,
    port: Entry,
    username: Entry,
    domain: Entry,
    password: Option<Entry>,
    allow_tls_only: bool,
    clipboard: bool,
    invalid: Option<Field>,
}

impl Form {
    pub(super) fn new(
        state: Entity<AppState>,
        host: String,
        window: &mut Window,
        cx: &mut Context<RdpTab>,
    ) -> Self {
        Self {
            route: route::Route::new(state, cx),
            host: Entry::new(Field::Host, host, window, cx),
            port: Entry::new(Field::Port, "3389".into(), window, cx),
            username: Entry::new(Field::Username, String::new(), window, cx),
            domain: Entry::new(Field::Domain, String::new(), window, cx),
            password: Some(Entry::new(Field::Password, String::new(), window, cx)),
            allow_tls_only: false,
            clipboard: false,
            invalid: None,
        }
    }

    pub(super) fn lock(&mut self) {
        // Lock can arrive without a Window. Discard both the masked editor
        // (including its undo history) and its Enter subscription.
        self.password = None;
        self.route.close();
        self.reset_options();
        self.invalid = None;
    }

    /// Permissions belong to this endpoint and route alone.
    pub(super) fn reset_options(&mut self) {
        self.allow_tls_only = false;
        self.clipboard = false;
    }

    pub(super) fn focus_handle(&self, cx: &App) -> FocusHandle {
        if let Some(search) = self.route.search_focus(cx) {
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

    fn config(&self, cx: &App) -> Result<Config, Field> {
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
        let password = self.input(Field::Password).read(cx);
        if password.text().len() == 0 {
            return Err(Field::Password);
        }
        Ok(Config {
            host,
            port,
            username,
            domain: (!domain.is_empty()).then_some(domain),
            password: crate::lock::secret_text(password),
            allow_tls_only: self.allow_tls_only,
            clipboard: self.clipboard,
            width: 1280,
            height: 720,
        })
    }

    pub(super) fn take_config(
        &mut self,
        window: &mut Window,
        cx: &mut Context<RdpTab>,
    ) -> Option<Config> {
        self.password.as_ref()?;
        if self.route.search_focus(cx).is_some() {
            return None;
        }
        match self.config(cx) {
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
        let route = self.route.render(window, cx);
        let field = |key: Field, id: &'static str| {
            let input = self.input(key);
            let invalid = self.invalid == Some(key);
            let control = widgets::text_input_with(
                Input::new(input).aria_label(key.label()),
                input,
                id,
                invalid,
                window,
                cx,
            );
            widgets::field(key.label(), control, invalid.then(|| key.error()), cx)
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
        let compatibility = v_flex()
            .gap(metrics::SPACE_1)
            .child(
                Checkbox::new("rdp-allow-tls-only")
                    .label(tr("Allow TLS without NLA", "Разрешить TLS без NLA"))
                    .checked(self.allow_tls_only)
                    .on_click(cx.listener(|tab, checked: &bool, _, cx| {
                        tab.form.allow_tls_only = *checked;
                        cx.notify();
                    })),
            )
            .child(
                widgets::caption(
                    tr(
                        "For older servers only. Without Network Level Authentication (NLA), the client sends the password to the server over TLS.",
                        "Для старых серверов. Без предварительной сетевой аутентификации (NLA) клиент отправляет пароль серверу по защищённому соединению TLS.",
                    ),
                    cx,
                )
                .when(self.allow_tls_only, |hint| hint.text_color(cx.theme().warning)),
            );
        let clipboard = v_flex()
            .gap(metrics::SPACE_1)
            .child(
                Checkbox::new("rdp-clipboard")
                    .label(tr("Share clipboard text", "Обмен текстом через буфер"))
                    .checked(self.clipboard)
                    .on_click(cx.listener(|tab, checked: &bool, _, cx| {
                        tab.form.clipboard = *checked;
                        cx.notify();
                    })),
            )
            .child(widgets::caption(clipboard_hint(), cx));
        v_flex()
            .id("rdp-form")
            .test_support()
            .gap(metrics::SPACE_3)
            .child(dialog::title(
                tr("Remote desktop · RDP", "Удалённый рабочий стол · RDP"),
                cx,
            ))
            .child(route)
            .child(endpoint)
            .child(account)
            .child(password)
            .child(clipboard)
            .child(compatibility)
            .when_some(failure, |view, failure| {
                view.child(
                    dialog::body(message(failure), cx)
                        .id("rdp-message")
                        .test_support()
                        .when(failure != Failure::Closed, |label| {
                            label.text_color(cx.theme().danger)
                        }),
                )
            })
            .child(
                h_flex()
                    .flex_wrap()
                    .justify_between()
                    .gap(metrics::SPACE_2)
                    .child(widgets::caption(
                        tr("Password is not saved", "Пароль не сохраняется"),
                        cx,
                    ))
                    .child(submit),
            )
    }
}

fn clipboard_hint() -> &'static str {
    if cfg!(target_os = "macos") {
        tr(
            "Cmd+C copies text from the active remote desktop. Cmd+V and Send text share your local text with it. Up to 256 KiB.",
            "Cmd+C копирует текст с активного удалённого рабочего стола. Cmd+V и «Отправить текст» передают туда ваш текст. До 256 КиБ.",
        )
    } else {
        tr(
            "Ctrl+C copies text from the active remote desktop. Ctrl+V and Send text share your local text with it. Up to 256 KiB.",
            "Ctrl+C копирует текст с активного удалённого рабочего стола. Ctrl+V и «Отправить текст» передают туда ваш текст. До 256 КиБ.",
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
            "Session ended. Enter your password to reconnect.",
            "Сеанс завершён. Чтобы подключиться заново, введите пароль.",
        ),
        Failure::Unavailable => tr(
            "Could not start the RDP client. Try again.",
            "Не удалось запустить клиент RDP. Повторите попытку.",
        ),
    }
}

#[cfg(test)]
impl RdpTab {
    pub(crate) fn host_value(&self, cx: &App) -> String {
        self.form.host.text(cx)
    }

    pub(crate) fn password_is_empty(&self, cx: &App) -> bool {
        self.form
            .password
            .as_ref()
            .is_none_or(|entry| entry.input.read(cx).text().len() == 0)
    }
}
