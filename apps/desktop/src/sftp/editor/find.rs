//! Search is local to the displayed text. Even Replace all is one undoable
//! edit of the draft, with the same encoding and size checks as review.

mod advanced;
use std::ops::Range;

use gpui::prelude::*;
use gpui::{ClickEvent, Context, Entity, Subscription, Window, div};
use gpui_kit::TestSupportExt as _;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{EditorState, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Selectable as _, h_flex, v_flex};

use super::{ControlButton, ControlKind, EDIT_LIMIT, Format, Mode, TextEditor, metrics, tr};
use crate::panels::widgets;

pub(super) struct Find {
    pub(super) open: bool,
    pub(super) line_open: bool,
    line: Entity<InputState>,
    invalid_line: bool,
    replace: bool,
    match_case: bool,
    advanced: advanced::Advanced,
    query: Entity<InputState>,
    replacement: Entity<InputState>,
    error: Option<&'static str>,
    _subscriptions: Vec<Subscription>,
}

impl Find {
    pub(super) fn new(window: &mut Window, cx: &mut Context<TextEditor>) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Find", "Найти")));
        let replacement =
            cx.new(|cx| InputState::new(window, cx).placeholder(tr("Replace with", "Заменить на")));
        let line =
            cx.new(|cx| InputState::new(window, cx).placeholder(tr("Line number", "Номер строки")));
        let subscriptions = vec![
            cx.subscribe_in(
                &line,
                window,
                |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter { .. } => this.go_line(window, cx),
                    InputEvent::Change => {
                        this.find.invalid_line = false;
                        cx.notify();
                    }
                    _ => {}
                },
            ),
            cx.subscribe(&query, |this, _, event: &InputEvent, cx| match event {
                InputEvent::Change => this.run_find(cx),
                InputEvent::PressEnter { shift, .. } => this.step_match(*shift, cx),
                _ => {}
            }),
            cx.subscribe(&replacement, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) && this.find.error.take().is_some() {
                    cx.notify();
                }
            }),
        ];
        Self {
            open: false,
            line_open: false,
            line,
            invalid_line: false,
            replace: false,
            match_case: true,
            advanced: Default::default(),
            query,
            replacement,
            error: None,
            _subscriptions: subscriptions,
        }
    }
}

/// The match ranges are ordered, disjoint UTF-8 byte ranges from GPUI.
/// Bound the output before allocating it, including a large pasted replacement.
fn replaced(
    text: &str,
    ranges: &[Range<usize>],
    replacement: &str,
    format: &Format,
) -> Option<String> {
    let removed = ranges.iter().map(|range| range.len()).sum::<usize>();
    let added = replacement.len().checked_mul(ranges.len())?;
    let size = text.len().checked_sub(removed)?.checked_add(added)?;
    if size > 2 * EDIT_LIMIT {
        return None;
    }
    let mut result = String::with_capacity(size);
    let mut start = 0;
    for range in ranges {
        result.push_str(text.get(start..range.start)?);
        result.push_str(replacement);
        start = range.end;
    }
    result.push_str(text.get(start..)?);
    format.encode(&result)?;
    Some(result)
}

fn replace_matches(
    editor: &mut EditorState,
    format: &Format,
    replacement: &str,
    all: bool,
    window: &mut Window,
    cx: &mut Context<EditorState>,
) -> Result<(), &'static str> {
    let session = editor.search_session();
    if !session.is_active() || !editor.is_replaceable() {
        return Ok(());
    }
    let Some(ix) = session.matcher.current() else {
        return Ok(());
    };
    let ranges = session.matcher.matched_ranges();
    let targets = if all {
        ranges.as_slice()
    } else {
        &ranges[ix..=ix]
    };
    let text = editor.value();
    let result = replaced(&text, targets, replacement, format).ok_or_else(|| {
        tr(
            "Replacement exceeds 1 MiB or contains unsupported characters.",
            "После замены файл превысит 1 МиБ или будет содержать недопустимые символы.",
        )
    })?;
    if result.as_str() == &*text {
        editor.next_search_match(cx);
    } else if all {
        editor.replace_all(result, window, cx);
    } else if editor.replace_current_search_match(replacement, window, cx) {
        // GPUI preserves the old match index, which can now point into the
        // inserted text. Resume at the first match beyond it, wrapping once.
        let resume = ranges[ix].start + replacement.len();
        let matcher = &editor.search_session().matcher;
        if let Some(current) = matcher.current() {
            let matches = matcher.matched_ranges();
            let next = matches.partition_point(|range| range.start < resume) % matches.len();
            // GPUI only exposes relative navigation. Take the shorter route
            // when a replacement contains many occurrences of the query.
            let forward = (next + matches.len() - current) % matches.len();
            let backward = matches.len() - forward;
            if forward <= backward {
                for _ in 0..forward {
                    editor.next_search_match(cx);
                }
            } else {
                for _ in 0..backward {
                    editor.previous_search_match(cx);
                }
            }
        }
    }
    Ok(())
}

