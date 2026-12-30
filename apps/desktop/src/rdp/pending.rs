//! Connection progress and the tab-local certificate decision. As in the
//! SSH host key dialog, only the body scrolls when the window is short.
use gpui::prelude::*;
use gpui::{
    AnyElement, App, ClickEvent, Context, Div, KeyDownEvent, SharedString, Window, div, px,
};
use gpui_kit::TestSupportExt as _;
use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};

use super::{CertificateReason, RdpTab, Stage, fingerprint_lines, footer, neutral_button, panel};
use crate::language::tr;
use crate::panels::widgets;
use crate::session_ui::dialog::{self, Kind};
use crate::terminal::fonts::JETBRAINS_MONO;
use crate::theme::{self, metrics};

fn fingerprint(sha256: &[u8; 32], cx: &App) -> Div {
    let value = shellpp_core::sync::fingerprint_text(sha256);
    // Two eight-byte groups per row normally. At high zoom a whole group
    // moves to the next line, so no hex pair is split or elided.
    let groups = fingerprint_lines(&value);
    let bytes = h_flex()
        .id("rdp-fingerprint")
        .test_support()
        .role(gpui::Role::Label)
        .aria_label(value)
        .flex_wrap()
        .gap_x(metrics::SPACE_4)
        .p(metrics::SPACE_3)
        .rounded(metrics::RADIUS_CONTROL)
        .bg(theme::tokens(cx).bg_input.hsla())
        .border_1()
        .border_color(cx.theme().input)
        .font_family(JETBRAINS_MONO)
        .text_size(metrics::FONT_SIZE_DENSE)
        .children(
            groups
                .lines()
                .map(|line| div().flex_none().child(line.to_owned())),
        );
    v_flex()
        .gap(metrics::SPACE_1)
        .child(widgets::caption(
            tr("SHA-256 fingerprint", "Отпечаток SHA-256"),
            cx,
        ))
        .child(bytes)
}

fn certificate_message(reason: CertificateReason) -> &'static str {
    match reason {
        CertificateReason::MissingSan => tr(
            "The server issued its own certificate without a DNS name or IP address in the SAN.",
            "Сервер выдал себе сертификат без DNS-имени или IP-адреса в поле SAN.",
        ),
        CertificateReason::UnknownIssuer => tr(
            "This device could not verify the certificate chain back to a trusted root.",
            "Система не смогла проверить цепочку до доверенного корневого сертификата.",
        ),
        CertificateReason::LongValidity => tr(
            "This self-signed certificate exceeds the validity period allowed by macOS. Without checking its fingerprint, you could sign in to an impostor server.",
            "Срок действия этого самоподписанного сертификата превышает лимит macOS. Если не сверить отпечаток, можно подключиться к поддельному серверу.",
        ),
    }
}

