//! The Shortcuts section of the Settings window (UI 12.5; D67, D76): the
//! set of keys (PC or Mac), then the app's actions and the terminal's with
//! their keys. A click on the keys records new ones (Esc cancels); × leaves
//! the action unassigned; ↺ brings its default back; actions that share
//! keys are marked. Changes are written to `shortcuts.overrides` and
//! `shortcuts.preset` and bound at once ([`crate::shell::shortcuts::apply`]).

use gpui::prelude::*;
use gpui::{AnyElement, ClickEvent, Context, IntoElement, KeyDownEvent, SharedString, Window, div};
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use serde_json::{Map, Value, json};

use super::{SettingsView, strings};
use crate::hosts::controls::{ControlButton, ControlKind};
use crate::panels::widgets;
use crate::shell::shortcuts::{self, Group, OVERRIDES_KEY, PRESET_KEY, Preset, SHORTCUTS};
use crate::theme::{self, metrics};

/// Fixed gestures of the focused list, independent of the terminal preset.
/// Include them in search without presenting them as editable bindings.
fn list_shortcuts(query: &str, cx: &gpui::App) -> Option<AnyElement> {
    use crate::language::tr;
    let primary = if cfg!(target_os = "macos") {
        "Cmd"
    } else {
        "Ctrl"
    };
    let actions = [
        (
            "Select filtered rows",
            "Выделить результаты поиска",
            "Mod+A",
        ),
        ("Toggle one row", "Добавить или убрать строку", "Mod+Click"),
        ("Select a range", "Выделить диапазон", "Shift+Click"),
        ("Add a range", "Добавить диапазон", "Mod+Shift+Click"),
        ("Extend the selection", "Расширить выделение", "Shift+↑ / ↓"),
        (
            "First or last row",
            "Первая или последняя строка",
            "Home / End",
        ),
        ("Search this list", "Поиск по списку", "Mod+F"),
        (
            "Copy addresses, fingerprints or log rows",
            "Копировать адреса, отпечатки или строки журнала",
            "Mod+C",
        ),
        (
            "Review removal of selected items",
            "Подтвердить удаление выбранных записей",
            "Del / Backspace",
        ),
        (
            "Restore from Recently deleted",
            "Восстановить из корзины",
            "Mod+R",
        ),
        ("Clear selection", "Снять выделение", "Esc / Mod+Shift+A"),
        ("Invert selection", "Инвертировать выделение", "Mod+I"),
        (
            "Toggle current row",
            "Переключить выбор строки",
            "Mod+Space",
        ),
        (
            "Undo while the notification is visible",
            "Отменить действие, пока видно уведомление",
            "Mod+Z",
        ),
        (
            "Rename selected item",
            "Переименовать выбранную запись",
            "F2",
        ),
        ("Open details", "Открыть подробности", "Alt+Enter"),
        (
            "Duplicate host, snippet or rule",
            "Дублировать хост, сниппет или правило",
            "Mod+D",
        ),
        ("Host context menu", "Контекстное меню хоста", "Shift+F10"),
        ("Refresh list", "Обновить список", "F5"),
        ("Switch focus", "Переключить фокус", "F6 / Shift+F6"),
    ];
    let rows: Vec<_> = actions
        .into_iter()
        .filter_map(|(en, ru, keys)| {
            let keys = keys.replace("Mod", primary);
            let text = format!("lists списки {en} {ru} {keys}").to_lowercase();
            if !query.split_whitespace().all(|word| text.contains(word)) {
                return None;
            }
            Some(
                h_flex()
                    .w_full()
                    .gap(metrics::SPACE_2)
                    .min_h(metrics::rpx(36.))
                    .items_center()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(div().flex_1().min_w_0().child(tr(en, ru)))
                    .child(
                        div()
                            .flex_none()
                            .text_color(cx.theme().muted_foreground)
                            .child(keys.replace("Click", tr("Click", "щелчок"))),
                    ),
            )
        })
        .collect();
    if rows.is_empty() {
        return None;
    }
    Some(
        v_flex()
            .w_full()
            .text_size(metrics::FONT_SIZE_BODY)
            .child(widgets::caption(
                tr(
                    "Lists · fixed shortcuts when a row has focus",
                    "Списки · стандартные сочетания при фокусе на строке",
                ),
                cx,
            ))
            .children(rows)
            .into_any_element(),
    )
}

