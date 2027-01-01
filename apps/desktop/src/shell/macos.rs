//! macOS keeps windows and sessions alive when the red button is pressed.
//! The application menu must also work when no window has keyboard focus.

use gpui::{App, KeyBinding, Menu, MenuItem, Window};

use super::{actions::Exit, all_windows};

/// Install before first run or unlock. GPUI has one close callback per window.
pub(crate) fn minimize_on_close(window: &Window, cx: &App, minimize: impl Fn(&Window) + 'static) {
    window.on_window_should_close(cx, move |window, _| {
        minimize(window);
        false
    });
}

pub(crate) fn bind_quit(cx: &mut App) {
    // AppKit reads the menu item's key equivalent when GPUI builds the menu.
    cx.bind_keys([KeyBinding::new("cmd-q", Exit, None)]);
    cx.on_action(|_: &Exit, cx| cx.defer(quit_from_anywhere));
    refresh_menu(cx);
}

pub(crate) fn refresh_menu(cx: &App) {
    cx.set_menus([Menu::new(crate::i18n::APP_NAME).items([MenuItem::action(
        crate::language::tr("Quit Shell++", "Завершить Shell++"),
        Exit,
    )])]);
}

/// The focused shell handles Exit directly. Over dialogs, while locked, or
/// with all windows minimized, use the same check for sessions and transfers.
/// Defer until GPUI has finished dispatching the key in the active window.
fn quit_from_anywhere(cx: &mut App) {
    let active = cx.active_window();
    let mut windows = all_windows(cx);
    windows.sort_by_key(|(handle, _)| Some(*handle) != active);
    for (handle, shell) in windows {
        if handle
            .update(cx, |_, window, cx| {
                shell.update(cx, |shell, cx| shell.request_exit(window, cx));
            })
            .is_ok()
        {
            return;
        }
    }

    // No shell yet (first run, startup error, or never unlocked).
    cx.quit();
}

#[cfg(target_os = "macos")]
pub(crate) fn reopen(cx: &mut App) {
    // AppKit calls this when the Dock icon is clicked with no visible windows.
    if let Some(handle) = cx.windows().into_iter().next() {
        let _ = handle.update(cx, |_, window, _| window.activate_window());
    }
}
