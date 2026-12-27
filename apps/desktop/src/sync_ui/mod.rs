//! The sync interface of stage 7 (UI 12.2, 13.2, 13.5, 13.6, 13.7, 14):
//!
//! - the connect wizard: the server address, the certificate trust dialog
//!   when the system does not trust the server, sign-in or registration
//!   (with the invitation code of an invite-only server) and the TOTP step;
//!   at first run the same wizard is "Restore from sync" (sign-in only);
//! - the Account & Sync block of Settings: status, Sync now, the toggles,
//!   Devices, Review, Recently deleted, Sign out, Delete account and the
//!   re-post of "server state rolled back";
//! - Review (conflicts, each opening the comparison of [`compare`], possible
//!   duplicates, each opening the side-by-side comparison of
//!   [`duplicates`], the records a resync brought back with Keep / Delete
//!   again); Recently deleted is a screen of its own (`crate::trash`);
//! - the comparison of a conflict, the list "Conflicts: N" opens and the
//!   conflict badge of a card ([`compare`]);
//! - the duplicates hint of a screen ([`duplicates::DuplicatesHint`]).
//! - the recovery key (Show, Reissue, the wizard's key step) and Change
//!   master password with "My old password may be compromised" ([`keys`]).
//!
//! Every network call runs off the UI thread; nothing here logs addresses,
//! emails, passwords, codes or tokens.

#[cfg(test)]
mod badge_tests;
pub mod compare;
#[cfg(test)]
mod dialog_tests;
pub mod duplicates;
pub mod kdf;
#[cfg(test)]
mod key_tests;
pub mod keys;
pub mod strings;
#[cfg(test)]
mod tests;
pub mod trust;
#[cfg(test)]
mod trust_tests;

use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Entity, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString, Styled as _,
    Subscription, Task, Window, div, prelude::FluentBuilder as _,
};
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, WindowExt as _, h_flex, v_flex};
use secrecy::SecretString;
use serde_json::{Map, Value};
use shellpp_core::CoreError;
use shellpp_core::service::{
    BroughtBackItem, ConflictItem, DeviceItem, DuplicateItem, LocalCopyFile, LocalOnly,
    ServerCheck, SignInInput, SignInOutcome, SyncStatus,
};
use shellpp_core::sync::{HttpError, OriginError, TlsProblem, fingerprint_text};
use trust::TrustPanel;
use zeroize::Zeroizing;

use crate::hosts::controls::{ControlButton, ControlKind};
use crate::panels::widgets;
use crate::state::AppState;
use crate::theme::metrics;
pub use keys::{
    PasswordChangeDialog, RecoveryKeyDialog, RecoveryKeyMode, open_password_change,
    open_recovery_key,
};

const DIALOG_WIDTH: f32 = 480.;

/// Enter in one of `inputs` runs the dialog's step (UI 13.5; run 10): the
/// subscriptions the dialog keeps.
fn on_enter<T: 'static>(
    inputs: &[&Entity<InputState>],
    window: &mut Window,
    cx: &mut Context<T>,
    step: impl Fn(&mut T, &mut Window, &mut Context<T>) + Clone + 'static,
) -> Vec<Subscription> {
    inputs
        .iter()
        .map(|input| {
            let step = step.clone();
            cx.subscribe_in(
                *input,
                window,
                move |this: &mut T, _, event: &InputEvent, window, cx| {
                    if let InputEvent::PressEnter { .. } = event {
                        step(this, window, cx);
                    }
                },
            )
        })
        .collect()
}

/// Enter in a form's field (UI 13.5; cross review of run 10): the focus
/// goes on to the next empty field after it, and from the last one, or when
/// every later field is filled, the step runs. So a field that may be left
/// empty (a TOTP code without two-factor) is not skipped over by accident: a
/// server counts an empty code as an attempt.
fn on_enter_form<T: 'static>(
    fields: &[&Entity<InputState>],
    window: &mut Window,
    cx: &mut Context<T>,
    step: impl Fn(&mut T, &mut Window, &mut Context<T>) + Clone + 'static,
) -> Vec<Subscription> {
    let all: Vec<Entity<InputState>> = fields.iter().map(|field| (*field).clone()).collect();
    fields
        .iter()
        .enumerate()
        .map(|(index, field)| {
            let step = step.clone();
            let later: Vec<Entity<InputState>> = all[index + 1..].to_vec();
            cx.subscribe_in(
                *field,
                window,
                move |this: &mut T, _, event: &InputEvent, window, cx| {
                    if !matches!(event, InputEvent::PressEnter { .. }) {
                        return;
                    }
                    match later.iter().find(|field| input_text(field, cx).is_empty()) {
                        Some(empty) => empty.update(cx, |input, cx| input.focus(window, cx)),
                        None => step(this, window, cx),
                    }
                },
            )
        })
        .collect()
}

/// Gives `input` the focus once per `mark` (a step of a dialog): the field
/// of a step has it when the step opens (run 10). Called from the render,
/// never while the dialog is made: `open_dialog` records the focus of that
/// moment as the place to return to when the dialog closes.
fn focus_once(
    focused: &mut Option<u8>,
    mark: u8,
    input: &Entity<InputState>,
    window: &mut Window,
    cx: &mut App,
) {
    if *focused != Some(mark) {
        *focused = Some(mark);
        input.update(cx, |input, cx| input.focus(window, cx));
    }
}

/// The text for an error of a sync operation.
pub fn error_text(error: &CoreError) -> &'static str {
    match error {
        CoreError::InvalidPassword => crate::language::label(strings::ERROR_PASSWORD),
        CoreError::Sync(HttpError::Origin(OriginError::HttpNotLocal)) => {
            crate::language::label(strings::ERROR_HTTP)
        }
        CoreError::Sync(error) => code_text(&error.code()),
        _ => crate::language::label(strings::ERROR_OTHER),
    }
}

/// The text for an error code of the server (SP 8) or of the sync client,
/// as `sync_state.last_error` keeps it: the app shows its own text, never
/// the code (SP 8; run 10). An unknown code gets the general text; the code
/// stays in the log.
pub fn code_text(code: &str) -> &'static str {
    match code {
        "invalid_origin" => crate::language::label(strings::ERROR_ADDRESS),
        "network" | "timeout" => crate::language::label(strings::ERROR_NETWORK),
        "invalid_credentials" => crate::language::label(strings::ERROR_CREDENTIALS),
        "invalid_totp" => crate::language::label(strings::ERROR_TOTP),
        "ticket_expired" => crate::language::label(strings::ERROR_TICKET),
        "rate_limited" => crate::language::label(strings::ERROR_RATE_LIMITED),
        "registration_closed" => crate::language::label(strings::ERROR_CLOSED),
        "email_taken" => crate::language::label(strings::ERROR_TAKEN),
        "unsafe_kdf" | "weak_kdf_params" => crate::language::label(strings::ERROR_KDF),
        "weaker_kdf" => crate::language::label(strings::ERROR_WEAKER_KDF),
        "kdf_changed" => crate::language::label(strings::ERROR_KDF_CHANGED),
        "previous_account" => crate::language::label(strings::ERROR_PREVIOUS),
        "rolled_back" => crate::language::label(strings::ERROR_ROLLED_BACK),
        "forged_epoch" => crate::language::label(strings::FORGED_EPOCH),
        "integrity" => crate::language::label(strings::ERROR_INTEGRITY),
        "signed_out" | "unauthenticated" | "refresh_token_reused" => {
            crate::language::label(strings::ERROR_SIGNED_OUT)
        }
        "account_binding" => crate::language::label(strings::ERROR_ACCOUNT_BINDING),
        "bad_request" | "validation_failed" | "invalid_envelope" | "class_not_allowed" => {
            crate::language::label(strings::ERROR_REQUEST)
        }
        "account_deleted" => crate::language::label(strings::ERROR_ACCOUNT_DELETED),
        "account_disabled" => crate::language::label(strings::ERROR_ACCOUNT_DISABLED),
        "forbidden" | "not_member" | "insufficient_role" | "sole_owner" => {
            crate::language::label(strings::ERROR_FORBIDDEN)
        }
        "not_found" | "invitation_expired" | "invitation_state" => {
            crate::language::label(strings::ERROR_NOT_FOUND)
        }
        "revision_conflict" | "stale_key_epoch" | "epoch_conflict" => {
            crate::language::label(strings::ERROR_SAME_TIME)
        }
        "cursor_expired" => crate::language::label(strings::ERROR_RESYNC),
        "payload_too_large" => crate::language::label(strings::ERROR_TOO_LARGE),
        "answer_too_large" => crate::language::label(strings::ERROR_ANSWER_TOO_LARGE),
        "internal" | "unavailable" => crate::language::label(strings::ERROR_SERVER_DOWN),
        "quota_exceeded" => crate::language::label(strings::ERROR_QUOTA),
        "malformed_answer" => crate::language::label(strings::ERROR_MALFORMED),
        "certificate_refused" => crate::language::label(strings::ERROR_CERTIFICATE),
        "certificate_changed" => crate::language::label(strings::ERROR_CERTIFICATE_CHANGED),
        "incomplete_snapshot" => crate::language::label(strings::ERROR_SNAPSHOT),
        "newer_epoch" => crate::language::label(strings::ERROR_NEWER_EPOCH),
        "unsupported_server" => crate::language::label(strings::ERROR_UNSUPPORTED_SERVER),
        "totp_secret" => crate::language::label(strings::ERROR_TOTP_SECRET),
        "email_mismatch" => crate::language::label(strings::ERROR_EMAIL_MISMATCH),
        "already_bound" => crate::language::label(strings::ERROR_ALREADY_BOUND),
        _ => crate::language::label(strings::ERROR_OTHER),
    }
}

/// The fingerprint in two lines of 16 pairs each.
fn fingerprint_lines(sha256: &[u8; 32]) -> Vec<gpui::Div> {
    let text = fingerprint_text(sha256);
    let pairs: Vec<&str> = text.split(':').collect();
    pairs
        .chunks(16)
        .map(|line| div().child(line.join(":")))
        .collect()
}

/// A stored RFC 3339 time as the app shows dates.
fn when(text: &str) -> String {
    crate::dates::parse(text).map_or_else(|| text.to_owned(), crate::dates::date_time)
}

fn title(text: &'static str) -> impl IntoElement {
    div()
        .text_size(metrics::FONT_SIZE_TITLE)
        .font_weight(FontWeight::SEMIBOLD)
        .child(text)
}

fn label(text: impl Into<gpui::SharedString>, cx: &App) -> impl IntoElement {
    div()
        .text_size(metrics::FONT_SIZE_BODY)
        .font_weight(metrics::FONT_WEIGHT_MEDIUM)
        .text_color(cx.theme().popover_foreground)
        .child(text.into())
}

fn error_line(error: Option<&'static str>, cx: &App) -> Option<impl IntoElement> {
    error.map(|error| {
        div()
            .id("sync-error")
            .test_support()
            .text_size(metrics::FONT_SIZE_CAPTION)
            .text_color(cx.theme().danger)
            .child(error)
    })
}

fn input_text(input: &Entity<InputState>, cx: &App) -> String {
    input.read(cx).value().to_string()
}

fn secret(input: &Entity<InputState>, cx: &App) -> SecretString {
    SecretString::from(input.read(cx).value().to_string())
}

// ---------------------------------------------------------------------------
// The connect wizard (UI 13.5; "Restore from sync", UI 13.2)
// ---------------------------------------------------------------------------

