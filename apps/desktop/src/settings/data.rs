//! The Account & Sync, SFTP and Logs sections of the Settings window
//! (UI 12.2, 12.6; stage 6, D67).
//!
//! - Account & Sync: connection status, encrypted backups and data transfer.
//! - SFTP: hidden files, delete confirmation, the answer to name
//!   conflicts, parallel transfers and the program for Open.
//! - Logs: the retention period, session output recording (off by
//!   default; turning it on asks first, since output can hold secrets;
//!   D75) and Clear the log with a confirmation.
//!
//! Every change is written at once (`settings_set`); there is no Save.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, ClickEvent, Context, FontWeight, IntoElement, SharedString, Window, div,
};
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, WindowExt as _, h_flex, v_flex};
use serde_json::{Map, Value, json};
use shellpp_core::service::dto::SettingsSetInput;

use super::{SettingsView, layout::heading, strings};
use crate::hosts::controls::{ControlButton, ControlKind};
use crate::language::tr;
use crate::panels::widgets;
use crate::theme::focus::FocusRingExt as _;
use crate::theme::metrics;
use crate::updates::flow::{self, Failure, Status};

/// The answers to name conflicts (5.7), as stored.
pub const CONFLICTS: [(&str, &str); 4] = [
    ("ask", strings::CONFLICT_ASK),
    ("replace", strings::CONFLICT_REPLACE),
    ("skip", strings::CONFLICT_SKIP),
    ("rename", strings::CONFLICT_RENAME),
];

/// Parallel transfers offered (the setting takes 1 to 10).
pub const PARALLEL: [u64; 6] = [1, 2, 3, 4, 6, 10];

/// Retention periods offered, in days.
pub const RETENTION: [u64; 5] = [7, 30, 90, 180, 365];

fn label(text: &'static str, cx: &App) -> impl IntoElement {
    div()
        .text_size(metrics::FONT_SIZE_BODY)
        .font_weight(metrics::FONT_WEIGHT_MEDIUM)
        .text_color(cx.theme().popover_foreground)
        .child(text)
}

/// A setting with a switch on the right and its explanation below.
fn switch_row(
    id: &'static str,
    title: &'static str,
    hint: &'static str,
    control: impl IntoElement,
    cx: &App,
) -> impl IntoElement {
    v_flex()
        .id(id)
        .test_support()
        .gap(metrics::SPACE_2)
        .child(
            h_flex()
                .justify_between()
                .gap(metrics::SPACE_3)
                .child(label(title, cx))
                .child(control),
        )
        .child(widgets::caption(hint, cx))
}

impl SettingsView {
    /// The stored settings (defaults included).
    pub(super) fn values(&self, cx: &App) -> Map<String, Value> {
        self.state
            .read(cx)
            .core()
            .and_then(|core| core.settings_get().ok())
            .map(|values| values.into_iter().collect())
            .unwrap_or_default()
    }

    /// Writes one setting now.
    pub fn set_value(&mut self, key: &str, value: Value, cx: &mut Context<Self>) {
        let Some(core) = self.state.read(cx).core().cloned() else {
            return;
        };
        let written = core.settings_set(SettingsSetInput {
            values: [(key.to_owned(), value)].into_iter().collect(),
            reset: Vec::new(),
        });
        self.error = match written {
            Ok(_) => None,
            Err(error) => {
                tracing::warn!(code = error.code(), "setting not saved");
                Some(crate::language::label(strings::FAILED).into())
            }
        };
        cx.notify();
    }

    /// The program for Open (the field writes as it is typed).
    pub(super) fn open_program_changed(&mut self, cx: &mut Context<Self>) {
        let text = self.open_program.read(cx).value().trim().to_owned();
        let value = if text.is_empty() {
            Value::Null
        } else {
            json!(text)
        };
        self.set_value("sftp.open_program", value, cx);
    }

