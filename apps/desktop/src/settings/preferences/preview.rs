//! Only validated settings reach this dialog. Render localized labels and
//! known choices instead of arbitrary strings from the selected file.
use std::rc::Rc;

use gpui::{AnyElement, App, Context, Window, div, prelude::*};
use gpui_kit::component::{ActiveTheme as _, WindowExt as _, h_flex, v_flex};
use serde_json::Value;

use super::{Preview, SettingsView, file};
use crate::hosts::controls::{ControlButton, ControlKind};
use crate::language::tr;
use crate::panels::widgets;
use crate::settings::{interface, terminal};
use crate::theme::{
    interface::{CUSTOM_COLORS, CustomColors, PALETTE},
    metrics, scheme,
};

fn display(key: &str, value: &Value) -> String {
    let text = match value {
        Value::Bool(true) => tr("On", "Вкл."),
        Value::Bool(false) => tr("Off", "Выкл."),
        Value::Number(number) => return number.to_string(),
        Value::String(id) if key == PALETTE => interface::name(id),
        _ if key == terminal::KEY_DEFAULT_THEME => {
            terminal::BuiltinTheme::from_ref(value).map_or("—", |theme| theme.label())
        }
        _ => match value.as_str().unwrap_or_default() {
            "ru" => "Русский",
            "en" => "English",
            "auto" | "system" => tr("System", "Системный"),
            "dark" => tr("Dark", "Тёмный"),
            "light" => tr("Light", "Светлый"),
            "block" => tr("Block", "Блок"),
            "bar" => tr("Bar", "Черта"),
            "underline" => tr("Underline", "Подчёркивание"),
            "off" => tr("Off", "Выкл."),
            "palette" => tr("Palette only", "Только палитра"),
            "always" => tr("Always", "Всегда"),
            "grid" => tr("Grid", "Плитка"),
            "list" => tr("List", "Список"),
            "manual" => tr("Manual", "Вручную"),
            "name" => tr("By name", "По имени"),
            "created" => tr("By creation date", "По дате создания"),
            "modified" => tr("By modification date", "По дате изменения"),
            _ => "—",
        },
    };
    text.to_owned()
}

fn summary(preview: &Preview, cx: &App) -> AnyElement {
    let changes = preview.changes();
    let rows = file::FIELDS.iter().filter_map(|&(key, en, ru)| {
        let value = changes.get(key)?;
        let row = v_flex()
            .flex_none()
            .gap(metrics::SPACE_1)
            .child(widgets::caption(tr(en, ru), cx));
        if key == CUSTOM_COLORS {
            let colors = CustomColors::load(changes)?;
            return Some(row.children([false, true].map(|dark| {
                let resolved = colors.resolve(dark).expect("validated preference colors");
                let label = if dark {
                    tr("Dark", "Тёмная")
                } else {
                    tr("Light", "Светлая")
                };
                h_flex()
                    .flex_wrap()
                    .gap(metrics::SPACE_2)
                    .children(scheme::colors(&resolved).map(|color| interface::swatch(color, cx)))
                    .child(label)
            })));
        }
        Some(row.child(display(key, value)))
    });
    widgets::hit("preferences-preview")
        .flex()
        .flex_col()
        .gap(metrics::SPACE_3)
        .text_size(metrics::FONT_SIZE_BODY)
        .child(tr(
            "Only the following preferences will change.",
            "Изменятся только перечисленные настройки.",
        ))
        .when(changes.contains_key("sftp.show_hidden"), |row| {
            row.child(widgets::caption(
                tr(
                    "The SFTP setting applies to new panels.",
                    "Настройка SFTP действует для новых панелей.",
                ),
                cx,
            ))
        })
        .children(rows)
        .into_any_element()
}

pub(super) fn open(preview: Preview, window: &mut Window, cx: &mut Context<SettingsView>) {
    let preview = Rc::new(preview);
    let view = cx.entity().downgrade();
    window.open_dialog(cx, move |dialog, _, cx| {
        let view = view.clone();
        let preview = preview.clone();
        dialog
            .w(metrics::scaled(480., cx))
            .bg(cx.theme().popover)
            .rounded(metrics::RADIUS_OVERLAY)
            .close_button(false)
            .title(
                div()
                    .text_size(metrics::FONT_SIZE_TITLE)
                    .font_weight(metrics::FONT_WEIGHT_SEMIBOLD)
                    .child(tr("Apply preferences?", "Применить настройки?")),
            )
            .child(summary(&preview, cx))
            .on_ok(|_, _, _| false)
            .footer(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .justify_end()
                    .gap(metrics::SPACE_2)
                    .child(
                        ControlButton::new("preferences-cancel", ControlKind::Neutral)
                            .label(tr("Cancel", "Отмена"))
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        ControlButton::new("preferences-apply", ControlKind::Accent)
                            .label(tr("Apply", "Применить"))
                            .on_click(move |_, window, cx| {
                                window.close_dialog(cx);
                                let _ = view.update(cx, |view, cx| {
                                    view.confirm_preferences(&preview, window, cx)
                                });
                            }),
                    ),
            )
    });
}