/// Where the wizard is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnectStep {
    Server,
    Trust(TlsProblem),
    Account,
    Totp,
    /// Registration only: the account's recovery key, with the required
    /// "I saved the recovery key" (UI 13.5, step 4).
    RecoveryKey,
    Done,
}

pub struct ConnectDialog {
    state: Entity<AppState>,
    server: Entity<InputState>,
    email: Entity<InputState>,
    password: Entity<InputState>,
    invite: Entity<InputState>,
    totp: Entity<InputState>,
    pub step: ConnectStep,
    /// The certificate step's panel (`ConnectStep::Trust`).
    pub trust: Option<Entity<TrustPanel>>,
    /// The checked server origin (step 1).
    pub origin: Option<String>,
    invite_only: bool,
    /// Create an account (else sign in); never at first run.
    pub register: bool,
    first_run: bool,
    /// The account's recovery key on the step that shows it.
    recovery_key: Option<SecretString>,
    pub key_saved: bool,
    key_copied: Option<bool>,
    busy: bool,
    pub(crate) error: Option<&'static str>,
    task: Option<Task<()>>,
    /// The server's key derivation settings differ from this device's (SP
    /// 4.2): the next sign-in carries the current password the user typed
    /// after being told so.
    pub kdf_changed: bool,
    /// The weaker settings the user accepted (D189), kept for that sign-in.
    accepted_kdf: Option<shellpp_core::crypto::KdfParams>,
    /// The step whose field got the focus.
    focused: Option<u8>,
    _subscriptions: Vec<Subscription>,
}

impl ConnectDialog {
    pub fn new(
        state: Entity<AppState>,
        first_run: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let server = cx.new(|cx| InputState::new(window, cx).placeholder("sync.example.com"));
        let email = cx.new(|cx| InputState::new(window, cx).placeholder("you@example.com"));
        let password = cx.new(|cx| InputState::new(window, cx).masked(true));
        let invite = cx.new(|cx| InputState::new(window, cx));
        let totp = cx.new(|cx| InputState::new(window, cx).placeholder("123456"));
        let subscriptions = on_enter(
            &[&server, &email, &password, &invite, &totp],
            window,
            cx,
            |this: &mut Self, window, cx| {
                if this.busy {
                    return;
                }
                match this.step {
                    ConnectStep::Server => this.check(window, cx),
                    // No password yet: Enter goes on to it, so nothing is
                    // sent that the server would count as a failure.
                    ConnectStep::Account if input_text(&this.password, cx).is_empty() => {
                        this.password
                            .update(cx, |input, cx| input.focus(window, cx));
                    }
                    ConnectStep::Account => this.run(window, cx),
                    ConnectStep::Totp if input_text(&this.totp, cx).trim().is_empty() => {}
                    ConnectStep::Totp => this.verify(window, cx),
                    _ => {}
                }
            },
        );
        Self {
            state,
            server,
            email,
            password,
            invite,
            totp,
            step: ConnectStep::Server,
            trust: None,
            origin: None,
            invite_only: false,
            register: false,
            first_run,
            recovery_key: None,
            key_saved: false,
            key_copied: None,
            busy: false,
            error: None,
            task: None,
            kdf_changed: false,
            accepted_kdf: None,
            focused: None,
            _subscriptions: subscriptions,
        }
    }

    fn fail(&mut self, error: &CoreError, cx: &mut Context<Self>) {
        self.busy = false;
        self.error = Some(error_text(error));
        tracing::info!(code = error.code(), "sync connect step failed");
        cx.notify();
    }

    /// Step 1: `GET /v1/server` with the stored trust.
    pub fn check(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(core) = self.state.read(cx).core().cloned() else {
            return;
        };
        self.accepted_kdf = None;
        self.kdf_changed = false;
        let address = input_text(&self.server, cx);
        if address.trim().is_empty() {
            self.error = Some(crate::language::label(strings::ERROR_ADDRESS));
            cx.notify();
            return;
        }
        self.busy = true;
        self.error = None;
        cx.notify();
        let checked = cx.background_spawn(async move { core.sync_server_check(address.trim()) });
        self.task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = checked.await;
            let _ = this.update(cx, |dialog, cx| {
                dialog.busy = false;
                match result {
                    Ok(ServerCheck::Ready {
                        origin,
                        invite_only,
                        ..
                    }) => {
                        dialog.origin = Some(origin);
                        dialog.invite_only = invite_only;
                        dialog.step = ConnectStep::Account;
                    }
                    Ok(ServerCheck::Certificate { origin, problem }) => {
                        return dialog.show_trust(origin, problem, cx);
                    }
                    Err(error) => return dialog.fail(&error, cx),
                }
                cx.notify();
            });
        }));
    }

    /// The certificate step (UI 13.5, step 1; SP 2.1): the trust choice or
    /// the changed certificate. A kept choice goes on to the account step.
    pub fn show_trust(&mut self, origin: String, problem: TlsProblem, cx: &mut Context<Self>) {
        let wizard = cx.entity().downgrade();
        let on_trusted: trust::Trusted = std::rc::Rc::new(move |check, _, cx| {
            let _ = wizard.update(cx, |dialog, cx| {
                if let ServerCheck::Ready {
                    origin,
                    invite_only,
                    ..
                } = check
                {
                    dialog.origin = Some(origin);
                    dialog.invite_only = invite_only;
                    dialog.trust = None;
                    dialog.error = None;
                    dialog.step = ConnectStep::Account;
                    cx.notify();
                }
            });
        });
        let state = self.state.clone();
        self.origin = Some(origin.clone());
        self.trust = Some(cx.new(|_| TrustPanel::new(state, origin, problem.clone(), on_trusted)));
        self.step = ConnectStep::Trust(problem);
        cx.notify();
    }

    /// Step 2: sign in or register.
    pub fn run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.run_accepting(None, window, cx);
    }

    /// Step 2, after the user confirmed `accepted`, the weaker KDF
    /// parameters the server sent (D189): a sign-in with exactly these.
    pub fn run_accepting(
        &mut self,
        accepted: Option<shellpp_core::crypto::KdfParams>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(core), Some(origin)) = (self.state.read(cx).core().cloned(), self.origin.clone())
        else {
            return;
        };
        let code = input_text(&self.invite, cx);
        let input = SignInInput {
            origin,
            email: input_text(&self.email, cx),
            password: secret(&self.password, cx),
            registration_code: (!code.trim().is_empty()).then(|| SecretString::from(code)),
        };
        let register = self.register && !self.first_run;
        if accepted.is_some() {
            self.accepted_kdf = accepted.clone();
        }
        let accepted = accepted.or_else(|| self.accepted_kdf.clone());
        let kdf_changed = self.kdf_changed;
        self.busy = true;
        self.error = None;
        cx.notify();
        let ran = cx.background_spawn(async move {
            if register {
                return core.sync_register(input).map(SignInOutcome::Done);
            }
            match (kdf_changed, accepted) {
                (true, accepted) => core.sync_sign_in_after_kdf_change(input, accepted),
                (false, Some(kdf)) => core.sync_sign_in_accepting_kdf(input, kdf),
                (false, None) => core.sync_sign_in(input),
            }
        });
        self.task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = ran.await;
            let _ = this.update_in(cx, |dialog, window, cx| {
                // Weaker KDF parameters: their dialog of its own (D189).
                let offer = matches!(
                    &result,
                    Err(CoreError::Sync(HttpError::Refused("weaker_kdf")))
                )
                .then(|| {
                    dialog
                        .state
                        .read(cx)
                        .core()
                        .and_then(|core| core.sync_weaker_kdf())
                })
                .flatten();
                // Changed settings (SP 4.2): the password typed is not the
                // account's current one; it is asked for again.
                if matches!(
                    &result,
                    Err(CoreError::Sync(HttpError::Refused("kdf_changed")))
                ) {
                    dialog.kdf_changed = true;
                    dialog
                        .password
                        .update(cx, |input, cx| input.set_value("", window, cx));
                    dialog.focused = None;
                }
                dialog.finish(result, cx);
                if let Some(offer) = offer {
                    kdf::open_weaker_kdf(cx.entity(), offer, window, cx);
                }
            });
        }));
    }

    /// The TOTP step.
    pub fn verify(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(core) = self.state.read(cx).core().cloned() else {
            return;
        };
        let code = input_text(&self.totp, cx);
        self.busy = true;
        self.error = None;
        cx.notify();
        let ran = cx.background_spawn(async move { core.sync_sign_in_totp(&code) });
        self.task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = ran.await;
            let _ = this.update(cx, |dialog, cx| dialog.finish(result, cx));
        }));
    }

    fn finish(&mut self, result: Result<SignInOutcome, CoreError>, cx: &mut Context<Self>) {
        self.busy = false;
        match result {
            Ok(SignInOutcome::TotpRequired) => self.step = ConnectStep::Totp,
            Ok(SignInOutcome::Done(status)) => {
                self.step = ConnectStep::Done;
                if self.register && !self.first_run {
                    // The first time the user sees the key (D29): the
                    // registration granted the core to give it once more.
                    let shown = self
                        .state
                        .read(cx)
                        .core()
                        .map(|core| core.recovery_key_granted());
                    match shown {
                        Some(Ok(shown)) => {
                            self.recovery_key = Some(shown.recovery_key);
                            self.step = ConnectStep::RecoveryKey;
                        }
                        Some(Err(error)) => {
                            tracing::warn!(code = error.code(), "recovery key not shown");
                            self.error =
                                Some(crate::language::label(strings::KEY_REGISTERED_NOT_SHOWN));
                        }
                        None => {}
                    }
                }
                self.state
                    .update(cx, |state, cx| state.set_sync_status(status, cx));
            }
            Err(error) => return self.fail(&error, cx),
        }
        cx.notify();
    }

    pub fn back(&mut self, cx: &mut Context<Self>) {
        self.error = None;
        self.trust = None;
        // What the user confirmed or was told belongs to that server and
        // email (D189, D200; review of run 10).
        self.accepted_kdf = None;
        self.kdf_changed = false;
        self.step = match self.step {
            ConnectStep::Totp => ConnectStep::Account,
            _ => ConnectStep::Server,
        };
        cx.notify();
    }

    /// The key step with `key` (the screenshot run, which shows a made-up
    /// key instead of registering).
    pub fn show_registered_key(&mut self, key: SecretString, cx: &mut Context<Self>) {
        self.recovery_key = Some(key);
        self.key_saved = false;
        self.step = ConnectStep::RecoveryKey;
        cx.notify();
    }

    /// UI 13.5, step 4: the key, "Copy" and the required checkbox.
    fn render_recovery_key(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(key) = self.recovery_key.clone() else {
            return div().into_any_element();
        };
        let this = cx.entity().downgrade();
        let block = keys::key_block(
            &self.state,
            &key,
            shellpp_core::service::dto::SecretCopyTarget::RecoveryKey,
            self.key_copied,
            move |cx, copied| {
                let _ = this.update(cx, |dialog, cx| {
                    dialog.key_copied = Some(copied);
                    cx.notify();
                });
            },
            cx,
        );
        v_flex()
            .id("sync-registered-key")
            .test_support()
            .gap(metrics::SPACE_2)
            .child(label(
                crate::language::label(strings::KEY_REGISTERED_TITLE),
                cx,
            ))
            .child(widgets::caption(
                crate::language::label(strings::KEY_REGISTERED_TEXT),
                cx,
            ))
            .child(block)
            .child(
                Checkbox::new("sync-key-saved")
                    .label(crate::language::label(strings::KEY_SAVED))
                    .checked(self.key_saved)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.key_saved = *checked;
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    fn render_account(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let register = self.register && !self.first_run;
        let mut body = v_flex()
            .id("sync-account-form")
            .test_support()
            .gap(metrics::SPACE_3);
        if !self.first_run {
            body = body.child(
                h_flex()
                    .gap(metrics::SPACE_2)
                    .child(
                        ControlButton::new(
                            "sync-mode-sign-in",
                            if register {
                                ControlKind::Neutral
                            } else {
                                ControlKind::Accent
                            },
                        )
                        .label(crate::language::label(strings::MODE_SIGN_IN))
                        .on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| {
                                this.register = false;
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        ControlButton::new(
                            "sync-mode-register",
                            if register {
                                ControlKind::Accent
                            } else {
                                ControlKind::Neutral
                            },
                        )
                        .label(crate::language::label(strings::MODE_REGISTER))
                        .on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| {
                                this.register = true;
                                cx.notify();
                            },
                        )),
                    ),
            );
        }
        body = body
            .child(widgets::field(
                crate::language::label(strings::EMAIL),
                widgets::text_input(&self.email, "sync-email", false, window, cx),
                None,
                cx,
            ))
            .child(widgets::field(
                crate::language::label(strings::PASSWORD),
                widgets::text_input(&self.password, "sync-password", false, window, cx),
                None,
                cx,
            ))
            .child(widgets::caption(
                if register {
                    crate::language::label(strings::PASSWORD_HINT_REGISTER)
                } else {
                    crate::language::label(strings::PASSWORD_HINT_SIGN_IN)
                },
                cx,
            ));
        if register && self.invite_only {
            body = body
                .child(widgets::field(
                    crate::language::label(strings::INVITE_CODE),
                    widgets::text_input(&self.invite, "sync-invite", false, window, cx),
                    None,
                    cx,
                ))
                .child(widgets::caption(
                    crate::language::label(strings::INVITE_HINT),
                    cx,
                ));
        }
        if !register && !self.first_run {
            body = body.child(widgets::caption(
                crate::language::label(strings::MERGE_NOTE),
                cx,
            ));
        }
        body.into_any_element()
    }
}

