//! Native file pickers run independently of the Settings view. Only a
//! confirmed preview can replace Custom, and never an open editor's draft.
use gpui::{ClickEvent, Context, Window, div, prelude::*};
use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, WindowExt as _, h_flex, v_flex};

use super::{CustomColors, Selection, SettingsView, editor, file, interface, metrics, scheme};
use crate::hosts::controls::{ControlButton, ControlKind};
use crate::language::tr;
use crate::panels::widgets;
use crate::shell::show_toast;

impl file::Error {
    fn message(&self) -> &'static str {
        match self {
            Self::Read => tr(
                "Could not read the theme file.",
                "Не удалось прочитать файл темы.",
            ),
            Self::TooLarge => tr(
                "Choose a theme file of 16 KiB or less.",
                "Выберите файл темы размером до 16 КиБ.",
            ),
            Self::Format => tr(
                "Choose a Shell++ theme JSON with five #RRGGBB colors for each mode.",
                "Выберите JSON-файл темы Shell++ с пятью цветами #RRGGBB для каждого режима.",
            ),
            Self::Version => tr(
                "This version of the theme file is not supported.",
                "Эта версия файла темы не поддерживается.",
            ),
            Self::Contrast => tr(
                "Check the light and dark backgrounds and text contrast in both modes.",
                "Проверьте яркость фона и контраст текста в обоих вариантах темы.",
            ),
        }
    }
}

pub(super) fn export_button(
    colors: Option<CustomColors>,
    draft: bool,
    cx: &Context<SettingsView>,
) -> ControlButton {
    let label = if draft {
        tr("Export draft…", "Экспорт черновика…")
    } else {
        tr("Export custom theme…", "Экспорт своей темы…")
    };
    ControlButton::new("palette-export", ControlKind::Neutral)
        .border_1()
        .border_color(cx.theme().border)
        .icon(IconName::Download)
        .label(label)
        .disabled(colors.is_none())
        .on_click(cx.listener(move |_, _: &ClickEvent, window, cx| {
            if let Some(colors) = colors {
                export(colors, window, cx);
            }
        }))
}

fn export(colors: CustomColors, window: &mut Window, cx: &mut Context<SettingsView>) {
    let directory = dirs::document_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_default();
    let chosen = cx.prompt_for_new_path(&directory, Some("shellpp-theme.json"));
    cx.spawn_in(window, async move |_, cx| {
        let saved = match chosen.await {
            Ok(Ok(Some(path))) => cx
                .background_spawn(async move { file::write(&path, colors) })
                .await
                .is_ok(),
            Ok(Ok(None)) => return,
            _ => false,
        };
        let _ = cx.update(|window, cx| {
            let message = if saved {
                tr("Theme exported.", "Тема экспортирована.")
            } else {
                tr(
                    "Could not save the theme file.",
                    "Не удалось сохранить файл темы.",
                )
            };
            show_toast(message, window, cx);
        });
    })
    .detach();
}

impl SettingsView {
    pub(super) fn import_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let previous = Selection::current(cx).custom();
        let chosen = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = match chosen.await {
                Ok(Ok(Some(paths))) => {
                    let Some(path) = paths.into_iter().next() else {
                        return;
                    };
                    cx.background_spawn(async move { file::read(&path) }).await
                }
                Ok(Ok(None)) => return,
                _ => Err(file::Error::Read),
            };
            let _ = this.update_in(cx, |view, window, cx| {
                if view.can_transfer_appearance(cx) {
                    match result {
                        Ok(colors) => preview(colors, previous, window, cx),
                        Err(error) => show_toast(error.message(), window, cx),
                    }
                }
            });
        })
        .detach();
    }

    fn apply_import(
        &mut self,
        colors: CustomColors,
        previous: Option<CustomColors>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_transfer_appearance(cx) {
            return;
        }
        let Some(values) = self
            .state
            .read(cx)
            .core()
            .and_then(|core| core.settings_get().ok())
        else {
            show_toast(
                crate::language::label(crate::settings::strings::FAILED),
                window,
                cx,
            );
            return;
        };
        let latest = CustomColors::load(&values).filter(CustomColors::valid);
        if latest != previous {
            show_toast(
                tr(
                    "Your custom theme changed in another window. Review it before importing again.",
                    "Своя тема изменилась в другом окне. Проверьте её перед повторным импортом.",
                ),
                window,
                cx,
            );
            return;
        }
        self.select_palette(interface::CUSTOM, Some(colors), window, cx);
    }
}

fn preview(
    colors: CustomColors,
    previous: Option<CustomColors>,
    window: &mut Window,
    cx: &mut Context<SettingsView>,
) {
    let view = cx.entity().downgrade();
    let samples = [false, true]
        .map(|dark| scheme::colors(&colors.resolve(dark).expect("validated theme file")));
    window.open_dialog(cx, move |dialog, _, cx| {
        let view = view.clone();
        let (hint, confirm) = if previous.is_some() {
            (
                tr(
                    "Importing replaces both versions of your custom theme and applies it now.",
                    "Импорт заменит оба варианта вашей темы и сразу применит новую палитру.",
                ),
                tr("Replace and apply", "Заменить и применить"),
            )
        } else {
            (
                tr(
                    "Save both versions as your custom theme and apply it now?",
                    "Сохранить оба варианта как свою тему и сразу применить её?",
                ),
                tr("Save and apply", "Сохранить и применить"),
            )
        };
        let labels = [tr("Light", "Светлая"), tr("Dark", "Тёмная")];
        dialog
            .w(metrics::scaled(464., cx))
            .bg(cx.theme().popover)
            .rounded(metrics::RADIUS_OVERLAY)
            .close_button(false)
            .title(
                div()
                    .text_size(metrics::FONT_SIZE_TITLE)
                    .font_weight(metrics::FONT_WEIGHT_SEMIBOLD)
                    .child(tr("Import theme", "Импорт темы")),
            )
            .child(
                widgets::hit("palette-import-preview")
                    .flex()
                    .flex_col()
                    .gap(metrics::SPACE_3)
                    .text_size(metrics::FONT_SIZE_BODY)
                    .child(hint)
                    .children(labels.into_iter().zip(samples).map(|(label, sample)| {
                        v_flex()
                            .gap(metrics::SPACE_1)
                            .child(widgets::caption(label, cx))
                            .child(editor::preview(sample, cx))
                    })),
            )
            // Only the explicit button may commit, never a repeated Enter
            // from the native file chooser.
            .on_ok(|_, _, _| false)
            .footer(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .justify_end()
                    .gap(metrics::SPACE_2)
                    .child(
                        ControlButton::new("palette-import-cancel", ControlKind::Neutral)
                            .label(tr("Cancel", "Отмена"))
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        ControlButton::new("palette-import-apply", ControlKind::Accent)
                            .label(confirm)
                            .on_click(move |_, window, cx| {
                                window.close_dialog(cx);
                                let _ = view.update(cx, |view, cx| {
                                    view.apply_import(colors, previous, window, cx)
                                });
                            }),
                    ),
            )
    });
}