fn line_offset(text: &str, number: &str) -> Option<usize> {
    let line = number.trim().parse::<usize>().ok()?.checked_sub(1)?;
    if line == 0 {
        return Some(0);
    }
    text.match_indices('\n').nth(line - 1).map(|(i, _)| i + 1)
}

impl TextEditor {
    pub(super) fn show_line(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.open {
            self.hide_find(window, cx);
        }
        self.find.line_open = true;
        self.find.invalid_line = false;
        let current = self.input.read(cx).cursor_position().line + 1;
        self.find.line.update(cx, |field, cx| {
            field.set_value(current.to_string(), window, cx);
            field.focus(window, cx);
            field.select_all(window, cx);
        });
        cx.notify();
    }

    fn go_line(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.find.line_open || !matches!(self.mode, Mode::Edit) {
            return;
        }
        if let Some(offset) = line_offset(
            &self.input.read(cx).value(),
            &self.find.line.read(cx).value(),
        ) {
            self.input
                .update(cx, |field, cx| field.set_selected_range(offset..offset, cx));
            self.hide_find(window, cx);
        } else {
            self.find.invalid_line = true;
            cx.notify();
        }
    }

    pub(super) fn line_bar(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        h_flex()
            .gap(metrics::SPACE_1)
            .child(div().min_w_0().flex_1().child(widgets::text_input(
                &self.find.line,
                "sftp-line-number",
                self.find.invalid_line,
                window,
                cx,
            )))
            .when(self.find.invalid_line, |row| {
                row.child(widgets::error_text(
                    tr("Line not found", "Нет такой строки"),
                    cx,
                ))
            })
            .child(
                ControlButton::new("sftp-line-go", ControlKind::Neutral)
                    .label(tr("Go", "Перейти"))
                    .on_click(
                        cx.listener(|this, _: &ClickEvent, window, cx| this.go_line(window, cx)),
                    ),
            )
            .child(
                ControlButton::new("sftp-line-close", ControlKind::Ghost)
                    .icon(IconName::Close)
                    .tooltip(tr("Close · Esc", "Закрыть · Esc"))
                    .on_click(
                        cx.listener(|this, _: &ClickEvent, window, cx| this.hide_find(window, cx)),
                    ),
            )
    }

