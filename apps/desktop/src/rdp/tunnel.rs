//! SSH is a separate login. The RDP worker receives only one authenticated
//! byte stream. Host-key decisions and credential prompts stay on the GUI.
use std::rc::Rc;

use futures::StreamExt as _;
use gpui::prelude::*;
use gpui::{App, Context, Entity, FocusHandle, Focusable, Task, Window, div};
use gpui_kit::TestSupportExt as _;
use shellpp_rdp::Failure;

use super::RdpTab;
use crate::language::tr;
use crate::session_ui::{
    HostKeyAsk, HostKeyInfo, HostKeyReply, PromptForm, PromptReply as FormReply, bridge, dialog,
    host_key::{self, AnswersHostKey},
};
use crate::sessions::{
    self, DirectGateway, DirectStream, HostKeyChoice, PromptKind, PromptReply, SessionError,
    SessionEvent, SessionHandle, SessionState, SessionView,
};
use crate::state::AppState;
use crate::theme::metrics;

pub(super) struct Tunnel {
    view: Entity<TunnelView>,
    handle: SessionHandle,
    _events: Task<()>,
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        // Close synchronously from the tab even if the RDP worker has yet
        // to poll its cancellation signal.
        self.handle.close();
    }
}

impl Tunnel {
    pub(super) fn pending(&self, cx: &App) -> Option<Entity<TunnelView>> {
        self.view.read(cx).pending.then(|| self.view.clone())
    }
}

pub(super) fn start(
    state: Entity<AppState>,
    gateway: DirectGateway,
    host: String,
    port: u16,
    window: &mut Window,
    cx: &mut Context<RdpTab>,
) -> Result<
    (
        Tunnel,
        impl Future<Output = Result<DirectStream, Failure>> + Send + 'static + use<>,
    ),
    Failure,
> {
    let vault = state.read(cx);
    if !vault.is_unlocked()
        || vault.host(gateway.id.record_id).is_none_or(|saved| {
            saved.vault_id != gateway.id.vault_id
                || saved.address != gateway.address
                || saved.port.unwrap_or(22) != gateway.port
        })
    {
        return Err(Failure::Tunnel);
    }
    let (opened, connect) = sessions::ui::manager(cx)
        .ok_or(Failure::Tunnel)?
        .open_direct_tcpip(gateway, host, port)
        .map_err(|error| {
            crate::shell::show_toast(bridge::failure_of(error).text(), window, cx);
            Failure::Tunnel
        })?;
    let handle = opened.handle;
    let mut events = opened.events;
    let view = cx.new(|cx| TunnelView {
        focus: cx.focus_handle(),
        pending: true,
        step: None,
        question: None,
        handle: handle.clone(),
    });
    let id = view.entity_id();
    // Let GPUI retire the last SSH prompt before the RDP worker can present
    // the certificate or deliver an already connected screen.
    let (displayed, wait) = tokio::sync::oneshot::channel();
    let events = cx.spawn_in(window, async move |tab, cx| {
        while let Some(SessionEvent::Changed(update)) = events.next().await {
            let pending = update.state == SessionState::Connecting;
            let connected = update.state == SessionState::Connected;
            let current = tab.update_in(cx, |tab, window, cx| {
                let Some(view) = tab.attempt.as_ref().and_then(|a| a.ssh_view(cx)) else {
                    return false;
                };
                if view.entity_id() != id || !state.read(cx).is_unlocked() {
                    return false;
                }
                let focused = view.update(cx, |view, cx| view.apply(&update, window, cx));
                if !pending {
                    if focused {
                        window.focus(&tab.focus, cx);
                    }
                    if let Some(error) = update.error {
                        if matches!(
                            error,
                            SessionError::Cancelled
                                | SessionError::Ssh(shellpp_ssh::FailureKind::HostKeyRejected)
                        ) {
                            tab.finish(None, window, cx);
                        } else {
                            crate::shell::show_toast(bridge::failure_of(error).text(), window, cx);
                        }
                    }
                    cx.notify();
                }
                true
            });
            if !matches!(current, Ok(true)) {
                return;
            }
            if !pending {
                let _ = displayed.send(connected);
                return;
            }
        }
    });
    let transport = async move {
        if wait.await != Ok(true) {
            return Err(Failure::Tunnel);
        }
        connect.await.map_err(|_| Failure::Tunnel)
    };
    Ok((
        Tunnel {
            view,
            handle,
            _events: events,
        },
        transport,
    ))
}

