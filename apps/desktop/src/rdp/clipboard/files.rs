//! Explicit file exchange for one RDP screen. Only a user gesture can open
//! this dialog. A clipboard offer is not authority to touch the filesystem.
mod io;

use super::Screen;
use crate::hosts::controls::{ControlButton, ControlKind};
use crate::language::tr;
use crate::theme::{self, metrics};
use gpui::prelude::*;
use gpui::{
    App, ClickEvent, ClipboardEntry, ClipboardItem, Context, EntityId, PathPromptOptions,
    SharedString, Task, WeakEntity, Window, div,
};
use gpui_kit::TestSupportExt as _;
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Icon, WindowExt as _, checkbox::Checkbox, h_flex, v_flex,
};
use shellpp_rdp::{ClipboardFile, PasteKey};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(any(target_os = "linux", test))]
pub(super) const TEXT_CONFIRM_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

pub(super) fn external_paths(item: &ClipboardItem) -> Option<Vec<PathBuf>> {
    item.entries().iter().find_map(|entry| match entry {
        ClipboardEntry::ExternalPaths(paths) => Some(
            paths
                .paths()
                .iter()
                .take(ClipboardFile::MAX_FILES + 1)
                .cloned()
                .collect(),
        ),
        _ => None,
    })
}

#[cfg(all(target_os = "linux", not(test)))]
pub(super) fn linux_paths() -> Result<Option<Vec<PathBuf>>, ()> {
    let mut clipboard = arboard::Clipboard::new().map_err(|_| ())?;
    match clipboard.get().file_list() {
        Ok(paths) => Ok(Some(paths)),
        Err(arboard::Error::ContentNotAvailable) => Ok(None),
        Err(_) => Err(()),
    }
}

type SendFiles = Box<dyn Fn(Vec<ClipboardFile>, Option<PasteKey>) -> bool>;

pub(in crate::rdp) struct Exchange {
    endpoint: SharedString,
    send: SendFiles,
    dialog: Option<WeakEntity<Request>>,
    // The X11 owner must stay alive after the dialog is dismissed.
    #[cfg(not(test))]
    owner: Option<arboard::Clipboard>,
}

impl Exchange {
    pub(in crate::rdp) fn new(
        endpoint: SharedString,
        send: impl Fn(Vec<ClipboardFile>, Option<PasteKey>) -> bool + 'static,
    ) -> Self {
        Self {
            endpoint,
            send: Box::new(send),
            dialog: None,
            #[cfg(not(test))]
            owner: None,
        }
    }

    fn current(&self, id: EntityId) -> bool {
        self.dialog
            .as_ref()
            .is_some_and(|request| request.entity_id() == id)
    }

    pub(super) fn cancel(&mut self, cx: &mut App) {
        if let Some(dialog) = self.dialog.take() {
            let _ = dialog.update(cx, |request, cx| {
                request.cancel();
                cx.notify();
            });
        }
    }

    pub(in crate::rdp) fn window_inactive(&mut self, cx: &mut App) {
        if self
            .dialog
            .as_ref()
            .and_then(WeakEntity::upgrade)
            .is_some_and(|request| match request.read(cx).state {
                State::Busy => true,
                #[cfg(any(target_os = "linux", test))]
                State::UnverifiedText(_) => true,
                _ => false,
            })
        {
            self.cancel(cx);
        }
    }

    fn open(&mut self, state: State, window: &mut Window, cx: &mut Context<Screen>) {
        self.cancel(cx);
        let pick = matches!(&state, State::Local(paths) if paths.is_empty());
        let request = Request::open(
            Some(cx.weak_entity()),
            self.endpoint.clone(),
            state,
            window,
            cx,
        );
        self.dialog = Some(request.downgrade());
        if pick {
            request.update(cx, |request, cx| request.pick(window, cx));
        }
    }

    pub(in crate::rdp) fn choose(&mut self, window: &mut Window, cx: &mut Context<Screen>) {
        self.open(State::Local(Vec::new()), window, cx);
    }