impl RdpTab {
    pub(super) fn pending(
        &self,
        stage: &Stage,
        endpoint: SharedString,
        gateway: Option<SharedString>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let generation = self.generation;
        let (title, icon, color) = match stage {
            Stage::Connecting if self.retry_wait.is_some() => (
                tr("Connection lost", "Соединение прервано"),
                IconName::RefreshCw,
                cx.theme().warning,
            ),
            Stage::Certificate { .. } => (
                tr("Verify the RDP certificate", "Проверка сертификата RDP"),
                IconName::TriangleAlert,
                cx.theme().warning,
            ),
            Stage::Authenticating => (
                tr("Signing in…", "Вход в систему…"),
                IconName::Lock,
                cx.theme().primary,
            ),
            _ => (
                tr("Connecting…", "Подключение…"),
                IconName::Monitor,
                cx.theme().primary,
            ),
        };
        let header = h_flex()
            .gap(metrics::SPACE_2)
            .child(
                Icon::new(icon)
                    .size(metrics::FONT_SIZE_TITLE)
                    .flex_none()
                    .text_color(color),
            )
            .child(dialog::title(title, cx));
        let mut body = v_flex()
            .gap(metrics::SPACE_3)
            .child(header)
            .when_some(self.retry_wait.as_ref(), |body, wait| {
                body.child(dialog::body(wait.message(), cx))
            })
            .child(dialog::key_row(
                "rdp-endpoint",
                tr("Server", "Сервер"),
                endpoint,
                false,
                cx,
            ))
            .when_some(gateway, |body, gateway| {
                body.child(dialog::key_row(
                    "rdp-gateway",
                    tr("Via", "Через"),
                    gateway,
                    false,
                    cx,
                ))
            });
        let mut buttons = vec![
            neutral_button("rdp-cancel", tr("Cancel", "Отмена"), cx)
                .on_click(cx.listener(move |tab, _: &ClickEvent, window, cx| {
                    if generation == tab.generation {
                        tab.cancel_pending(window, cx);
                    }
                }))
                .into_any_element(),
        ];
        if let Stage::Certificate { sha256, reason } = stage {
            body = body
                .child(dialog::body(certificate_message(*reason), cx))
                .child(fingerprint(sha256, cx))
                .child(dialog::body(
                    tr(
                        "Check the full fingerprint in a trusted server console. Cancel if it differs or you cannot verify it.",
                        "Сверьте весь отпечаток в доверенной консоли сервера. Если он отличается или проверить его нельзя, отмените подключение.",
                    ),
                    cx,
                ))
                .child(widgets::caption(
                    tr(
                        "If you save this certificate, this device will block sign-in with any other certificate for the same address, port and route.",
                        "Если запомнить сертификат, это устройство заблокирует вход с другим сертификатом для того же адреса, порта и маршрута.",
                    ),
                    cx,
                ));
            // No default Enter action. Each decision requires activating
            // its own button and applies only to this connection attempt.
            let once = neutral_button(
                "rdp-accept",
                tr("Connect once", "Подключиться один раз"),
                cx,
            );
            let save = dialog::button(
                "rdp-remember",
                tr("Trust and remember", "Доверять и запомнить"),
                Kind::Accent,
                true,
                cx,
            );
            for (button, remember) in [(once, false), (save, true)] {
                buttons.push(
                    button
                        .on_click(cx.listener(move |tab, _: &ClickEvent, window, cx| {
                            tab.accept_certificate(generation, remember, window, cx);
                        }))
                        .into_any_element(),
                );
            }
        }
        panel(cx)
            .id("rdp-pending")
            .test_support()
            .role(gpui::Role::Dialog)
            .aria_label(title)
            .max_h_full()
            .gap(metrics::SPACE_4)
            .child(
                div()
                    .id("rdp-pending-scroll")
                    .test_support()
                    .min_h_0()
                    .track_scroll(&self.pending_scroll)
                    .overflow_y_scroll()
                    .child(body),
            )
            .child(footer(buttons, cx))
            .into_any_element()
    }

    /// Also works with focus on a footer button. Leave modified keys to the
    /// window and retain one line of context between successive pages.
    pub(super) fn scroll_pending(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let scroll = &self.pending_scroll;
        if event.keystroke.modifiers.modified() || scroll.max_offset().y <= px(0.) {
            return;
        }
        let mut offset = scroll.offset();
        let bottom = -scroll.max_offset().y;
        let height = scroll.bounds().size.height;
        let page = (height - window.line_height()).max(height / 2.);
        offset.y = match event.keystroke.key.as_str() {
            "pagedown" => (offset.y - page).max(bottom),
            "pageup" => (offset.y + page).min(px(0.)),
            "home" => px(0.),
            "end" => bottom,
            _ => return,
        };
        cx.stop_propagation();
        if offset != scroll.offset() {
            scroll.set_offset(offset);
            cx.notify();
        }
    }

    pub(super) fn cancel_pending(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(any(test, feature = "screenshots"))]
        if std::mem::take(&mut self.preview_certificate) {
            cx.emit(super::TitleChanged("RDP".into()));
        }
        self.finish(None, window, cx);
    }
}

// Draw the real prompt with sample data, without creating a connection or
// giving the buttons an attempt on which they could record a decision.
#[cfg(any(test, feature = "screenshots"))]
impl RdpTab {
    const PREVIEW_ENDPOINT: &'static str = "workstation.lan:3389";

    pub(crate) fn preview_certificate(&mut self, cx: &mut Context<Self>) {
        self.preview_certificate = true;
        cx.emit(super::TitleChanged(format!(
            "RDP · {}",
            Self::PREVIEW_ENDPOINT
        )));
        cx.notify();
    }

