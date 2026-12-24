//! Preview, launch and edit a named workspace. Opening the preview or saving
//! an edit never starts a session. Only an explicit Connect requests it.

mod tabs;

use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{App, Entity, FontWeight, Window, div};
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::input::InputState;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, WindowExt as _, h_flex, v_flex};
use serde_json::{Map, json};
use shellpp_core::model::{text, workspace};
use shellpp_core::service::last_session::SavedTab;
use shellpp_core::service::snippets::{RecordInput, WorkspaceView};

use self::tabs::Tabs;
use super::strings;
use crate::hosts::controls::{ControlButton, ControlKind};
use crate::language::{label, tr};
use crate::panels::widgets;
use crate::state::AppState;
use crate::theme::metrics;

const DIALOG_WIDTH: gpui::Rems = metrics::rpx(600.);

pub(crate) enum Draft {
    New(Vec<SavedTab>),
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
    launch: impl Fn(Vec<SavedTab>, bool, &mut App) + 'static,
) {
    let tabs = Tabs::new(view.tabs.clone(), Some(&view));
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
        let available = tabs.available(state.read(cx)) && !changed_since_preview;
        let start = {
            let launch = launch.clone();
            let state = state.clone();
            let view = view.clone();
            let stale = stale.clone();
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
                window.close_dialog(cx);
                launch(view.tabs.clone(), dormant, cx);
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
    let (title, name, tabs, source, duplicate) = match draft {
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
    let tabs = Rc::new(Tabs::new(tabs, source.as_ref()));
    let input = cx.new(|cx| {
        InputState::new(window, cx)
            .default_value(name)
            .placeholder(label(strings::WORKSPACE_NAME_PLACEHOLDER))
    });
    let save = {
        let state = state.clone();
        let tabs = tabs.clone();
        move |name: &str, cx: &mut App| -> Result<(), &'static str> {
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
            let data = Map::from_iter([
                ("name".to_owned(), json!(name)),
                ("tabs".to_owned(), json!(tabs.ordered())),
                ("host_names".to_owned(), json!(tabs.saved_names())),
            ]);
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
            saved(&view.name, cx);
            Ok(())
        }
    };
    let error = Rc::new(Cell::new(None));
    let submit = {
        let error = error.clone();
        let input = input.clone();
        Rc::new(move |window: &mut Window, cx: &mut App| {
            let name = input.read(cx).value();
            match save(&name, cx) {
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
                    .child(tabs.render(true, state.read(cx), cx)),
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