pub(super) struct TunnelView {
    focus: FocusHandle,
    pending: bool,
    step: Option<sessions::ConnectStep>,
    question: Option<(u64, Question)>,
    handle: SessionHandle,
}

enum Question {
    Key(Entity<KeyQuestion>),
    Form(Entity<PromptForm>),
}

impl Focusable for TunnelView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match &self.question {
            Some((_, Question::Key(key))) => key.read(cx).focus.clone(),
            Some((_, Question::Form(form))) => form.focus_handle(cx),
            None => self.focus.clone(),
        }
    }
}

impl TunnelView {
    fn apply(&mut self, view: &SessionView, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let focused =
            self.focus.contains_focused(window, cx) || self.focus_handle(cx).is_focused(window);
        self.pending = view.state == SessionState::Connecting;
        self.step = view.step;
        if self.question.as_ref().map(|(id, _)| *id) != view.prompt.as_ref().map(|p| p.id) {
            self.question = self.question(view, window, cx);
            if self.pending && focused {
                window.focus(&self.focus_handle(cx), cx);
            }
        }
        cx.notify();
        focused
    }

    fn question(
        &self,
        view: &SessionView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(u64, Question)> {
        let prompt = view.prompt.as_ref()?;
        let id = prompt.id;
        let handle = self.handle.clone();
        let ask = match &prompt.kind {
            PromptKind::HostKeyUnknown { key } => HostKeyAsk::Unknown(bridge::host_key_of(key)),
            PromptKind::HostKeyChanged {
                key,
                old_key_type,
                old_fingerprint,
            } => HostKeyAsk::Changed {
                key: bridge::host_key_of(key),
                old_key_type: old_key_type.clone(),
                old_fingerprint: old_fingerprint.clone(),
            },
            PromptKind::AgentSignature { .. } => {
                // This SSH connection never forwards an agent.
                handle.close();
                return None;
            }
            kind => {
                let reply = Rc::new(move |answer, _: &mut Window, _: &mut App| {
                    let reply = match answer {
                        FormReply::Answer { value, keep } => {
                            PromptReply::Text { value, save: keep }
                        }
                        FormReply::Cancel => PromptReply::Cancel,
                        FormReply::Allow => PromptReply::Allow,
                    };
                    let _ = handle.reply(id, reply);
                });
                let target = HostKeyInfo::openssh_address(
                    view.address.as_deref().unwrap_or(&view.title),
                    view.port.unwrap_or(22),
                );
                let form = cx.new(|cx| {
                    PromptForm::new(bridge::prompt_of(kind), target.into(), reply, window, cx)
                });
                return Some((id, Question::Form(form)));
            }
        };
        let key = cx.new(|cx| KeyQuestion {
            focus: cx.focus_handle(),
            first_button: host_key::focuses_first_button(&ask),
            ask,
            handle,
            id,
        });
        Some((id, Question::Key(key)))
    }
}

impl Render for TunnelView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("rdp-tunnel")
            .test_support()
            .track_focus(&self.focus)
            .key_context(dialog::KEY_CONTEXT)
            .on_action(cx.listener(|this, _: &dialog::Dismiss, _, _| this.handle.cancel()))
            .relative()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .p(metrics::SPACE_3)
            .child(match &self.question {
                Some((_, Question::Key(key))) => key.clone().into_any_element(),
                Some((_, Question::Form(form))) => form.clone().into_any_element(),
                None => dialog::title(
                    self.step.map_or(
                        tr("Connecting via SSH…", "Подключение по SSH…"),
                        |step| bridge::step_of(step).label(),
                    ),
                    cx,
                )
                .into_any_element(),
            })
    }
}

/// A separate entity binds every button to the *displayed* question id.
/// A delayed click cannot approve a different hop's host key.
struct KeyQuestion {
    focus: FocusHandle,
    first_button: bool,
    ask: HostKeyAsk,
    id: u64,
    handle: SessionHandle,
}