impl Render for ConnectDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The step's first field to fill has the focus when the step opens.
        let target = match self.step {
            ConnectStep::Server => Some((1, self.server.clone())),
            ConnectStep::Account if input_text(&self.email, cx).trim().is_empty() => {
                Some((2, self.email.clone()))
            }
            ConnectStep::Account => Some((2, self.password.clone())),
            ConnectStep::Totp => Some((3, self.totp.clone())),
            _ => None,
        };
        if let Some((mark, input)) = target {
            focus_once(&mut self.focused, mark, &input, window, cx);
        }
        let step = match self.step.clone() {
            ConnectStep::Server => v_flex()
                .id("sync-server")
                .test_support()
                .gap(metrics::SPACE_2)
                .child(widgets::field(
                    crate::language::label(strings::SERVER_ADDRESS),
                    widgets::text_input(
                        &self.server,
                        "sync-server-address",
                        self.error.is_some(),
                        window,
                        cx,
                    ),
                    None,
                    cx,
                ))
                .child(widgets::caption(
                    crate::language::label(strings::SERVER_HINT),
                    cx,
                ))
                .into_any_element(),
            ConnectStep::Trust(_) => match &self.trust {
                Some(panel) => panel.clone().into_any_element(),
                None => div().into_any_element(),
            },
            ConnectStep::Account => self.render_account(window, cx),
            ConnectStep::Totp => v_flex()
                .id("sync-totp")
                .test_support()
                .gap(metrics::SPACE_2)
                .child(label(crate::language::label(strings::TOTP_TITLE), cx))
                .child(widgets::field(
                    crate::language::label(strings::TOTP_CODE),
                    widgets::text_input(
                        &self.totp,
                        "sync-totp-code",
                        self.error.is_some(),
                        window,
                        cx,
                    ),
                    None,
                    cx,
                ))
                .into_any_element(),
            ConnectStep::RecoveryKey => self.render_recovery_key(cx),
            ConnectStep::Done => v_flex()
                .id("sync-done")
                .test_support()
                .gap(metrics::SPACE_2)
                .child(label(crate::language::label(strings::DONE_TITLE), cx))
                .child(widgets::caption(
                    crate::language::label(strings::DONE_TEXT),
                    cx,
                ))
                .into_any_element(),
        };
        v_flex()
            .id("sync-connect")
            .test_support()
            .w_full()
            .gap(metrics::SPACE_3)
            .child(step)
            .children(error_line(self.error, cx))
    }
}

fn connect_footer(dialog: &Entity<ConnectDialog>, cx: &App) -> AnyElement {
    let this = dialog.read(cx);
    // The certificate panel's check counts too: closing or going back
    // during it would keep a choice behind a closed step (D187).
    let (trust_busy, ca_shown) = this.trust.as_ref().map_or((false, false), |panel| {
        let panel = panel.read(cx);
        (panel.busy(), panel.ca.is_some())
    });
    let busy = this.busy || trust_busy;
    let step = this.step.clone();
    let register = this.register && !this.first_run;
    let handle = dialog.downgrade();
    let row = h_flex().w_full().justify_end().gap(metrics::SPACE_2);
    if step == ConnectStep::Done {
        return row
            .child(
                ControlButton::new("sync-close", ControlKind::Accent)
                    .label(crate::language::label(strings::CLOSE))
                    .on_click(|_, window, cx| window.close_dialog(cx)),
            )
            .into_any_element();
    }
    if step == ConnectStep::RecoveryKey {
        // The account exists: "Finish" only, once the key is saved.
        let saved = this.key_saved;
        return row
            .child(
                ControlButton::new("sync-finish", ControlKind::Accent)
                    .label(crate::language::label(strings::FINISH))
                    .disabled(!saved)
                    .on_click(move |_, window, cx| {
                        let _ = handle.update(cx, |dialog, cx| {
                            dialog.recovery_key = None;
                            dialog.step = ConnectStep::Done;
                            cx.notify();
                        });
                        window.close_dialog(cx);
                    }),
            )
            .into_any_element();
    }
    let row = row.child(
        ControlButton::new("sync-cancel", ControlKind::Neutral)
            .label(crate::language::label(strings::CANCEL))
            .disabled(trust_busy)
            .on_click({
                let handle = handle.clone();
                move |_, window, cx| {
                    if let Some(dialog) = handle.upgrade() {
                        let core = dialog.read(cx).state.read(cx).core().cloned();
                        if let Some(core) = core {
                            core.sync_sign_in_cancel();
                        }
                    }
                    window.close_dialog(cx);
                }
            }),
    );
    // The CA confirmation has its own Back (to the choice).
    let row = if matches!(step, ConnectStep::Server) || ca_shown {
        row
    } else {
        let back = handle.clone();
        row.child(
            ControlButton::new("sync-back", ControlKind::Neutral)
                .label(crate::language::label(strings::BACK))
                .disabled(busy)
                .on_click(move |_, _, cx| {
                    let _ = back.update(cx, |dialog, cx| dialog.back(cx));
                }),
        )
    };
    let (id, text): (&'static str, &'static str) = match &step {
        ConnectStep::Server => (
            "sync-check",
            if busy {
                crate::language::label(strings::CHECKING)
            } else {
                crate::language::label(strings::CHECK)
            },
        ),
        // The certificate panel's own choices (none for a refusal).
        ConnectStep::Trust(_) => {
            let actions = this
                .trust
                .as_ref()
                .map(|panel| TrustPanel::actions(panel, cx))
                .unwrap_or_default();
            return row.children(actions).into_any_element();
        }
        ConnectStep::Account => (
            "sync-run",
            if busy {
                crate::language::label(strings::RUNNING)
            } else if register {
                crate::language::label(strings::RUN_REGISTER)
            } else {
                crate::language::label(strings::RUN_SIGN_IN)
            },
        ),
        ConnectStep::Totp => ("sync-verify", crate::language::label(strings::TOTP_RUN)),
        ConnectStep::RecoveryKey | ConnectStep::Done => unreachable!("handled above"),
    };
    row.child(
        ControlButton::new(id, ControlKind::Accent)
            .label(text)
            .disabled(busy)
            .on_click(move |_, window, cx| {
                let _ = handle.update(cx, |dialog, cx| match dialog.step {
                    ConnectStep::Server => dialog.check(window, cx),
                    ConnectStep::Trust(_) => {}
                    ConnectStep::Account => dialog.run(window, cx),
                    ConnectStep::Totp => dialog.verify(window, cx),
                    ConnectStep::RecoveryKey | ConnectStep::Done => {}
                });
            }),
    )
    .into_any_element()
}

/// Opens the connect wizard (`first_run`: "Restore from sync", sign-in only).
pub fn open_connect(
    state: Entity<AppState>,
    first_run: bool,
    window: &mut Window,
    cx: &mut App,
) -> Entity<ConnectDialog> {
    let dialog = cx.new(|cx| ConnectDialog::new(state, first_run, window, cx));
    let shown = dialog.clone();
    window.open_dialog(cx, move |modal, _, cx| {
        // The key step closes only with "Finish", after "I saved it".
        let closable = shown.read(cx).step != ConnectStep::RecoveryKey;
        let checking = shown
            .read(cx)
            .trust
            .as_ref()
            .is_some_and(|panel| panel.read(cx).busy());
        modal
            // Enter runs the step of a field (`on_enter`), it never closes.
            .on_ok(|_, _, _| false)
            .keyboard(!checking && closable)
            .overlay_closable(!checking && closable)
            .w(metrics::scaled(DIALOG_WIDTH, cx))
            .bg(cx.theme().popover)
            .rounded(metrics::RADIUS_OVERLAY)
            .close_button(false)
            .title(title(if first_run {
                crate::language::label(strings::RESTORE_FROM_SYNC)
            } else {
                crate::language::label(strings::CONNECT_TITLE)
            }))
            .child(shown.clone())
            .footer(connect_footer(&shown, cx))
    });
    dialog
}

// ---------------------------------------------------------------------------
// The Account & Sync block of Settings (UI 12.2)
// ---------------------------------------------------------------------------

/// The toggles of data-model 17 with their labels and defaults.
pub const TOGGLES: [(&str, &str, bool); 10] = [
    ("hosts", "Hosts and groups, including RDP", true),
    ("keys", "Keys and identities", true),
    ("snippets", "Snippets", true),
    ("forwarding", "Forwarding rules", true),
    ("known_hosts", "Known hosts", true),
    ("workspaces", "Workspaces", true),
    ("terminal_themes", "Custom terminal themes", true),
    ("highlight_rules", "Keyword highlighting rules", true),
    ("history", "Command history", false),
    ("connection_log", "Connection log", false),
];

fn status_line(status: &SyncStatus) -> String {
    use crate::language::tr;
    let mut parts = Vec::new();
    if !status.signed_in {
        parts.push(crate::language::label(strings::STATUS_SIGNED_OUT).to_owned());
    }
    parts.push(
        match status.last_sync_at.as_deref().and_then(crate::dates::parse) {
            Some(at) => format!(
                "{} {}",
                tr("Last successful sync", "Последняя успешная синхронизация"),
                crate::dates::date_time(at)
            ),
            None => crate::language::label(strings::STATUS_NEVER).to_owned(),
        },
    );
    // Refused changes can also be pending. Do not add these counts together.
    parts.push(format!(
        "{} {}",
        tr("Pending", "Ожидают отправки"),
        status.pending
    ));
    parts.push(format!("{} {}", tr("Rejected", "Отклонено"), status.failed));
    if status.integrity_warnings > 0 {
        parts.push(format!(
            "{} {}",
            status.integrity_warnings,
            crate::language::label(strings::INTEGRITY)
        ));
    }
    parts.join(" · ")
}

