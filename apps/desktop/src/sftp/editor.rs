//! Remote text documents live only in this modal. A pending write keeps
//! the original connection and bytes, even if a different tab is activated.
mod find;
mod pages;

use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::*;
use gpui::{
    App, ClickEvent, Context, Entity, KeyDownEvent, Render, Subscription, WeakEntity, Window, div,
};
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::input::{self, Editor, EditorState, InputEvent, InputHighlighter};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, WindowExt as _, h_flex, v_flex};
use shellpp_ssh::Sftp;
use shellpp_ssh::sftp::editor::{Document, EDIT_LIMIT, EditError};

use super::{display_name, panel::FilePanel};
use crate::hosts::controls::{ControlButton, ControlKind};
use crate::language::tr;
use crate::snippets::shell_highlight::{self, ShellHighlighter};
use crate::theme::metrics;

#[derive(Clone, Copy, Default)]
enum Encoding {
    #[default]
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
}

impl Encoding {
    fn label(self) -> &'static str {
        match self {
            Self::Utf8 => "UTF-8",
            Self::Utf8Bom => "UTF-8 BOM",
            Self::Utf16Le => "UTF-16 LE",
            Self::Utf16Be => "UTF-16 BE",
        }
    }

    fn decode(raw: &[u8], preview: bool) -> Option<(Self, String)> {
        let (codec, body) = if let Some(body) = raw.strip_prefix(b"\xff\xfe") {
            (Self::Utf16Le, body)
        } else if let Some(body) = raw.strip_prefix(b"\xfe\xff") {
            (Self::Utf16Be, body)
        } else {
            let (codec, body) = raw
                .strip_prefix(b"\xef\xbb\xbf")
                .map_or((Self::Utf8, raw), |body| (Self::Utf8Bom, body));
            let text = match std::str::from_utf8(body) {
                Ok(text) => text,
                Err(e) if preview && e.error_len().is_none() => {
                    std::str::from_utf8(&body[..e.valid_up_to()]).ok()?
                }
                _ => return None,
            };
            return Some((codec, text.to_owned()));
        };
        let (words, remainder) = body.as_chunks::<2>();
        if !preview && !remainder.is_empty() {
            return None;
        }
        let mut units = words
            .iter()
            .map(|pair| {
                if matches!(codec, Self::Utf16Le) {
                    u16::from_le_bytes(*pair)
                } else {
                    u16::from_be_bytes(*pair)
                }
            })
            .collect::<Vec<_>>();
        if preview && matches!(units.last(), Some(0xd800..=0xdbff)) {
            units.pop();
        }
        Some((codec, String::from_utf16(&units).ok()?))
    }

    fn encode(self, text: &str) -> Vec<u8> {
        match self {
            Self::Utf8 => text.as_bytes().to_vec(),
            Self::Utf8Bom => [b"\xef\xbb\xbf".as_slice(), text.as_bytes()].concat(),
            Self::Utf16Le => std::iter::once(0xfeff)
                .chain(text.encode_utf16())
                .flat_map(u16::to_le_bytes)
                .collect(),
            Self::Utf16Be => std::iter::once(0xfeff)
                .chain(text.encode_utf16())
                .flat_map(u16::to_be_bytes)
                .collect(),
        }
    }
}

#[derive(Default)]
struct Format {
    encoding: Encoding,
    crlf: bool,
    mixed: bool,
}

fn binary(text: &str) -> bool {
    text.chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\t' | '\r'))
}

