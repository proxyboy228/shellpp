//! The host key dialogs (UI 10.2), inside the tab:
//!
//! - **first connection** (TOFU): address, key type and SHA256 fingerprint;
//!   "Accept and save" (the default, Enter), "Connect once", "Cancel" (Esc);
//! - **changed key**: the connection is blocked; a warning on
//!   `--danger-subtle` with the danger icon explains a possible attack; the
//!   saved and the presented fingerprints; only the explicit "Replace saved
//!   key" (a danger button) continues. The keyboard focus starts on Cancel;
//!   Enter and Esc cancel; "Replace saved key" answers only a mouse click or
//!   Space once Tab has moved the focus to it; Enter on it does nothing
//!   (stage 2b, owner step 0.3). There is no "don't ask again";
//! - **revoked key**: not a question: the attempt fails and the failure
//!   screen shows the danger warning with the key ([`revoked_block`]).
//!
//! The dialogs answer any view that asks ([`AnswersHostKey`]): a session
//! tab, and the remote panel of the SFTP tab (stage 4).

use gpui::prelude::*;
use gpui::{
    AnyElement, App, ClickEvent, Context, FocusHandle, IntoElement, KeyBinding, SharedString,
    Window, div,
};
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _, h_flex, v_flex};

use super::SessionPane;
use super::dialog::{self, Confirm, Dismiss, Kind};
use super::model::{HostKeyAsk, HostKeyInfo, HostKeyReply};
use super::strings;
use crate::theme::{self, metrics};

/// Key context around "Replace saved key".
const REPLACE_CONTEXT: &str = "HostKeyReplace";

gpui_kit::actions!(
    host_key,
    [
        /// Enter on a focused "Replace saved key": nothing happens. Taking
        /// the key here keeps it from the dialog's Enter (Cancel) and from
        /// the button's own keyboard click.
        EnterOnReplace,
    ]
);

/// Enter on "Replace saved key" does nothing (it binds deeper than the
/// dialog's Enter).
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new(
        "enter",
        EnterOnReplace,
        Some(REPLACE_CONTEXT),
    )]);
}

/// A view that shows the host key dialogs and takes their answer.
pub trait AnswersHostKey: Sized + 'static {
    fn answer_host_key(&mut self, reply: HostKeyReply, cx: &mut Context<Self>);
}

impl AnswersHostKey for SessionPane {
    fn answer_host_key(&mut self, reply: HostKeyReply, cx: &mut Context<Self>) {
        SessionPane::answer_host_key(self, reply, cx);
    }
}

/// Whether the dialog for `ask` starts with the keyboard focus on its first
/// button (Cancel of the changed-key dialog) rather than on its frame.
pub fn focuses_first_button(ask: &HostKeyAsk) -> bool {
    matches!(ask, HostKeyAsk::Changed { .. })
}

/// The dialog for `ask`.
pub fn render<T: AnswersHostKey>(
    ask: &HostKeyAsk,
    focus: &FocusHandle,
    cx: &mut Context<T>,
) -> impl IntoElement {
    match ask {
        HostKeyAsk::Unknown(key) => unknown(key, focus, cx),
        HostKeyAsk::Changed {
            key,
            old_key_type,
            old_fingerprint,
        } => changed(key, old_key_type, old_fingerprint, focus, cx),
    }
}

fn reply<T: AnswersHostKey>(
    reply: HostKeyReply,
) -> impl Fn(&mut T, &ClickEvent, &mut Window, &mut Context<T>) + 'static {
    move |this, _, _, cx| this.answer_host_key(reply, cx)
}

fn key_rows(key: &HostKeyInfo, cx: &App) -> impl IntoElement {
    v_flex()
        .gap(metrics::SPACE_3)
        .child(dialog::key_row(
            "host-key-fingerprint",
            crate::language::label(strings::HOST_KEY_FINGERPRINT),
            key.fingerprint.clone(),
            true,
            cx,
        ))
        .child(dialog::key_row(
            "host-key-address",
            crate::language::label(strings::HOST_KEY_ADDRESS),
            key.address.clone(),
            false,
            cx,
        ))
        .child(dialog::key_row(
            "host-key-type",
            crate::language::label(strings::HOST_KEY_TYPE),
            key.key_type.clone(),
            false,
            cx,
        ))
}

/// The blocking warning: danger icon and `--text-primary` text on
/// `--danger-subtle` (design-system 2.5).
fn warning(id: &'static str, text: String, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    h_flex()
        .id(id)
        .test_support()
        .w_full()
        .items_start()
        .gap(metrics::SPACE_2)
        .px(metrics::SPACE_3)
        .py(metrics::SPACE_1)
        .rounded(metrics::RADIUS_CONTROL)
        .bg(theme::tokens(cx).danger_subtle.hsla())
        .child(
            div().flex_none().pt(gpui::px(1.)).child(
                Icon::new(IconName::TriangleAlert)
                    .small()
                    .text_color(theme.danger),
            ),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(metrics::FONT_SIZE_BODY)
                .text_color(theme.foreground)
                .child(text),
        )
}