/// The Account & Sync block: the connect button, or the bound account.
pub fn account_block(state: &Entity<AppState>, cx: &App) -> AnyElement {
    let status = state.read(cx).sync_status().cloned().unwrap_or_default();
    let notice = (status.unsupported_records > 0).then(|| {
        widgets::caption(
            format!(
                "{} {}. {}",
                crate::language::tr("Unreadable records", "Недоступные записи"),
                status.unsupported_records,
                crate::language::tr(
                    "Update Shell++ to view them.",
                    "Обновите Shell++, чтобы их увидеть."
                )
            ),
            cx,
        )
    });
    if !status.bound {
        let connect = state.clone();
        return v_flex()
            .id("sync-block")
            .test_support()
            .gap(metrics::SPACE_2)
            .child(label(
                crate::language::label(crate::settings::strings::SYNC_SERVER),
                cx,
            ))
            .children(notice)
            .child(widgets::caption(
                crate::language::label(crate::settings::strings::SYNC_SERVER_HINT),
                cx,
            ))
            .child(
                h_flex().child(
                    ControlButton::new("settings-connect-sync", ControlKind::Neutral)
                        .label(crate::language::label(
                            crate::settings::strings::CONNECT_SYNC,
                        ))
                        .on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            open_connect(connect.clone(), false, window, cx);
                        }),
                ),
            )
            // Conflicts kept from an account signed out of (UI 13.6).
            .when(status.conflicts > 0, |this| {
                this.child(h_flex().child(compare::conflicts_button(state, status.conflicts)))
            })
            .into_any_element();
    }
    let theme = cx.theme();
    let mut block = v_flex()
        .id("sync-block")
        .test_support()
        .gap(metrics::SPACE_3)
        .child(label(crate::language::label(strings::ACCOUNT), cx))
        .children(notice)
        .child(
            v_flex()
                .gap(metrics::SPACE_1)
                .child(
                    div()
                        .id("sync-account-email")
                        .test_support()
                        .text_size(metrics::FONT_SIZE_BODY)
                        .text_color(theme.popover_foreground)
                        .child(status.email.clone().unwrap_or_default()),
                )
                .child(widgets::caption(
                    status.server_url.clone().unwrap_or_default(),
                    cx,
                ))
                // How the certificate is trusted (UI 12.2; D187).
                .children(
                    status
                        .server_url
                        .as_deref()
                        .and_then(|origin| trust::trust_row(state, origin, cx)),
                ),
        )
        .child(
            div()
                .id("sync-status")
                .test_support()
                .text_size(metrics::FONT_SIZE_CAPTION)
                .text_color(
                    if status.failed > 0 || !status.signed_in || status.integrity_warnings > 0 {
                        theme.warning
                    } else {
                        theme.muted_foreground
                    },
                )
                .child(status_line(&status)),
        );
    let warning = |id: &'static str, text: &'static str, cx: &App| {
        div()
            .id(id)
            .test_support()
            .text_size(metrics::FONT_SIZE_CAPTION)
            .text_color(cx.theme().warning)
            .child(text)
    };
    let rolled_back = status.last_error.as_deref() == Some("rolled_back");
    let forged = status.last_error.as_deref() == Some("forged_epoch");
    // A changed or refused certificate stops sync (SP 2.1): its dialog.
    let certificate = match status.last_error.as_deref() {
        Some("certificate_changed") => {
            Some(crate::language::label(strings::CERTIFICATE_CHANGED_ROW))
        }
        Some("certificate_refused") => {
            Some(crate::language::label(strings::CERTIFICATE_REFUSED_ROW))
        }
        _ => None,
    };
    if let (Some(text), Some(origin)) = (certificate, status.server_url.clone()) {
        let review = state.clone();
        block = block.child(
            v_flex()
                .gap(metrics::SPACE_2)
                .child(warning("sync-certificate-warning", text, cx))
                .child(
                    h_flex().child(
                        ControlButton::new("sync-certificate-review", ControlKind::Neutral)
                            .label(crate::language::label(strings::CERTIFICATE_REVIEW))
                            .on_click(move |_, window, cx| {
                                window.close_dialog(cx);
                                trust::review(review.clone(), origin.clone(), window, cx);
                            }),
                    ),
                ),
        );
    } else if rolled_back {
        block = block.child(warning(
            "sync-rolled-back",
            crate::language::label(strings::ROLLED_BACK),
            cx,
        ));
    } else if forged {
        block = block.child(warning(
            "sync-forged-epoch",
            crate::language::label(strings::FORGED_EPOCH),
            cx,
        ));
    } else if let Some(error) = &status.last_error
        && status.signed_in
    {
        block = block.child(widgets::caption(
            format!(
                "{}: {}",
                crate::language::label(strings::STATUS_ERROR),
                code_text(error)
            ),
            cx,
        ));
    }
    if status.newer_epoch {
        block = block.child(warning(
            "sync-newer-epoch",
            crate::language::label(strings::NEWER_EPOCH),
            cx,
        ));
    }
    if status.recovery_mismatch {
        block = block.child(warning(
            "sync-recovery-mismatch",
            crate::language::label(strings::RECOVERY_MISMATCH),
            cx,
        ));
    }
    if status.recovery_reissue_needed {
        // SP 5.1, re-post step 4 (D195): the server's verifier is the older
        // key's; a reissue (shown first, with "I saved it") repairs it.
        let reissue = state.clone();
        block = block
            .child(warning(
                "sync-recovery-reissue-needed",
                crate::language::label(strings::RECOVERY_REISSUE_NEEDED),
                cx,
            ))
            .child(
                h_flex().child(
                    ControlButton::new("sync-recovery-reissue", ControlKind::Accent)
                        .label(crate::language::label(strings::KEY_REISSUE))
                        .on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            open_recovery_key(
                                reissue.clone(),
                                RecoveryKeyMode::Reissue,
                                window,
                                cx,
                            );
                        }),
                ),
            );
    }
    let totp = state.clone();
    let (now, again, devices, review, out, delete, repost) = (
        state.clone(),
        state.clone(),
        state.clone(),
        state.clone(),
        state.clone(),
        state.clone(),
        state.clone(),
    );
    let reset = state.clone();
    let mut buttons = h_flex().gap(metrics::SPACE_2).flex_wrap();
    buttons = if status.signed_in {
        buttons.child(
            ControlButton::new("sync-now", ControlKind::Accent)
                .label(if status.failed > 0 || status.last_error.is_some() {
                    crate::language::tr("Retry sync", "Повторить синхронизацию")
                } else {
                    crate::language::label(strings::SYNC_NOW)
                })
                .on_click(move |_, _, cx| now.update(cx, |state, cx| state.sync_now(cx))),
        )
    } else {
        buttons.child(
            ControlButton::new("sync-sign-in-again", ControlKind::Accent)
                .label(crate::language::label(strings::SIGN_IN_AGAIN))
                .on_click(move |_, window, cx| {
                    window.close_dialog(cx);
                    let dialog = open_connect(again.clone(), false, window, cx);
                    let origin = again
                        .read(cx)
                        .sync_status()
                        .and_then(|s| s.server_url.clone());
                    dialog.update(cx, |dialog, cx| {
                        if let Some(origin) = origin {
                            dialog
                                .server
                                .update(cx, |input, cx| input.set_value(origin, window, cx));
                        }
                    });
                }),
        )
    };
    if rolled_back {
        buttons = buttons.child(
            ControlButton::new("sync-repost", ControlKind::Neutral)
                .label(crate::language::label(strings::REPOST))
                .on_click(move |_, window, cx| {
                    window.close_dialog(cx);
                    open_password_action(repost.clone(), PasswordAction::Repost, window, cx);
                }),
        );
    }
    if forged && status.signed_in {
        buttons = buttons.child(
            ControlButton::new("sync-reset", ControlKind::Neutral)
                .label(crate::language::label(strings::RESET_SYNC))
                .on_click(move |_, window, cx| {
                    window.close_dialog(cx);
                    open_reset(reset.clone(), window, cx);
                }),
        );
    }
    // "Conflicts: N" opens their list (UI 13.6).
    if status.conflicts > 0 {
        buttons = buttons.child(compare::conflicts_button(state, status.conflicts));
    }
    let review_count = status.conflicts + status.duplicates + status.brought_back;
    buttons = buttons
        .child(
            ControlButton::new("sync-devices", ControlKind::Neutral)
                .label(crate::language::label(strings::DEVICES))
                .on_click(move |_, window, cx| {
                    window.close_dialog(cx);
                    open_devices(devices.clone(), window, cx);
                }),
        )
        .child(
            ControlButton::new("sync-review", ControlKind::Neutral)
                .label(if review_count > 0 {
                    format!(
                        "{} ({review_count})",
                        crate::language::label(strings::REVIEW)
                    )
                } else {
                    crate::language::label(strings::REVIEW).to_owned()
                })
                .on_click(move |_, window, cx| {
                    window.close_dialog(cx);
                    open_review(review.clone(), window, cx);
                }),
        )
        .child(
            // The screen of its own (UI 14), below the sidebar's separator.
            ControlButton::new("sync-trash", ControlKind::Neutral)
                .label(crate::language::label(strings::RECENTLY_DELETED))
                .on_click(move |_, window, cx| {
                    window.close_dialog(cx);
                    crate::shell::open_section(crate::shell::Section::RecentlyDeleted, window, cx);
                }),
        );
    block = block.child(buttons).child(widgets::divider(cx));
    // The toggles (data-model 17).
    let toggles: Map<String, Value> = state
        .read(cx)
        .core()
        .and_then(|core| core.settings_get().ok())
        .and_then(|values| {
            values
                .get("sync.toggles")
                .and_then(Value::as_object)
                .cloned()
        })
        .unwrap_or_default();
    let mut list = v_flex()
        .id("sync-toggles")
        .test_support()
        .gap(metrics::SPACE_2)
        .child(label(crate::language::label(strings::TOGGLES), cx))
        .child(widgets::caption(
            crate::language::label(strings::TOGGLES_HINT),
            cx,
        ));
    for (key, text, default) in TOGGLES {
        let on = toggles.get(key).and_then(Value::as_bool).unwrap_or(default);
        let writer = state.clone();
        list = list.child(
            h_flex()
                .justify_between()
                .child(
                    div()
                        .text_size(metrics::FONT_SIZE_BODY)
                        .text_color(cx.theme().popover_foreground)
                        .child(crate::language::label(text)),
                )
                .child(
                    Switch::new(gpui::SharedString::from(format!("sync-toggle-{key}")))
                        .checked(on)
                        .on_click(move |checked: &bool, _, cx| {
                            set_toggle(&writer, key, *checked, cx);
                        }),
                ),
        );
    }
    block
        .child(list)
        .child(widgets::divider(cx))
        .child(
            h_flex()
                .gap(metrics::SPACE_2)
                .child(
                    ControlButton::new("sync-totp-setup", ControlKind::Neutral)
                        .label(crate::language::label(strings::TOTP_SETUP))
                        .on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            open_totp(totp.clone(), window, cx);
                        }),
                )
                .child(
                    ControlButton::new("sync-sign-out", ControlKind::Neutral)
                        .label(crate::language::label(strings::SIGN_OUT))
                        .on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            open_sign_out(out.clone(), window, cx);
                        }),
                )
                .child(
                    ControlButton::new("sync-delete-account", ControlKind::Danger)
                        .label(crate::language::label(strings::DELETE_ACCOUNT))
                        .on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            open_password_action(
                                delete.clone(),
                                PasswordAction::DeleteAccount,
                                window,
                                cx,
                            );
                        }),
                ),
        )
        .into_any_element()
}

