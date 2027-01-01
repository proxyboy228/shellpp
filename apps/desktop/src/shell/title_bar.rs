//! Pieces of the top bar (UI 1.1, design-system 6): 44 px, `--bg-base`, a
//! `--border-subtle` line at the bottom. Left to right: the app menu, the
//! persistent Vaults tab with the vault switcher arrow, the persistent SFTP
//! tab, the session tabs and "+"; on the right the notification center, the
//! terminal sidebar button (session tabs only) and the window buttons (drawn
//! by gpui-kit's `TitleBar`).
//!
//! Tabs: 32 px (`--height-tab`) inside the 44 px bar, 10 px inside
//! (`--padding-tab`), 4 px apart; `--text-secondary` text, hover
//! `--bg-raised-hover`, pressed `--bg-pressed`; the active tab gets the
//! `--accent-subtle` background, `--text-primary` text and the 2 px
//! `--accent` bar (audit decision 2), never an accent fill. The Vaults tab
//! and its vault switcher arrow are one pill: the active state spans both,
//! and the arrow is a click zone of its own with its own hover
//! (design-system 6 [decision]).
//!
//! Windows: gpui-kit's `TitleBar` makes the whole bar a drag region
//! (`HTCAPTION`), including whatever sits on top of it. Every interactive
//! child occludes it (`.occlude()`), or real clicks start a window drag.
//! The session tab strip occludes it as a whole, and its tabs block the
//! mouse except the wheel (`.block_mouse_except_scroll()`), so the wheel
//! over a tab scrolls the strip.

use crate::language::tr;
use gpui::prelude::*;
use gpui::{Animation, AnimationExt as _};
use gpui::{
    AnyElement, App, ElementId, FocusHandle, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, div,
};
use gpui_kit::TestSupportExt as _;
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    ActiveTheme as _, FocusableExt as _, Icon, IconName, Sizable as _, TitleBar, h_flex,
};

use super::sessions::SessionTab;
use crate::i18n;
use crate::panes::PaneStatus;
use crate::theme::focus::FocusRingExt as _;
use crate::theme::{self, controls, metrics};

/// Height of a tab and of the icon buttons in the bar.
const TAB_HEIGHT: gpui::Rems = metrics::HEIGHT_TAB;
/// Width of the vault switcher arrow inside the Vaults pill.
const SWITCHER_WIDTH: gpui::Rems = metrics::rpx(20.);
/// Width limits of a session tab (below the minimum the strip scrolls).
pub(super) const SESSION_TAB_MIN_WIDTH: gpui::Rems = metrics::rpx(96.);
const SESSION_TAB_MAX_WIDTH: gpui::Rems = metrics::rpx(220.);
/// The icon size in tabs and bar buttons.
const ICON_SIZE: gpui::Rems = metrics::rpx(16.);

/// A title bar without tabs, for the lock screens (UI 13.2: only the window
/// buttons stay available) and the startup error; the shell's top bar adds
/// its tabs to it. Its close button (drawn by the kit on Linux) asks first
/// when sessions are active and saves the tabs for Restore, as the system
/// close does ([`super::request_close_window`]).
pub fn bare_title_bar(cx: &App) -> TitleBar {
    let theme = cx.theme();
    TitleBar::new()
        .on_close_window(|_, window, cx| super::request_close_window(window, cx))
        .h(metrics::HEIGHT_TOP_BAR)
        // macOS keeps the kit's room for the system buttons on the left.
        .when(!cfg!(target_os = "macos"), |bar| bar.pl(metrics::SPACE_1))
        .bg(theme.title_bar)
        .border_color(theme.title_bar_border)
}

/// The 2 px `--accent` bar under the active tab.
fn active_bar(cx: &App) -> impl IntoElement {
    div()
        .absolute()
        .bottom_0()
        .left(metrics::SPACE_3)
        .right(metrics::SPACE_3)
        .h(metrics::SIZE_TAB_INDICATOR)
        .rounded(metrics::SIZE_TAB_INDICATOR)
        .bg(cx.theme().primary)
}

/// The shared look of a tab: 32 px, radius 6, states of design-system 6.
fn tab_base<I: Into<ElementId>>(
    id: I,
    focus: &FocusHandle,
    active: bool,
    cx: &App,
) -> impl StatefulInteractiveElement + ParentElement + Styled + IntoElement + use<I> {
    let tokens = theme::tokens(cx);
    tab_zone(id, focus, active, cx)
        .rounded(metrics::RADIUS_CONTROL)
        .when(active, |tab| {
            tab.bg(tokens.accent_subtle.hsla()).child(active_bar(cx))
        })
}

