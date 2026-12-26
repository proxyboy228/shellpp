use serde::{Deserialize, Serialize};
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    Copy,
    Paste,
    Select,
    Search,
    Clear,
    ClearHistory,
    Reconnect,
    Duplicate,
    Split,
    Sftp,
    SftpHere,
    SftpSetup,
    Tmux,
    LockInput,
    UnlockInput,
    Save,
    Settings,
    Info,
    LinuxMonitor,
    Notifications,
    RightClick,
}
#[derive(Default, Clone, Copy)]
pub(crate) struct Availability {
    pub active: bool,
    pub reconnect: bool,
    pub duplicate: bool,
    pub split: bool,
    pub saved_host: bool,
    pub input_locked: bool,
    pub sftp_here: bool,
    pub live_ssh: bool,
    pub monitoring: bool,
}
#[derive(Default, Clone, Copy, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Preferences {
    pub menu: bool,
    pub notifications: bool,
}
use super::{App, ClipboardItem, Context, SelectAll, TerminalView, WeakEntity, Window, div};
use crate::{
    language::tr,
    shell::{self, Shell},
    theme::metrics,
};
use gpui::{
    AppContext as _, Global, InteractiveElement as _, IntoElement as _, ParentElement as _,
};
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::{
    WindowExt as _,
    menu::{PopupMenu, PopupMenuItem},
};
impl Global for Preferences {}

pub(super) fn prefs(cx: &App) -> Preferences {
    cx.try_global::<Preferences>().copied().unwrap_or_default()
}

pub(super) fn install(window: &mut Window, cx: &mut Context<TerminalView>) {
    if cx.try_global::<Preferences>().is_none() {
        window.defer(cx, |window, cx| {
            if cx.try_global::<Preferences>().is_none() {
                cx.set_global(Shell::load_terminal_preferences(window, cx).unwrap_or_default());
            }
        });
    }
}

pub(super) fn menu(
    owner: &WeakEntity<TerminalView>,
    mut menu: PopupMenu,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let Some(view) = owner.upgrade() else {
        return menu;
    };
    let terminal = view.read(cx);
    let modifiers = window.modifiers();
    let settings = prefs(cx);
    if terminal.reports_mouse(modifiers) || (!settings.menu && !modifiers.control) {
        // The kit focuses even an empty popup in a deferred callback.
        // Return focus after that callback so the next keystroke still
        // reaches a terminal that handled the right button itself.
        let owner = owner.clone();
        window.defer(cx, move |window, cx| {
            if let Some(view) = owner.upgrade() {
                let focus = view.read(cx).focus.clone();
                focus.focus(window, cx);
            }
        });
        return menu;
    }
    let status = shell::shell_for(window, cx)
        .map(|s| s.read(cx).terminal_actions(view.entity_id(), cx))
        .unwrap_or_default();
    menu = menu.min_w(metrics::scaled(225., cx));
    if let Some((row, col, _)) = terminal.cell_at(window.mouse_position())
        && let Some(link) = terminal.link_at(row, col)
    {
        menu = menu
            .item(
                PopupMenuItem::element(|_, _| {
                    div()
                        .id("terminal-copy-link")
                        .test_support()
                        .child(tr("Copy link", "Скопировать ссылку"))
                        .into_any_element()
                })
                .on_click(move |_, window, cx| {
                    if !Shell::terminal_unlocked(window, cx) {
                        return;
                    }
                    cx.write_to_clipboard(ClipboardItem::new_string(link.url.clone()))
                }),
            )
            .separator();
    }
    use Action::*;
    for (action, title, enabled) in [
        (Copy, tr("Copy", "Копировать"), terminal.selection.is_some()),
        (
            Paste,
            tr("Paste", "Вставить"),
            !terminal.dimmed && !terminal.is_input_locked(),
        ),
        (Select, tr("Select all", "Выделить всё"), true),
        (Search, tr("Search", "Поиск"), status.active),
        (Clear, tr("Clear screen", "Очистить экран"), true),
        (
            ClearHistory,
            tr("Clear scrollback", "Очистить буфер прокрутки"),
            !terminal.mode().contains(super::TermMode::ALT_SCREEN),
        ),
        (
            Reconnect,
            tr("Reconnect", "Переподключиться"),
            status.reconnect,
        ),
        (Duplicate, tr("Duplicate", "Дублировать"), status.duplicate),
        (Split, tr("Split right", "Разделить справа"), status.split),
        (Sftp, tr("Open SFTP", "Открыть SFTP"), status.saved_host),
        (
            SftpHere,
            tr("Open folder in SFTP", "Открыть папку в SFTP"),
            status.sftp_here,
        ),
        (
            SftpSetup,
            tr("Set up SFTP folders…", "Настроить переход в SFTP…"),
            status.live_ssh && status.saved_host && !status.sftp_here,
        ),
        (
            Tmux,
            tr("Open tmux in new tab…", "Открыть tmux в новой вкладке…"),
            status.saved_host,
        ),
        (
            LockInput,
            tr("Lock terminal input", "Заблокировать ввод"),
            status.live_ssh && !status.input_locked,
        ),
        (
            UnlockInput,
            tr("Unlock terminal input", "Разблокировать ввод"),
            status.live_ssh && status.input_locked,
        ),
        (Save, tr("Save output…", "Сохранить вывод…"), true),
        (
            Info,
            tr("Session information", "Сведения о сессии"),
            status.active,
        ),
        (
            LinuxMonitor,
            tr(
                "Linux monitor  ·  Ctrl+Shift+M",
                "Мониторинг Linux  ·  Ctrl+Shift+M",
            ),
            status.live_ssh,
        ),
        (
            Settings,
            tr("Terminal settings", "Настройки терминала"),
            status.active,
        ),
        (
            Notifications,
            tr("Command alerts (OSC 133)", "Уведомления команд (OSC 133)"),
            true,
        ),
        (
            RightClick,
            tr("Right-click opens menu", "Меню по правой кнопке"),
            true,
        ),
    ] {
        if matches!(
            action,
            SftpHere | SftpSetup | Tmux | LockInput | UnlockInput
        ) && !enabled
        {
            continue;
        }
        if matches!(action, Clear | Reconnect | Save | Notifications) {
            menu = menu.separator();
        }
        let owner = owner.clone();
        let checked = match action {
            LinuxMonitor => status.monitoring,
            Notifications => settings.notifications,
            RightClick => settings.menu,
            _ => false,
        };
        menu = menu.item(
            PopupMenuItem::element(move |_, _| div().child(title).into_any_element())
                .disabled(!enabled)
                .checked(checked)
                .on_click(move |_, window, cx| {
                    if !Shell::terminal_unlocked(window, cx) {
                        return;
                    }
                    let Some(view) = owner.upgrade() else { return };
                    match action {
                        Copy => view.update(cx, |v, cx| v.copy(&super::Copy, window, cx)),
                        Paste => view.update(cx, |v, cx| v.paste_clipboard(cx)),
                        Select => view.update(cx, |v, cx| v.select_all(&SelectAll, window, cx)),
                        Clear | ClearHistory => view.update(cx, |v, cx| {
                            v.set_selection(None);
                            v.handle.clear_local(action == ClearHistory);
                            v.clear_search(cx);
                            cx.notify();
                        }),
                        Save => save(owner.clone(), window, cx),
                        RightClick | Notifications => {
                            let mut settings = prefs(cx);
                            if action == RightClick {
                                settings.menu = !settings.menu
                            } else {
                                settings.notifications = !settings.notifications
                            }
                            Shell::save_terminal_preferences(settings, window, cx);
                            cx.set_global(settings);
                        }
                        _ => {
                            if let Some(shell) = shell::shell_for(window, cx) {
                                shell.update(cx, |s, cx| {
                                    s.terminal_action(view.entity_id(), action, window, cx)
                                });
                            }
                        }
                    }
                }),
        );
    }
    menu
}

