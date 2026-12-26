use super::*;
use crate::language::tr;
use crate::rdp::trust;

impl SettingsView {
    pub(super) fn rdp_trust(&self, cx: &Context<Self>) -> impl IntoElement {
        let state = self.state.read(cx);
        let mut section = v_flex()
            .id("settings-rdp-trust")
            .test_support()
            .gap(metrics::SPACE_2)
            .child(label(
                tr("Trusted RDP servers", "Доверенные серверы RDP"),
                cx,
            ));
        let Ok(pins) = trust::list(state) else {
            return section.child(widgets::caption(
                tr(
                    "Could not read the trusted certificates.",
                    "Не удалось прочитать доверенные сертификаты.",
                ),
                cx,
            ));
        };
        if pins.is_empty() {
            return section.child(widgets::caption(
                tr(
                    "No RDP certificates saved on this device.",
                    "На этом устройстве пока нет сохранённых сертификатов RDP.",
                ),
                cx,
            ));
        }
        section = section.child(widgets::caption(tr(
            "Forget a certificate only after confirming the change. The next connection will check the server again.",
            "Забывайте сертификат только после сверки изменений. При следующем подключении клиент снова проверит сервер.",
        ), cx));
        for (i, pin) in pins.into_iter().enumerate() {
            let confirming = self.forgetting_rdp.as_ref() == Some(&pin);
            let text = if confirming {
                tr("Confirm removal", "Подтвердить удаление")
            } else {
                tr("Forget", "Забыть")
            };
            let mut buttons = h_flex().flex_wrap().gap(metrics::SPACE_2);
            if confirming {
                buttons = buttons.child(
                    widgets::text_button("rdp-forget-cancel", tr("Cancel", "Отмена"), true, cx)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.forgetting_rdp = None;
                            cx.notify();
                        })),
                );
            }
            let title = pin.title(state);
            let fingerprint = pin.fingerprint();
            buttons = buttons.child(
                widgets::text_button(format!("rdp-forget-{i}"), text, true, cx)
                    .when(confirming, |button| button.text_color(cx.theme().danger))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if this.forgetting_rdp.as_ref() == Some(&pin) {
                            this.forgetting_rdp = None;
                            if pin.forget(this.state.read(cx)).is_err() {
                                this.error = Some(
                                    tr(
                                        "Could not forget the RDP certificate.",
                                        "Не удалось забыть сертификат RDP.",
                                    )
                                    .into(),
                                );
                            } else {
                                this.state.update(cx, |_, cx| cx.notify());
                            }
                        } else {
                            this.forgetting_rdp = Some(pin.clone());
                        }
                        cx.notify();
                    })),
            );
            section = section.child(
                v_flex()
                    .gap(metrics::SPACE_1)
                    .child(div().text_size(metrics::FONT_SIZE_BODY).child(title))
                    .child(widgets::caption(format!("SHA-256\n{fingerprint}"), cx))
                    .child(buttons),
            );
        }
        section
    }
}
