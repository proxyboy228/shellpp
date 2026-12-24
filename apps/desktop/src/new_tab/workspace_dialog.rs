//! Preview, launch and edit a named workspace. Opening the preview or saving
//! an edit never starts a session. Only an explicit Connect requests it.

pub(crate) mod styles;
mod tabs;

use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{App, Entity, FontWeight, Window, div};
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::InputState;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, WindowExt as _, h_flex, v_flex};
use serde_json::{Map, json};
use shellpp_core::model::{text, workspace};
use shellpp_core::service::last_session::{SavedTab, SavedWindow};
use shellpp_core::service::snippets::{RecordInput, WorkspaceView};

use self::tabs::Tabs;
use super::strings;
use crate::hosts::controls::{ControlButton, ControlKind};
use crate::language::{label, tr};
use crate::panels::widgets;
use crate::shell::restore::{Review, ReviewedWorkspace};
use crate::state::AppState;
use crate::theme::metrics;

const DIALOG_WIDTH: gpui::Rems = metrics::rpx(600.);

pub(crate) enum Draft {
    New(Vec<SavedTab>),
    Capture(SavedWindow),
    Edit(WorkspaceView),
    Duplicate(WorkspaceView),
}

fn changed() -> &'static str {
    tr(
        "Saved records changed. Reopen the workspace to review it.",
        "Данные изменились. Откройте рабочее пространство заново.",
    )
}

fn current(state: &AppState, source: &WorkspaceView) -> bool {
    state.vault_id() == Some(source.record.vault_id)
        && state
            .core()
            .and_then(|core| core.workspace_get(source.record).ok())
            .as_ref()
            == Some(source)
}

pub(crate) fn preview(
    state: Entity<AppState>,
    view: WorkspaceView,
    window: &mut Window,
    cx: &mut App,
    launch: impl Fn(ReviewedWorkspace, bool, bool, &mut Window, &mut App) + 'static,
) {
    let review = Review::capture(&view.tabs, state.read(cx));
    let styles = state
        .read(cx)
        .core()
        .map(|core| styles::read(core, &view))
        .unwrap_or_default();
    let tabs = Rc::new(Tabs::new(view.tabs.clone(), styles, Some(&view)));
    let new_window = Rc::new(Cell::new(false));
    // A changed target, restored host or startup snippet can change the
    // effect of Connect without changing the saved workspace itself.
    let generation = state.read(cx).records_generation();
    let view = Rc::new(view);
    let stale = Rc::new(Cell::new(false));
    let launch = Rc::new(launch);
    let launch_hint = tr(
        "Layout only lets you start tabs individually. Connect starts sessions and runs configured SSH startup snippets.",
        "«Только раскладка» позволяет запускать вкладки по одной. При подключении выполнятся настроенные стартовые сниппеты SSH.",
    );
    window.open_dialog(cx, move |dialog, _, cx| {
        let changed_since_preview =
            stale.get() || state.read(cx).records_generation() != generation;
        let (selected, total) = tabs.counts(state.read(cx));
        let available = selected > 0 && !changed_since_preview;
        let start = {
            let launch = launch.clone();
            let review = review.clone();
            let state = state.clone();
            let view = view.clone();
            let stale = stale.clone();
            let tabs = tabs.clone();
            let new_window = new_window.clone();
            Rc::new(move |dormant: bool, window: &mut Window, cx: &mut App| {
                if !available {
                    return;
                }
                if state.read(cx).records_generation() != generation
                    || !current(state.read(cx), &view)
                {
                    stale.set(true);
                    window.refresh();
                    return;
                }
                let saved = tabs.ordered(Some(state.read(cx)));
                if saved.tabs.is_empty() {
                    return;
                }
                window.close_dialog(cx);
                launch(
                    ReviewedWorkspace {
                        window: saved,
                        review: review.clone(),
                    },
                    dormant,
                    new_window.get(),
                    window,
                    cx,
                );
            })
        };
        let on_ok = start.clone();
        let layout = start.clone();
        let duplicate = {
            let state = state.clone();
            let view = view.clone();
            move |_: &gpui::ClickEvent, window: &mut Window, cx: &mut App| {
                window.close_dialog(cx);
                edit(
                    state.clone(),
                    Draft::Duplicate((*view).clone()),
                    window,
                    cx,
                    |_, _| {},
                );
            }
        };
        let advice = if available {
            widgets::caption(launch_hint, cx).into_any_element()
        } else {
            let reason = if changed_since_preview {
                changed()
            } else if total > 0 {
                tr("Select at least one tab.", "Выберите хотя бы одну вкладку.")
            } else {
                label(strings::WORKSPACE_EMPTY)
            };
            div()
                .id("workspace-unavailable")
                .test_support()
                .child(widgets::error_text(reason, cx))
                .into_any_element()
        };
        let actions = h_flex()
            .w_full()
            .flex_wrap()
            .gap(metrics::SPACE_2)
            .child(
                ControlButton::new("workspace-duplicate", ControlKind::Ghost)
                    .label(tr("Duplicate…", "Создать копию…"))
                    .disabled(changed_since_preview)
                    .on_click(duplicate),
            )
            .child(div().flex_1())
            .child(cancel())
            .child(
                ControlButton::new("workspace-connect", ControlKind::Neutral)
                    .label(tr("Connect", "Подключиться"))
                    .disabled(!available)
                    .on_click(move |_, window, cx| start(false, window, cx)),
            )
            .child(
                ControlButton::new("workspace-layout", ControlKind::Accent)
                    .label(tr("Layout only", "Только раскладка"))
                    .disabled(!available)
                    .on_click(move |_, window, cx| layout(true, window, cx)),
            );
        let destination = new_window.clone();
        let selection = h_flex()
            .flex_wrap()
            .gap(metrics::SPACE_3)
            .child(tabs.select_all(selected, total))
            .child(
                div()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!("{selected} / {total}")),
            )
            .child(div().flex_1())
            .child(
                Checkbox::new("workspace-new-window")
                    .label(tr("New window", "Новое окно"))
                    .checked(destination.get())
                    .on_click(move |value: &bool, window, _| {
                        destination.set(*value);
                        window.refresh();
                    }),
            );
        dialog
            .w(metrics::to_px(DIALOG_WIDTH, cx))
            .bg(cx.theme().popover)
            .rounded(metrics::RADIUS_OVERLAY)
            .title(
                div()
                    .text_size(metrics::FONT_SIZE_TITLE)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(view.name.clone()),
            )
            .child(
                v_flex()
                    .id("workspace-preview")
                    .test_support()
                    .gap(metrics::SPACE_2)
                    .child(selection)
                    .child(tabs.render(false, state.read(cx), cx))
                    .child(advice),
            )
            .on_ok(move |_, window, cx| {
                on_ok(true, window, cx);
                false
            })
            .footer(actions)
    });
}