    /// Clear the log (12.6): asks first.
    /// "Record session output" (UI 12.6, D16): turning it on asks first.
    pub fn set_record_output(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !on {
            self.set_value("logs.record_output", json!(false), cx);
            return;
        }
        let view = cx.entity().downgrade();
        let record = Rc::new(move |_: &mut Window, cx: &mut App| {
            let _ = view.update(cx, |view, cx| {
                view.set_value("logs.record_output", json!(true), cx)
            });
        });
        window.open_dialog(cx, move |dialog, _, cx| {
            let confirm = record.clone();
            let on_ok = record.clone();
            dialog
                .w(metrics::scaled(420., cx))
                .bg(cx.theme().popover)
                .rounded(metrics::RADIUS_OVERLAY)
                .close_button(false)
                .title(
                    div()
                        .text_size(metrics::FONT_SIZE_TITLE)
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(crate::language::label(strings::RECORD_TITLE)),
                )
                .child(
                    div()
                        .id("settings-record-dialog")
                        .test_support()
                        .text_size(metrics::FONT_SIZE_BODY)
                        .text_color(cx.theme().muted_foreground)
                        .child(crate::language::label(strings::RECORD_BODY)),
                )
                .on_ok(move |_, window, cx| {
                    window.close_dialog(cx);
                    on_ok(window, cx);
                    false
                })
                .footer(
                    h_flex()
                        .w_full()
                        .justify_end()
                        .gap(metrics::SPACE_2)
                        .child(
                            ControlButton::new("settings-record-cancel", ControlKind::Neutral)
                                .label(crate::language::label(strings::CANCEL))
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            ControlButton::new("settings-record-confirm", ControlKind::Accent)
                                .label(crate::language::label(strings::RECORD_CONFIRM))
                                .on_click(move |_, window, cx| {
                                    window.close_dialog(cx);
                                    confirm(window, cx);
                                }),
                        ),
                )
        });
    }

    pub fn confirm_clear_log(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.entity().downgrade();
        let clear = Rc::new(move |window: &mut Window, cx: &mut App| {
            let _ = view.update(cx, |view, cx| view.clear_log(window, cx));
        });
        window.open_dialog(cx, move |dialog, _, cx| {
            let confirm = clear.clone();
            let on_ok = clear.clone();
            dialog
                .w(metrics::scaled(420., cx))
                .bg(cx.theme().popover)
                .rounded(metrics::RADIUS_OVERLAY)
                .close_button(false)
                .title(
                    div()
                        .text_size(metrics::FONT_SIZE_TITLE)
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(crate::language::label(strings::CLEAR_LOG_TITLE)),
                )
                .child(
                    div()
                        .id("settings-clear-log-dialog")
                        .test_support()
                        .text_size(metrics::FONT_SIZE_BODY)
                        .text_color(cx.theme().muted_foreground)
                        .child(crate::language::label(strings::CLEAR_LOG_BODY)),
                )
                .on_ok(move |_, window, cx| {
                    window.close_dialog(cx);
                    on_ok(window, cx);
                    false
                })
                .footer(
                    h_flex()
                        .w_full()
                        .justify_end()
                        .gap(metrics::SPACE_2)
                        .child(
                            ControlButton::new("settings-clear-log-cancel", ControlKind::Neutral)
                                .label(crate::language::label(strings::CANCEL))
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            ControlButton::new("settings-clear-log-confirm", ControlKind::Danger)
                                .label(crate::language::label(strings::CLEAR_LOG))
                                .on_click(move |_, window, cx| {
                                    window.close_dialog(cx);
                                    confirm(window, cx);
                                }),
                        ),
                )
        });
    }

    pub fn clear_log(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(core) = self.state.read(cx).core().cloned() else {
            return;
        };
        match core.connection_log_clear() {
            Ok(count) => {
                self.cleared = Some(count);
                self.error = None;
            }
            Err(error) => {
                tracing::warn!(code = error.code(), "connection log not cleared");
                self.error = Some(crate::language::label(strings::FAILED).into());
            }
        }
        // The core reports the change: the Logs screen reads the log again.
        cx.notify();
    }