/// The element id of an action's keys and of its buttons.
pub fn keys_id(id: &str) -> SharedString {
    format!("shortcut-{id}").into()
}

pub fn unassign_id(id: &str) -> SharedString {
    format!("shortcut-unassign-{id}").into()
}

pub fn reset_id(id: &str) -> SharedString {
    format!("shortcut-reset-{id}").into()
}

/// Keys that only modify: recording waits for the key they go with.
fn is_modifier(key: &str) -> bool {
    matches!(
        key,
        "shift" | "control" | "ctrl" | "alt" | "platform" | "cmd" | "function" | "fn" | "super"
    )
}

impl SettingsView {
    pub(super) fn overrides(&self, cx: &gpui::App) -> Map<String, Value> {
        self.values(cx)
            .get(OVERRIDES_KEY)
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default()
    }

    /// The set of keys in use.
    pub fn preset(&self, cx: &gpui::App) -> Preset {
        Preset::of(&self.values(cx))
    }

    /// Writes the user's shortcuts and binds them now.
    fn write_overrides(&mut self, overrides: Map<String, Value>, cx: &mut Context<Self>) {
        self.set_value(OVERRIDES_KEY, Value::Object(overrides.clone()), cx);
        if self.error.is_none() {
            let preset = self.preset(cx);
            shortcuts::apply(&overrides, preset, cx);
        }
    }

    /// The PC or the Mac set (the user's own keys stay).
    pub fn set_preset(&mut self, preset: Preset, cx: &mut Context<Self>) {
        self.set_value(PRESET_KEY, json!(preset.name()), cx);
        if self.error.is_none() {
            let overrides = self.overrides(cx);
            shortcuts::apply(&overrides, preset, cx);
        }
    }

    /// Starts recording the keys of `id` (a second click cancels).
    pub fn record_shortcut(
        &mut self,
        id: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.recording = (self.recording != Some(id)).then_some(id);
        window.focus(&self.shortcuts_focus, cx);
        cx.notify();
    }

    /// Sets the keys of `id` (`None`: unassigned).
    pub fn set_shortcut(&mut self, id: &'static str, keys: Option<String>, cx: &mut Context<Self>) {
        let mut overrides = self.overrides(cx);
        overrides.insert(id.to_owned(), keys.map_or(Value::Null, Value::String));
        self.recording = None;
        self.write_overrides(overrides, cx);
    }

    /// The default keys of `id` again.
    pub fn reset_shortcut(&mut self, id: &'static str, cx: &mut Context<Self>) {
        let mut overrides = self.overrides(cx);
        overrides.remove(id);
        self.write_overrides(overrides, cx);
    }

    pub fn reset_all_shortcuts(&mut self, cx: &mut Context<Self>) {
        self.recording = None;
        self.write_overrides(Map::new(), cx);
    }

