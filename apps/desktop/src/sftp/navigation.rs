//! Keyboard path entry and the panel's device-local Places menu.
use gpui::prelude::*;
use gpui::{App, Context, Entity, Window, div};
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, WindowExt as _, h_flex, v_flex};

use super::listing::PathStyle;
use super::panel::FilePanel;
use super::places::absolute;
use crate::hosts::controls::{ControlButton, ControlKind};
use crate::language::tr;
use crate::panels::{menus, widgets};
use crate::theme::metrics;

pub(super) fn open_path(panel: &Entity<FilePanel>, window: &mut Window, cx: &mut App) {
    let source = panel.read(cx);
    if !source.is_ready() {
        return;
    }
    let current = source.path().to_owned();
    let style = source.style();
    let places = source.places(cx);
    let mut candidates = places.pins;
    candidates.extend(places.recent);
    candidates.extend(
        source
            .rows()
            .iter()
            .filter(|row| row.is_folder_like())
            .map(|row| source.child_path(&row.name)),
    );
    candidates.sort();
    candidates.dedup();
    candidates.retain(|p| p != &current && absolute(p, style));
    let sep = if style == PathStyle::Windows {
        '\\'
    } else {
        '/'
    };
    let mut initial = current;
    if !initial.ends_with(sep) {
        initial.push(sep);
    }
    let input = cx.new(|cx| InputState::new(window, cx).default_value(initial));
    input.update(cx, |field, cx| field.focus(window, cx));
    let panel = panel.downgrade();
    let go = move |path: String, window: &mut Window, cx: &mut App| {
        if absolute(&path, style) {
            let _ = panel.update(cx, |p, cx| p.go(&path, cx));
            window.close_dialog(cx);
        }
    };
    let enter = go.clone();
    let subscription = window.subscribe(
        &input,
        cx,
        move |field, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => enter(field.read(cx).value().to_string(), window, cx),
            InputEvent::Change => window.refresh(),
            _ => {}
        },
    );
    window.open_dialog(cx, move |dialog, window, cx| {
        let _ = &subscription;
        let path = input.read(cx).value().to_string();
        let valid = absolute(&path, style);
        let suggestions = candidates
            .iter()
            .filter(|p| p.starts_with(&path) && **p != path)
            .take(6)
            .enumerate()
            .map(|(index, candidate)| {
                let target = candidate.clone();
                let open = go.clone();
                div()
                    .id(("sftp-path-suggestion", index))
                    .truncate()
                    .cursor_pointer()
                    .text_size(metrics::FONT_SIZE_DENSE)
                    .py(metrics::SPACE_1)
                    .hover(|style| style.bg(cx.theme().accent))
                    .child(candidate.clone())
                    .on_click(move |_, window, cx| open(target.clone(), window, cx))
            })
            .collect::<Vec<_>>();
        let submit = go.clone();
        dialog
            .w(metrics::scaled(560., cx))
            .title(tr("Go to folder", "Перейти в папку"))
            .child(
                v_flex()
                    .id("sftp-path")
                    .test_support()
                    .gap(metrics::SPACE_1)
                    .child(widgets::text_input(
                        &input,
                        "sftp-path-value",
                        !valid,
                        window,
                        cx,
                    ))
                    .when(!valid, |this| {
                        this.child(widgets::error_text(
                            tr("Enter an absolute path", "Введите абсолютный путь"),
                            cx,
                        ))
                    })
                    .children(suggestions),
            )
            .footer(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap(metrics::SPACE_2)
                    .child(
                        ControlButton::new("sftp-path-cancel", ControlKind::Neutral)
                            .label(tr("Cancel", "Отмена"))
                            .on_click(|_, w, cx| w.close_dialog(cx)),
                    )
                    .child(
                        ControlButton::new("sftp-path-go", ControlKind::Accent)
                            .label(tr("Go", "Перейти"))
                            .disabled(!valid)
                            .on_click(move |_, w, cx| submit(path.clone(), w, cx)),
                    ),
            )
    });
}

fn short_path(path: &str) -> String {
    let suffix = path.chars().rev().take(43).collect::<Vec<_>>();
    if suffix.len() < 43 {
        return path.to_owned();
    }
    format!("…{}", suffix.into_iter().rev().collect::<String>())
}