impl AnswersHostKey for KeyQuestion {
    fn answer_host_key(&mut self, reply: HostKeyReply, _: &mut Context<Self>) {
        let choice = match reply {
            HostKeyReply::AcceptAndSave => HostKeyChoice::AcceptAndSave,
            HostKeyReply::ConnectOnce => HostKeyChoice::ConnectOnce,
            HostKeyReply::Replace => HostKeyChoice::Replace,
            HostKeyReply::Cancel => HostKeyChoice::Cancel,
        };
        let _ = self.handle.reply(self.id, PromptReply::HostKey(choice));
    }
}

impl Render for KeyQuestion {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.first_button) {
            let focus = self.focus.clone();
            window.defer(cx, move |window, cx| {
                if focus.is_focused(window) {
                    window.focus_next(cx);
                }
            });
        }
        host_key::render(&self.ask, &self.focus, window, cx).into_any_element()
    }
}

#[cfg(test)]
#[gpui_kit::test]
fn gateway_trust_and_password_prompt_are_separate_from_rdp(cx: &mut gpui::TestAppContext) {
    use std::time::{Duration, Instant};

    use gpui_kit::test::TestWindowExt as _;
    use shellpp_test_sshd::{ServerConfig, ServerEvent, TestServer, UserConfig};

    cx.executor().allow_parking();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let password = crate::profile::random_suffix().unwrap();
    let user = UserConfig::new("ops").with_password(secrecy::SecretString::from(password.clone()));
    let server = runtime
        .block_on(TestServer::start(ServerConfig::new(vec![user])))
        .unwrap();
    let (handle, tab) = super::tests::open("desktop.private.invalid", cx);
    cx.update_window(handle, |_, window, cx| {
        let state = tab.read(cx).form.route.state.clone();
        assert!(sessions::ui::install(
            &state,
            sessions::ManagerOptions::with_keys(sessions::KeySources::none()),
            cx,
        ));
        let gateway = state.update(cx, |state, cx| {
            let host = serde_json::json!({
                "address": "127.0.0.1",
                "ssh": { "username": "ops", "port": server.port() }
            });
            state
                .save_host(None, host.as_object().unwrap().clone(), cx)
                .unwrap()
        });
        window.click("rdp-route", cx);
        window.click(
            gpui::SharedString::from(format!("rdp-gateway-{}", gateway.record_id)),
            cx,
        );
        window.click("rdp-username", cx);
        window.input("desktop-user", cx);
        window.click("rdp-password", cx);
        // This would also work on the gateway, but must never be tried there.
        window.input(&password, cx);
        window.click("rdp-connect", cx);
        assert!(tab.read(cx).is_connected());
        assert!(tab.read(cx).password_is_empty(cx));
    })
    .unwrap();
    let wait = |id: &'static str, cx: &mut gpui::TestAppContext| {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            cx.run_until_parked();
            if cx
                .update_window(handle, |_, window, cx| {
                    window.render_frame(cx);
                    window.try_find(id).is_some_and(|item| item.visible())
                })
                .unwrap()
            {
                return;
            }
            assert!(Instant::now() < deadline, "timeout waiting for {id}");
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    wait("host-key-unknown", cx);
    cx.update_window(handle, |_, window, cx| {
        assert!(tab.focus_handle(cx).is_focused(window));
        window.press("enter", cx);
    })
    .unwrap();
    wait("session-prompt-input", cx);
    cx.update_window(handle, |_, window, cx| {
        let state = tab.read(cx).form.route.state.read(cx);
        let known = state.core().unwrap().known_hosts_list().unwrap();
        assert_eq!(known[0].fingerprint, server.host_key_fingerprint());
        assert!(tab.focus_handle(cx).is_focused(window));
        window.press("escape", cx);
    })
    .unwrap();
    wait("rdp-connect", cx);
    cx.update_window(handle, |_, window, cx| {
        assert!(!tab.read(cx).is_connected());
        assert!(tab.read(cx).failure.is_none());
        assert!(sessions::ui::manager(cx).unwrap().views().is_empty());
        sessions::ui::shutdown(cx);
        super::tests::close(&tab, window, cx);
    })
    .unwrap();
    assert!(!server.events().iter().any(|e| matches!(
        e,
        ServerEvent::Auth { ok: true, .. } | ServerEvent::DirectTcpip { .. }
    )));
    runtime.block_on(server.shutdown());
}