impl Format {
    fn decode(bytes: &[u8], preview: bool) -> Result<(Self, String), &'static str> {
        let (encoding, text) = Encoding::decode(bytes, preview).ok_or_else(|| {
            tr(
                "Expected UTF-8 or UTF-16 with BOM",
                "Нужен UTF-8 или UTF-16 с BOM",
            )
        })?;
        if binary(&text) {
            return Err(tr(
                "Binary files cannot be edited",
                "Двоичные файлы нельзя редактировать",
            ));
        }
        let crlf = text.contains("\r\n");
        let normalized = text.replace("\r\n", "\n");
        let mixed = normalized.contains('\r') || (crlf && text.replace("\r\n", "").contains('\n'));
        Ok((
            Self {
                encoding,
                crlf,
                mixed,
            },
            normalized,
        ))
    }

    fn encode(&self, text: &str) -> Option<Vec<u8>> {
        if self.mixed || text.len() > 2 * EDIT_LIMIT || binary(text) {
            return None;
        }
        let mut text = text.replace("\r\n", "\n");
        if text.contains('\r') {
            return None;
        }
        if self.crlf {
            text = text.replace('\n', "\r\n");
        }
        let bytes = self.encoding.encode(&text);
        (bytes.len() <= EDIT_LIMIT).then_some(bytes)
    }
}

/// Compare by line number with bounded output, including a final empty
/// line. For long lines show the first differing columns, not just column 1.
fn preview(before: &str, after: &str) -> String {
    use std::fmt::Write as _;
    // Strip identical tails without allocating a line table. An insertion
    // near the top must not use the review budget on unchanged lines.
    let suffix = before
        .rsplit('\n')
        .zip(after.rsplit('\n'))
        .take_while(|(a, b)| a == b)
        .count();
    let changed = |text: &str| text.split('\n').count() - suffix;
    let mut a = before.split('\n').take(changed(before));
    let mut b = after.split('\n').take(changed(after));
    let mut out = String::new();
    let mut line = 0;
    let mut changes = 0;
    loop {
        let (old, new) = (a.next(), b.next());
        if old.is_none() && new.is_none() {
            break;
        }
        line += 1;
        if old == new {
            continue;
        }
        changes += 1;
        if changes > 80 {
            continue;
        }
        let common = old
            .unwrap_or_default()
            .chars()
            .zip(new.unwrap_or_default().chars())
            .take_while(|(a, b)| a == b)
            .count();
        let start = common.saturating_sub(24);
        let excerpt = |text: Option<&str>| match text {
            None => "∅".to_owned(),
            Some(text) => {
                let mut chars = text.chars().skip(start);
                let mut excerpt = chars.by_ref().take(80).collect::<String>();
                if start > 0 {
                    excerpt.insert(0, '…');
                }
                if chars.next().is_some() {
                    excerpt.push('…');
                }
                display_name(&excerpt)
            }
        };
        let _ = writeln!(
            out,
            "{} {line}\n− {}\n+ {}",
            tr("Line", "Строка"),
            excerpt(old),
            excerpt(new)
        );
    }
    if changes > 80 {
        let _ = write!(
            out,
            "… {} {}",
            tr("More differing lines", "Ещё различающихся строк"),
            changes - 80
        );
    }
    out
}

enum Mode {
    Loading,
    Edit,
    Review(String, Vec<u8>),
    Saving,
    Discard,
    Failed,
}

struct TextEditor {
    panel: WeakEntity<FilePanel>,
    channel: Arc<Sftp>,
    path: String,
    original: Option<Document>,
    format: Format,
    input: Entity<EditorState>,
    find: find::Find,
    _subscription: Subscription,
    mode: Mode,
    status: String,
    dirty: bool,
    readonly: bool,
    page: u64,
}

/// Exit can be requested while a modal editor in any window has focus.
/// The modal owns the document. Tracking it must not extend its lifetime.
#[derive(Default)]
struct OpenEditors(Vec<WeakEntity<TextEditor>>);

impl gpui::Global for OpenEditors {}

pub(crate) fn has_unsaved_edits(cx: &App) -> bool {
    cx.try_global::<OpenEditors>().is_some_and(|editors| {
        editors
            .0
            .iter()
            .filter_map(WeakEntity::upgrade)
            .any(|view| {
                let editor = view.read(cx);
                editor.dirty || matches!(editor.mode, Mode::Saving)
            })
    })
}