fn set_toggle(state: &Entity<AppState>, key: &str, on: bool, cx: &mut App) {
    let Some(core) = state.read(cx).core().cloned() else {
        return;
    };
    let mut toggles: Map<String, Value> = core
        .settings_get()
        .ok()
        .and_then(|values| {
            values
                .get("sync.toggles")
                .and_then(Value::as_object)
                .cloned()
        })
        .unwrap_or_default();
    toggles.insert(key.to_owned(), Value::Bool(on));
    let input = shellpp_core::service::dto::SettingsSetInput {
        values: std::collections::BTreeMap::from([(
            "sync.toggles".to_owned(),
            Value::Object(toggles),
        )]),
        reset: Vec::new(),
    };
    if let Err(error) = core.settings_set(input) {
        tracing::warn!(code = error.code(), "sync toggle not saved");
    }
    state.update(cx, |_, cx| cx.notify());
}

// ---------------------------------------------------------------------------
// Review: conflicts, duplicates, brought back (UI 13.6, 13.7; SP 6.9)
// ---------------------------------------------------------------------------

pub struct ReviewDialog {
    state: Entity<AppState>,
    pub conflicts: Vec<ConflictItem>,
    pub duplicates: Vec<DuplicateItem>,
    pub brought_back: Vec<BroughtBackItem>,
    error: Option<&'static str>,
}

impl ReviewDialog {
    pub fn new(state: Entity<AppState>, cx: &mut Context<Self>) -> Self {
        let mut dialog = Self {
            state,
            conflicts: Vec::new(),
            duplicates: Vec::new(),
            brought_back: Vec::new(),
            error: None,
        };
        dialog.reload(cx);
        dialog
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let Some(core) = self.state.read(cx).core().cloned() else {
            return;
        };
        self.conflicts = core.sync_conflicts().unwrap_or_default();
        self.duplicates = core.sync_duplicates().unwrap_or_default();
        self.brought_back = core.sync_brought_back().unwrap_or_default();
        self.state
            .update(cx, |state, cx| state.refresh_sync_status(cx));
        cx.notify();
    }

    fn act(&mut self, result: Result<(), CoreError>, cx: &mut Context<Self>) {
        if let Err(error) = result {
            self.error = Some(error_text(&error));
        } else {
            self.error = None;
        }
        self.reload(cx);
        self.state.update(cx, |state, cx| state.kick_sync(cx));
    }
}

fn row_text(main: String, detail: Option<String>, cx: &App) -> impl IntoElement {
    v_flex()
        .flex_1()
        .min_w_0()
        .child(
            div()
                .text_size(metrics::FONT_SIZE_BODY)
                .text_color(cx.theme().popover_foreground)
                .truncate()
                .child(main),
        )
        .children(detail.map(|detail| widgets::caption(detail, cx)))
}

impl Render for ReviewDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut body = v_flex()
            .id("sync-review")
            .test_support()
            .w_full()
            .gap(metrics::SPACE_3);
        if self.conflicts.is_empty() && self.duplicates.is_empty() && self.brought_back.is_empty() {
            body = body.child(widgets::caption(
                crate::language::label(strings::NOTHING_TO_REVIEW),
                cx,
            ));
        }
        if !self.conflicts.is_empty() {
            body = body
                .child(label(crate::language::label(strings::CONFLICTS), cx))
                .child(widgets::caption(
                    crate::language::label(strings::CONFLICTS_HINT),
                    cx,
                ));
            // A click opens the comparison (UI 13.6); the choice is made
            // there and the list reloads after it.
            for (index, item) in self.conflicts.iter().enumerate() {
                let opened = item.clone();
                let click = cx.listener(move |this, _: &ClickEvent, window, cx| {
                    let review = cx.entity().downgrade();
                    let reload: compare::Resolved = std::rc::Rc::new(move |_, cx| {
                        let _ = review.update(cx, |review, cx| review.reload(cx));
                    });
                    compare::open(this.state.clone(), opened.clone(), Some(reload), window, cx);
                });
                body = body.child(compare::conflict_row(
                    ("sync-conflict", index),
                    item,
                    click,
                    cx,
                ));
            }
        }
        if !self.duplicates.is_empty() {
            body = body
                .child(label(crate::language::label(strings::DUPLICATES), cx))
                .child(widgets::caption(
                    crate::language::label(strings::DUPLICATES_HINT),
                    cx,
                ));
            for (index, item) in self.duplicates.clone().into_iter().enumerate() {
                let of = duplicates::DuplicatesOf::Pair(item.record_id, item.other_record_id);
                body = body.child(
                    h_flex()
                        .id(("sync-duplicate", index))
                        .test_support()
                        .gap(metrics::SPACE_2)
                        .child(row_text(
                            item.title.clone(),
                            Some(strings::type_label(&item.type_name)),
                            cx,
                        ))
                        .child(
                            ControlButton::new(("sync-compare", index), ControlKind::Neutral)
                                .label(crate::language::label(strings::COMPARE))
                                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    // The comparison opens over Review, which
                                    // reads the pairs again after a choice.
                                    let review = cx.entity().downgrade();
                                    duplicates::open_duplicates_then(
                                        this.state.clone(),
                                        of,
                                        move |cx| {
                                            let _ =
                                                review.update(cx, |review, cx| review.reload(cx));
                                        },
                                        window,
                                        cx,
                                    );
                                })),
                        ),
                );
            }
        }
        if !self.brought_back.is_empty() {
            body = body
                .child(label(crate::language::label(strings::BROUGHT_BACK), cx))
                .child(widgets::caption(
                    crate::language::label(strings::BROUGHT_BACK_HINT),
                    cx,
                ));
            for (index, item) in self.brought_back.clone().into_iter().enumerate() {
                let id = item.record_id;
                body = body.child(
                    h_flex()
                        .id(("sync-brought-back", index))
                        .test_support()
                        .gap(metrics::SPACE_2)
                        .child(row_text(item.title.clone(), None, cx))
                        .child(
                            ControlButton::new(("sync-keep", index), ControlKind::Neutral)
                                .label(crate::language::label(strings::KEEP))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    let core = this.state.read(cx).core().cloned();
                                    if let Some(core) = core {
                                        let result = core.sync_brought_back_keep(&[id]);
                                        this.act(result, cx);
                                    }
                                })),
                        )
                        .child(
                            ControlButton::new(("sync-delete-again", index), ControlKind::Danger)
                                .label(crate::language::label(strings::DELETE_AGAIN))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    let core = this.state.read(cx).core().cloned();
                                    if let Some(core) = core {
                                        let result = core.sync_brought_back_delete(&[id]);
                                        this.act(result, cx);
                                    }
                                })),
                        ),
                );
            }
        }
        body.children(error_line(self.error, cx))
    }
}

fn close_footer(id: &'static str) -> AnyElement {
    h_flex()
        .w_full()
        .justify_end()
        .child(
            ControlButton::new(id, ControlKind::Neutral)
                .label(crate::language::label(strings::CLOSE))
                .on_click(|_, window, cx| window.close_dialog(cx)),
        )
        .into_any_element()
}

fn open_simple<V: Render + 'static>(
    view: Entity<V>,
    heading: &'static str,
    footer_id: &'static str,
    window: &mut Window,
    cx: &mut App,
) {
    window.open_dialog(cx, move |modal, _, cx| {
        modal
            // Enter runs the step of a field (`on_enter`), it never closes.
            .on_ok(|_, _, _| false)
            .w(metrics::scaled(DIALOG_WIDTH, cx))
            .bg(cx.theme().popover)
            .rounded(metrics::RADIUS_OVERLAY)
            .close_button(false)
            .title(title(heading))
            .child(view.clone())
            .footer(close_footer(footer_id))
    });
}

pub fn open_review(
    state: Entity<AppState>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<ReviewDialog> {
    let dialog = cx.new(|cx| ReviewDialog::new(state, cx));
    open_simple(
        dialog.clone(),
        crate::language::label(strings::REVIEW_TITLE),
        "sync-review-close",
        window,
        cx,
    );
    dialog
}

// ---------------------------------------------------------------------------
// Devices (UI 12.2)
// ---------------------------------------------------------------------------

pub struct DevicesDialog {
    state: Entity<AppState>,
    pub devices: Vec<DeviceItem>,
    /// The device whose revoke asks "Was this device lost or stolen?".
    pub asking: Option<uuid::Uuid>,
    loading: bool,
    error: Option<&'static str>,
    task: Option<Task<()>>,
}

impl DevicesDialog {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut dialog = Self {
            state,
            devices: Vec::new(),
            asking: None,
            loading: true,
            error: None,
            task: None,
        };
        dialog.reload(window, cx);
        dialog
    }

    fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(core) = self.state.read(cx).core().cloned() else {
            return;
        };
        self.loading = true;
        let listed = cx.background_spawn(async move { core.sync_devices() });
        self.task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = listed.await;
            let _ = this.update(cx, |dialog, cx| {
                dialog.loading = false;
                match result {
                    Ok(devices) => dialog.devices = devices,
                    Err(error) => dialog.error = Some(error_text(&error)),
                }
                cx.notify();
            });
        }));
    }

    /// Revokes; with `lost`, then opens the password change with the
    /// option fixed on, which revokes the device once more right before it
    /// sends the change (UI 12.2, "Lost or stolen"; SP 4.7).
    fn revoke(
        &mut self,
        device_id: uuid::Uuid,
        lost: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(core) = self.state.read(cx).core().cloned() else {
            return;
        };
        self.asking = None;
        let revoked = cx.background_spawn(async move { core.sync_device_revoke(device_id) });
        self.task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = revoked.await;
            let _ = this.update_in(cx, |dialog, window, cx| {
                match result {
                    Ok(()) if lost => {
                        window.close_dialog(cx);
                        open_password_change(dialog.state.clone(), Some(device_id), window, cx);
                        return;
                    }
                    Ok(()) => {}
                    Err(error) => dialog.error = Some(error_text(&error)),
                }
                dialog.reload(window, cx);
            });
        }));
    }
}

