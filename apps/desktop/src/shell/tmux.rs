//! Only the explicit tmux dialog can request creation. Restore only attaches.
use super::{Input, InputEvent, InputState, PaneTarget, TopTab, with_shell};
use crate::{language::tr, theme::metrics};
use gpui::{App, AppContext as _, EntityId, ParentElement as _, SharedString, Styled as _, Window};
use gpui_kit::component::{WindowExt as _, v_flex};
use shellpp_ssh::TmuxSession;

pub(super) fn open(
    source: EntityId,
    host: shellpp_core::service::dto::RecordRef,
    title: SharedString,
    window: &mut Window,
    cx: &mut App,
) {
    let input = cx.new(|cx| InputState::new(window, cx));
    input.update(cx, |input, cx| {
        input.set_value("shellpp", window, cx);
        input.select_all(window, cx);
    });
    let submit = {
        let input = input.clone();
        move |window: &mut Window, cx: &mut App| {
            let Some(session) = TmuxSession::new(&input.read(cx).value()) else {
                input.update(cx, |i, cx| i.focus(window, cx));
                return false;
            };
            with_shell(window, cx, move |shell, _, cx| {
                let TopTab::Session(id) = shell.top_tab else {
                    return;
                };
                if !shell.terminal_actions(source, cx).saved_host
                    || shell
                        .group(id)
                        .and_then(|g| g.read(cx).active_target(cx))
                        .and_then(|target| target.ssh_host())
                        != Some(host)
                {
                    return;
                }
                shell.open_target(PaneTarget::Tmux { host, session }, Some(id), cx);
            });
            true
        }
    };
    let enter = submit.clone();
    let subscription = window.subscribe(&input, cx, move |_, event: &InputEvent, window, cx| {
        if matches!(event, InputEvent::Change) {
            window.refresh();
        }
        if matches!(event, InputEvent::PressEnter { .. }) && enter(window, cx) {
            window.close_dialog(cx);
        }
    });
    let field = input.clone();
    window.open_alert_dialog(cx, move |dialog, _, cx| {
        let _ = &subscription;
        let invalid = TmuxSession::new(&field.read(cx).value()).is_none();
        let submit = submit.clone();
        dialog
            .title(format!("tmux · {title}"))
            .description(v_flex().gap(metrics::SPACE_2)
                .child(tr("Session name", "Имя сессии"))
                .child(Input::new(&field))
                .child(if invalid {
                    tr("Use 1–48 letters (A–Z, a–z), digits, _ or -. Do not start with -.",
                       "Введите от 1 до 48 знаков. Подойдут латинские буквы, цифры, _ и дефис. Дефис в начале запрещён.")
                } else {
                    tr("Create or join this session in a new tab. Reconnect and workspace restore only reattach by name. Requires tmux on the host.",
                       "В новой вкладке откроется существующая или новая сессия. При восстановлении вкладки Shell++ подключится к ней по имени. На хосте нужен tmux.")
                }))
            .show_cancel(true)
            .ok_text(tr("Open", "Открыть"))
            .on_ok(move |_, window, cx| submit(window, cx))
    });
    window.defer(cx, move |window, cx| {
        input.update(cx, |i, cx| i.focus(window, cx))
    });
}