/// A tab's click zone without the active fill: text colors, hover and
/// pressed while inactive, focus. A plain tab adds the fill and the bar
/// ([`tab_base`]); the Vaults pill paints them around its two zones.
fn tab_zone<I: Into<ElementId>>(
    id: I,
    focus: &FocusHandle,
    active: bool,
    cx: &App,
) -> impl StatefulInteractiveElement + ParentElement + Styled + IntoElement + use<I> {
    let theme = cx.theme();
    let hover = theme.secondary_hover;
    let pressed = theme.secondary_active;
    h_flex()
        .id(id)
        .test_support()
        .occlude()
        .relative()
        .flex_none()
        .h(TAB_HEIGHT)
        .px(metrics::PADDING_TAB)
        .gap(metrics::SPACE_2)
        .items_center()
        .cursor_pointer()
        .track_focus(focus)
        .tab_index(0)
        .text_size(metrics::FONT_SIZE_BODY)
        .focus_ring_visible(theme.title_bar, cx)
        .when(active, |tab| tab.text_color(theme.tab_active_foreground))
        .when(!active, |tab| {
            tab.text_color(theme.tab_foreground)
                .hover(move |style| style.bg(hover))
                .active(move |style| style.bg(pressed))
        })
}

/// At high zoom the two persistent tabs make room for the session name.
/// Keep the same accessible name and show the label on hover.
fn persistent_label<T: StatefulInteractiveElement + ParentElement>(
    tab: T,
    label: &'static str,
    compact: bool,
) -> T {
    let tab = tab.role(gpui::Role::Tab).aria_label(label);
    if compact {
        tab.tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
    } else {
        tab.child(label)
    }
}

/// A persistent tab (Vaults, SFTP): icon and label.
pub fn top_tab<I: Into<ElementId>>(
    id: I,
    focus: &FocusHandle,
    icon: Lucide,
    label: &'static str,
    active: bool,
    compact: bool,
    cx: &App,
) -> impl StatefulInteractiveElement + ParentElement + Styled + IntoElement + use<I> {
    let tab = tab_base(id, focus, active, cx)
        .aria_selected(active)
        .child(Icon::new(icon).size(ICON_SIZE));
    persistent_label(tab, label, compact)
}

/// The Vaults tab's click zone (icon and label): the left part of the
/// Vaults pill ([`vaults_pill`]). Both zones keep radius 6 (the kit button
/// of the arrow rounds all four corners), so their hovers are two rounded
/// zones inside the pill.
pub fn vaults_tab<I: Into<ElementId>>(
    id: I,
    focus: &FocusHandle,
    icon: Lucide,
    label: &'static str,
    active: bool,
    compact: bool,
    cx: &App,
) -> impl StatefulInteractiveElement + ParentElement + Styled + IntoElement + use<I> {
    let tab = tab_zone(id, focus, active, cx)
        .aria_selected(active)
        .rounded(metrics::RADIUS_CONTROL)
        // The arrow sits right after the label: less padding between them.
        .pr(metrics::SPACE_1)
        .child(Icon::new(icon).size(ICON_SIZE));
    persistent_label(tab, label, compact)
}

/// The Vaults pill (UI 1.1, design-system 6 [decision]): the tab zone and
/// the vault switcher arrow in one 32 px pill. While Vaults is active, the
/// `--accent-subtle` fill and the `--accent` bar span both zones.
pub fn vaults_pill(
    tab: impl IntoElement,
    switcher: impl IntoElement,
    active: bool,
    cx: &App,
) -> impl IntoElement {
    let tokens = theme::tokens(cx);
    h_flex()
        .id("vaults-pill")
        .test_support()
        .relative()
        .flex_none()
        .h(TAB_HEIGHT)
        .items_center()
        .rounded(metrics::RADIUS_CONTROL)
        .when(active, |pill| pill.bg(tokens.accent_subtle.hsla()))
        .child(tab)
        .child(switcher)
        .when(active, |pill| pill.child(active_bar(cx)))
}