impl Render for DevicesDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut body = v_flex()
            .id("sync-devices")
            .test_support()
            .w_full()
            .gap(metrics::SPACE_3);
        if self.loading {
            body = body.child(widgets::caption(
                crate::language::label(strings::CHECKING),
                cx,
            ));
        }
        for (index, device) in self.devices.clone().into_iter().enumerate() {
            let id = device.device_id;
            let mut detail = format!(
                "{} {}",
                crate::language::label(strings::LAST_SEEN),
                when(&device.last_seen_at)
            );
            if device.current {
                detail = format!(
                    "{} · {detail}",
                    crate::language::label(strings::THIS_DEVICE)
                );
            }
            if device.revoked {
                detail = format!("{detail} · {}", crate::language::label(strings::REVOKED));
            }
            let asking = self.asking == Some(id);
            body = body.child(
                h_flex()
                    .id(("sync-device", index))
                    .test_support()
                    .gap(metrics::SPACE_2)
                    .child(row_text(device.device_id.to_string(), Some(detail), cx))
                    .when(!device.current && !device.revoked && !asking, |row| {
                        row.child(
                            ControlButton::new(("sync-revoke", index), ControlKind::Danger)
                                .label(crate::language::label(strings::REVOKE))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.asking = Some(id);
                                    cx.notify();
                                })),
                        )
                    }),
            );
            if asking {
                body = body.child(
                    v_flex()
                        .id("sync-lost-question")
                        .test_support()
                        .gap(metrics::SPACE_2)
                        .child(label(crate::language::label(strings::LOST_QUESTION), cx))
                        .child(
                            h_flex()
                                .gap(metrics::SPACE_2)
                                .child(
                                    ControlButton::new("sync-revoke-only", ControlKind::Neutral)
                                        .label(crate::language::label(strings::REVOKE_ONLY))
                                        .on_click(cx.listener(
                                            move |this, _: &ClickEvent, window, cx| {
                                                this.revoke(id, false, window, cx)
                                            },
                                        )),
                                )
                                .child(
                                    ControlButton::new("sync-lost", ControlKind::Danger)
                                        .label(crate::language::label(strings::LOST_OR_STOLEN))
                                        .on_click(cx.listener(
                                            move |this, _: &ClickEvent, window, cx| {
                                                this.revoke(id, true, window, cx)
                                            },
                                        )),
                                ),
                        ),
                );
            }
        }
        body.children(error_line(self.error, cx))
    }
}

pub fn open_devices(
    state: Entity<AppState>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<DevicesDialog> {
    let dialog = cx.new(|cx| DevicesDialog::new(state, window, cx));
    open_simple(
        dialog.clone(),
        crate::language::label(strings::DEVICES_TITLE),
        "sync-devices-close",
        window,
        cx,
    );
    dialog
}

// ---------------------------------------------------------------------------
// Sign out, delete account, re-post (password and confirmation dialogs)
// ---------------------------------------------------------------------------

pub struct SignOutDialog {
    state: Entity<AppState>,
    pub delete_local: bool,
    /// "Also delete the local copy" asks a second time (D197), listing the
    /// set-aside copies and backups the server does not have.
    pub confirming: Option<Vec<LocalCopyFile>>,
    /// What only this device holds (history, classes sync leaves out,
    /// recordings): the second step says it is lost for good.
    pub local_only: LocalOnly,
    busy: bool,
    error: Option<&'static str>,
    task: Option<Task<()>>,
}

impl SignOutDialog {
    fn run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(core) = self.state.read(cx).core().cloned() else {
            return;
        };
        let delete_local = self.delete_local;
        if delete_local && self.confirming.is_none() {
            // The first click only asks again: nothing is deleted yet.
            match core
                .local_copy_files()
                .and_then(|files| Ok((files, core.local_only_data()?)))
            {
                Ok((files, only)) => {
                    self.confirming = Some(files);
                    self.local_only = only;
                }
                Err(error) => self.error = Some(error_text(&error)),
            }
            cx.notify();
            return;
        }
        self.busy = true;
        cx.notify();
        let done = cx.background_spawn(async move { core.sync_sign_out(delete_local) });
        self.task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = done.await;
            let _ = this.update_in(cx, |dialog, window, cx| {
                dialog.busy = false;
                match result {
                    Ok(()) => {
                        dialog
                            .state
                            .update(cx, |state, cx| state.refresh_sync_status(cx));
                        window.close_dialog(cx);
                    }
                    Err(error) => dialog.error = Some(error_text(&error)),
                }
                cx.notify();
            });
        }));
    }
}

impl Render for SignOutDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(files) = &self.confirming {
            let lines: Vec<String> = files
                .iter()
                .map(|file| {
                    strings::local_file_line(
                        &file.name,
                        file.set_aside,
                        file.modified.as_deref().map(when).as_deref(),
                        &crate::sftp::listing::human_size(file.bytes),
                    )
                })
                .collect();
            let only = strings::delete_local_only(
                self.local_only.records,
                self.local_only.recordings,
                &crate::sftp::listing::human_size(self.local_only.recording_bytes),
            );
            return v_flex()
                .id("sync-delete-local-confirm")
                .test_support()
                .w_full()
                .gap(metrics::SPACE_3)
                .child(widgets::caption(
                    crate::language::label(strings::DELETE_CONFIRM_TEXT),
                    cx,
                ))
                .when_some(only, |this, text| {
                    this.child(
                        div()
                            .id("sync-delete-local-only")
                            .test_support()
                            .text_size(metrics::FONT_SIZE_CAPTION)
                            .text_color(cx.theme().warning)
                            .child(text),
                    )
                })
                .when(!lines.is_empty(), |this| {
                    this.child(widgets::caption(
                        crate::language::label(strings::DELETE_CONFIRM_FILES),
                        cx,
                    ))
                    .child(
                        v_flex()
                            .id("sync-delete-local-files")
                            .test_support()
                            .gap(metrics::SPACE_1)
                            .children(lines.into_iter().enumerate().map(|(n, line)| {
                                div()
                                    .id(("sync-delete-local-file", n))
                                    .text_size(metrics::FONT_SIZE_CAPTION)
                                    .text_color(cx.theme().warning)
                                    .child(line)
                            })),
                    )
                })
                .children(error_line(self.error, cx))
                .into_any_element();
        }
        v_flex()
            .id("sync-sign-out-dialog")
            .test_support()
            .w_full()
            .gap(metrics::SPACE_3)
            .child(widgets::caption(
                crate::language::label(strings::SIGN_OUT_TEXT),
                cx,
            ))
            .child(
                Checkbox::new("sync-delete-local")
                    .label(crate::language::label(strings::DELETE_LOCAL))
                    .checked(self.delete_local)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.delete_local = *checked;
                        cx.notify();
                    })),
            )
            // What "delete" does (D197): everything on this device goes.
            .when(self.delete_local, |this| {
                this.child(widgets::caption(
                    crate::language::label(strings::DELETE_LOCAL_HINT),
                    cx,
                ))
            })
            // What is not on the server is deleted with the local copy.
            .when_some(
                self.delete_local
                    .then(|| self.state.read(cx).sync_status().cloned())
                    .flatten()
                    .and_then(|status| {
                        strings::delete_local_unsynced(
                            status.pending + status.failed,
                            status.conflicts,
                        )
                    }),
                |this, text| {
                    this.child(
                        div()
                            .id("sync-delete-local-unsynced")
                            .test_support()
                            .text_size(metrics::FONT_SIZE_CAPTION)
                            .text_color(cx.theme().warning)
                            .child(text),
                    )
                },
            )
            .children(error_line(self.error, cx))
            .into_any_element()
    }
}

pub fn open_sign_out(
    state: Entity<AppState>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<SignOutDialog> {
    let dialog = cx.new(|_| SignOutDialog {
        state,
        delete_local: false,
        confirming: None,
        local_only: LocalOnly::default(),
        busy: false,
        error: None,
        task: None,
    });
    let shown = dialog.clone();
    window.open_dialog(cx, move |modal, _, cx| {
        let run = shown.downgrade();
        let busy = shown.read(cx).busy;
        let delete_local = shown.read(cx).delete_local;
        let confirming = shown.read(cx).confirming.is_some();
        modal
            // Enter runs the step of a field (`on_enter`), it never closes.
            .on_ok(|_, _, _| false)
            .w(metrics::scaled(DIALOG_WIDTH, cx))
            .bg(cx.theme().popover)
            .rounded(metrics::RADIUS_OVERLAY)
            .close_button(false)
            .title(title(crate::language::label(strings::SIGN_OUT_TITLE)))
            .child(shown.clone())
            .footer(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap(metrics::SPACE_2)
                    .child(
                        ControlButton::new("sync-sign-out-cancel", ControlKind::Neutral)
                            .label(crate::language::label(strings::CANCEL))
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        // The second step's button is another one (D197): a
                        // double-click on "Sign out" does not reach it with
                        // its second click (review of run 10).
                        ControlButton::new(
                            if confirming {
                                "sync-delete-local-run"
                            } else {
                                "sync-sign-out-run"
                            },
                            if delete_local {
                                ControlKind::Danger
                            } else {
                                ControlKind::Accent
                            },
                        )
                        .label(if confirming {
                            crate::language::label(strings::DELETE_CONFIRM_RUN)
                        } else {
                            crate::language::label(strings::SIGN_OUT_RUN)
                        })
                        .disabled(busy)
                        .on_click(move |event: &ClickEvent, window, cx| {
                            if confirming && event.click_count() > 1 {
                                return;
                            }
                            let _ = run.update(cx, |dialog, cx| dialog.run(window, cx));
                        }),
                    ),
            )
    });
    dialog
}

/// "Reset sync state of this vault" (UI 12.2): the confirmation, then the
/// full resync of sync-protocol 6.9 that refuses the forged epoch.
#[derive(Debug)]
pub struct ResetDialog {
    state: Entity<AppState>,
    busy: bool,
    error: Option<&'static str>,
    task: Option<Task<()>>,
}

impl ResetDialog {
    fn run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(core) = self.state.read(cx).core().cloned() else {
            return;
        };
        self.busy = true;
        self.error = None;
        cx.notify();
        let done = cx.background_spawn(async move { core.sync_reset_vault_state() });
        self.task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = done.await;
            let _ = this.update_in(cx, |dialog, window, cx| {
                dialog.busy = false;
                dialog
                    .state
                    .update(cx, |state, cx| state.refresh_sync_status(cx));
                match result {
                    Ok(_) => window.close_dialog(cx),
                    Err(error) => dialog.error = Some(error_text(&error)),
                }
                cx.notify();
            });
        }));
    }
}

impl Render for ResetDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .id("sync-reset-dialog")
            .test_support()
            .w_full()
            .gap(metrics::SPACE_3)
            .child(widgets::caption(
                crate::language::label(strings::RESET_TEXT),
                cx,
            ))
            .child(widgets::caption(
                crate::language::label(strings::RESET_HINT),
                cx,
            ))
            .children(error_line(self.error, cx))
    }
}

pub fn open_reset(
    state: Entity<AppState>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<ResetDialog> {
    let dialog = cx.new(|_| ResetDialog {
        state,
        busy: false,
        error: None,
        task: None,
    });
    let shown = dialog.clone();
    window.open_dialog(cx, move |modal, _, cx| {
        let run = shown.downgrade();
        let busy = shown.read(cx).busy;
        modal
            // Enter runs the step of a field (`on_enter`), it never closes.
            .on_ok(|_, _, _| false)
            .w(metrics::scaled(DIALOG_WIDTH, cx))
            .bg(cx.theme().popover)
            .rounded(metrics::RADIUS_OVERLAY)
            .close_button(false)
            .title(title(crate::language::label(strings::RESET_TITLE)))
            .child(shown.clone())
            .footer(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap(metrics::SPACE_2)
                    .child(
                        ControlButton::new("sync-reset-cancel", ControlKind::Neutral)
                            .label(crate::language::label(strings::CANCEL))
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        ControlButton::new("sync-reset-run", ControlKind::Accent)
                            .label(crate::language::label(strings::RESET_RUN))
                            .disabled(busy)
                            .on_click(move |_, window, cx| {
                                let _ = run.update(cx, |dialog, cx| dialog.run(window, cx));
                            }),
                    ),
            )
    });
    dialog
}

/// What a password dialog does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasswordAction {
    DeleteAccount,
    Repost,
}