    /// The keys pressed while recording: Esc cancels, a key with its
    /// modifiers becomes the action's keys.
    fn on_shortcut_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let Some(id) = self.recording else {
            return;
        };
        let stroke = &event.keystroke;
        if is_modifier(&stroke.key) {
            return;
        }
        cx.stop_propagation();
        if stroke.key == "escape" && !stroke.modifiers.modified() {
            self.recording = None;
            cx.notify();
            return;
        }
        // A key without Ctrl, Alt, Cmd or Fn would fire while typing (the
        // F-keys excepted): recording waits for one with a modifier.
        let modifiers = stroke.modifiers;
        let function_key = stroke.key.len() > 1
            && stroke.key.starts_with('f')
            && stroke.key[1..].bytes().all(|byte| byte.is_ascii_digit());
        if !(modifiers.control || modifiers.alt || modifiers.platform || modifiers.function)
            && !function_key
        {
            return;
        }
        let keys = stroke.unparse();
        if shortcuts::is_valid(&keys) {
            self.set_shortcut(id, Some(keys), cx);
        }
    }

    pub(super) fn render_shortcuts(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let foreground = cx.theme().popover_foreground;
        let tokens = theme::tokens(cx);
        let overrides = self.overrides(cx);
        let preset = self.preset(cx);
        let groups = shortcuts::conflict_groups(&overrides, preset);
        let mut conflicts: std::collections::HashSet<_> =
            groups.iter().flatten().copied().collect();
        let mut list_conflicts = std::collections::HashMap::new();
        for shortcut in &SHORTCUTS {
            if matches!(
                shortcut.scope,
                shortcuts::Scope::Terminal | shortcuts::Scope::Panes
            ) || !overrides.contains_key(shortcut.id)
            {
                continue;
            }
            let Some(keys) = overrides.get(shortcut.id).and_then(Value::as_str) else {
                continue;
            };
            let Ok(stroke) = gpui::Keystroke::parse(keys) else {
                continue;
            };
            let primary = gpui::Modifiers::secondary_key();
            let name = match stroke.key.as_str() {
                "a" if stroke.modifiers
                    == (gpui::Modifiers {
                        shift: true,
                        ..primary
                    }) =>
                {
                    crate::language::tr("Clear selection", "Снять выделение")
                }
                "f2" if !stroke.modifiers.modified() => {
                    crate::language::tr("Rename", "Переименовать")
                }
                "f5" if !stroke.modifiers.modified() => {
                    crate::language::tr("Refresh list", "Обновить список")
                }
                "f6" if !stroke.modifiers.modified()
                    || stroke.modifiers == gpui::Modifiers::shift() =>
                {
                    crate::language::tr("Switch focus", "Переключить фокус")
                }
                "f10" if stroke.modifiers == gpui::Modifiers::shift() => {
                    crate::language::tr("Host context menu", "Контекстное меню хоста")
                }
                "enter" if stroke.modifiers == gpui::Modifiers::alt() => {
                    crate::language::tr("Open details", "Открыть подробности")
                }
                _ if stroke.modifiers != primary => continue,
                "i" => crate::language::tr("Invert selection", "Инвертировать выделение"),
                "d" => crate::language::tr("Duplicate", "Дублировать"),
                "space" => crate::language::tr("Toggle current row", "Переключить выбор строки"),
                "z" => crate::language::tr("Undo", "Отменить"),
                "a" => crate::language::tr("Select filtered rows", "Выделить результаты поиска"),
                "f" => crate::language::tr("Search this list", "Поиск по списку"),
                "c" => crate::language::tr("Copy selected rows", "Копировать выбранные строки"),
                "r" => {
                    crate::language::tr("Restore from Recently deleted", "Восстановить из корзины")
                }
                _ => continue,
            };
            list_conflicts.insert(shortcut.id, name);
            conflicts.insert(shortcut.id);
        }
        let query = self.shortcut_search.read(cx).value().trim().to_lowercase();
        let list_rows = if self.shortcut_conflicts_only {
            None
        } else {
            list_shortcuts(&query, cx)
        };
        let matches: Vec<_> = SHORTCUTS
            .iter()
            .filter(|shortcut| {
                if self.shortcut_conflicts_only && !conflicts.contains(&shortcut.id) {
                    return false;
                }
                if query.is_empty() {
                    return true;
                }
                let keys = shortcuts::effective(shortcut, &overrides, preset);
                let text = format!(
                    "{} {} {} {}",
                    shortcut.label,
                    crate::language::label(shortcut.label),
                    keys.join(" "),
                    keys.iter()
                        .map(|key| shortcuts::display(key))
                        .collect::<Vec<_>>()
                        .join(" ")
                )
                .to_lowercase();
                query.split_whitespace().all(|word| text.contains(word))
            })
            .collect();
        let row = |shortcut: &shortcuts::Shortcut, cx: &mut Context<Self>| {
            let theme = cx.theme();
            let id = shortcut.id;
            let keys = shortcuts::effective(shortcut, &overrides, preset);
            let recording = self.recording == Some(id);
            let conflict = conflicts.contains(&id);
            let text: SharedString = if recording {
                crate::language::label(strings::PRESS_KEYS).into()
            } else if keys.is_empty() {
                crate::language::label(strings::UNASSIGNED).into()
            } else {
                keys.iter()
                    .map(|keys| shortcuts::display(keys))
                    .collect::<Vec<_>>()
                    .join(" / ")
                    .into()
            };
            let border = if recording {
                theme.ring
            } else if conflict {
                theme.danger
            } else {
                theme.input
            };
            let hover = theme.secondary_hover;
            let face = widgets::pressable(keys_id(id), true, theme.secondary, cx)
                .flex_none()
                .min_w(metrics::rpx(180.))
                .h(metrics::rpx(32.))
                .px(metrics::SPACE_3)
                .flex()
                .items_center()
                .rounded(metrics::RADIUS_CONTROL)
                .border_1()
                .border_color(border)
                .bg(tokens.bg_input.hsla())
                .text_size(metrics::FONT_SIZE_DENSE)
                .text_color(if conflict {
                    theme.danger
                } else if keys.is_empty() && !recording {
                    theme.muted_foreground
                } else {
                    theme.popover_foreground
                })
                .cursor_pointer()
                .hover(move |style| style.bg(hover))
                .child(text)
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.record_shortcut(id, window, cx)
                }));
            let changed = overrides.contains_key(id);
            h_flex()
                .w_full()
                .min_h(metrics::rpx(40.))
                .gap(metrics::SPACE_2)
                .items_center()
                .border_b_1()
                .border_color(theme.border)
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .text_size(metrics::FONT_SIZE_BODY)
                                .text_color(theme.popover_foreground)
                                .child(crate::language::label(shortcut.label)),
                        )
                        .when(conflict, |this| {
                            let others = SHORTCUTS
                                .iter()
                                .filter(|other| {
                                    other.id != id
                                        && groups.iter().any(|group| {
                                            group.contains(&id) && group.contains(&other.id)
                                        })
                                })
                                .map(|other| crate::language::label(other.label))
                                .chain(list_conflicts.get(id).copied())
                                .collect::<Vec<_>>()
                                .join(", ");
                            this.child(
                                div()
                                    .text_size(metrics::FONT_SIZE_CAPTION)
                                    .text_color(theme.danger)
                                    .child(format!(
                                        "{} {}",
                                        crate::language::tr(
                                            "Also assigned to",
                                            "Также назначено для"
                                        ),
                                        others
                                    )),
                            )
                        }),
                )
                .child(face)
                .child(
                    ControlButton::new(unassign_id(id), ControlKind::Ghost)
                        .icon(gpui_kit::component::IconName::Close)
                        .tooltip(crate::language::label(strings::UNASSIGN))
                        .height(metrics::rpx(32.))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.set_shortcut(id, None, cx)
                        })),
                )
                .child(div().w(metrics::rpx(32.)).children(changed.then(|| {
                    ControlButton::new(reset_id(id), ControlKind::Ghost)
                        .icon(gpui_kit::assets::IconName::RotateCcw)
                        .tooltip(crate::language::label(strings::RESET_SHORTCUT))
                        .height(metrics::rpx(32.))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.reset_shortcut(id, cx)
                        }))
                })))
                .into_any_element()
        };
        let group = |group: Group, title: &'static str, cx: &mut Context<Self>| {
            let rows: Vec<AnyElement> = matches
                .iter()
                .filter(|shortcut| shortcut.group == group)
                .map(|shortcut| row(shortcut, cx))
                .collect();
            if rows.is_empty() {
                return None;
            }
            Some(
                v_flex()
                    .w_full()
                    .child(
                        div()
                            .pt(metrics::SPACE_2)
                            .pb(metrics::SPACE_1)
                            .text_size(metrics::FONT_SIZE_CAPTION)
                            .font_weight(metrics::FONT_WEIGHT_SEMIBOLD)
                            .text_color(cx.theme().muted_foreground)
                            .child(title),
                    )
                    .children(rows),
            )
        };
        let segment = |id: &'static str,
                       label: &'static str,
                       set: Preset,
                       cx: &mut Context<Self>| {
            widgets::segment(id, label, preset == set, cx)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.set_preset(set, cx)))
                .into_any_element()
        };
        let presets = widgets::segments([
            segment(
                "shortcuts-preset-pc",
                crate::language::label(strings::PRESET_PC),
                Preset::Pc,
                cx,
            ),
            segment(
                "shortcuts-preset-mac",
                crate::language::label(strings::PRESET_MAC),
                Preset::Mac,
                cx,
            ),
        ]);
        let app_rows = group(Group::App, crate::language::label(strings::GROUP_APP), cx);
        let terminal_rows = group(
            Group::Terminal,
            crate::language::label(strings::GROUP_TERMINAL),
            cx,
        );
        v_flex()
            .id("settings-shortcuts")
            .test_support()
            .track_focus(&self.shortcuts_focus)
            .capture_key_down(
                cx.listener(|this, event: &KeyDownEvent, _, cx| this.on_shortcut_key(event, cx)),
            )
            // Esc while recording ends the recording, not the window (the
            // dialog's own Cancel comes here first).
            .on_action(
                cx.listener(|this, _: &gpui_kit::base::actions::Cancel, _, cx| {
                    if this.recording.take().is_some() {
                        cx.notify();
                    } else {
                        cx.propagate();
                    }
                }),
            )
            .gap(metrics::SPACE_3)
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_size(metrics::FONT_SIZE_HEADING)
                            .font_weight(metrics::FONT_WEIGHT_SEMIBOLD)
                            .text_color(foreground)
                            .child(crate::language::label(strings::SHORTCUTS)),
                    )
                    .when(!overrides.is_empty(), |this| {
                        this.child(
                            ControlButton::new("shortcuts-reset-all", ControlKind::Neutral)
                                .label(crate::language::label(strings::RESET_ALL))
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.reset_all_shortcuts(cx)
                                })),
                        )
                    }),
            )
            .child(widgets::caption(
                crate::language::label(strings::SHORTCUTS_HINT),
                cx,
            ))
            .child(
                v_flex()
                    .id("shortcuts-preset")
                    .test_support()
                    .gap(metrics::SPACE_1)
                    .child(
                        div()
                            .text_size(metrics::FONT_SIZE_BODY)
                            .text_color(foreground)
                            .child(crate::language::label(strings::PRESET)),
                    )
                    .child(presets)
                    .child(widgets::caption(
                        crate::language::label(if cfg!(target_os = "windows") {
                            strings::PRESET_WINDOWS
                        } else if cfg!(target_os = "linux") {
                            strings::PRESET_LINUX
                        } else {
                            strings::PRESET_HINT
                        }),
                        cx,
                    )),
            )
            .child(
                h_flex()
                    .gap(metrics::SPACE_2)
                    .child(
                        div().flex_1().min_w_0().child(widgets::text_input_with(
                            gpui_kit::component::input::Input::new(&self.shortcut_search)
                                .cleanable(true),
                            &self.shortcut_search,
                            "shortcut-search",
                            false,
                            window,
                            cx,
                        )),
                    )
                    .when(
                        !conflicts.is_empty() || self.shortcut_conflicts_only,
                        |bar| {
                            bar.child(
                                ControlButton::new(
                                    "shortcut-conflicts",
                                    if self.shortcut_conflicts_only {
                                        ControlKind::Accent
                                    } else {
                                        ControlKind::Neutral
                                    },
                                )
                                .label(if self.shortcut_conflicts_only {
                                    crate::language::tr("Show all", "Показать все").to_owned()
                                } else {
                                    format!(
                                        "{} ({})",
                                        crate::language::tr("Conflicts", "Конфликты"),
                                        conflicts.len()
                                    )
                                })
                                .on_click(cx.listener(
                                    |this, _: &ClickEvent, _, cx| {
                                        this.shortcut_conflicts_only =
                                            !this.shortcut_conflicts_only;
                                        this.recording = None;
                                        cx.notify();
                                    },
                                )),
                            )
                        },
                    ),
            )
            .when(matches.is_empty() && list_rows.is_none(), |this| {
                this.child(widgets::caption(
                    if self.shortcut_conflicts_only && conflicts.is_empty() {
                        crate::language::tr("No conflicts left", "Все конфликты устранены")
                    } else {
                        crate::language::tr("No matching shortcuts", "Сочетания не найдены")
                    },
                    cx,
                ))
            })
            .children(app_rows)
            .children(terminal_rows)
            .children(list_rows)
            .into_any_element()
    }
}