/// A session tab (UI 1.1): the OS icon (the close button replaces it on the
/// active tab and under the pointer), the name, the 8 px state dot right
/// after it (design-system 3.3; none while the tab has no session), a key
/// in `--warning` while a pane waits for the answer to a signature question
/// (`asks_signature`, D68) and the session type icon on the right. `rename` replaces the name with the
/// inline Rename field (UI 4.4). `close` is the tab's close button
/// ([`session_tab_close`] with the caller's click handler); the caller
/// attaches the tab's own click handler.
/// The marks of a session tab next to its name: the state dot, the key of
/// a waiting signature question (D68) and the tower of Broadcast input
/// (D86).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TabMarks {
    pub unread: bool,
    pub pinned: bool,
    pub marked: Option<shellpp_core::service::dto::TagColor>,
    pub state: Option<PaneStatus>,
    pub command_result: Option<u8>,
    pub countdown: Option<u64>,
    pub asks_signature: bool,
    pub broadcasting: bool,
}

pub(super) fn state_label(state: PaneStatus) -> &'static str {
    match state {
        PaneStatus::Connected => tr("Connected", "Подключено"),
        PaneStatus::Connecting => tr("Connecting", "Подключение"),
        PaneStatus::Dropped => tr("Connection lost", "Соединение потеряно"),
        PaneStatus::Ended => tr("Session ended", "Сессия завершена"),
    }
}

impl TabMarks {
    /// Also used by the tab list for tabs outside the visible strip.
    pub(super) fn summary(self) -> String {
        let mut parts = Vec::new();
        if let Some(state) = self.state {
            parts.push(state_label(state).to_owned());
        }
        if self.unread {
            parts.push(tr("New terminal output", "Новый вывод в терминале").to_owned());
        }
        if let Some(code) = self.command_result {
            parts.push(format!("{} {code}", tr("Exit code", "Код возврата")));
        }
        parts.join(" · ")
    }
}