fn cancel() -> ControlButton {
    ControlButton::new("workspace-cancel", ControlKind::Neutral)
        .label(label(strings::CANCEL))
        .on_click(|_, window, cx| window.close_dialog(cx))
}

pub(crate) fn edit(
    state: Entity<AppState>,
    draft: Draft,
    window: &mut Window,
    cx: &mut App,
    saved: impl Fn(&str, &mut App) + 'static,
) {
    let Some(vault_id) = state.read(cx).vault_id() else {
        return;
    };
    let mut styles = Vec::new();
    let (title, name, tabs, source, duplicate) = match draft {
        Draft::Capture(snapshot) => {
            styles = snapshot.styles;
            (
                label(strings::CREATE_WORKSPACE),
                String::new(),
                snapshot.tabs,
                None,
                false,
            )
        }
        Draft::New(tabs) => (
            label(strings::CREATE_WORKSPACE),
            String::new(),
            tabs,
            None,
            false,
        ),
        Draft::Edit(view) => (
            tr("Edit workspace", "Изменить рабочее пространство"),
            view.name.clone(),
            view.tabs.clone(),
            Some(view),
            false,
        ),
        Draft::Duplicate(view) => {
            let name = format!("{} {}", tr("Copy of", "Копия"), view.name);
            (
                tr("Duplicate workspace", "Копия рабочего пространства"),
                name,
                view.tabs.clone(),
                Some(view),
                true,
            )
        }
    };
    let source_id = source.as_ref().map(|view| view.record.record_id);
    let record_id = source_id.filter(|_| !duplicate);
    if let Some(view) = &source
        && let Some(core) = state.read(cx).core()
    {
        styles = styles::read(core, view);
    }
    let tabs = Rc::new(Tabs::new(tabs, styles, source.as_ref()));
    let input = cx.new(|cx| {
        InputState::new(window, cx)
            .default_value(name)
            .placeholder(label(strings::WORKSPACE_NAME_PLACEHOLDER))
    });
    let save = {
        let state = state.clone();
        let tabs = tabs.clone();
        move |name: &str, window: &mut Window, cx: &mut App| -> Result<(), &'static str> {
            let state = state.read(cx);
            let failure = label(strings::WORKSPACE_NOT_SAVED);
            let core = state.core().ok_or(failure)?;
            let name = text::string(name, workspace::MAX_NAME_CHARS)
                .map_err(|_| {
                    tr(
                        "Use a name of up to 256 characters.",
                        "Введите название до 256 символов.",
                    )
                })?
                .ok_or(label(strings::WORKSPACE_NAME_NEEDED))?;
            if state.vault_id() != Some(vault_id)
                || (duplicate && source.as_ref().is_some_and(|view| !current(state, view)))
            {
                return Err(changed());
            }
            let folded = text::fold(&name);
            if core
                .workspace_names(vault_id)
                .map_err(|_| failure)?
                .iter()
                .any(|(id, other)| Some(*id) != record_id && text::fold(other) == folded)
            {
                return Err(tr(
                    "A workspace with this name already exists.",
                    "Рабочее пространство с таким названием уже есть.",
                ));
            }
            let ordered = tabs.ordered(None);
            let data = Map::from_iter([
                ("name".to_owned(), json!(name)),
                ("tabs".to_owned(), json!(ordered.tabs)),
                ("host_names".to_owned(), json!(tabs.saved_names())),
            ]);
            // A new record only gets its ID on save. Reserve the manual
            // launch policy first so a failed second write stays safe.
            if record_id.is_none() {
                styles::reserve_manual(core, &ordered).map_err(|_| failure)?;
            }
            let view = match &source {
                Some(view) if !duplicate => core.workspace_edit(view, data),
                _ => core.workspace_save(RecordInput {
                    vault_id,
                    record_id: None,
                    data,
                }),
            }
            .map_err(|error| {
                tracing::info!(code = error.code(), "workspace not saved");
                if matches!(error, shellpp_core::CoreError::NotFound) {
                    changed()
                } else {
                    failure
                }
            })?;
            if styles::write(core, &view, ordered.styles).is_err() {
                crate::shell::show_toast(
                    tr(
                        "Workspace saved. Local tab settings could not be saved.",
                        "Рабочее пространство сохранено. Не удалось сохранить локальные настройки вкладок.",
                    ),
                    window,
                    cx,
                );
            } else {
                saved(&view.name, cx);
            }
            Ok(())
        }
    };
    let error = Rc::new(Cell::new(None));
    let submit = {
        let error = error.clone();
        let input = input.clone();
        Rc::new(move |window: &mut Window, cx: &mut App| {
            let name = input.read(cx).value();
            match save(&name, window, cx) {
                Ok(()) => window.close_dialog(cx),
                Err(message) => {
                    error.set(Some(message));
                    window.refresh();
                }
            }
        })
    };
    let field = input.clone();
    window.open_dialog(cx, move |dialog, window, cx| {
        let submit = submit.clone();
        let on_ok = submit.clone();
        dialog
            .w(metrics::to_px(DIALOG_WIDTH, cx))
            .bg(cx.theme().popover)
            .rounded(metrics::RADIUS_OVERLAY)
            .close_button(false)
            .title(
                div()
                    .text_size(metrics::FONT_SIZE_TITLE)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
            .child(
                v_flex()
                    .id("workspace-dialog")
                    .test_support()
                    .gap(metrics::SPACE_2)
                    .child(widgets::field(
                        label(strings::WORKSPACE_NAME),
                        widgets::text_input(
                            &field,
                            "workspace-name",
                            error.get().is_some(),
                            window,
                            cx,
                        ),
                        None,
                        cx,
                    ))
                    .when_some(error.get(), |this, message| {
                        this.child(
                            div()
                                .id("workspace-name-error")
                                .test_support()
                                .child(widgets::error_text(message, cx)),
                        )
                    })
                    .child(tabs.render(true, state.read(cx), cx))
                    .child(widgets::caption(
                        tr(
                            "Pins, tab colors and the active tab are saved on this device.",
                            "Закрепление, цвета и активная вкладка сохраняются на этом устройстве.",
                        ),
                        cx,
                    )),
            )
            .on_ok(move |_, window, cx| {
                on_ok(window, cx);
                false
            })
            .footer(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap(metrics::SPACE_2)
                    .child(cancel())
                    .child(
                        ControlButton::new("workspace-create", ControlKind::Accent)
                            .label(if record_id.is_some() {
                                tr("Save", "Сохранить")
                            } else {
                                label(strings::CREATE)
                            })
                            .on_click(move |_, window, cx| submit(window, cx)),
                    ),
            )
    });
    input.update(cx, |input, cx| input.focus(window, cx));
}