fn unknown<T: AnswersHostKey>(
    key: &HostKeyInfo,
    focus: &FocusHandle,
    cx: &mut Context<T>,
) -> AnyElement {
    let content = v_flex()
        .gap(metrics::SPACE_4)
        .child(
            v_flex()
                .gap(metrics::SPACE_2)
                .child(dialog::title(
                    crate::language::label(strings::UNKNOWN_TITLE),
                    cx,
                ))
                .child(dialog::body(strings::unknown_text(&key.address), cx)),
        )
        .child(key_rows(key, cx));
    let content = div()
        .id("host-key-scroll")
        .min_h_0()
        .overflow_y_scroll()
        .child(content);
    let footer = dialog::buttons([
        dialog::button(
            "host-key-cancel",
            crate::language::label(strings::CANCEL),
            Kind::Neutral,
            true,
            cx,
        )
        .on_click(cx.listener(reply::<T>(HostKeyReply::Cancel)))
        .into_any_element(),
        dialog::button(
            "host-key-once",
            crate::language::label(strings::CONNECT_ONCE),
            Kind::Neutral,
            true,
            cx,
        )
        .on_click(cx.listener(reply::<T>(HostKeyReply::ConnectOnce)))
        .into_any_element(),
        dialog::button(
            "host-key-accept",
            crate::language::label(strings::ACCEPT_AND_SAVE),
            Kind::Accent,
            true,
            cx,
        )
        .on_click(cx.listener(reply::<T>(HostKeyReply::AcceptAndSave)))
        .into_any_element(),
    ])
    .flex_none();
    dialog::frame_with_footer("host-key-unknown", focus, content, Some(footer), cx)
        .on_action(cx.listener(|this, _: &Confirm, _, cx| {
            this.answer_host_key(HostKeyReply::AcceptAndSave, cx)
        }))
        .on_action(
            cx.listener(|this, _: &Dismiss, _, cx| this.answer_host_key(HostKeyReply::Cancel, cx)),
        )
        .into_any_element()
}

fn changed<T: AnswersHostKey>(
    key: &HostKeyInfo,
    old_key_type: &str,
    old_fingerprint: &str,
    focus: &FocusHandle,
    cx: &mut Context<T>,
) -> AnyElement {
    let old = if old_key_type == key.key_type {
        SharedString::from(old_fingerprint.to_owned())
    } else {
        SharedString::from(format!("{old_fingerprint} ({old_key_type})"))
    };
    let new = if old_key_type == key.key_type {
        SharedString::from(key.fingerprint.clone())
    } else {
        SharedString::from(format!("{} ({})", key.fingerprint, key.key_type))
    };
    let content = v_flex()
        .gap(metrics::rpx(2.))
        .child(
            dialog::title(crate::language::label(strings::CHANGED_TITLE), cx)
                .text_color(cx.theme().danger),
        )
        .child(warning(
            "host-key-changed-warning",
            strings::changed_text(&key.address),
            cx,
        ))
        .child(
            v_flex()
                .gap(metrics::SPACE_1)
                .child(dialog::key_row(
                    "host-key-old",
                    crate::language::label(strings::CHANGED_OLD),
                    old,
                    true,
                    cx,
                ))
                .child(dialog::key_row(
                    "host-key-new",
                    crate::language::label(strings::CHANGED_NEW),
                    new,
                    true,
                    cx,
                ))
                .child(dialog::key_row(
                    "host-key-address",
                    crate::language::label(strings::HOST_KEY_ADDRESS),
                    key.address.clone(),
                    false,
                    cx,
                )),
        )
        .child(dialog::body(
            crate::language::label(strings::CHANGED_HINT),
            cx,
        ));
    let content = div()
        .id("host-key-scroll")
        .min_h_0()
        .overflow_y_scroll()
        .child(content);
    let footer = dialog::buttons([
        // The first focus stop: the dialog opens with the focus here.
        dialog::button(
            "host-key-cancel",
            crate::language::label(strings::CANCEL),
            Kind::Neutral,
            true,
            cx,
        )
        .on_click(cx.listener(reply::<T>(HostKeyReply::Cancel)))
        .into_any_element(),
        // A click, or Space after Tab; Enter on it does nothing.
        div()
            .key_context(REPLACE_CONTEXT)
            .on_action(|_: &EnterOnReplace, _, _| {})
            .child(
                dialog::button(
                    "host-key-replace",
                    crate::language::label(strings::REPLACE_KEY),
                    Kind::Danger,
                    true,
                    cx,
                )
                .on_click(cx.listener(reply::<T>(HostKeyReply::Replace))),
            )
            .into_any_element(),
    ])
    .flex_none();
    // Enter never replaces the key: on the dialog and on Cancel it cancels.
    dialog::frame_with_footer("host-key-changed", focus, content, Some(footer), cx)
        .on_action(
            cx.listener(|this, _: &Confirm, _, cx| this.answer_host_key(HostKeyReply::Cancel, cx)),
        )
        .on_action(
            cx.listener(|this, _: &Dismiss, _, cx| this.answer_host_key(HostKeyReply::Cancel, cx)),
        )
        .into_any_element()
}

/// The revoked-key warning of the failure screen (UI 10.2): the danger
/// warning and the presented key; there is no way to continue.
pub fn revoked_block(key: &HostKeyInfo, cx: &App) -> impl IntoElement {
    v_flex()
        .id("host-key-revoked")
        .test_support()
        .w_full()
        .gap(metrics::SPACE_3)
        .child(warning(
            "host-key-revoked-warning",
            strings::revoked_text(&key.address),
            cx,
        ))
        .child(key_rows(key, cx))
        .child(dialog::body(
            crate::language::label(strings::REVOKED_HINT),
            cx,
        ))
}