    #[cfg(any(target_os = "linux", test))]
    pub(super) fn confirm_text(
        &mut self,
        send: impl FnOnce(&App) -> bool + 'static,
        window: &mut Window,
        cx: &mut Context<Screen>,
    ) {
        self.open(State::UnverifiedText(Box::new(send)), window, cx);
    }

    pub(super) fn offer(
        &mut self,
        paths: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Screen>,
    ) {
        if io::allowed_paths(&paths) {
            self.open(State::Local(paths), window, cx);
        } else {
            crate::shell::show_toast(invalid_files(), window, cx);
        }
    }

    pub(super) fn receive(
        &mut self,
        files: Vec<ClipboardFile>,
        window: &mut Window,
        cx: &mut Context<Screen>,
    ) {
        if ClipboardFile::valid_batch(&files) {
            self.open(State::Remote(files, None), window, cx);
        }
    }

    #[cfg(not(test))]
    fn copy_saved(&mut self, paths: &[PathBuf], _: &mut App) -> bool {
        if self.owner.is_none() {
            self.owner = arboard::Clipboard::new().ok();
        }
        self.owner
            .as_mut()
            .is_some_and(|clipboard| clipboard.set().file_list(paths).is_ok())
    }

    #[cfg(test)]
    fn copy_saved(&mut self, paths: &[PathBuf], cx: &mut App) -> bool {
        cx.write_to_clipboard(ClipboardItem {
            entries: vec![ClipboardEntry::ExternalPaths(gpui::ExternalPaths(
                paths.iter().cloned().collect(),
            ))],
        });
        true
    }
}

fn invalid_files() -> &'static str {
    tr(
        "Choose up to 16 regular files with distinct names, 16 MiB total. Links and folders are not supported.",
        "Выберите до 16 обычных файлов с разными именами, всего до 16 МиБ. Ссылки и папки не поддерживаются.",
    )
}

enum State {
    #[cfg(any(target_os = "linux", test))]
    UnverifiedText(Box<dyn FnOnce(&App) -> bool>),
    Local(Vec<PathBuf>),
    Remote(Vec<ClipboardFile>, Option<PathBuf>),
    Busy,
    Notice(String),
}

struct Request {
    screen: Option<WeakEntity<Screen>>,
    endpoint: SharedString,
    state: State,
    copy_paths: bool,
    stop: Arc<AtomicBool>,
    task: Option<Task<()>>,
}

#[cfg(feature = "screenshots")]
pub(crate) fn preview_files(receiving: bool, window: &mut Window, cx: &mut App) {
    let names = ["Deployment notes.md", "Project.zip", "Network.png"];
    let state = if receiving {
        State::Remote(
            names
                .into_iter()
                .zip([2800, 123000, 48000])
                .map(|(name, size)| ClipboardFile::new(name.into(), vec![0; size]).unwrap())
                .collect(),
            Some(PathBuf::from("Downloads")),
        )
    } else {
        State::Local(
            names
                .map(|name| PathBuf::from("Documents").join(name))
                .into(),
        )
    };
    Request::open(None, "office.example.org:3389".into(), state, window, cx);
}