pub struct PasswordDialog {
    state: Entity<AppState>,
    action: PasswordAction,
    password: Entity<InputState>,
    code: Entity<InputState>,
    busy: bool,
    error: Option<&'static str>,
    task: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
    /// Whether the first field got the focus.
    focused: Option<u8>,
}

impl PasswordDialog {
    fn run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(core) = self.state.read(cx).core().cloned() else {
            return;
        };
        let password = secret(&self.password, cx);
        let code = input_text(&self.code, cx);
        let action = self.action;
        self.busy = true;
        self.error = None;
        cx.notify();
        let done = cx.background_spawn(async move {
            match action {
                PasswordAction::DeleteAccount => {
                    core.sync_account_delete(password, (!code.trim().is_empty()).then_some(code))
                }
                PasswordAction::Repost => core.sync_repost_epochs(password).map(|_| ()),
            }
        });
        self.task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = done.await;
            let _ = this.update_in(cx, |dialog, window, cx| {
                dialog.busy = false;
                match result {
                    Ok(()) => {
                        dialog
                            .state
                            .update(cx, |state, cx| state.refresh_sync_status(cx));
                        window.close_dialog(cx);
                    }
                    Err(error) => dialog.error = Some(error_text(&error)),
                }
                cx.notify();
            });
        }));
    }
}

impl Render for PasswordDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let input = self.password.clone();
        focus_once(&mut self.focused, 1, &input, window, cx);
        let text = match self.action {
            PasswordAction::DeleteAccount => crate::language::label(strings::DELETE_TEXT),
            PasswordAction::Repost => crate::language::label(strings::REPOST_TEXT),
        };
        let export = self.state.clone();
        v_flex()
            .id("sync-password-dialog")
            .test_support()
            .w_full()
            .gap(metrics::SPACE_3)
            .child(widgets::caption(text, cx))
            .when(self.action == PasswordAction::DeleteAccount, |this| {
                this.child(
                    h_flex().child(
                        ControlButton::new("sync-export-first", ControlKind::Neutral)
                            .label(crate::language::label(strings::EXPORT_FIRST))
                            .on_click(move |_, window, cx| {
                                window.close_dialog(cx);
                                crate::data_transfer::open_export(export.clone(), window, cx);
                            }),
                    ),
                )
            })
            .child(widgets::field(
                crate::language::label(strings::PASSWORD),
                widgets::text_input(
                    &self.password,
                    "sync-action-password",
                    self.error.is_some(),
                    window,
                    cx,
                ),
                None,
                cx,
            ))
            .when(self.action == PasswordAction::DeleteAccount, |this| {
                this.child(widgets::field(
                    crate::language::label(strings::TOTP_CODE),
                    widgets::text_input(&self.code, "sync-action-code", false, window, cx),
                    None,
                    cx,
                ))
            })
            .children(error_line(self.error, cx))
    }
}

pub fn open_password_action(
    state: Entity<AppState>,
    action: PasswordAction,
    window: &mut Window,
    cx: &mut App,
) -> Entity<PasswordDialog> {
    let dialog = cx.new(|cx| {
        let password = cx.new(|cx| InputState::new(window, cx).masked(true));
        let code = cx.new(|cx| InputState::new(window, cx));
        // Deleting the account asks for the code too (shown only there).
        let fields: Vec<&Entity<InputState>> = match action {
            PasswordAction::DeleteAccount => vec![&password, &code],
            PasswordAction::Repost => vec![&password],
        };
        let subscriptions = on_enter_form(
            &fields,
            window,
            cx,
            |this: &mut PasswordDialog, window, cx| {
                if !this.busy {
                    this.run(window, cx);
                }
            },
        );
        PasswordDialog {
            state,
            action,
            password,
            code,
            busy: false,
            error: None,
            task: None,
            focused: None,
            _subscriptions: subscriptions,
        }
    });
    let shown = dialog.clone();
    let (heading, run_text, kind) = match action {
        PasswordAction::DeleteAccount => (
            crate::language::label(strings::DELETE_TITLE),
            crate::language::label(strings::DELETE_RUN),
            ControlKind::Danger,
        ),
        PasswordAction::Repost => (
            crate::language::label(strings::REPOST_TITLE),
            crate::language::label(strings::REPOST_RUN),
            ControlKind::Accent,
        ),
    };
    window.open_dialog(cx, move |modal, _, cx| {
        let run = shown.downgrade();
        let busy = shown.read(cx).busy;
        modal
            // Enter runs the step of a field (`on_enter`), it never closes.
            .on_ok(|_, _, _| false)
            .w(metrics::scaled(DIALOG_WIDTH, cx))
            .bg(cx.theme().popover)
            .rounded(metrics::RADIUS_OVERLAY)
            .close_button(false)
            .title(title(heading))
            .child(shown.clone())
            .footer(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap(metrics::SPACE_2)
                    .child(
                        ControlButton::new("sync-action-cancel", ControlKind::Neutral)
                            .label(crate::language::label(strings::CANCEL))
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        ControlButton::new("sync-action-run", kind)
                            .label(run_text)
                            .disabled(busy)
                            .on_click(move |_, window, cx| {
                                let _ = run.update(cx, |dialog, cx| dialog.run(window, cx));
                            }),
                    ),
            )
    });
    dialog
}

macro_rules! debug_opaque {
    ($($name:ident),*) => {
        $(impl std::fmt::Debug for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.debug_struct(stringify!($name)).finish_non_exhaustive()
            }
        })*
    };
}

debug_opaque!(
    ConnectDialog,
    ReviewDialog,
    DevicesDialog,
    SignOutDialog,
    PasswordDialog
);

// ---------------------------------------------------------------------------
// Two-step sign-in (TOTP, UI 13.5 step 5; docs/sync-protocol.md, 5.5)
// ---------------------------------------------------------------------------

/// Where the TOTP setup is.
#[derive(Clone, PartialEq, Eq)]
pub enum TotpStep {
    Password,
    /// The secret for the authenticator app and the code to confirm it,
    /// wiped when the step is left (D192).
    Code {
        secret: Zeroizing<String>,
        /// `None`: the server's URI was not one for the QR code (D188).
        uri: Option<Zeroizing<String>>,
    },
    Done,
}

impl std::fmt::Debug for TotpStep {
    /// Never the secret or its `otpauth://` text.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Password => "Password",
            Self::Code { .. } => "Code(..)",
            Self::Done => "Done",
        })
    }
}

pub struct TotpDialog {
    state: Entity<AppState>,
    password: Entity<InputState>,
    code: Entity<InputState>,
    pub step: TotpStep,
    busy: bool,
    error: Option<&'static str>,
    task: Option<Task<()>>,
    /// The step whose field got the focus.
    focused: Option<u8>,
    _subscriptions: Vec<Subscription>,
}

impl TotpDialog {
    fn next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(core) = self.state.read(cx).core().cloned() else {
            return;
        };
        self.busy = true;
        self.error = None;
        cx.notify();
        match self.step.clone() {
            TotpStep::Password => {
                let password = secret(&self.password, cx);
                let setup = cx.background_spawn(async move { core.sync_totp_setup(password) });
                self.task = Some(cx.spawn_in(window, async move |this, cx| {
                    let result = setup.await;
                    let _ = this.update(cx, |dialog, cx| {
                        dialog.busy = false;
                        match result {
                            Ok(setup) => {
                                use secrecy::ExposeSecret as _;
                                dialog.step = TotpStep::Code {
                                    secret: Zeroizing::new(setup.secret.expose_secret().to_owned()),
                                    uri: setup
                                        .otpauth_uri
                                        .as_ref()
                                        .map(|uri| Zeroizing::new(uri.expose_secret().to_owned())),
                                };
                            }
                            Err(error) => dialog.error = Some(error_text(&error)),
                        }
                        cx.notify();
                    });
                }));
            }
            TotpStep::Code { .. } => {
                let code = input_text(&self.code, cx);
                let enabled = cx.background_spawn(async move { core.sync_totp_enable(&code) });
                self.task = Some(cx.spawn_in(window, async move |this, cx| {
                    let result = enabled.await;
                    let _ = this.update(cx, |dialog, cx| {
                        dialog.busy = false;
                        match result {
                            Ok(()) => dialog.step = TotpStep::Done,
                            Err(error) => dialog.error = Some(error_text(&error)),
                        }
                        cx.notify();
                    });
                }));
            }
            TotpStep::Done => {}
        }
    }
}

impl Render for TotpDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match self.step {
            TotpStep::Password => {
                let input = self.password.clone();
                focus_once(&mut self.focused, 1, &input, window, cx);
            }
            TotpStep::Code { .. } => {
                let input = self.code.clone();
                focus_once(&mut self.focused, 2, &input, window, cx);
            }
            _ => {}
        }
        let body = match self.step.clone() {
            TotpStep::Password => v_flex()
                .gap(metrics::SPACE_2)
                .child(widgets::caption(
                    crate::language::label(strings::TOTP_INTRO),
                    cx,
                ))
                .child(widgets::field(
                    crate::language::label(strings::PASSWORD),
                    widgets::text_input(
                        &self.password,
                        "sync-totp-password",
                        self.error.is_some(),
                        window,
                        cx,
                    ),
                    None,
                    cx,
                ))
                .into_any_element(),
            TotpStep::Code { secret, uri } => v_flex()
                .gap(metrics::SPACE_2)
                .child(widgets::caption(
                    crate::language::label(strings::TOTP_SECRET_HINT),
                    cx,
                ))
                // Only an otpauth://totp/ URI of this secret (D188).
                .children(uri.as_ref().and_then(|uri| qr_code(uri.as_str())))
                .child(
                    div()
                        .id("sync-totp-secret")
                        .test_support()
                        .font_family(crate::terminal::fonts::JETBRAINS_MONO)
                        .text_size(metrics::FONT_SIZE_BODY)
                        .text_color(cx.theme().popover_foreground)
                        .child(SharedString::new(secret.as_str())),
                )
                .children(
                    uri.as_ref()
                        .map(|uri| widgets::caption(SharedString::new(uri.as_str()), cx)),
                )
                .child(widgets::field(
                    crate::language::label(strings::TOTP_CODE),
                    widgets::text_input(
                        &self.code,
                        "sync-totp-confirm",
                        self.error.is_some(),
                        window,
                        cx,
                    ),
                    None,
                    cx,
                ))
                .into_any_element(),
            TotpStep::Done => {
                widgets::caption(crate::language::label(strings::TOTP_ON), cx).into_any_element()
            }
        };
        v_flex()
            .id("sync-totp-dialog")
            .test_support()
            .w_full()
            .gap(metrics::SPACE_3)
            .child(body)
            .children(error_line(self.error, cx))
    }
}

debug_opaque!(TotpDialog);

