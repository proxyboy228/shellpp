//! Portable preferences are separate from both vault backups and theme files.
mod file;
mod preview;

use gpui::{AnyElement, App, ClickEvent, Context, Window, prelude::*};
use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};

use super::{Section, SettingsView, terminal::TerminalPrefs};
use crate::hosts::controls::{ControlButton, ControlKind};
use crate::language::tr;
use crate::panels::widgets;
use crate::theme::{self, metrics};
use file::{Error, Preview};

#[derive(Clone, Copy)]
enum Success {
    Saved,
    Unchanged,
    Applied,
}

#[derive(Clone, Copy)]
pub(super) struct Notice(Result<Success, Error>);

impl Notice {
    fn message(self) -> &'static str {
        match self.0 {
            Ok(Success::Saved) => tr("Preferences saved.", "Настройки сохранены в файл."),
            Ok(Success::Unchanged) => tr(
                "These preferences are already in use.",
                "Эти настройки уже применены.",
            ),
            Ok(Success::Applied) => tr("Preferences applied.", "Настройки применены."),
            Err(Error::Read) => tr("Could not read the file.", "Не удалось прочитать файл."),
            Err(Error::Write) => tr("Could not save the file.", "Не удалось сохранить файл."),
            Err(Error::Size) => tr(
                "Choose a preferences file of 32 KiB or less.",
                "Выберите файл настроек размером до 32 КиБ.",
            ),
            Err(Error::Version) => tr(
                "This preferences file version is not supported.",
                "Эта версия файла настроек не поддерживается.",
            ),
            Err(Error::Format) => tr(
                "Invalid preferences. Choose a file saved with Export preferences.",
                "Некорректные настройки. Выберите файл, созданный через «Экспорт настроек».",
            ),
            Err(Error::Stale) => tr(
                "Preferences changed after the preview. Open the file again to review the changes.",
                "После предпросмотра настройки изменились. Откройте файл заново, чтобы сверить изменения.",
            ),
            Err(Error::Settings) => crate::language::label(super::strings::FAILED),
        }
    }
}

impl SettingsView {
    pub(super) fn can_transfer_appearance(&self, cx: &App) -> bool {
        self.section == Section::Appearance
            && !self.nav_open
            && self.palette_editor.is_none()
            && self.state.read(cx).is_unlocked()
    }

    pub(super) fn preference_transfer(&self, cx: &Context<Self>) -> AnyElement {
        let button = |id: &'static str, icon: IconName, label: &'static str| {
            ControlButton::new(id, ControlKind::Neutral)
                .border_1()
                .border_color(cx.theme().border)
                .icon(icon)
                .label(label)
        };
        v_flex()
            .gap(metrics::SPACE_2)
            .child(super::label(tr("Transfer preferences", "Перенос настроек"), cx))
            .child(widgets::caption(
                tr(
                    "Save appearance, terminal display, host list and SFTP view to a separate JSON file. Hosts, secrets and security settings stay on this device.",
                    "Отдельный JSON-файл для оформления, вида терминала, списка хостов и SFTP. Сами хосты, секреты и настройки безопасности остаются на устройстве.",
                ),
                cx,
            ))
            .when_some(self.transfer_notice, |row, notice| {
                row.child(
                    widgets::hit("preferences-notice")
                        .role(gpui::Role::Status)
                        .text_size(metrics::FONT_SIZE_BODY)
                        .text_color(if notice.0.is_err() { cx.theme().danger } else { cx.theme().foreground })
                        .child(notice.message()),
                )
            })
            .child(
                h_flex().flex_wrap().gap(metrics::SPACE_2)
                    .child(button("preferences-export", IconName::Download, tr("Export preferences…", "Экспорт настроек…"))
                        .on_click(cx.listener(|view, _: &ClickEvent, window, cx| view.export_preferences(window, cx))))
                    .child(button("preferences-import", IconName::Import, tr("Import preferences…", "Импорт настроек…"))
                        .on_click(cx.listener(|view, _: &ClickEvent, window, cx| view.import_preferences(window, cx)))),
            )
            .into_any_element()
    }

    fn export_preferences(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(current) = self
            .state
            .read(cx)
            .core()
            .and_then(|core| core.settings_get().ok())
        else {
            self.transfer_notice = Some(Notice(Err(Error::Settings)));
            cx.notify();
            return;
        };
        self.transfer_notice = None;
        cx.notify();
        let values = file::snapshot(&current);
        let directory = dirs::document_dir()
            .or_else(dirs::home_dir)
            .unwrap_or_default();
        let chosen = cx.prompt_for_new_path(&directory, Some("shellpp-preferences.json"));
        cx.spawn_in(window, async move |this, cx| {
            let result = match chosen.await {
                Ok(Ok(Some(path))) => {
                    cx.background_spawn(async move { file::save(&path, values) })
                        .await
                }
                Ok(Ok(None)) => return,
                _ => Err(Error::Write),
            };
            let _ = this.update(cx, |view, cx| {
                if view.can_transfer_appearance(cx) {
                    view.transfer_notice = Some(Notice(result.map(|()| Success::Saved)));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn import_preferences(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(core) = self.state.read(cx).core().cloned() else {
            return;
        };
        self.transfer_notice = None;
        cx.notify();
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
                    cx.background_spawn(async move { file::load(&path, &core) })
                        .await
                }
                Ok(Ok(None)) => return,
                _ => Err(Error::Read),
            };
            let _ = this.update_in(cx, |view, window, cx| {
                if !view.can_transfer_appearance(cx) {
                    return;
                }
                let result = match result {
                    Ok(preview) if preview.changes().is_empty() => Ok(Success::Unchanged),
                    Ok(preview) => return preview::open(preview, window, cx),
                    Err(error) => Err(error),
                };
                view.transfer_notice = Some(Notice(result));
                cx.notify();
            });
        })
        .detach();
    }

    fn confirm_preferences(
        &mut self,
        preview: &Preview,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_transfer_appearance(cx) {
            return;
        }
        let Some(core) = self.state.read(cx).core().cloned() else {
            return;
        };
        let result = preview.apply(&core).map(|values| {
            theme::interface::apply_stored(&values, cx);
            if let Some(mode) = values["appearance.ui_theme"]
                .as_str()
                .and_then(theme::Appearance::parse)
                && mode != theme::appearance(cx)
            {
                theme::set_appearance(mode, Some(window), cx);
            }
            theme::zoom::apply_stored(&core, cx);
            cx.set_global(TerminalPrefs::from_values(&values));
            if preview
                .changes()
                .keys()
                .any(|key| key.starts_with("view.hosts."))
            {
                for shell in crate::shell::all_shells(cx) {
                    let hosts = shell.read(cx).hosts_screen().clone();
                    hosts.update(cx, |view, cx| view.reload_preferences(cx));
                }
            }
            cx.refresh_windows();
            Success::Applied
        });
        self.transfer_notice = Some(Notice(result));
        cx.notify();
    }
}