pub(super) fn open(panel: &Entity<FilePanel>, name: &str, window: &mut Window, cx: &mut App) {
    let source = panel.read(cx);
    let (Some(channel), Some(handle)) = (source.sftp(), source.handle().cloned()) else {
        return;
    };
    let path = source.child_path(name);
    let title = format!("{} · {}", display_name(&source.title()), display_name(name));
    let remote = channel.clone();
    let requested = path.clone();
    let load = handle.spawn(async move { remote.read_document(&requested).await });
    let view = cx.new(|cx| {
        let input = cx.new(|cx| {
            let input = EditorState::new(window, cx)
                .line_number(true)
                .folding(false)
                // Keep the native matcher. This document's replace actions
                // also check its encoded byte limit before changing the draft.
                .searchable(false);
            let lower = name.to_ascii_lowercase();
            let extension = lower.rsplit('.').next().unwrap_or_default();
            if lower == "dockerfile" || lower.starts_with("dockerfile.") || lower == "containerfile"
            {
                input.language("dockerfile")
            } else if extension == "json" || extension == "jsonl" {
                input.language("json")
            } else if matches!(
                extension,
                "ini" | "conf" | "toml" | "yaml" | "yml" | "env" | "properties"
            ) || lower.starts_with(".env.")
            {
                input.language("config")
            } else if matches!(
                extension,
                "sh" | "bash" | "bashrc" | "profile" | "zsh" | "zshrc"
            ) {
                input.language(shell_highlight::LANGUAGE)
            } else {
                input
            }
        });
        input.update(cx, |field, cx| {
            field.set_highlighter_factory(
                Rc::new(|language: &str| {
                    ShellHighlighter::for_document(language)
                        .map(|h| Box::new(h) as Box<dyn InputHighlighter>)
                }),
                cx,
            )
        });
        let subscription = cx.subscribe(
            &input,
            |this: &mut TextEditor, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change)
                    && matches!(this.mode, Mode::Edit)
                    && !this.readonly
                {
                    if this.find.open && this.advanced_mode() {
                        this.run_find(cx);
                    }
                    if !this.dirty
                        && this.original.as_ref().is_some_and(|doc| {
                            this.format.encode(&this.input.read(cx).value()).as_deref()
                                == Some(doc.bytes())
                        })
                    {
                        return;
                    }
                    this.dirty = true;
                    this.status.clear();
                    cx.notify();
                }
            },
        );
        TextEditor {
            panel: panel.downgrade(),
            channel,
            path,
            original: None,
            format: Format::default(),
            input,
            find: find::Find::new(window, cx),
            _subscription: subscription,
            mode: Mode::Loading,
            status: String::new(),
            dirty: false,
            readonly: true,
            page: 0,
        }
    });
    let editors = cx.default_global::<OpenEditors>();
    editors.0.retain(|editor| editor.upgrade().is_some());
    editors.0.push(view.downgrade());
    view.update(cx, |_, cx| {
        cx.spawn_in(window, async move |this, cx| {
            let loaded = load.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.mode = Mode::Failed;
                let doc = match loaded {
                    Ok(Ok(doc)) => doc,
                    _ => {
                        this.status = tr(
                            "Cannot read this remote file",
                            "Не удалось прочитать файл на сервере",
                        )
                        .into();
                        cx.notify();
                        return;
                    }
                };
                match Format::decode(doc.bytes(), doc.truncated()) {
                    Err(reason) => this.status = reason.to_owned(),
                    Ok((format, text)) => {
                        this.readonly = format.mixed || !doc.writable();
                        this.format = format;
                        this.original = Some(doc);
                        this.input.update(cx, |field, cx| {
                            field.set_value(text, window, cx);
                            field.focus(window, cx);
                        });
                        this.mode = Mode::Edit;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    });
    window.open_dialog(cx, move |dialog, _, cx| {
        dialog
            .keyboard(false)
            .overlay_closable(false)
            .close_button(false)
            .w(metrics::scaled(830., cx))
            .bg(cx.theme().popover)
            .rounded(metrics::RADIUS_OVERLAY)
            .title(div().truncate().child(title.clone()))
            .child(view.clone())
    });
}

impl TextEditor {
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.mode, Mode::Saving) {
            return;
        }
        if self.dirty {
            self.mode = Mode::Discard;
            cx.notify();
        } else {
            window.close_dialog(cx);
        }
    }

    fn review(&mut self, cx: &mut Context<Self>) {
        if self.readonly || !self.dirty || !matches!(self.mode, Mode::Edit) {
            return;
        }
        let Some(original) = self.original.as_ref() else {
            return;
        };
        let text = self.input.read(cx).value();
        if let Some(bytes) = self.format.encode(&text) {
            if bytes == original.bytes() {
                self.dirty = false;
                self.status = tr("No changes", "Нет изменений").into();
            } else if let Ok((_, before)) = Format::decode(original.bytes(), false) {
                self.mode = Mode::Review(preview(&before, &text), bytes);
            }
        } else {
            self.status = tr(
                "Check the 1 MiB limit, line endings and NUL characters",
                "Проверьте размер (до 1 МиБ), переносы строк и символы NUL",
            )
            .into();
        }
        cx.notify();
    }

    fn save(&mut self, keep_backup: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.mode, Mode::Review(..)) || self.readonly {
            return;
        }
        let Some(base) = self.original.clone() else {
            return;
        };
        let Mode::Review(_, bytes) = &self.mode else {
            return;
        };
        let data = bytes.clone();
        let Some(handle) = self.panel.upgrade().and_then(|panel| {
            let p = panel.read(cx);
            let channel = p.sftp()?;
            if !Arc::ptr_eq(&channel, &self.channel) {
                return None;
            }
            p.handle().cloned()
        }) else {
            self.mode = Mode::Edit;
            self.status = tr(
                "Connection changed. Copy your edits before closing.",
                "Подключение изменилось. Скопируйте текст перед закрытием.",
            )
            .into();
            cx.notify();
            return;
        };
        let path = self.path.clone();
        let channel = self.channel.clone();
        let save = handle.spawn(async move {
            channel
                .save_document_with_backup(&path, &base, &data, keep_backup)
                .await
        });
        self.mode = Mode::Saving;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let outcome = save.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.mode = Mode::Edit;
                this.status = match outcome {
                    Ok(Ok((doc, backup))) => {
                        this.original = Some(doc);
                        this.dirty = false;
                        if let Some(name) = backup {
                            format!(
                                "{} {name}",
                                tr(
                                    "Saved. Previous version in this folder",
                                    "Сохранено. Предыдущая версия в этой папке"
                                )
                            )
                        } else {
                            tr("Saved", "Сохранено").into()
                        }
                    }
                    Ok(Err(EditError::Conflict)) => tr(
                        "The file changed on the server. Copy your edits and reopen it.",
                        "Файл изменился на сервере. Скопируйте текст и откройте файл заново.",
                    )
                    .into(),
                    Ok(Err(EditError::Attributes)) => tr(
                        "Cannot preserve owner, group or permissions",
                        "Нельзя сохранить владельца, группу или права",
                    )
                    .into(),
                    Ok(Err(EditError::Recovery(name))) => format!(
                        "{} {name}",
                        tr(
                            "Check the file and recovery copy",
                            "Проверьте файл и резервную копию"
                        )
                    ),
                    Ok(Err(EditError::Backup(name))) => {
                        this.dirty = false;
                        this.readonly = true;
                        format!(
                            "{} {name}",
                            tr(
                                "Saved. Previous version remains in",
                                "Сохранено. Предыдущая версия осталась в"
                            )
                        )
                    }
                    _ => tr(
                        "Save not confirmed. Check the file on the server.",
                        "Запись не подтверждена. Проверьте файл на сервере.",
                    )
                    .into(),
                };
                if let Some(panel) = this.panel.upgrade() {
                    panel.update(cx, |p, cx| p.refresh(cx));
                }
                this.input.update(cx, |field, cx| field.focus(window, cx));
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for TextEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let prompt = matches!(self.mode, Mode::Review(..) | Mode::Discard);
        let busy = matches!(self.mode, Mode::Saving);
        let editable = matches!(self.mode, Mode::Edit) && !self.readonly;
        let subtitle = match &self.mode {
            Mode::Loading => tr("Reading…", "Чтение…"),
            Mode::Saving => tr(
                "Checking the original and saving…",
                "Проверка оригинала и сохранение…",
            ),
            Mode::Discard => tr(
                "Discard unsaved changes?",
                "Закрыть без сохранения изменений?",
            ),
            Mode::Review(..) => tr(
                "SFTP v3 replaces the file in two steps. You can keep a backup in this folder.",
                "SFTP v3 заменяет файл в два шага. Можно оставить копию в этой папке.",
            ),
            _ if !self.status.is_empty() => &self.status,
            _ if self.original.as_ref().is_some_and(Document::truncated) => tr(
                "Read only · 64 KiB pages · Search within this page",
                "Просмотр · Страницы по 64 КиБ · Поиск в пределах страницы",
            ),
            _ if self.format.mixed => tr(
                "Read only · Mixed or unsupported line endings",
                "Только чтение · Смешанные или неподдерживаемые переносы строк",
            ),
            _ if self.readonly => tr("Read only", "Только чтение"),
            _ if self.dirty => tr(
                "Unsaved · Ctrl+S to review · Locking discards this draft",
                "Есть изменения · Ctrl+S для проверки · При блокировке черновик исчезнет",
            ),
            _ => tr(
                "Ctrl+F to find · Ctrl+H to replace",
                "Ctrl+F для поиска · Ctrl+H для замены",
            ),
        };
        let encoding = self.format.encoding.label();
        let eol = if self.format.mixed {
            "—"
        } else if self.format.crlf {
            "CRLF"
        } else {
            "LF"
        };
        let confirm = match self.mode {
            Mode::Discard => tr("Discard", "Не сохранять"),
            Mode::Review(..) => tr("Save", "Сохранить"),
            _ => tr("Review changes", "Проверить изменения"),
        };
        v_flex()
            .id("sftp-editor")
            .test_support()
            .gap(metrics::SPACE_2)
            .capture_action(cx.listener(|this, _: &input::Search, window, cx| {
                cx.stop_propagation();
                this.show_find(false, window, cx);
            }))
            .capture_action(cx.listener(|this, _: &input::Replace, window, cx| {
                cx.stop_propagation();
                this.show_find(true, window, cx);
            }))
            .capture_action(cx.listener(|this, _: &input::Escape, window, cx| {
                if (this.find.open || this.find.line_open) && matches!(this.mode, Mode::Edit) {
                    cx.stop_propagation();
                    this.hide_find(window, cx);
                }
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let key = &event.keystroke;
                if key.key == "g" && key.modifiers.secondary() && matches!(this.mode, Mode::Edit) {
                    cx.stop_propagation();
                    this.show_line(window, cx);
                } else if key.key == "s" && key.modifiers.secondary() {
                    cx.stop_propagation();
                    this.review(cx);
                } else if key.key == "f3" && matches!(this.mode, Mode::Edit) {
                    cx.stop_propagation();
                    if this.find.open {
                        this.step_match(key.modifiers.shift, cx);
                    } else {
                        this.show_find(false, window, cx);
                    }
                } else if key.key == "escape" {
                    cx.stop_propagation();
                    if (this.find.open || this.find.line_open) && matches!(this.mode, Mode::Edit) {
                        this.hide_find(window, cx);
                    } else {
                        this.cancel_or_close(window, cx);
                    }
                }
            }))
            .child(
                h_flex()
                    .gap(metrics::SPACE_2)
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .text_size(metrics::FONT_SIZE_DENSE)
                            .text_color(cx.theme().muted_foreground)
                            .child(display_name(&self.path)),
                    )
                    .when(matches!(self.mode, Mode::Edit), |row| {
                        row.child(
                            ControlButton::new("sftp-editor-goto", ControlKind::Ghost)
                                .label(format!(
                                    "{} {}",
                                    tr("Line", "Строка"),
                                    self.input.read(cx).cursor_position().line + 1
                                ))
                                .tooltip(tr("Go to line · Ctrl+G", "Перейти к строке · Ctrl+G"))
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.show_line(window, cx)
                                })),
                        )
                        .child(
                            ControlButton::new("sftp-editor-find", ControlKind::Ghost)
                                .label(tr("Find", "Найти"))
                                .tooltip("Ctrl+F")
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.show_find(false, window, cx)
                                })),
                        )
                        .when(editable, |row| {
                            row.child(
                                ControlButton::new("sftp-editor-replace", ControlKind::Ghost)
                                    .label(tr("Replace", "Замена"))
                                    .tooltip("Ctrl+H")
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                        this.show_find(true, window, cx)
                                    })),
                            )
                        })
                    }),
            )
            .when(
                matches!(self.mode, Mode::Edit)
                    && self.original.as_ref().is_some_and(Document::truncated),
                |view| view.child(self.pages(cx)),
            )
            .when(
                self.find.line_open && matches!(self.mode, Mode::Edit),
                |view| view.child(self.line_bar(window, cx)),
            )
            .when(self.find.open && matches!(self.mode, Mode::Edit), |view| {
                view.child(self.find_bar(window, cx))
            })
            .when(self.original.is_some(), |this| {
                this.child(
                    Editor::new(&self.input)
                        .h(metrics::scaled(
                            if prompt
                                || self.find.open
                                || self.find.line_open
                                || self.original.as_ref().is_some_and(Document::truncated)
                            {
                                210.
                            } else {
                                290.
                            },
                            cx,
                        ))
                        .readonly(!editable)
                        .disabled(prompt || busy)
                        .aria_label(tr("Remote file", "Файл на сервере"))
                        .text_size(metrics::FONT_SIZE_DENSE)
                        .font_family(crate::terminal::fonts::JETBRAINS_MONO)
                        .rounded(metrics::RADIUS_CONTROL),
                )
            })
            .child(
                div()
                    .text_size(metrics::FONT_SIZE_DENSE)
                    .child(subtitle.to_owned()),
            )
            .when_some(
                match &self.mode {
                    Mode::Review(review, _) => Some(review.clone()),
                    _ => None,
                },
                |this, review| {
                    this.child(
                        div()
                            .id("sftp-review")
                            .test_support()
                            .max_h(metrics::scaled(130., cx))
                            .overflow_y_scroll()
                            .on_scroll_wheel(crate::panels::widgets::contain_scroll)
                            .font_family(crate::terminal::fonts::JETBRAINS_MONO)
                            .text_size(metrics::FONT_SIZE_DENSE)
                            .child(review),
                    )
                },
            )
            .child(
                h_flex()
                    .w_full()
                    .gap(metrics::SPACE_2)
                    .justify_end()
                    .child(
                        div()
                            .flex_1()
                            .text_size(metrics::FONT_SIZE_DENSE)
                            .text_color(cx.theme().muted_foreground)
                            .when(self.original.is_some(), |this| {
                                this.child(format!("{encoding} · {eol}"))
                            }),
                    )
                    .child(
                        ControlButton::new("sftp-editor-close", ControlKind::Neutral)
                            .label(if prompt {
                                tr("Back", "Назад")
                            } else {
                                tr("Close", "Закрыть")
                            })
                            .disabled(busy)
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.cancel_or_close(window, cx)
                            })),
                    )
                    .when(
                        matches!(self.mode, Mode::Review(..)) && !self.readonly,
                        |this| {
                            this.child(
                                ControlButton::new("sftp-editor-backup", ControlKind::Neutral)
                                    .label(tr("Save with backup", "Сохранить с копией"))
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                        this.save(true, window, cx)
                                    })),
                            )
                        },
                    )
                    .when(!self.readonly, |this| {
                        this.child(
                            ControlButton::new("sftp-editor-save", ControlKind::Accent)
                                .label(confirm)
                                .disabled(busy || !self.dirty)
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                    match this.mode {
                                        Mode::Discard => window.close_dialog(cx),
                                        Mode::Review(..) => this.save(false, window, cx),
                                        _ => this.review(cx),
                                    }
                                })),
                        )
                    }),
            )
    }
}

