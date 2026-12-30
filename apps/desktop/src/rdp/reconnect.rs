//! A live session may opt in to a bounded number of retries. No password
//! or certificate decision is retained while waiting for the next attempt.
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::Selectable as _;

use super::*;

const DELAYS: [u64; 3] = [3, 6, 12];

#[derive(Clone, Copy, Default)]
pub(super) struct Policy {
    enabled: bool,
    used: usize,
}

impl Policy {
    fn next(mut self, failure: Failure, stage: &Stage, tunnel: bool) -> Option<(Self, u64)> {
        // A server logoff, credentials, trust prompt or SSH failure must
        // return to the user. In particular a prompt can itself time out.
        if !self.enabled
            || !matches!(failure, Failure::Network | Failure::Timeout)
            || !(matches!(stage, Stage::Online { .. })
                || (!tunnel && matches!(stage, Stage::Connecting)))
        {
            return None;
        }
        let seconds = *DELAYS.get(self.used)?;
        self.used += 1;
        Some((self, seconds))
    }
}

pub(super) struct Waiting {
    pub(super) endpoint: SharedString,
    pub(super) gateway: Option<SharedString>,
    number: usize,
    seconds: u64,
    _timer: Task<()>,
}

impl Waiting {
    pub(super) fn message(&self) -> String {
        format!(
            "{} {} {} {} · {} {} {}",
            tr("Attempt", "Попытка"),
            self.number,
            tr("of", "из"),
            DELAYS.len(),
            tr("Reconnecting in", "Повтор через"),
            self.seconds,
            tr("s", "с"),
        )
    }
}

impl RdpTab {
    pub(super) fn reconnect_control(
        &self,
        attempt: &Attempt,
        cx: &Context<Self>,
    ) -> Option<ControlButton> {
        let policy = attempt.reconnect?;
        if policy.used >= DELAYS.len() || !self.form.saved_login(cx) {
            return None;
        }
        let generation = self.generation;
        let tooltip = if policy.enabled {
            tr("Turn off auto-reconnect", "Отключить автопереподключение")
        } else {
            tr(
                "Auto-reconnect after network loss · Up to three attempts this session",
                "Автопереподключение при потере сети · До трёх попыток за сеанс",
            )
        };
        Some(
            ControlButton::new("rdp-auto-reconnect", ControlKind::Ghost)
                .height(metrics::HEIGHT_TAB)
                .icon(IconName::RefreshCw)
                .selected(policy.enabled)
                .tooltip(tooltip)
                .on_click(cx.listener(move |tab, _: &ClickEvent, _, cx| {
                    if generation == tab.generation
                        && tab.is_online()
                        && tab.form.saved_login(cx)
                        && let Some(policy) =
                            tab.attempt.as_mut().and_then(|a| a.reconnect.as_mut())
                    {
                        policy.enabled = !policy.enabled;
                        cx.notify();
                    }
                })),
        )
    }

    pub(super) fn schedule_retry(
        &mut self,
        failure: Failure,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(attempt) = &self.attempt else {
            return false;
        };
        let Some((policy, seconds)) = attempt
            .reconnect
            .and_then(|policy| policy.next(failure, &attempt.stage, attempt.tunnel.is_some()))
        else {
            return false;
        };
        if !self.form.saved_login(cx) {
            return false;
        }
        let generation = self.generation;
        let wait = Waiting {
            endpoint: attempt.endpoint.clone(),
            gateway: attempt.gateway.clone(),
            number: policy.used,
            seconds,
            _timer: cx.spawn_in(window, async move |tab, cx| {
                cx.background_executor()
                    .timer(Duration::from_secs(seconds))
                    .await;
                let _ = tab.update_in(cx, |tab, window, cx| {
                    if tab.generation != generation || tab.retry_wait.is_none() {
                        return;
                    }
                    let Some(config) = tab.form.retry_config(window, cx) else {
                        tab.finish(Some(failure), window, cx);
                        return;
                    };
                    tab.start(config, Some(policy), window, cx);
                });
            }),
        };
        let focused = self.focus.contains_focused(window, cx);
        self.drop_attempt(cx);
        self.retry_wait = Some(wait);
        if focused {
            window.focus(&self.focus, cx);
        }
        cx.notify();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rdp::tests::{close, open};
    use gpui::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;

    #[test]
    fn retries_are_opt_in_bounded_and_only_for_transport_loss() {
        let mut policy = Policy::default();
        assert!(
            policy
                .next(Failure::Network, &Stage::Connecting, false)
                .is_none()
        );
        policy.enabled = true;
        for error in [
            Failure::Closed,
            Failure::Tunnel,
            Failure::Authentication,
            Failure::Certificate,
            Failure::CertificatePinMismatch,
            Failure::TlsHandshake,
            Failure::Protocol,
        ] {
            assert!(policy.next(error, &Stage::Connecting, false).is_none());
        }
        for stage in [
            Stage::Authenticating,
            Stage::Certificate {
                sha256: [0; 32],
                reason: shellpp_rdp::CertificateReason::MissingSan,
            },
        ] {
            assert!(policy.next(Failure::Timeout, &stage, false).is_none());
        }
        assert!(
            policy
                .next(Failure::Timeout, &Stage::Connecting, true)
                .is_none()
        );
        for delay in [3, 6, 12] {
            let (next, seconds) = policy
                .next(Failure::Network, &Stage::Connecting, false)
                .unwrap();
            assert_eq!(seconds, delay);
            policy = next;
        }
        assert!(
            policy
                .next(Failure::Network, &Stage::Connecting, false)
                .is_none()
        );
    }

    #[gpui_kit::test]
    fn manual_password_overrides_never_enable_reconnect(cx: &mut TestAppContext) {
        let (handle, tab) = open("desktop.office", cx);
        cx.update_window(handle, |_, window, cx| {
            window.input("alex", cx);
            assert!(!tab.read(cx).form.saved_login(cx));
            window.click("rdp-password", cx);
            window.input("temporary", cx);
            window.click("rdp-save-profile", cx);
            window.click("rdp-profile-remember", cx);
            window.click("rdp-profile-confirm", cx);
            window.render_frame(cx);
            assert!(tab.read(cx).form.saved_login(cx));
            window.click("rdp-password", cx);
            window.input("once", cx);
            assert!(tab.read(cx).form.retry_config(window, cx).is_none());
            tab.update(cx, |tab, cx| tab.lock(cx));
            assert!(tab.read(cx).form.retry_config(window, cx).is_none());
            close(&tab, window, cx);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn pending_retries_can_be_cancelled_or_locked(cx: &mut TestAppContext) {
        let (handle, tab) = open("desktop.office", cx);
        cx.update_window(handle, |_, window, cx| {
            for lock in [false, true] {
                tab.update(cx, |tab, cx| {
                    tab.retry_wait = Some(Waiting {
                        endpoint: "desktop.office:3389".into(),
                        gateway: None,
                        number: 1,
                        seconds: DELAYS[0],
                        _timer: cx.spawn(async |_, _| std::future::pending::<()>().await),
                    });
                    cx.notify();
                });
                window.render_frame(cx);
                assert!(tab.read(cx).is_connected());
                assert!(window.find("rdp-cancel").visible());
                if lock {
                    tab.update(cx, |tab, cx| tab.lock(cx));
                } else {
                    window.click("rdp-cancel", cx);
                }
                assert!(!tab.read(cx).is_connected());
                assert!(tab.read(cx).failure.is_none());
            }
            close(&tab, window, cx);
        })
        .unwrap();
    }
}