    pub(super) fn preview_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        self.pending(
            &Stage::Certificate {
                sha256: [
                    0x5C, 0xA7, 0xEF, 0x22, 0x91, 0x37, 0x3D, 0x8B, 0xAE, 0x93, 0x6B, 0xF5, 0xCF,
                    0x78, 0x16, 0x90, 0x20, 0x36, 0x49, 0xBF, 0x21, 0xD4, 0x0B, 0x5C, 0xBC, 0x9F,
                    0x85, 0x16, 0x76, 0xAD, 0xD8, 0x11,
                ],
                reason: CertificateReason::MissingSan,
            },
            Self::PREVIEW_ENDPOINT.into(),
            None,
            cx,
        )
    }
}

#[cfg(test)]
mod tests {
    use crate::rdp::tests::{close, open};
    use gpui::{AppContext as _, Focusable as _, ScrollDelta, TestAppContext, point, px};
    use gpui_kit::test::TestWindowExt as _;

    #[gpui_kit::test]
    fn certificate_prompt_keeps_the_fingerprint_and_explicit_choices_together(
        cx: &mut TestAppContext,
    ) {
        let (handle, tab) = open("", cx);
        cx.update_window(handle, |_, window, cx| {
            tab.update(cx, |tab, cx| tab.preview_certificate(cx));
            let focus = tab.read(cx).focus.clone();
            window.focus(&focus, cx);
            window.render_frame(cx);
            let fingerprint = window.find("rdp-fingerprint");
            assert!(fingerprint.visible());
            assert_eq!(fingerprint.label().unwrap().split(':').count(), 32);
            assert_eq!(
                fingerprint.bounds().left(),
                window.find("rdp-endpoint").bounds().left()
            );
            for id in ["rdp-cancel", "rdp-accept", "rdp-remember"] {
                let button = window.find(id);
                assert!(button.visible());
                assert!(button.bounds().top() >= fingerprint.bounds().bottom());
            }
            window.press("enter", cx);
            assert!(window.find("rdp-pending").visible());
            window.press("tab", cx);
            assert_eq!(window.find("rdp-cancel").focused(), Some(true));
            window.press("escape", cx);
            window.render_frame(cx);
            assert!(window.try_find("rdp-pending").is_none());
            assert!(tab.focus_handle(cx).is_focused(window));
            close(&tab, window, cx);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn certificate_prompt_keeps_actions_pinned_at_double_zoom(cx: &mut TestAppContext) {
        let (handle, tab) = open("", cx);
        cx.update(|cx| {
            crate::theme::zoom::set(2., cx);
            tab.update(cx, |tab, cx| tab.preview_certificate(cx));
        });
        cx.update_window(handle, |_, window, cx| {
            let focus = tab.read(cx).focus.clone();
            window.focus(&focus, cx);
            window.render_frame(cx);
            let before = window.find("rdp-cancel").bounds();
            let fingerprint = window.find("rdp-fingerprint").bounds();
            window.press("pagedown", cx);
            assert!(window.find("rdp-fingerprint").bounds().top() < fingerprint.top());
            assert_eq!(window.find("rdp-cancel").bounds(), before);
            window.press("pageup", cx);
            assert_eq!(window.find("rdp-fingerprint").bounds(), fingerprint);
            window.press("tab", cx);
            window.press("end", cx);
            let scroll = &tab.read(cx).pending_scroll;
            assert_eq!(scroll.offset().y, -scroll.max_offset().y);
            assert_eq!(window.find("rdp-cancel").focused(), Some(true));
            window.press("home", cx);
            assert_eq!(window.find("rdp-fingerprint").bounds(), fingerprint);
            window.scroll(
                "rdp-pending-scroll",
                ScrollDelta::Pixels(point(px(0.), px(-180.))),
                cx,
            );
            window.render_frame(cx);
            assert!(window.find("rdp-fingerprint").bounds().top() < fingerprint.top());
            assert_eq!(window.find("rdp-cancel").bounds(), before);
            for id in ["rdp-cancel", "rdp-accept", "rdp-remember"] {
                let button = window.find(id);
                assert!(button.visible());
                assert!(button.bounds().bottom() <= window.viewport_size().height);
            }
            window.click("rdp-cancel", cx);
            window.render_frame(cx);
            assert!(window.try_find("rdp-pending").is_none());
            close(&tab, window, cx);
        })
        .unwrap();
    }
}