impl Drop for Request {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

impl Request {
    fn open(
        screen: Option<WeakEntity<Screen>>,
        endpoint: SharedString,
        state: State,
        window: &mut Window,
        cx: &mut App,
    ) -> gpui::Entity<Self> {
        let title = match &state {
            #[cfg(any(target_os = "linux", test))]
            State::UnverifiedText(_) => tr("Send text to RDP?", "Отправить текст в RDP?"),
            State::Local(..) => tr("Paste files into RDP", "Вставка файлов в RDP"),
            _ => tr("Save files from RDP", "Сохранение файлов из RDP"),
        };
        let request = cx.new(|_cx| {
            #[cfg(any(target_os = "linux", test))]
            let task = matches!(state, State::UnverifiedText(_)).then(|| {
                _cx.spawn_in(window, async move |request, cx| {
                    cx.background_executor().timer(TEXT_CONFIRM_TIMEOUT).await;
                    let _ = request.update_in(cx, |request: &mut Self, _, cx| {
                        if matches!(request.state, State::UnverifiedText(_)) {
                            request.cancel();
                            cx.notify();
                        }
                    });
                })
            });
            #[cfg(not(any(target_os = "linux", test)))]
            let task = None;
            Self {
                screen,
                state,
                endpoint,
                copy_paths: false,
                stop: Arc::default(),
                task,
            }
        });
        let view = request.clone();
        let stop = request.read(cx).stop.clone();
        window.open_dialog(cx, move |dialog, window, cx| {
            let stop = stop.clone();
            dialog
                .title(title)
                // Escape and backdrop dismissal can run a closing animation.
                // Revoke authority before the view itself is dropped.
                .on_close(move |_, _, _| stop.store(true, Ordering::Release))
                .w(metrics::scaled(560., cx).min(window.viewport_size().width * 0.90))
                .child(view.clone())
        });
        request
    }

    fn cancel(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.task = None;
        self.endpoint = SharedString::default();
        self.state = State::Notice(tr("Transfer cancelled", "Передача отменена").into());
    }

    fn with_exchange(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
        run: impl FnOnce(&mut Exchange, &mut App) -> bool,
    ) -> bool {
        let Some(screen) = &self.screen else {
            return false;
        };
        let id = cx.entity_id();
        !self.stop.load(Ordering::Acquire)
            && screen
                .update(cx, |screen, cx| {
                    screen
                        .file_exchange(window, cx)
                        .is_some_and(|exchange| exchange.current(id) && run(exchange, cx))
                })
                .unwrap_or(false)
    }

    fn pick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.screen.is_none() {
            return;
        }
        let local = matches!(self.state, State::Local(..));
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: local,
            directories: !local,
            multiple: local,
            prompt: Some(
                if local {
                    tr("Choose files", "Выбрать файлы")
                } else {
                    tr("Choose folder", "Выбрать папку")
                }
                .into(),
            ),
        });
        self.task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = picker.await;
            let _ = this.update_in(cx, |request, window, cx| {
                if request.stop.load(Ordering::Acquire) {
                    return;
                }
                let Ok(Ok(Some(mut paths))) = result else {
                    if matches!(&request.state, State::Local(current) if current.is_empty()) {
                        window.close_dialog(cx);
                    }
                    return;
                };
                match &mut request.state {
                    State::Local(current) if io::allowed_paths(&paths) => *current = paths,
                    State::Remote(_, dir) if paths.len() == 1 => *dir = paths.pop(),
                    _ => request.state = State::Notice(invalid_files().into()),
                }
                cx.notify();
            });
        }));
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.with_exchange(window, cx, |_, _| true) {
            self.cancel();
            cx.notify();
            return;
        }
        let stop = self.stop.clone();
        match std::mem::replace(&mut self.state, State::Busy) {
            #[cfg(any(target_os = "linux", test))]
            State::UnverifiedText(send) => {
                if send(cx) {
                    window.close_dialog(cx);
                } else {
                    self.state = State::Notice(
                        tr(
                            "Could not send text. Copy it again.",
                            "Не удалось отправить текст. Скопируйте его ещё раз.",
                        )
                        .into(),
                    );
                }
            }
            State::Local(paths) if !paths.is_empty() => {
                let read = cx.background_spawn(async move { io::read(paths, &stop) });
                self.task = Some(cx.spawn_in(window, async move |this, cx| {
                    let result = read.await;
                    let _ = this.update_in(cx, |request, window, cx| {
                        if request.stop.load(Ordering::Acquire) {
                            return;
                        }
                        if let Some(files) = result {
                            if request.with_exchange(window, cx, |exchange, _| {
                                (exchange.send)(files, Some(PasteKey::V))
                            }) {
                                window.close_dialog(cx);
                                return;
                            }
                            request.state = State::Notice(
                                tr(
                                    "Could not send the files. Try again.",
                                    "Не удалось отправить файлы. Повторите попытку.",
                                )
                                .into(),
                            );
                        } else {
                            request.state = State::Notice(invalid_files().into());
                        }
                        cx.notify();
                    });
                }));
            }
            State::Remote(files, Some(folder)) => {
                let save = cx.background_spawn(async move { io::save(&folder, &files, &stop) });
                self.task = Some(cx.spawn_in(window, async move |this, cx| {
                    let result = save.await;
                    let _ = this.update_in(cx, |request, window, cx| {
                        if request.stop.load(Ordering::Acquire) {
                            return;
                        }
                        let saved = tr("Files saved", "Сохранено файлов");
                        let message = match result {
                            Ok(paths) if request.copy_paths && !request.with_exchange(window, cx,
                                |exchange, cx| exchange.copy_saved(&paths, cx)) =>
                                tr("Saved files. Could not update your clipboard.",
                                   "Файлы сохранены. Не удалось обновить буфер обмена.").to_owned(),
                            Ok(paths) => format!("{saved} · {}", paths.len()),
                            Err(n) => format!("{saved} · {n}. {}", tr(
                                "Check names, free space and hard link support. Nothing was replaced.",
                                "Проверьте имена, место и поддержку жёстких ссылок. Ничего не заменено.",
                            )),
                        };
                        window.close_dialog(cx);
                        crate::shell::show_toast(message, window, cx);
                    });
                }));
            }
            previous => self.state = previous,
        }
        cx.notify();
    }
}