pub fn session_tab<C: IntoElement>(
    tab: &SessionTab,
    marks: TabMarks,
    rename: Option<AnyElement>,
    focus: &FocusHandle,
    active: bool,
    close: C,
    cx: &App,
) -> impl StatefulInteractiveElement + ParentElement + Styled + IntoElement + use<C> {
    let TabMarks {
        unread,
        pinned,
        marked,
        command_result,
        countdown,
        state,
        asks_signature,
        broadcasting,
    } = marks;
    let theme = cx.theme();
    let dropped = !active && state == Some(PaneStatus::Dropped);
    let badges = [
        unread,
        pinned,
        command_result.is_some(),
        countdown.is_some(),
        asks_signature,
        broadcasting,
    ]
    .into_iter()
    .filter(|shown| *shown)
    .count();
    let group: SharedString = format!("{}-group", tab.element_id()).into();
    let icon_slot = div()
        .relative()
        .flex_none()
        .size(ICON_SIZE)
        .child(
            div()
                .absolute()
                .inset_0()
                .when(active, |icon| icon.invisible())
                .group_hover(group.clone(), |style| style.invisible())
                .child(Icon::new(tab.icon()).size(ICON_SIZE)),
        )
        .child(
            div()
                .absolute()
                .inset_0()
                .when(!active, |close| close.invisible())
                .group_hover(group.clone(), |style| style.visible())
                .child(close),
        );
    let title = match rename {
        Some(field) => div().flex_1().min_w_0().child(field).into_any_element(),
        None => div()
            .id(SharedString::from(format!("{}-title", tab.element_id())))
            .test_support()
            .flex_shrink(1.)
            .min_w_0()
            .truncate()
            .child(tab.title().clone())
            .into_any_element(),
    };
    tab_base(tab.element_id(), focus, active, cx)
        .role(gpui::Role::Tab)
        .aria_label(tab.title().clone())
        .aria_description(marks.summary())
        .aria_selected(active)
        // Inside the occluding strip: the wheel reaches the strip's scroll.
        .block_mouse_except_scroll()
        .group(group)
        .flex_shrink(1.)
        .min_w(SESSION_TAB_MIN_WIDTH)
        .max_w(SESSION_TAB_MAX_WIDTH)
        // Keep the title and status readable when several marks arrive at once.
        .when(badges > 0, |row| {
            row.gap(metrics::SPACE_1).min_w(metrics::rpx(
                metrics::design_px(SESSION_TAB_MIN_WIDTH) + 16. * badges as f32,
            ))
        })
        .when(unread, |container| {
            container.child(
                div()
                    .id(SharedString::from(format!("{}-unread", tab.element_id())))
                    .test_support()
                    .flex_none()
                    .text_color(theme.primary)
                    .child(Icon::new(Lucide::MessageSquare).size(metrics::rpx(12.)))
                    .tooltip(|window, cx| {
                        Tooltip::new(tr("New terminal output", "Новый вывод в терминале"))
                            .build(window, cx)
                    }),
            )
        })
        .when_some(marked, |tab, color| {
            tab.border_b_2()
                .border_color(crate::theme::palette::tag_color(color).hsla())
        })
        .when(pinned, |tab| {
            tab.child(Icon::new(Lucide::Pin).size(metrics::rpx(12.)))
        })
        .child(icon_slot)
        .child(title)
        .when_some(command_result, |row, code| {
            row.child(
                div()
                    .id(SharedString::from(format!("{}-result", tab.element_id())))
                    .flex_none()
                    .text_color(if code == 0 {
                        theme.success
                    } else {
                        theme.danger
                    })
                    .child(if code == 0 { "✓" } else { "!" })
                    .tooltip(move |window, cx| {
                        Tooltip::new(format!("{} {code}", tr("Exit code", "Код возврата")))
                            .build(window, cx)
                    }),
            )
        })
        .when_some(countdown, |row, seconds| {
            row.child(
                div()
                    .flex_none()
                    .text_size(metrics::FONT_SIZE_CAPTION)
                    .text_color(theme.warning)
                    .child(format!("↻ {seconds}")),
            )
        })
        .children(state.map(|state| state_dot(tab, state, cx)))
        .when(asks_signature, |this| {
            this.child(
                div()
                    .id(SharedString::from(format!(
                        "{}-signature",
                        tab.element_id()
                    )))
                    .test_support()
                    .flex_none()
                    .text_color(theme.warning)
                    .child(Icon::new(Lucide::KeyRound).size(metrics::rpx(14.)))
                    .tooltip(|window, cx| {
                        Tooltip::new(crate::language::label(
                            crate::session_ui::strings::SIGN_WAITING,
                        ))
                        .build(window, cx)
                    }),
            )
        })
        .when(broadcasting, |this| {
            this.child(
                div()
                    .id(SharedString::from(format!(
                        "{}-broadcast",
                        tab.element_id()
                    )))
                    .test_support()
                    .flex_none()
                    .text_color(theme.warning)
                    .child(Icon::new(Lucide::RadioTower).size(metrics::rpx(14.)))
                    .tooltip(|window, cx| {
                        Tooltip::new(crate::language::label(super::strings::BROADCAST_TITLE))
                            .build(window, cx)
                    }),
            )
        })
        // The type icon keeps to the right edge; the dot stays by the name.
        .child(div().flex_1())
        .when(dropped, |row| {
            row.child(
                div()
                    .id(SharedString::from(format!("{}-dropped", tab.element_id())))
                    .test_support()
                    .flex_none()
                    .text_color(theme.danger)
                    .child(Icon::new(Lucide::CircleAlert).size(ICON_SIZE)),
            )
        })
        .when(!dropped, |row| {
            row.children(tab.kind().type_icon().map(|icon| {
                div()
                    .flex_none()
                    .text_color(theme.muted_foreground)
                    .child(Icon::new(icon).size(metrics::rpx(14.)))
            }))
        })
}

/// The state dot of a session tab (design-system 3.3): 8 px, connecting
/// `--warning`, connected `--success`, drop `--danger`, ended with a
/// non-zero code `--text-muted`.
fn state_dot(tab: &SessionTab, state: PaneStatus, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let color = match state {
        PaneStatus::Connected => theme.success,
        PaneStatus::Connecting => theme.warning,
        PaneStatus::Dropped => theme.danger,
        // Inactive (UI 1.1): `--text-muted`.
        PaneStatus::Ended => crate::theme::tokens(cx).text_muted.hsla(),
    };
    let text = state_label(state);
    let dot = div()
        .id(tab.dot_element_id())
        .test_support()
        .flex_none()
        .size(metrics::SIZE_STATUS_DOT)
        .tooltip(move |window, cx| Tooltip::new(text).build(window, cx))
        .when(
            matches!(state, PaneStatus::Connected | PaneStatus::Connecting),
            |dot| dot.rounded_full(),
        )
        .when(
            matches!(state, PaneStatus::Connecting | PaneStatus::Ended),
            |dot| dot.border_2().border_color(color),
        )
        .when(
            matches!(state, PaneStatus::Connected | PaneStatus::Dropped),
            |dot| dot.bg(color),
        );
    let duration = crate::theme::motion::normal(cx);
    if state == PaneStatus::Connecting && !duration.is_zero() {
        dot.with_animation(
            SharedString::from(format!("{}-pulse", tab.element_id())),
            Animation::new(duration * 8).repeat(),
            |dot, t| dot.opacity(0.55 + 0.45 * (t * std::f32::consts::PI).sin()),
        )
        .into_any_element()
    } else {
        dot.into_any_element()
    }
}