pub fn open_totp(state: Entity<AppState>, window: &mut Window, cx: &mut App) -> Entity<TotpDialog> {
    let dialog = cx.new(|cx| {
        let password = cx.new(|cx| InputState::new(window, cx).masked(true));
        let code = cx.new(|cx| InputState::new(window, cx).placeholder("123456"));
        let subscriptions = on_enter(
            &[&password, &code],
            window,
            cx,
            |this: &mut TotpDialog, window, cx| {
                if !this.busy && this.step != TotpStep::Done {
                    this.next(window, cx);
                }
            },
        );
        TotpDialog {
            state,
            password,
            code,
            step: TotpStep::Password,
            busy: false,
            error: None,
            task: None,
            focused: None,
            _subscriptions: subscriptions,
        }
    });
    let shown = dialog.clone();
    window.open_dialog(cx, move |modal, _, cx| {
        let next = shown.downgrade();
        let busy = shown.read(cx).busy;
        let done = shown.read(cx).step == TotpStep::Done;
        let row = h_flex().w_full().justify_end().gap(metrics::SPACE_2);
        let row = if done {
            row.child(
                ControlButton::new("sync-totp-close", ControlKind::Accent)
                    .label(crate::language::label(strings::CLOSE))
                    .on_click(|_, window, cx| window.close_dialog(cx)),
            )
        } else {
            row.child(
                ControlButton::new("sync-totp-cancel", ControlKind::Neutral)
                    .label(crate::language::label(strings::CANCEL))
                    .on_click(|_, window, cx| window.close_dialog(cx)),
            )
            .child(
                ControlButton::new("sync-totp-next", ControlKind::Accent)
                    .label(crate::language::label(strings::CHECK))
                    .disabled(busy)
                    .on_click(move |_, window, cx| {
                        let _ = next.update(cx, |dialog, cx| dialog.next(window, cx));
                    }),
            )
        };
        modal
            // Enter runs the step of a field (`on_enter`), it never closes.
            .on_ok(|_, _, _| false)
            .w(metrics::scaled(DIALOG_WIDTH, cx))
            .bg(cx.theme().popover)
            .rounded(metrics::RADIUS_OVERLAY)
            .close_button(false)
            .title(title(crate::language::label(strings::TOTP_TITLE)))
            .child(shown.clone())
            .footer(row)
    });
    dialog
}

// ---------------------------------------------------------------------------
// Forgot password? → Restore from sync (UI 13.2; SP 5.2)
// ---------------------------------------------------------------------------

pub struct RecoveryDialog {
    state: Entity<AppState>,
    key: Entity<InputState>,
    email: Entity<InputState>,
    new: Entity<InputState>,
    repeat: Entity<InputState>,
    totp: Entity<InputState>,
    busy: bool,
    /// The server could not be reached or refused: the local recovery is
    /// offered.
    pub offer_local: bool,
    error: Option<&'static str>,
    task: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
    /// Whether the first field got the focus.
    focused: Option<u8>,
}

impl RecoveryDialog {
    fn checked(&mut self, cx: &mut Context<Self>) -> Option<(SecretString, SecretString)> {
        let new = input_text(&self.new, cx);
        if new != input_text(&self.repeat, cx) {
            self.error = Some(crate::language::label(strings::PASSWORDS_DIFFER));
            cx.notify();
            return None;
        }
        if new.chars().count() < 8 {
            self.error = Some(crate::language::label(strings::PASSWORD_SHORT));
            cx.notify();
            return None;
        }
        Some((secret(&self.key, cx), SecretString::from(new)))
    }

    /// Through the server: the account password changes too.
    fn run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(core) = self.state.read(cx).core().cloned() else {
            return;
        };
        let Some((key, new)) = self.checked(cx) else {
            return;
        };
        let email = input_text(&self.email, cx);
        let code = input_text(&self.totp, cx);
        self.busy = true;
        self.error = None;
        cx.notify();
        let done = cx.background_spawn(async move {
            core.recovery_unlock_server(key, new, &email, (!code.trim().is_empty()).then_some(code))
        });
        self.task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = done.await;
            let _ = this.update_in(cx, |dialog, window, cx| {
                dialog.busy = false;
                match result {
                    Ok(_) => window.close_dialog(cx),
                    // The certificate is checked as in the wizard (UI 13.2):
                    // its dialog comes first; the recovery waits for it and
                    // runs again with Restore.
                    Err(CoreError::Sync(HttpError::Tls(problem))) => {
                        // Local recovery stays on offer, as for a server that
                        // does not answer.
                        dialog.error = Some(crate::language::label(strings::RECOVERY_CERTIFICATE));
                        dialog.offer_local = true;
                        let origin = dialog
                            .state
                            .read(cx)
                            .core()
                            .and_then(|core| core.sync_status().ok())
                            .and_then(|status| status.server_url);
                        if let Some(origin) = origin {
                            let on_trusted: trust::Trusted = std::rc::Rc::new(|_, _, _| {});
                            trust::open_trust(
                                dialog.state.clone(),
                                origin,
                                *problem,
                                on_trusted,
                                window,
                                cx,
                            );
                        }
                    }
                    Err(error) => {
                        dialog.error = Some(match &error {
                            CoreError::InvalidRecoveryKey => {
                                crate::language::label(strings::RECOVERY_KEY_WRONG)
                            }
                            CoreError::Sync(HttpError::Api { status: 401, .. }) => {
                                crate::language::label(strings::RECOVERY_REFUSED)
                            }
                            other => error_text(other),
                        });
                        // Anything but a wrong key or a TOTP step offers the
                        // local recovery (UI 13.2).
                        dialog.offer_local = !matches!(error, CoreError::InvalidRecoveryKey)
                            && error_text(&error) != crate::language::label(strings::ERROR_TOTP);
                    }
                }
                cx.notify();
            });
        }));
    }

    /// This device only: the new password opens the local copy; the
    /// device is signed out of the account.
    fn run_local(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(core) = self.state.read(cx).core().cloned() else {
            return;
        };
        let Some((key, new)) = self.checked(cx) else {
            return;
        };
        self.busy = true;
        cx.notify();
        let done = cx.background_spawn(async move { core.recovery_unlock(key, new) });
        self.task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = done.await;
            let _ = this.update_in(cx, |dialog, window, cx| {
                dialog.busy = false;
                match result {
                    Ok(_) => window.close_dialog(cx),
                    Err(error) => dialog.error = Some(error_text(&error)),
                }
                cx.notify();
            });
        }));
    }
}

impl Render for RecoveryDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let input = self.key.clone();
        focus_once(&mut self.focused, 1, &input, window, cx);
        v_flex()
            .id("sync-recovery")
            .test_support()
            .w_full()
            .gap(metrics::SPACE_3)
            .child(widgets::caption(
                crate::language::label(strings::RECOVERY_TEXT),
                cx,
            ))
            .child(widgets::field(
                crate::language::label(strings::RECOVERY_KEY),
                widgets::text_input(&self.key, "sync-recovery-key", false, window, cx),
                None,
                cx,
            ))
            .child(widgets::field(
                crate::language::label(strings::EMAIL),
                widgets::text_input(&self.email, "sync-recovery-email", false, window, cx),
                None,
                cx,
            ))
            .child(widgets::field(
                crate::language::label(strings::NEW_PASSWORD),
                widgets::text_input(&self.new, "sync-recovery-new", false, window, cx),
                None,
                cx,
            ))
            .child(widgets::field(
                crate::language::label(strings::REPEAT_PASSWORD),
                widgets::text_input(&self.repeat, "sync-recovery-repeat", false, window, cx),
                None,
                cx,
            ))
            .child(widgets::field(
                crate::language::label(strings::RECOVERY_TOTP),
                widgets::text_input(&self.totp, "sync-recovery-totp", false, window, cx),
                None,
                cx,
            ))
            .children(error_line(self.error, cx))
            .when(self.offer_local, |this| {
                this.child(widgets::caption(
                    crate::language::label(strings::RECOVER_LOCAL_HINT),
                    cx,
                ))
            })
    }
}

debug_opaque!(RecoveryDialog);

/// Opens "Restore from sync" of the unlock screen (bound devices).
pub fn open_recovery(
    state: Entity<AppState>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<RecoveryDialog> {
    let email = state
        .read(cx)
        .core()
        .and_then(|core| core.sync_status().ok())
        .and_then(|status| status.email)
        .unwrap_or_default();
    let dialog = cx.new(|cx| {
        let key = cx.new(|cx| InputState::new(window, cx));
        let email = cx.new(|cx| InputState::new(window, cx).default_value(email));
        let new = cx.new(|cx| InputState::new(window, cx).masked(true));
        let repeat = cx.new(|cx| InputState::new(window, cx).masked(true));
        let totp = cx.new(|cx| InputState::new(window, cx));
        let subscriptions = on_enter_form(
            &[&key, &email, &new, &repeat, &totp],
            window,
            cx,
            |this: &mut RecoveryDialog, window, cx| {
                if !this.busy {
                    this.run(window, cx);
                }
            },
        );
        RecoveryDialog {
            state,
            key,
            email,
            new,
            repeat,
            totp,
            busy: false,
            offer_local: false,
            error: None,
            task: None,
            focused: None,
            _subscriptions: subscriptions,
        }
    });
    let shown = dialog.clone();
    window.open_dialog(cx, move |modal, _, cx| {
        let run = shown.downgrade();
        let local = shown.downgrade();
        let busy = shown.read(cx).busy;
        let offer_local = shown.read(cx).offer_local;
        let row = h_flex()
            .w_full()
            .justify_end()
            .gap(metrics::SPACE_2)
            .child(
                ControlButton::new("sync-recovery-cancel", ControlKind::Neutral)
                    .label(crate::language::label(strings::CANCEL))
                    .on_click(|_, window, cx| window.close_dialog(cx)),
            )
            .when(offer_local, |row| {
                row.child(
                    ControlButton::new("sync-recovery-local", ControlKind::Neutral)
                        .label(crate::language::label(strings::RECOVER_LOCAL))
                        .disabled(busy)
                        .on_click(move |_, window, cx| {
                            let _ = local.update(cx, |dialog, cx| dialog.run_local(window, cx));
                        }),
                )
            })
            .child(
                ControlButton::new("sync-recovery-run", ControlKind::Accent)
                    .label(crate::language::label(strings::RECOVERY_RUN))
                    .disabled(busy)
                    .on_click(move |_, window, cx| {
                        let _ = run.update(cx, |dialog, cx| dialog.run(window, cx));
                    }),
            );
        modal
            // Enter runs the step of a field (`on_enter`), it never closes.
            .on_ok(|_, _, _| false)
            .w(metrics::scaled(DIALOG_WIDTH, cx))
            .bg(cx.theme().popover)
            .rounded(metrics::RADIUS_OVERLAY)
            .close_button(false)
            .title(title(crate::language::label(strings::RESTORE_FROM_SYNC)))
            .child(shown.clone())
            .footer(row)
    });
    dialog
}

/// The QR code of the `otpauth://` text (UI 13.5): dark modules on white
/// whatever the theme, with the 4-module quiet zone scanners need.
fn qr_code(text: &str) -> Option<AnyElement> {
    let code = qrcode::QrCode::new(text.as_bytes()).ok()?;
    let width = code.width();
    let colors = code.to_colors();
    let module = metrics::rpx(4.);
    let quiet = 4;
    let white = crate::theme::qr_light();
    let black = crate::theme::qr_dark();
    let mut rows = v_flex()
        .id("sync-totp-qr")
        .test_support()
        .bg(white)
        .p(module * quiet as f32);
    for row in colors.chunks(width) {
        let mut line = h_flex();
        for color in row {
            let fill = if *color == qrcode::Color::Dark {
                black
            } else {
                white
            };
            line = line.child(div().w(module).h(module).bg(fill));
        }
        rows = rows.child(line);
    }
    Some(h_flex().child(rows).into_any_element())
}
