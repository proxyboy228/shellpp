//! Interface colors are independent of terminal schemes. Selecting a preset
//! applies immediately. Editing uses an isolated draft until Save and apply.
mod editor;
mod file;
mod transfer;
pub(super) use editor::Editor;

use gpui::{AnyElement, App, ClickEvent, Context, SharedString, Window, div, prelude::*};
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _, h_flex, v_flex};
use shellpp_core::service::dto::SettingsSetInput;

use super::SettingsView;
use crate::hosts::controls::{ControlButton, ControlKind};
use crate::language::tr;
use crate::panels::widgets;
use crate::theme::{
    self,
    interface::{self, CustomColors, Selection},
    metrics,
    palette::Token,
    scheme,
};

pub(super) fn name(id: &str) -> &'static str {
    match id {
        "nord" => "Nord",
        "catppuccin" => "Catppuccin",
        "gruvbox" => "Gruvbox",
        "solarized" => "Solarized",
        interface::CUSTOM => tr("Custom", "Своя тема"),
        _ => "Graphite",
    }
}

pub(super) fn swatch(color: Token, cx: &App) -> impl IntoElement {
    div()
        .flex_none()
        .size(metrics::SPACE_4)
        .rounded_full()
        .bg(color.hsla())
        .border_1()
        .border_color(cx.theme().border)
}

fn option(id: SharedString, name: &'static str, selected: bool, cx: &App) -> widgets::Hit {
    let t = cx.theme();
    let hover = t.secondary_hover;
    let active = t.secondary_active;
    widgets::pressable(id, true, t.popover, cx)
        .role(gpui::Role::RadioButton)
        .aria_label(name)
        .aria_selected(selected)
        .cursor_pointer()
        .flex()
        .items_center()
        .gap(metrics::SPACE_2)
        .px(metrics::SPACE_3)
        .h(metrics::HEIGHT_ROW)
        .rounded(metrics::RADIUS_CONTROL)
        .border_1()
        .border_color(if selected { t.primary } else { t.border })
        .bg(if selected {
            theme::tokens(cx).accent_subtle.hsla()
        } else {
            t.secondary
        })
        .text_size(metrics::FONT_SIZE_BODY)
        .text_color(t.foreground)
        .when(!selected, |v| {
            v.hover(move |s| s.bg(hover)).active(move |s| s.bg(active))
        })
}

fn check(cx: &App) -> impl IntoElement {
    Icon::new(IconName::Check)
        .small()
        .text_color(theme::tokens(cx).accent_text.hsla())
}

impl SettingsView {
    fn select_palette(
        &mut self,
        id: &'static str,
        colors: Option<CustomColors>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(core) = self.state.read(cx).core().cloned() else {
            return;
        };
        let mut values = shellpp_core::service::dto::SettingsValues::from([(
            interface::PALETTE.to_owned(),
            id.into(),
        )]);
        if let Some(colors) = colors {
            values.insert(
                interface::CUSTOM_COLORS.to_owned(),
                serde_json::json!(colors),
            );
        }
        let result = core.settings_set(SettingsSetInput {
            values,
            reset: Vec::new(),
        });
        match result {
            Ok(values) => {
                interface::apply_stored(&values, cx);
                if self.palette_editor.is_some() {
                    self.close_palette_editor(window, cx);
                }
                cx.notify();
            }
            Err(_) => crate::shell::show_toast(
                crate::language::label(super::strings::FAILED).to_owned(),
                window,
                cx,
            ),
        }
    }

    fn open_palette_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette_editor = Some(Editor::new(window, cx));
        self.section_scroll.set_offset(Default::default());
        cx.notify();
    }

    pub(super) fn close_palette_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette_editor = None;
        self.section_scroll.set_offset(Default::default());
        self.customize_focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn palettes(&self, cx: &Context<Self>) -> AnyElement {
        let current = Selection::current(cx);
        let dark = cx.theme().is_dark();
        let tile = |id: &'static str| {
            let selected = id == current.id();
            let palette = if id == interface::CUSTOM {
                current.custom().and_then(|custom| custom.resolve(dark))
            } else {
                Some(scheme::preset(id, dark))
            };
            let title = name(id);
            let item = if let Some(p) = palette {
                option(format!("palette-{id}").into(), title, selected, cx)
                    .child(h_flex().gap(metrics::SPACE_1).children(
                        [p.bg_base, p.bg_surface, p.accent].map(|color| swatch(color, cx)),
                    ))
                    .child(div().flex_1().child(title))
                    .when(selected, |v| v.child(check(cx)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.select_palette(id, None, window, cx)
                    }))
            } else {
                let edit = tr("Create theme…", "Создать тему…");
                option("palette-edit".into(), edit, false, cx)
                    .role(gpui::Role::Button)
                    .track_focus(&self.customize_focus)
                    .child(Icon::new(IconName::Plus).small())
                    .child(edit)
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.open_palette_editor(window, cx)
                    }))
            };
            item.flex_1()
                .flex_basis(gpui::relative(0.30))
                .min_w(metrics::rpx(172.))
        };

        v_flex()
            .gap(metrics::SPACE_2)
            .child(
                h_flex().flex_wrap().gap(metrics::SPACE_2).children(
                    scheme::PRESETS
                        .iter()
                        .copied()
                        .chain([interface::CUSTOM])
                        .map(tile),
                ),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(metrics::SPACE_2)
                    .when(current.custom().is_some(), |row| {
                        row.child(
                            ControlButton::new("palette-edit", ControlKind::Neutral)
                                .border_1()
                                .border_color(cx.theme().border)
                                .icon(gpui_kit::assets::IconName::Pencil)
                                .focus_handle(self.customize_focus.clone())
                                .label(tr("Edit custom theme…", "Изменить свою тему…"))
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.open_palette_editor(window, cx)
                                })),
                        )
                    })
                    .child(
                        ControlButton::new("palette-import", ControlKind::Neutral)
                            .border_1()
                            .border_color(cx.theme().border)
                            .icon(gpui_kit::assets::IconName::Import)
                            .label(tr("Import theme…", "Импорт темы…"))
                            .on_click(cx.listener(|view, _: &ClickEvent, window, cx| {
                                view.import_theme(window, cx);
                            })),
                    )
                    .when_some(current.custom(), |row, colors| {
                        row.child(transfer::export_button(Some(colors), false, cx))
                    }),
            )
            .child(widgets::caption(
                tr(
                    "Terminal colors are set separately.",
                    "Цвета терминала настраиваются отдельно.",
                ),
                cx,
            ))
            .into_any_element()
    }
}