/// The close button of a session tab (16 px, inside the icon slot).
pub fn session_tab_close(
    tab: &SessionTab,
    cx: &App,
) -> impl StatefulInteractiveElement + ParentElement + IntoElement + use<> {
    let theme = cx.theme();
    let hover = theme.secondary_active;
    div()
        .id(tab.close_element_id())
        .role(gpui::Role::Button)
        .aria_label(format!(
            "{} {}",
            crate::language::tr("Close", "Закрыть"),
            tab.title()
        ))
        .test_support()
        .size(ICON_SIZE)
        .flex()
        .items_center()
        .justify_center()
        .rounded(metrics::RADIUS_CONTROL)
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
        .child(Icon::new(IconName::Close).xsmall())
}

/// A ghost icon button of the bar (32 px square, radius 6, hover
/// `--bg-raised-hover`, pressed `--bg-pressed`, icon `--text-secondary`).
pub fn icon_button(id: impl Into<ElementId>, icon: impl Into<Icon>, cx: &App) -> Button {
    let theme = cx.theme();
    Button::new(id)
        .custom(controls::ghost(cx))
        .icon(icon.into().size(ICON_SIZE))
        .size(TAB_HEIGHT)
        .rounded(metrics::to_px(metrics::RADIUS_CONTROL, cx))
        .focus_ring(false)
        .focus_ring_visible(theme.title_bar, cx)
}

/// A bar button of a later stage, shown disabled (D30; design-system 6): no
/// clicks, no hover, the whole button once at `--opacity-disabled`. The
/// icon keeps its normal color (the kit's own disabled style would fade it
/// a second time).
pub fn disabled(button: Button, cx: &App) -> Button {
    use gpui_kit::component::Disableable as _;
    button
        .disabled(true)
        .text_color(cx.theme().muted_foreground)
        .opacity(metrics::OPACITY_DISABLED)
}

/// The vault switcher arrow: the right zone of the Vaults pill, with its
/// own hover even inside the active pill.
pub fn vault_switcher_button(cx: &App) -> Button {
    let theme = cx.theme();
    Button::new("vault-switcher")
        .custom(controls::ghost(cx))
        .icon(Icon::new(IconName::ChevronDown).size(metrics::rpx(14.)))
        .w(SWITCHER_WIDTH)
        .h(TAB_HEIGHT)
        .rounded(metrics::to_px(metrics::RADIUS_CONTROL, cx))
        .accessibility_label(crate::language::label(i18n::top_bar::SWITCH_VAULT))
        .tooltip(crate::language::label(i18n::top_bar::SWITCH_VAULT))
        .focus_ring(false)
        .focus_ring_visible(theme.title_bar, cx)
}

/// The bell of the notification center with its unread counter.
pub fn notifications_button(unread: usize, cx: &App) -> Button {
    let theme = cx.theme();
    let tokens = theme::tokens(cx);
    let counter: Option<AnyElement> = (unread > 0).then(|| {
        div()
            .id("notification-count")
            .test_support()
            .absolute()
            .top(metrics::rpx(4.))
            .right(metrics::rpx(4.))
            .min_w(metrics::rpx(16.))
            .h(metrics::rpx(16.))
            .px(metrics::rpx(4.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(metrics::rpx(8.))
            // Inverse colors: a neutral, always legible counter (the accent
            // is reserved for the primary action, the danger color for
            // dangerous actions).
            .bg(theme.foreground)
            .text_color(tokens.bg_base.hsla())
            .text_size(metrics::FONT_SIZE_CAPTION)
            .font_weight(metrics::FONT_WEIGHT_SEMIBOLD)
            .child(i18n::notifications::counter(unread))
            .into_any_element()
    });
    icon_button("top-bar-notifications", IconName::Bell, cx)
        .relative()
        .accessibility_label(i18n::notifications::bell_label(unread))
        .children(counter)
}
