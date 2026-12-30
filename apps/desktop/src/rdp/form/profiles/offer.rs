//! Consent to remember a manually entered password belongs to one attempt.
//! The certificate decision and password storage are independent.
use super::*;
use secrecy::{ExposeSecret as _, SecretString};
use std::time::Duration;

#[cfg(test)]
mod tests;

pub(in crate::rdp) struct PasswordOffer {
    profile: Profile,
    create: bool,
    password: SecretString,
    pub(in crate::rdp) focus: FocusHandle,
}

impl Form {
    pub(in crate::rdp) fn password_offer(
        &self,
        config: &Config,
        saved: bool,
        cx: &App,
    ) -> Option<PasswordOffer> {
        let state = self.route.state.read(cx);
        if saved || config.allow_tls_only || !state.rdp_profiles_available() {
            return None;
        }
        let details = self.details(cx).ok()?;
        let via = self
            .route
            .selected
            .as_ref()
            .map(|g| (g.id, g.address.clone(), g.port));
        let profiles = state.rdp_profiles();
        // Prefer the explicitly selected profile. Never guess between two
        // profiles or attach a password by address alone.
        let existing = if let Some(selected) = self.matching_account(cx) {
            Some(profiles.iter().find(|p| *p == selected)?)
        } else {
            let mut matching = profiles
                .iter()
                .filter(|p| p.details == details && p.via == via);
            let first = matching.next();
            if matching.next().is_some() {
                return None;
            }
            first
        };
        if let Some(existing) = existing
            && let Some(revision) = existing.revision
        {
            let current = state
                .core()?
                .rdp_password(&serde_json::to_value(existing).ok()?, revision)
                .ok()?;
            if current.expose_secret() == config.password.expose_secret() {
                return None;
            }
        }
        let profile = existing.cloned().unwrap_or_else(|| Profile {
            id: Uuid::new_v4(),
            name: details.host.chars().take(128).collect(),
            details,
            via,
            tags: Vec::new(),
            group_id: state.location(),
            revision: None,
        });
        Some(PasswordOffer {
            profile,
            create: existing.is_none(),
            password: config.password.clone(),
            focus: cx.focus_handle(),
        })
    }

    fn remember_login(&mut self, offer: PasswordOffer, cx: &mut Context<RdpTab>) -> Result<(), ()> {
        let mut profile = offer.profile;
        let via = self
            .route
            .resolve(cx)
            .map_err(|_| ())?
            .map(|(g, _)| (g.id, g.address, g.port));
        if self.allow_tls_only
            || self.details(cx).ok().as_ref() != Some(&profile.details)
            || via != profile.via
        {
            return Err(());
        }
        let state = self.route.state.read(cx);
        let previous = read(state)?;
        let mut list = previous.clone();
        if offer.create {
            if previous.iter().any(|p| {
                p.id == profile.id || (p.details == profile.details && p.via == profile.via)
            }) || profile.group_id.is_some_and(|id| state.group(id).is_none())
            {
                return Err(());
            }
            list.insert(0, profile.clone());
        } else if !previous.contains(&profile) {
            // Includes the local password revision and any synced changes.
            return Err(());
        }
        write(
            state,
            &previous,
            &list,
            Some((profile.id, Some(offer.password))),
        )?;
        self.route
            .state
            .update(cx, |state, cx| state.reload_rdp_profiles(cx));
        let saved = self.route.state.read(cx).rdp_profiles();
        profile.revision = saved
            .iter()
            .find(|p| p.id == profile.id)
            .and_then(|p| p.revision);
        if !profile.saved_password() || !saved.contains(&profile) {
            return Err(());
        }
        self.profile = Some(profile);
        Ok(())
    }
}

impl PasswordOffer {
    pub(in crate::rdp) fn dialog(
        &self,
        generation: u64,
        cx: &Context<RdpTab>,
    ) -> impl IntoElement + use<> {
        let replace = self.profile.saved_password();
        let title = if replace {
            tr("Update the saved password?", "Обновить сохранённый пароль?")
        } else {
            tr("Save the RDP password?", "Сохранить пароль RDP?")
        };
        let name = div()
            .text_size(metrics::FONT_SIZE_BODY)
            .font_weight(metrics::FONT_WEIGHT_SEMIBOLD)
            .child(self.profile.name.clone());
        let details = v_flex()
            .gap(metrics::SPACE_2)
            .child(dialog::title(title, cx))
            .child(name)
            .child(dialog::body(self.profile.caption(), cx))
            .when(self.create, |body| body.child(dialog::body(tr(
                "This desktop will be added to Hosts. If host sync is enabled, the profile will sync too.",
                "Профиль появится в «Хостах». Если включена синхронизация хостов, профиль появится и на других устройствах.",
            ), cx)))
            .child(dialog::body(tr(
                "The password stays encrypted on this device. Double-click the profile to sign in next time.",
                "Пароль сохранится в зашифрованном виде только на этом устройстве. В следующий раз для входа дважды нажмите на профиль.",
            ), cx));
        let later = neutral_button("rdp-password-later", tr("Not now", "Не сейчас"), cx).on_click(
            cx.listener(move |tab, _: &ClickEvent, window, cx| {
                tab.answer_password_offer(generation, false, window, cx);
            }),
        );
        let label = if replace {
            tr("Update", "Обновить")
        } else {
            tr("Save", "Сохранить")
        };
        let save = dialog::button("rdp-password-save", label, dialog::Kind::Accent, true, cx)
            .on_click(cx.listener(move |tab, _: &ClickEvent, window, cx| {
                tab.answer_password_offer(generation, true, window, cx);
            }));
        let buttons = footer([later.into_any_element(), save.into_any_element()], cx);
        // No default Enter action. The user must activate a specific button.
        dialog::frame_with_footer(
            "rdp-password-offer",
            &self.focus,
            div()
                .id("rdp-password-scroll")
                .min_h_0()
                .overflow_y_scroll()
                .child(details),
            Some(buttons),
            cx,
        )
        .role(gpui::Role::Dialog)
        .aria_label(title)
        .on_action(cx.listener(move |tab, _: &dialog::Dismiss, window, cx| {
            tab.answer_password_offer(generation, false, window, cx);
        }))
    }
}

impl RdpTab {
    pub(in crate::rdp) fn expire_password_offer(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A background tab should not hold the submitted secret indefinitely.
        let generation = self.generation;
        cx.spawn_in(window, async move |tab, cx| {
            cx.background_executor()
                .timer(Duration::from_secs(120))
                .await;
            let _ = tab.update_in(cx, |tab, window, cx| {
                tab.answer_password_offer(generation, false, window, cx);
            });
        })
        .detach();
    }

    fn answer_password_offer(
        &mut self,
        generation: u64,
        save: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.generation != generation || !self.is_online() {
            return;
        }
        let Some(offer) = self.attempt.as_mut().and_then(|a| a.password_offer.take()) else {
            return;
        };
        let focused = self.focus.contains_focused(window, cx);
        if save {
            let message = if self.form.remember_login(offer, cx).is_ok() {
                tr(
                    "Password saved on this device.",
                    "Пароль сохранён на этом устройстве.",
                )
            } else {
                tr(
                    "Could not save the password. Reopen the profile and try again.",
                    "Не удалось сохранить пароль. Откройте профиль заново и повторите попытку.",
                )
            };
            crate::shell::show_toast(message, window, cx);
        }
        if focused {
            window.focus(&self.focus_handle(cx), cx);
        }
        cx.notify();
    }
}