    pub(super) fn render_account(&self, cx: &mut Context<Self>) -> AnyElement {
        let backup_state = self.state.clone();
        let state = self.state.clone();
        let import_state = self.state.clone();
        v_flex()
            .id("settings-account")
            .test_support()
            .gap(metrics::SPACE_4)
            .child(heading(crate::language::label(strings::ACCOUNT_SYNC), cx))
            // Stage 7: the connect wizard or the bound account (UI 12.2).
            .child(crate::sync_ui::account_block(&self.state, cx))
            .child(widgets::divider(cx))
            .child(
                v_flex()
                    .gap(metrics::SPACE_2)
                    .child(label(crate::language::label(strings::DATA), cx))
                    .child(widgets::caption(
                        crate::language::tr(
                            "Save an encrypted backup to a new file. Import lets you review it before making changes.",
                            "Сохраните зашифрованную копию в новый файл. При импорте можно проверить её до внесения изменений.",
                        ),
                        cx,
                    ))
                    .child(
                        h_flex()
                            .flex_wrap()
                            .gap(metrics::SPACE_2)
                            .child(
                                ControlButton::new("settings-backup", ControlKind::Neutral)
                                    .label(crate::language::tr("Back up…", "Создать копию…"))
                                    .on_click(move |_, window, cx| {
                                        window.close_dialog(cx);
                                        crate::data_transfer::open_backup(
                                            backup_state.clone(),
                                            window,
                                            cx,
                                        );
                                    }),
                            )
                            .child(
                                ControlButton::new("settings-export-data", ControlKind::Neutral)
                                    .label(crate::language::label(strings::EXPORT_DATA))
                                    .on_click(move |_, window, cx| {
                                        window.close_dialog(cx);
                                        crate::data_transfer::open_export(
                                            state.clone(),
                                            window,
                                            cx,
                                        );
                                    }),
                            )
                            .child(
                                ControlButton::new("settings-import-data", ControlKind::Neutral)
                                    .label(crate::language::label(strings::IMPORT_DATA))
                                    .on_click(move |_, window, cx| {
                                        window.close_dialog(cx);
                                        crate::data_transfer::open_import(
                                            import_state.clone(),
                                            window,
                                            cx,
                                        );
                                    }),
                            ),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn render_sftp(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let values = self.values(cx);
        let flag =
            |key: &str, default: bool| values.get(key).and_then(Value::as_bool).unwrap_or(default);
        let conflict = values
            .get("sftp.name_conflict")
            .and_then(Value::as_str)
            .unwrap_or("ask")
            .to_owned();
        let parallel = values
            .get("sftp.parallel_transfers")
            .and_then(Value::as_u64)
            .unwrap_or(3);
        let hidden = Switch::new("settings-sftp-hidden")
            .checked(flag("sftp.show_hidden", false))
            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                this.set_value("sftp.show_hidden", json!(*checked), cx)
            }));
        let confirm = Switch::new("settings-sftp-confirm-delete")
            .checked(flag("sftp.confirm_delete", true))
            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                this.set_value("sftp.confirm_delete", json!(*checked), cx)
            }));
        let conflicts = widgets::segments(CONFLICTS.iter().map(|(value, text)| {
            let value = *value;
            widgets::segment(
                SharedString::from(format!("settings-sftp-conflict-{value}")),
                crate::language::label(text),
                conflict == value,
                cx,
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.set_value("sftp.name_conflict", json!(value), cx)
            }))
            .into_any_element()
        }));
        let parallel = widgets::segments(PARALLEL.iter().map(|count| {
            let count = *count;
            widgets::segment(
                SharedString::from(format!("settings-sftp-parallel-{count}")),
                count.to_string(),
                parallel == count,
                cx,
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.set_value("sftp.parallel_transfers", json!(count), cx)
            }))
            .into_any_element()
        }));
        v_flex()
            .id("settings-sftp")
            .test_support()
            .gap(metrics::SPACE_4)
            .child(heading(crate::language::label(strings::SFTP), cx))
            .child(switch_row(
                "settings-sftp-hidden-row",
                crate::language::label(strings::SHOW_HIDDEN),
                crate::language::label(strings::SHOW_HIDDEN_HINT),
                hidden,
                cx,
            ))
            .child(switch_row(
                "settings-sftp-confirm-row",
                crate::language::label(strings::CONFIRM_DELETE),
                crate::language::label(strings::CONFIRM_DELETE_HINT),
                confirm,
                cx,
            ))
            .child(
                v_flex()
                    .gap(metrics::SPACE_2)
                    .child(label(crate::language::label(strings::NAME_CONFLICT), cx))
                    .child(conflicts),
            )
            .child(
                v_flex()
                    .gap(metrics::SPACE_2)
                    .child(label(crate::language::label(strings::PARALLEL), cx))
                    .child(parallel),
            )
            .child(
                v_flex()
                    .gap(metrics::SPACE_2)
                    .child(label(crate::language::label(strings::OPEN_PROGRAM), cx))
                    .child(widgets::caption(
                        crate::language::label(strings::OPEN_PROGRAM_HINT),
                        cx,
                    ))
                    .child(widgets::text_input(
                        &self.open_program,
                        "settings-sftp-open-program",
                        false,
                        window,
                        cx,
                    )),
            )
            .into_any_element()
    }

    pub(super) fn render_logs(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let values = self.values(cx);
        let retention = values
            .get("logs.retention_days")
            .and_then(Value::as_u64)
            .unwrap_or(90);
        let periods = widgets::segments(RETENTION.iter().map(|days| {
            let days = *days;
            widgets::segment(
                SharedString::from(format!("settings-logs-retention-{days}")),
                strings::days(days),
                retention == days,
                cx,
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.set_value("logs.retention_days", json!(days), cx);
                // The Logs screen reads the log again under the new period.
                this.state.update(cx, |state, cx| state.reload_records(cx));
            }))
            .into_any_element()
        }));
        let recording = values
            .get("logs.record_output")
            .and_then(|value| value.as_bool())
            .unwrap_or(false);
        let record = Switch::new("settings-logs-record")
            .checked(recording)
            .on_click(cx.listener(|this, checked: &bool, window, cx| {
                this.set_record_output(*checked, window, cx)
            }));
        let danger = theme.danger;
        let hover = theme.secondary_hover;
        let clear = div()
            .id("settings-clear-log")
            .test_support()
            .tab_index(0)
            .focus_ring_visible(theme.secondary, cx)
            .flex()
            .flex_none()
            .items_center()
            .h(metrics::HEIGHT_CONTROL)
            .px(metrics::SPACE_3)
            .rounded(metrics::RADIUS_CONTROL)
            .border_1()
            .border_color(theme.input)
            .text_size(metrics::FONT_SIZE_BODY)
            .font_weight(FontWeight::MEDIUM)
            .text_color(danger)
            .cursor_default()
            .hover(move |style| style.bg(hover))
            .child(crate::language::label(strings::CLEAR_LOG))
            .on_click(
                cx.listener(|this, _: &ClickEvent, window, cx| this.confirm_clear_log(window, cx)),
            );
        v_flex()
            .id("settings-logs")
            .test_support()
            .gap(metrics::SPACE_4)
            .child(heading(crate::language::label(strings::LOGS), cx))
            .child(
                ControlButton::new("copy-diagnostics", ControlKind::Neutral)
                    .label(crate::language::label("Copy system information"))
                    .tooltip(crate::language::label(
                        "App version, OS, CPU architecture, theme and zoom only",
                    ))
                    .on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                        let report = format!(
                            "Shell++ {}\nOS: {} {}\nTheme: {:?}\nZoom: {:.0}%",
                            env!("CARGO_PKG_VERSION"),
                            std::env::consts::OS,
                            std::env::consts::ARCH,
                            crate::theme::appearance(cx),
                            crate::theme::zoom::current(cx) * 100.
                        );
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(report));
                    })),
            )
            .child(
                v_flex()
                    .gap(metrics::SPACE_2)
                    .child(label(crate::language::label(strings::RETENTION), cx))
                    .child(widgets::caption(
                        crate::language::label(strings::RETENTION_HINT),
                        cx,
                    ))
                    .child(periods),
            )
            .child(switch_row(
                "settings-logs-record-row",
                crate::language::label(strings::RECORD_OUTPUT),
                crate::language::label(strings::RECORD_OUTPUT_HINT),
                record,
                cx,
            ))
            .child(widgets::divider(cx))
            .child(
                v_flex()
                    .gap(metrics::SPACE_2)
                    .child(label(crate::language::label(strings::CLEAR_LOG), cx))
                    .child(widgets::caption(
                        crate::language::label(strings::CLEAR_LOG_HINT),
                        cx,
                    ))
                    .child(h_flex().child(clear))
                    .when_some(self.cleared, |this, count| {
                        this.child(
                            div()
                                .id("settings-log-cleared")
                                .test_support()
                                .child(widgets::caption(strings::cleared(count), cx)),
                        )
                    }),
            )
            .into_any_element()
    }
}