fn save(owner: WeakEntity<TerminalView>, window: &mut Window, cx: &mut App) {
    window.open_alert_dialog(cx, move |dialog, _, _| {
        let owner = owner.clone();
        dialog
            .title(tr("Save terminal output?", "Сохранить вывод терминала?"))
            .description(tr(
                "The plain text may include secrets. Save to a new file only.",
                "Текст может содержать секреты. Выберите новый файл.",
            ))
            .show_cancel(true)
            .ok_text(tr("Choose file…", "Выбрать файл…"))
            .on_ok(move |_, window, cx| {
                if !Shell::terminal_unlocked(window, cx) {
                    return false;
                }
                let directory = dirs::document_dir()
                    .or_else(dirs::home_dir)
                    .unwrap_or_default();
                let chosen = cx.prompt_for_new_path(&directory, Some("terminal.txt"));
                let _ = owner.update(cx, |_, cx| {
                    cx.spawn_in(window, async move |owner, cx| {
                        let Ok(Ok(Some(path))) = chosen.await else {
                            return;
                        };
                        let Ok(Some(task)) = owner.update_in(cx, |view, window, cx| {
                            if !Shell::terminal_unlocked(window, cx) {
                                return None;
                            }
                            let handle = view.handle();
                            Some(cx.background_spawn(async move {
                                let output = {
                                    let term = handle.term().lock();
                                    handle.with_lines(&term, |lines| {
                                        let evicted = handle.evicted_lines();
                                        super::Selection::all(lines, evicted).text(lines, evicted)
                                    })
                                };
                                output.is_some_and(|text| {
                                    shellpp_private_file::write(
                                        &path,
                                        text.as_bytes(),
                                        shellpp_private_file::Existing::Refuse,
                                    )
                                    .is_ok()
                                })
                            }))
                        }) else {
                            return;
                        };
                        let message = if task.await {
                            tr("Output saved", "Вывод сохранён")
                        } else {
                            tr(
                                "Could not save. Choose a new file.",
                                "Не удалось сохранить. Выберите новый файл.",
                            )
                        };
                        let _ = cx
                            .update(|window, cx| shell::show_toast(message.to_owned(), window, cx));
                    })
                    .detach();
                });
                true
            })
    });
}