fn file_row(name: &str, size: Option<usize>, cx: &App) -> gpui::Div {
    let executable = crate::sftp::runnable_extension(name).is_some();
    let icon = if executable {
        IconName::TriangleAlert
    } else {
        IconName::FileText
    };
    let tint = if executable {
        cx.theme().warning
    } else {
        cx.theme().muted_foreground
    };
    h_flex()
        .gap(metrics::SPACE_2)
        .child(
            Icon::new(icon)
                .size(metrics::FONT_SIZE_HEADING)
                .flex_none()
                .text_color(tint),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(crate::sftp::display_name(name)),
        )
        .when_some(size, |row, size| {
            row.child(
                div()
                    .flex_none()
                    .text_size(metrics::FONT_SIZE_DENSE)
                    .text_color(cx.theme().muted_foreground)
                    .child(crate::sftp::listing::human_size(size as u64)),
            )
        })
}

impl Render for Request {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let cancel = ControlButton::new("rdp-files-cancel", ControlKind::Ghost)
            .label(if matches!(self.state, State::Notice(_)) {
                tr("Close", "Закрыть")
            } else {
                tr("Cancel", "Отмена")
            })
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.cancel();
                window.close_dialog(cx);
            }));
        let list = v_flex()
            .p(metrics::SPACE_3)
            .gap(metrics::SPACE_2)
            .rounded(metrics::RADIUS_CONTROL)
            .bg(theme::tokens(cx).bg_input.hsla())
            .border_1()
            .border_color(cx.theme().input);
        let mut body = v_flex()
            .gap(metrics::SPACE_3)
            .when(!self.endpoint.is_empty(), |v| {
                v.child(
                    h_flex()
                        .gap(metrics::SPACE_2)
                        .child(
                            Icon::new(IconName::Monitor)
                                .size(metrics::FONT_SIZE_HEADING)
                                .flex_none()
                                .text_color(muted),
                        )
                        .child(div().min_w_0().child(self.endpoint.clone())),
                )
            });
        let mut destination = None;
        let submit = match &self.state {
            #[cfg(any(target_os = "linux", test))]
            State::UnverifiedText(_) => {
                body = body.child(div().child(tr(
                    "The system cannot verify the clipboard format. Only continue if you copied plain text that you want to share with this server.",
                    "Не удалось проверить формат буфера обмена. Продолжайте, только если скопировали обычный текст и хотите передать его этому серверу.",
                )));
                Some(tr("Send text", "Отправить текст"))
            }
            State::Local(paths) => {
                let note = tr(
                    "Only names and contents are sent. Up to 16 files and 16 MiB in total.",
                    "На сервер передаются только имена и содержимое. До 16 файлов общим размером до 16 МиБ.",
                );
                body = body
                    .child(
                        list.children(
                            paths
                                .iter()
                                .map(|path| file_row(&path.to_string_lossy(), None, cx)),
                        ),
                    )
                    .child(
                        div()
                            .text_size(metrics::FONT_SIZE_DENSE)
                            .text_color(muted)
                            .child(note),
                    );
                (!paths.is_empty()).then(|| tr("Paste files", "Вставить файлы"))
            }
            State::Remote(files, folder) => {
                let note = tr(
                    "Existing files will not be replaced. Open saved files only if you trust the sender.",
                    "Существующие файлы останутся на месте. Открывайте файлы только от надёжного отправителя.",
                );
                let choose = ControlButton::new("rdp-files-folder", ControlKind::Neutral)
                    .icon(IconName::FolderOpen)
                    .label(tr("Choose folder…", "Выбрать папку…"))
                    .on_click(
                        cx.listener(|this, _: &ClickEvent, window, cx| this.pick(window, cx)),
                    );
                let copy = Checkbox::new("rdp-files-copy-paths")
                    .checked(self.copy_paths)
                    .label(tr(
                        "Also copy saved files to my clipboard",
                        "Также скопировать файлы в мой буфер обмена",
                    ))
                    .on_change(cx.listener(|this, value: &bool, _, cx| {
                        this.copy_paths = *value;
                        cx.notify();
                    }));
                body = body
                    .child(
                        list.children(
                            files
                                .iter()
                                .map(|file| file_row(file.name(), Some(file.bytes().len()), cx)),
                        ),
                    )
                    .child(
                        div()
                            .text_size(metrics::FONT_SIZE_DENSE)
                            .text_color(muted)
                            .child(note),
                    );
                destination =
                    Some(
                        v_flex()
                            .flex_none()
                            .gap(metrics::SPACE_2)
                            .child(h_flex().gap(metrics::SPACE_2).child(choose).when_some(
                                folder.as_ref(),
                                |v, path| {
                                    v.child(
                                        div().min_w_0().flex_1().truncate().child(
                                            crate::sftp::display_name(&path.to_string_lossy()),
                                        ),
                                    )
                                },
                            ))
                            .child(copy),
                    );
                folder
                    .is_some()
                    .then(|| tr("Save files", "Сохранить файлы"))
            }
            State::Busy => {
                body = body.child(div().child(tr("Transferring files…", "Передача файлов…")));
                None
            }
            State::Notice(message) => {
                body = body.child(div().child(message.clone()));
                None
            }
        };
        let buttons = h_flex()
            .flex_none()
            .flex_wrap()
            .gap(metrics::SPACE_2)
            .justify_end()
            .child(cancel)
            .when_some(submit, |footer, label| {
                footer.child(
                    ControlButton::new("rdp-files-submit", ControlKind::Accent)
                        .label(label)
                        .on_click(
                            cx.listener(|this, _: &ClickEvent, window, cx| this.submit(window, cx)),
                        ),
                )
            });
        v_flex()
            .id("rdp-files-dialog")
            .test_support()
            .max_h(window.viewport_size().height * 0.68)
            .gap(metrics::SPACE_3)
            .child(
                div()
                    .id("rdp-files-scroll")
                    .test_support()
                    .min_h_0()
                    .overflow_y_scroll()
                    .on_scroll_wheel(crate::panels::widgets::contain_scroll)
                    .child(body),
            )
            .children(destination)
            .child(buttons)
    }
}