pub(super) fn menu(
    menu: PopupMenu,
    panel: &Entity<FilePanel>,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let source = panel.read(cx);
    let places = source.places(cx);
    let linked = source.linked;
    let path = source.path().to_owned();
    let title = places.labels.get(&path).cloned().unwrap_or_default();
    let panel = panel.downgrade();
    menu.submenu(
        tr("Folders and bookmarks", "Папки и закладки"),
        window,
        cx,
        move |menu, window, cx| {
            let entry = panel.clone();
            let link = panel.clone();
            let home = panel.clone();
            let add = panel.clone();
            let name = title.clone();
            let here = path.clone();
            let mut menu = menu
                .scrollable(true)
                .max_h(metrics::scaled(420., cx))
                .item(menus::menu_item(
                    tr("Go to folder…   Ctrl+L", "Перейти в папку…   Ctrl+L"),
                    false,
                    false,
                    move |w, cx| {
                        if let Some(panel) = entry.upgrade() {
                            open_path(&panel, w, cx);
                        }
                    },
                ))
                .item(
                    menus::menu_item(
                        tr("Link folder navigation", "Синхронная навигация"),
                        false,
                        false,
                        move |_, cx| {
                            let _ = link.update(cx, |_, cx| {
                                cx.emit(super::panel::PanelEvent::Link(!linked))
                            });
                        },
                    )
                    .checked(linked),
                )
                .item(menus::menu_item(
                    tr("Home   Alt+Home", "Домашняя папка   Alt+Home"),
                    false,
                    false,
                    move |_, cx| {
                        let _ = home.update(cx, |p, cx| p.go_home(cx));
                    },
                ))
                .item(menus::menu_item(
                    tr("Name this bookmark…", "Задать имя закладки…"),
                    false,
                    false,
                    move |w, cx| {
                        let add = add.clone();
                        let here = here.clone();
                        super::menu::open_name_dialog(
                            "sftp-bookmark",
                            tr("Bookmark name", "Имя закладки"),
                            tr("Save", "Сохранить"),
                            name.clone(),
                            w,
                            cx,
                            move |label, w, cx| {
                                let _ = add
                                    .update(cx, |p, cx| p.toggle_pin(&here, Some(&label), w, cx));
                            },
                        );
                    },
                ));
            for remove in [false, true] {
                if places.pins.is_empty() {
                    break;
                }
                let heading = if remove {
                    tr("Remove bookmark", "Удалить закладку")
                } else {
                    tr("Bookmarks", "Закладки")
                };
                let pins = places.pins.clone();
                let labels = places.labels.clone();
                let panel = panel.clone();
                menu = menu.submenu(heading, window, cx, move |mut menu, _, cx| {
                    menu = menu.scrollable(true).max_h(metrics::scaled(420., cx));
                    for path in &pins {
                        let label = labels
                            .get(path)
                            .map(|name| {
                                format!(
                                    "{} · {}",
                                    short_path(&super::display_name(name)),
                                    short_path(path)
                                )
                            })
                            .unwrap_or_else(|| short_path(path));
                        let target = path.clone();
                        let panel = panel.clone();
                        menu = menu.item(PopupMenuItem::new(label).on_click(move |_, w, cx| {
                            let _ = panel.update(cx, |p, cx| {
                                if remove {
                                    p.toggle_pin(&target, None, w, cx);
                                } else {
                                    p.go(&target, cx)
                                }
                            });
                        }));
                    }
                    menu
                });
            }
            let remember = places.remember;
            let restore = places.restore;
            let record = panel.clone();
            let resume = panel.clone();
            let clear = panel.clone();
            menu = menu
                .separator()
                .item(
                    menus::menu_item(
                        tr("Remember recent folders", "Запоминать недавние папки"),
                        false,
                        false,
                        move |w, cx| {
                            let _ = record.update(cx, |p, cx| {
                                p.history_setting(!remember, false, false, w, cx)
                            });
                        },
                    )
                    .checked(remember),
                )
                .item(
                    menus::menu_item(
                        tr("Reopen last folder", "Восстанавливать последнюю папку"),
                        false,
                        !remember,
                        move |w, cx| {
                            let _ = resume.update(cx, |p, cx| {
                                p.history_setting(true, !restore, false, w, cx)
                            });
                        },
                    )
                    .checked(restore),
                )
                .item(menus::menu_item(
                    tr("Clear recent folders", "Очистить историю папок"),
                    false,
                    places.recent.is_empty(),
                    move |w, cx| {
                        let _ = clear.update(cx, |p, cx| {
                            p.history_setting(remember, restore, true, w, cx)
                        });
                    },
                ));
            if !places.recent.is_empty() {
                menu = menu.separator();
            }
            for path in &places.recent {
                let panel = panel.clone();
                let target = path.clone();
                menu = menu.item(
                    PopupMenuItem::new(short_path(path)).on_click(move |_, _, cx| {
                        let _ = panel.update(cx, |p, cx| p.go(&target, cx));
                    }),
                );
            }
            menu
        },
    )
}