    pub(super) fn show_find(&mut self, replace: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.mode, Mode::Edit) {
            return;
        }
        let selection = self.input.read(cx).selected_value();
        self.find.query.update(cx, |input, cx| {
            if !selection.is_empty() && !selection.contains(['\n', '\r']) {
                input.set_value(selection, window, cx);
            }
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        self.find.line_open = false;
        self.find.open = true;
        self.find.replace = replace && !self.readonly;
        self.run_find(cx);
    }

    pub(super) fn hide_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find.line_open = false;
        self.find.open = false;
        self.find.advanced.clear();
        self.input.update(cx, |input, cx| {
            input.close_search(cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    pub(super) fn run_find(&mut self, cx: &mut Context<Self>) {
        if !self.find.open || !matches!(self.mode, Mode::Edit) {
            return;
        }
        let query = self.find.query.read(cx).value();
        self.find.error = None;
        self.find.advanced.clear();
        if self.advanced_mode() {
            self.schedule_scan(cx);
            return;
        }
        self.input.update(cx, |editor, cx| {
            editor.set_search_query(query.to_string(), !self.find.match_case, cx);
            // Reveal the active result without advancing past it.
            if !editor.search_session().matcher.is_empty() {
                editor.previous_search_match(cx);
                editor.next_search_match(cx);
            }
        });
        cx.notify();
    }

    pub(super) fn step_match(&mut self, previous: bool, cx: &mut Context<Self>) {
        if !self.find.open || !matches!(self.mode, Mode::Edit) {
            return;
        }
        if self.advanced_mode() {
            self.advanced_step(previous, cx);
            return;
        }
        self.input.update(cx, |editor, cx| {
            if previous {
                editor.previous_search_match(cx);
            } else {
                editor.next_search_match(cx);
            }
        });
        cx.notify();
    }

    fn replace_matches(&mut self, all: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.find.open
            || !self.find.replace
            || self.readonly
            || !matches!(self.mode, Mode::Edit)
        {
            return;
        }
        if self.advanced_mode() {
            self.replace_advanced(all, window, cx);
            return;
        }
        let replacement = self.find.replacement.read(cx).value();
        self.find.error = self
            .input
            .update(cx, |editor, cx| {
                replace_matches(editor, &self.format, &replacement, all, window, cx)
            })
            .err();
        cx.notify();
    }

    pub(super) fn find_bar(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let matcher = &self.input.read(cx).search_session().matcher;
        let empty = if self.advanced_mode() {
            self.find.advanced.empty()
        } else {
            matcher.is_empty()
        };
        let count = if self.advanced_mode() {
            self.find.advanced.count()
        } else {
            matcher.label().to_string()
        };
        let query = widgets::text_input(&self.find.query, "sftp-find-query", false, window, cx);
        let row = h_flex()
            .gap(metrics::SPACE_1)
            .child(div().min_w_0().flex_1().child(query))
            .child(
                div()
                    .text_size(metrics::FONT_SIZE_DENSE)
                    .text_color(cx.theme().muted_foreground)
                    .child(count),
            )
            .child(
                ControlButton::new("sftp-find-regex", ControlKind::Ghost)
                    .label(".*")
                    .selected(self.find.advanced.regex)
                    .tooltip(tr(
                        "Regular expression · Literal replacement",
                        "Регулярное выражение · Замена обычным текстом",
                    ))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.find.advanced.regex = !this.find.advanced.regex;
                        this.run_find(cx);
                    })),
            )
            .child(
                ControlButton::new("sftp-find-case", ControlKind::Ghost)
                    .label("Aa")
                    .selected(self.find.match_case)
                    .tooltip(tr("Match case · Unicode", "Учитывать регистр · Unicode"))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.find.match_case = !this.find.match_case;
                        this.run_find(cx);
                    })),
            )
            .child(
                ControlButton::new("sftp-find-prev", ControlKind::Ghost)
                    .icon(IconName::ArrowUp)
                    .disabled(empty)
                    .tooltip(tr(
                        "Previous match · Shift+F3",
                        "Предыдущее совпадение · Shift+F3",
                    ))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.step_match(true, cx))),
            )
            .child(
                ControlButton::new("sftp-find-next", ControlKind::Ghost)
                    .icon(IconName::ArrowDown)
                    .disabled(empty)
                    .tooltip(tr("Next match · F3", "Следующее совпадение · F3"))
                    .on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| this.step_match(false, cx)),
                    ),
            )
            .child(
                ControlButton::new("sftp-find-close", ControlKind::Ghost)
                    .icon(IconName::Close)
                    .tooltip(tr("Close search · Esc", "Закрыть поиск · Esc"))
                    .on_click(
                        cx.listener(|this, _: &ClickEvent, window, cx| this.hide_find(window, cx)),
                    ),
            );
        v_flex()
            .id("sftp-find")
            .test_support()
            .gap(metrics::SPACE_1)
            .child(row)
            .when_some(self.find.advanced.message, |bar, error| {
                bar.child(widgets::error_text(error, cx))
            })
            .when(self.find.replace && !self.readonly, |bar| {
                let replacement = widgets::text_input(
                    &self.find.replacement,
                    "sftp-replacement",
                    self.find.error.is_some(),
                    window,
                    cx,
                );
                bar.child(
                    h_flex()
                        .gap(metrics::SPACE_1)
                        .child(div().min_w_0().flex_1().child(replacement))
                        .child(
                            ControlButton::new("sftp-replace-one", ControlKind::Neutral)
                                .label(tr("Replace", "Заменить"))
                                .disabled(empty)
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.replace_matches(false, window, cx)
                                })),
                        )
                        .child(
                            ControlButton::new("sftp-replace-all", ControlKind::Neutral)
                                .label(tr("Replace all", "Заменить все"))
                                .disabled(empty)
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.replace_matches(true, window, cx)
                                })),
                        ),
                )
                .when_some(self.find.error, |bar, error| {
                    bar.child(widgets::error_text(error, cx))
                })
            })
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, rc::Rc};

    use super::*;

    #[test]
    fn line_offsets_are_one_based_utf8_and_include_trailing_line() {
        let text = "🐚\nabc\n";
        for (n, result) in [
            ("0", None),
            ("1", Some(0)),
            (" 2 ", Some(5)),
            ("3", Some(9)),
            ("4", None),
            ("-1", None),
        ] {
            assert_eq!(line_offset(text, n), result);
        }
    }

    #[test]
    fn replacement_checks_encoded_size_and_line_endings() {
        let (format, _) = Format::decode(b"\xff\xfe\r\0\n\0", false).unwrap();
        let ranges = [0..1, 2..3];
        let result = replaced("x\nx", &ranges, "Я", &format).unwrap();
        assert_eq!(
            format.encode(&result).unwrap(),
            b"\xff\xfe\x2f\x04\r\0\n\0\x2f\x04"
        );
        assert!(replaced("x\nx", &ranges, &"x".repeat(EDIT_LIMIT / 4), &format).is_none());
        assert!(replaced("x\nx", &ranges, "\0", &format).is_none());
        assert_eq!(replaced("x\nx", &ranges, "", &format).unwrap(), "\n");
    }

    #[gpui_kit::test]
    fn single_replace_skips_matches_inside_inserted_text(cx: &mut gpui::TestAppContext) {
        cx.update(crate::testing::init_ui);
        cx.add_empty_window().update(|window, cx| {
            let editor = cx.new(|cx| EditorState::new(window, cx).searchable(false));
            let format = Format::default();
            editor.update(cx, |editor, cx| {
                for replacement in ["foobar", "🦀foofoo"] {
                    editor.set_value("foo foo", window, cx);
                    editor.set_search_query("foo", false, cx);
                    replace_matches(editor, &format, replacement, false, window, cx).unwrap();
                    let matcher = &editor.search_session().matcher;
                    assert_eq!(
                        matcher.matched_ranges()[matcher.current().unwrap()].start,
                        replacement.len() + 1
                    );
                    replace_matches(editor, &format, replacement, false, window, cx).unwrap();
                    assert_eq!(
                        editor.value().as_ref(),
                        format!("{replacement} {replacement}")
                    );
                    assert_eq!(editor.search_session().matcher.current(), Some(0));
                }
            });
        });
    }

    #[gpui_kit::test]
    fn navigation_is_clean_and_only_explicit_replacements_emit_edits(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(crate::testing::init_ui);
        let cx = cx.add_empty_window();
        let changes = Rc::new(Cell::new(0));
        let editor = cx.update(|window, cx| {
            let editor = cx.new(|cx| EditorState::new(window, cx).searchable(false));
            let count = changes.clone();
            cx.subscribe(&editor, move |_, event: &InputEvent, _| {
                if matches!(event, InputEvent::Change) {
                    count.set(count.get() + 1);
                }
            })
            .detach();
            editor.update(cx, |editor, cx| {
                editor.set_value("🦀one one one", window, cx);
                editor.set_search_query("one", false, cx);
                assert_eq!(editor.previous_search_match(cx), Some(12..15));
                assert_eq!(editor.next_search_match(cx), Some(4..7));
                assert_eq!(editor.next_search_match(cx), Some(8..11));
            });
            editor
        });
        assert_eq!(changes.get(), 0);
        let format = Format::default();
        cx.update(|window, cx| {
            editor.update(cx, |editor, cx| {
                replace_matches(editor, &format, "Я", false, window, cx).unwrap();
                assert_eq!(editor.value(), "🦀one Я one");
                replace_matches(editor, &format, "new", true, window, cx).unwrap();
                assert_eq!(editor.value(), "🦀new Я new");
            });
        });
        assert_eq!(changes.get(), 2);
        cx.update(|window, cx| {
            editor.update(cx, |editor, cx| {
                editor.set_search_query("new", false, cx);
                assert!(replace_matches(editor, &format, "\0", true, window, cx).is_err());
                editor.set_readonly(true, cx);
                replace_matches(editor, &format, "x", true, window, cx).unwrap();
                assert_eq!(editor.value(), "🦀new Я new");
            });
        });
        assert_eq!(changes.get(), 2);
    }
}