impl TextEditor {
    fn cancel_or_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.mode, Mode::Review(..) | Mode::Discard) {
            self.mode = Mode::Edit;
            self.input.update(cx, |field, cx| field.focus(window, cx));
            cx.notify();
        } else {
            self.close(window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn text_format_round_trip() {
        for raw in [
            "",
            "\u{feff}тест\r\nвторая\r\n",
            "plain\nno final line break",
            "🍕\r\n",
        ] {
            let (format, text) = Format::decode(raw.as_bytes(), false).unwrap();
            assert_eq!(format.encode(&text).unwrap(), raw.as_bytes());
        }
        let (format, _) = Format::decode(b"\xef\xbb\xbfline\r\n", false).unwrap();
        assert_eq!(format.encode("more\n").unwrap(), b"\xef\xbb\xbfmore\r\n");
        assert!(format.encode(&"x".repeat(EDIT_LIMIT)).is_none());
        assert!(format.encode("new\0data").is_none());
    }
    #[test]
    fn utf16_bom_and_surrogates_round_trip() {
        for codec in [Encoding::Utf16Le, Encoding::Utf16Be] {
            let encoded = codec.encode("🦀 тест\r\n");
            let (format, text) = Format::decode(&encoded, false).unwrap();
            assert_eq!(format.encode(&text).unwrap(), encoded);
            assert!(Format::decode(&encoded[..4], false).is_err());
            assert_eq!(Format::decode(&encoded[..4], true).unwrap().1, "");
            assert!(Format::decode(&encoded[..3], false).is_err());
        }
    }
    #[test]
    fn questionable_text_never_written() {
        for raw in [b"mixed\nlines\r\n".as_slice(), b"single\rCR"] {
            let (format, text) = Format::decode(raw, false).unwrap();
            assert!(format.mixed);
            assert!(format.encode(&text).is_none());
        }
        for raw in [b"a\0b".as_slice(), b"a\xffb", b"\xf0\x9f"] {
            assert!(Format::decode(raw, false).is_err());
        }
        assert_eq!(Format::decode(b"hi\xf0\x9f", true).unwrap().1, "hi");
        assert!(Format::decode(b"hi\xff", true).is_err());
    }
    #[test]
    fn inserted_and_removed_lines_do_not_repeat_the_rest_of_the_file() {
        let before = "start\nunchanged\n".repeat(200);
        let after = format!("new\n{before}");
        for diff in [preview(&before, &after), preview(&after, &before)] {
            assert!(diff.contains("new") && !diff.contains("unchanged"));
            assert!(diff.lines().count() <= 3);
        }
    }

    #[test]
    fn review_shows_a_bounded_changed_line() {
        let text = preview("a\nbefore\nunchanged", "a\nafter\nunchanged");
        assert!(text.contains("2\n− before\n+ after"));
        assert!(!text.contains("unchanged"));
        assert!(preview("a\n", "a").contains('∅'));
        assert!(preview("before", &"x".repeat(5000)).len() < 300);
    }
}
