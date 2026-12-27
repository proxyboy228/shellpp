//! Keep the dialog inside the same client area as the kit's dialog layer.
//! Only the navigation and the section own scrolling, even at 200% zoom.

use super::{Section, SettingsView, strings};
use crate::panels::widgets;
use crate::theme::{self, metrics};
use gpui::prelude::*;
use gpui::{App, Div, Entity, Pixels, Rems, Size, Window, div, px, size};
use gpui_kit::TestSupportExt as _;
use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, WindowExt as _, h_flex, window_paddings};

const MAX_WIDTH: Rems = metrics::rpx(960.);
const MAX_HEIGHT: Rems = metrics::rpx(700.);
const NAV_WIDTH: Rems = metrics::rpx(240.);

fn client_size(window: &Window) -> Size<Pixels> {
    let frame = window_paddings(window);
    window.viewport_size() - size(frame.left + frame.right, frame.top + frame.bottom)
}

fn dialog_size(window: &Window, cx: &App) -> Size<Pixels> {
    let client = client_size(window);
    // Keep the surrounding workspace visible even at the minimum window
    // size. Only a large text scale needs a little extra room for controls.
    let width = (client.width * 0.68)
        .max(metrics::scaled(364., cx))
        .min(client.width * 0.76);
    size(
        metrics::to_px(MAX_WIDTH, cx).min(width).round().max(px(0.)),
        metrics::to_px(MAX_HEIGHT, cx)
            .min(client.height * 0.76)
            .round()
            .max(px(0.)),
    )
}

/// On short or narrow windows the menu and the form take turns using
/// the whole body. This leaves enough width for the zoom controls at 200%.
pub(super) fn single_pane(window: &Window, cx: &App) -> bool {
    let size = dialog_size(window, cx);
    size.width < metrics::scaled(540., cx) || size.height < metrics::scaled(364., cx)
}

/// Keep about 440 design pixels for form fields before collapsing the labels.
pub(super) fn compact(window: &Window, cx: &App) -> bool {
    dialog_size(window, cx).width < metrics::scaled(752., cx)
}

pub(super) fn nav_width(compact: bool) -> Rems {
    if compact {
        metrics::HEIGHT_CONTROL + metrics::SPACE_3
    } else {
        NAV_WIDTH
    }
}

impl Section {
    pub(super) fn icon(self) -> IconName {
        match self {
            Self::AccountSync => IconName::CircleUser,
            Self::Security => IconName::Lock,
            Self::SshId => IconName::Key,
            Self::Team => IconName::Globe,
            Self::Appearance => IconName::Palette,
            Self::Terminal => IconName::SquareTerminal,
            Self::Sftp => IconName::FolderOpen,
            Self::Logs => IconName::ScrollText,
            Self::Shortcuts => IconName::CornerLeftUp,
            Self::Updates => IconName::Download,
            Self::Diagnostics => IconName::Wrench,
        }
    }
}

pub(super) fn version(cx: &App) -> Div {
    div()
        .text_size(metrics::FONT_SIZE_CAPTION)
        .font_weight(metrics::FONT_WEIGHT_REGULAR)
        .text_color(cx.theme().muted_foreground)
        .child(strings::version())
}

/// Align the first line of each pane with the first navigation row.
pub(super) fn heading(text: &'static str, cx: &App) -> impl IntoElement {
    h_flex()
        .id("settings-heading")
        .test_support()
        .min_h(metrics::HEIGHT_CONTROL)
        .items_center()
        .text_size(metrics::FONT_SIZE_HEADING)
        .font_weight(metrics::FONT_WEIGHT_SEMIBOLD)
        .text_color(cx.theme().popover_foreground)
        .child(text)
}

pub(super) fn open(view: Entity<SettingsView>, window: &mut Window, cx: &mut App) {
    window.open_dialog(cx, move |dialog, window, cx| {
        let size = dialog_size(window, cx);
        let single = single_pane(window, cx);
        let title = h_flex()
            .id("settings-title")
            .test_support()
            .items_center()
            .gap(metrics::SPACE_2)
            .h(metrics::HEIGHT_NAV_ITEM)
            .text_size(if single {
                metrics::FONT_SIZE_HEADING
            } else {
                metrics::FONT_SIZE_TITLE
            })
            .font_weight(metrics::FONT_WEIGHT_SEMIBOLD)
            .when(single, |title| {
                let settings = view.clone();
                title.child(
                    widgets::icon_button("settings-menu", gpui_kit::component::IconName::Menu, cx)
                        .role(gpui::Role::Button)
                        .aria_label(crate::language::tr("Settings sections", "Разделы настроек"))
                        .aria_expanded(view.read(cx).nav_open)
                        .on_click(move |_, window, cx| {
                            settings.update(cx, |view, cx| view.toggle_navigation(window, cx));
                        }),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(crate::language::label(strings::TITLE)),
            )
            .child(
                widgets::icon_button("settings-close", gpui_kit::component::IconName::Close, cx)
                    .role(gpui::Role::Button)
                    .aria_label(crate::language::tr("Close settings", "Закрыть настройки"))
                    .on_click(|_, window, cx| window.close_dialog(cx)),
            );
        let view = view.clone();
        dialog
            .w(size.width)
            .h(size.height)
            .margin_top((client_size(window).height - size.height) / 2.)
            .p(if single {
                metrics::SPACE_2
            } else {
                metrics::SPACE_4
            })
            .title(title)
            .close_button(false)
            .keyboard(true)
            .bg(cx.theme().popover)
            .rounded(metrics::RADIUS_OVERLAY)
            .shadow(theme::shadow_modal(cx))
            // `Dialog::child` adds a scrolling container around the whole body.
            .content(move |content, _, _| content.min_h_0().overflow_hidden().child(view.clone()))
    });
}