impl SettingsView {
    /// The update source as it is typed: written when it is empty (the
    /// default) or an https:// address; otherwise marked, not written.
    pub(super) fn manifest_url_changed(&mut self, cx: &mut Context<Self>) {
        flow::source_changed(cx);
        let text = self.manifest_url.read(cx).value().trim().to_owned();
        self.manifest_url_invalid = !text.is_empty() && !crate::updates::valid_source(&text);
        if self.manifest_url_invalid {
            cx.notify();
            return;
        }
        let value = if text.is_empty() {
            Value::Null
        } else {
            json!(text)
        };
        self.set_value(crate::updates::MANIFEST_URL, value, cx);
    }

    /// Reset to Default: the project's releases.
    pub fn reset_manifest_url(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.manifest_url
            .update(cx, |input, cx| input.set_value("", window, cx));
        flow::source_changed(cx);
        self.manifest_url_invalid = false;
        self.set_value(crate::updates::MANIFEST_URL, Value::Null, cx);
    }

    /// Check now: the same check as Help > Check for updates (1.4).
    pub fn check_updates_now(&mut self, cx: &mut Context<Self>) {
        if !self.manifest_url_invalid {
            flow::check_now(self.state.read(cx).core().cloned(), cx, |_, _| {});
        }
    }

    fn render_update_actions(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let status = flow::status(cx);
        let found = crate::updates::found(cx);
        let ready = matches!(status, Status::Ready | Status::Failed(Failure::Busy));
        let downloading = matches!(status, Status::Downloading(..) | Status::Preparing);
        let version = crate::updates::current_version();
        let mut panel = v_flex().gap(metrics::SPACE_2).child(
            h_flex()
                .items_center()
                .flex_wrap()
                .gap(metrics::SPACE_3)
                .child(heading(crate::language::label(strings::UPDATES), cx))
                .child(widgets::caption(format!("Shell++ {version}"), cx)),
        );
        let mut buttons = h_flex().flex_wrap().gap(metrics::SPACE_2);

        let message = match status {
            Status::Idle => found
                .as_ref()
                .map(|(v, _)| crate::updates::strings::available(v)),
            Status::Checking => {
                Some(crate::language::label(crate::updates::strings::CHECKING).into())
            }
            Status::Current => Some(crate::updates::strings::up_to_date(version)),
            Status::CheckFailed(error) => Some(crate::updates::strings::failed(error)),
            Status::Downloading(_, 0) => {
                Some(tr("Checking the package…", "Проверяем пакет…").into())
            }
            Status::Downloading(read, total) => Some(format!(
                "{} {}% · {:.1} / {:.1} {}",
                tr("Downloading", "Загрузка"),
                read * 100 / total,
                read as f64 / 1_048_576.0,
                total as f64 / 1_048_576.0,
                tr("MiB", "МиБ")
            )),
            Status::Preparing => Some(tr("Preparing the update…", "Подготовка обновления…").into()),
            Status::Ready => found.as_ref().map(|(v, _)| {
                format!(
                    "Shell++ {v} · {}",
                    tr(
                        "Verified and ready to install",
                        "Проверено и готово к установке"
                    )
                )
            }),
            Status::Failed(reason) => Some(crate::updates::strings::update_failed(reason).into()),
            Status::Restarting => Some(tr("Restarting…", "Перезапуск…").into()),
        };
        if let Some(text) = message {
            let error = matches!(status, Status::CheckFailed(_) | Status::Failed(_));
            panel = panel.child(
                div()
                    .id("settings-updates-status")
                    .test_support()
                    .text_size(metrics::FONT_SIZE_BODY)
                    .text_color(if error {
                        cx.theme().danger
                    } else {
                        cx.theme().popover_foreground
                    })
                    .child(text),
            );
        }
        if let Status::Downloading(read, total) = status
            && total > 0
        {
            panel = panel.child(
                div()
                    .w_full()
                    .h(metrics::SPACE_1)
                    .rounded_full()
                    .bg(cx.theme().muted)
                    .child(
                        div()
                            .h_full()
                            .rounded_full()
                            .bg(cx.theme().primary)
                            .w(gpui::relative(read as f32 / total as f32)),
                    ),
            );
        }
        if ready {
            panel = panel.child(widgets::caption(tr(
                "Restarting closes all windows and disconnects active sessions. Save your work first.",
                "При перезапуске закроются все окна и завершатся активные сеансы. Сохраните изменения.",
            ), cx));
            buttons = buttons.child(
                ControlButton::new("settings-updates-install", ControlKind::Accent)
                    .label(tr("Install and restart", "Установить и перезапустить"))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        if this.state.read(cx).is_unlocked() {
                            flow::install_and_restart(cx);
                        }
                    })),
            );
        } else if found.is_some()
            && !status.busy()
            && !matches!(
                status,
                Status::CheckFailed(_) | Status::Failed(Failure::Unsupported | Failure::Invalid)
            )
        {
            buttons = buttons.child(
                ControlButton::new("settings-updates-download", ControlKind::Accent)
                    .label(if super::layout::single_pane(window, cx) {
                        tr("Download", "Скачать")
                    } else {
                        tr("Download update", "Скачать обновление")
                    })
                    .disabled(self.manifest_url_invalid)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        if let Some(core) = this.state.read(cx).core().cloned() {
                            flow::start_download(&core, cx);
                        }
                    })),
            );
        }
        if downloading || ready {
            buttons = buttons.child(
                ControlButton::new("settings-updates-cancel", ControlKind::Neutral)
                    .label(tr("Cancel", "Отмена"))
                    .on_click(|_, _, cx| flow::cancel(cx)),
            );
        } else if status != Status::Restarting {
            buttons = buttons.child(
                ControlButton::new("settings-updates-check", ControlKind::Neutral)
                    .label(crate::language::label(strings::UPDATE_CHECK_NOW))
                    .disabled(status.busy() || self.manifest_url_invalid)
                    .on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| this.check_updates_now(cx)),
                    ),
            );
        }
        if let Some((_, page)) = found
            && !status.busy()
        {
            buttons = buttons.child(
                ControlButton::new("settings-updates-open", ControlKind::Ghost)
                    .label(tr("Release notes", "Что нового"))
                    .on_click(move |_, _, cx| cx.open_url(&page)),
            );
        }
        panel.child(buttons).into_any_element()
    }

    pub(super) fn render_updates(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let values = self.values(cx);
        let on = values
            .get(crate::updates::AUTO_CHECK)
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let auto = Switch::new("settings-updates-auto")
            .checked(on)
            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                this.set_value(crate::updates::AUTO_CHECK, json!(*checked), cx)
            }));
        let reset = widgets::outline_button(
            "settings-updates-reset",
            None,
            crate::language::label(strings::UPDATE_SOURCE_RESET),
            cx,
        )
        .on_click(
            cx.listener(|this, _: &ClickEvent, window, cx| this.reset_manifest_url(window, cx)),
        );
        let actions = self.render_update_actions(window, cx);
        v_flex()
            .id("settings-updates")
            .test_support()
            .gap(metrics::SPACE_4)
            .child(actions)
            .child(switch_row(
                "settings-updates-auto-row",
                crate::language::label(strings::AUTO_UPDATE_CHECK),
                crate::language::label(strings::AUTO_UPDATE_CHECK_HINT),
                auto,
                cx,
            ))
            .child(
                v_flex()
                    .gap(metrics::SPACE_2)
                    .child(label(crate::language::label(strings::UPDATE_SOURCE), cx))
                    .child(widgets::caption(
                        crate::language::label(strings::UPDATE_SOURCE_HINT),
                        cx,
                    ))
                    .child(
                        h_flex()
                            .gap(metrics::SPACE_2)
                            .child(div().flex_1().min_w_0().child(widgets::text_input(
                                &self.manifest_url,
                                "settings-updates-url",
                                self.manifest_url_invalid,
                                window,
                                cx,
                            )))
                            .child(reset),
                    )
                    .when(self.manifest_url_invalid, |this| {
                        this.child(widgets::error_text(
                            crate::language::label(strings::UPDATE_SOURCE_INVALID),
                            cx,
                        ))
                    }),
            )
            .into_any_element()
    }
}
