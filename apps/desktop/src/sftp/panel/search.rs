//! Read-only search. A result only navigates to its parent, never launches a file.
use super::*;
use crate::language::tr;
use crate::sftp::display_name;
use gpui::WeakEntity;
use gpui_kit::component::{
    WindowExt as _,
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Instant, SystemTime};

const MAX_VISITS: usize = 50_000;
const MAX_DIRS: usize = 2048;
const MAX_DEPTH: usize = 32;
const MAX_RESULTS: usize = 500;
const TIME_LIMIT: Duration = Duration::from_secs(120);

struct Query {
    name: String,
    min: u64,
    max: u64,
    since: Option<u64>,
    hidden: bool,
    recursive: bool,
}

impl Query {
    fn parse(inputs: [&str; 4], hidden: bool, recursive: bool, now: u64) -> Option<Self> {
        let [name, min, max, days] = inputs.map(str::trim);
        let number = |value: &str, default| {
            if value.is_empty() {
                Some(default)
            } else {
                value.parse::<u64>().ok()
            }
        };
        let min = number(min, 0)?;
        let max = number(max, u64::MAX)?;
        let days = number(days, 0)?;
        if min > max || name.len() > 255 || days > 36500 {
            return None;
        }
        Some(Self {
            name: name.to_lowercase(),
            min,
            max,
            since: (days > 0).then(|| now.saturating_sub(days * 86400)),
            hidden,
            recursive,
        })
    }
}

struct Hit {
    parent: String,
    name: String,
    size: u64,
    modified: Option<u64>,
}

#[derive(Default)]
struct Results {
    hits: Vec<Hit>,
    skipped: usize,
    visited: usize,
    limited: bool,
}

struct Walk {
    query: Query,
    stack: Vec<(String, usize)>,
    dirs: usize,
    found: Results,
    stop: Arc<AtomicBool>,
    started: Instant,
}

impl Walk {
    fn new(query: Query, root: String, stop: Arc<AtomicBool>) -> Self {
        Self {
            query,
            stack: vec![(root, 0)],
            dirs: 1,
            found: Results::default(),
            stop,
            started: Instant::now(),
        }
    }

    fn running(&mut self) -> bool {
        if self.found.visited >= MAX_VISITS
            || self.found.hits.len() >= MAX_RESULTS
            || self.started.elapsed() >= TIME_LIMIT
        {
            self.found.limited = true;
            return false;
        }
        !self.stop.load(Ordering::Relaxed)
    }

    fn visit(&mut self, parent: &str, depth: usize, style: PathStyle, entry: Entry) {
        self.found.visited += 1;
        if entry.hidden && !self.query.hidden {
            return;
        }
        let name = entry.name;
        if !valid_name(&name)
            || name.trim() != name
            || name.contains('\u{fffd}')
            || name.len() + parent.len() + 1 > 4096
            || display_name(&name) != name
        {
            self.found.skipped += 1;
            return;
        }
        if entry.kind == Kind::Folder && self.query.recursive {
            if depth >= MAX_DEPTH || self.dirs >= MAX_DIRS {
                self.found.limited = true;
            } else {
                self.stack.push((join(parent, &name, style), depth + 1));
                self.dirs += 1;
            }
        } else if entry.kind == Kind::File
            && (self.query.min..=self.query.max).contains(&entry.size)
            && self
                .query
                .since
                .is_none_or(|since| entry.modified.is_some_and(|time| time >= since))
            && name.to_lowercase().contains(&self.query.name)
        {
            self.found.hits.push(Hit {
                parent: parent.to_owned(),
                name,
                size: entry.size,
                modified: entry.modified,
            });
        }
    }

    fn local(mut self) -> Result<Results, String> {
        while let Some((dir, depth)) = self.stack.pop() {
            if !self.running() {
                break;
            }
            let entries = std::fs::symlink_metadata(&dir).and_then(|meta| {
                if !meta.is_dir() || reparse(&meta) {
                    return Err(std::io::ErrorKind::NotADirectory.into());
                }
                std::fs::read_dir(&dir)
            });
            let entries = match entries {
                Ok(entries) => entries,
                Err(error) if depth == 0 => return Err(error.to_string()),
                Err(_) => {
                    self.found.skipped += 1;
                    continue;
                }
            };
            for item in entries {
                if !self.running() {
                    break;
                }
                let Some((name, meta)) = item.ok().and_then(|item| {
                    Some((item.file_name().into_string().ok()?, item.metadata().ok()?))
                }) else {
                    self.found.visited += 1;
                    self.found.skipped += 1;
                    continue;
                };
                let kind = if reparse(&meta) {
                    Kind::Other
                } else if meta.is_dir() {
                    Kind::Folder
                } else if meta.is_file() {
                    Kind::File
                } else {
                    Kind::Other
                };
                self.visit(
                    &dir,
                    depth,
                    local_style(),
                    Entry {
                        hidden: local::hidden(&name, &meta),
                        name,
                        kind,
                        size: meta.len(),
                        modified: meta
                            .modified()
                            .ok()
                            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                            .map(|age| age.as_secs()),
                        permissions: None,
                        local_path: None,
                    },
                );
            }
        }
        Ok(self.found)
    }

    async fn remote(mut self, sftp: &Sftp) -> Result<Results, String> {
        let mut reader = sftp
            .directory_reader()
            .await
            .map_err(|error| error.to_string())?;
        while let Some((dir, depth)) = self.stack.pop() {
            if !self.running() {
                break;
            }
            let result = reader
                .visit(&dir, |entry| {
                    self.visit(&dir, depth, PathStyle::Posix, local::from_remote(&entry));
                    self.running()
                })
                .await;
            if let Err(error) = result {
                if depth == 0
                    || matches!(
                        error,
                        shellpp_ssh::SftpError::ConnectionLost | shellpp_ssh::SftpError::Timeout
                    )
                {
                    return Err(error.to_string());
                }
                self.found.skipped += 1;
            }
        }
        Ok(self.found)
    }
}

fn reparse(meta: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    meta.file_type().is_symlink()
}

struct Worker {
    stop: Arc<AtomicBool>,
    abort: Option<tokio::task::AbortHandle>,
    _task: Task<()>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(abort) = self.abort.take() {
            abort.abort();
        }
    }
}

struct Search {
    panel: WeakEntity<FilePanel>,
    generation: u64,
    fields: [Entity<InputState>; 4],
    recursive: bool,
    worker: Option<Worker>,
    note: String,
    hits: Vec<Hit>,
    scroll: VirtualListScrollHandle,
}

impl FilePanel {
    pub(super) fn find_files(panel: &Entity<Self>, window: &mut Window, cx: &mut App) {
        let source = panel.read(cx);
        if !source.is_ready() || source.path().is_empty() || !source.state.read(cx).is_unlocked() {
            return;
        }
        let generation = source.generation;
        let filter = source.filter.read(cx).value().to_string();
        let state = source.state.clone();
        let view = cx.new(|cx| {
            let fields = [filter, String::new(), String::new(), String::new()].map(|value| {
                let field = cx.new(|cx| InputState::new(window, cx).default_value(value));
                cx.subscribe(
                    &field,
                    |this: &mut Search, _, event: &InputEvent, cx| match event {
                        InputEvent::PressEnter { .. } => this.start(cx),
                        InputEvent::Change => this.reset(cx),
                        _ => {}
                    },
                )
                .detach();
                field
            });
            cx.subscribe(
                &state,
                |this: &mut Search, state, _: &crate::state::AppStateEvent, cx| {
                    if !state.read(cx).is_unlocked() {
                        this.reset(cx);
                    }
                },
            )
            .detach();
            cx.observe(panel, |this: &mut Search, _, cx| {
                if this.source(cx).is_none() {
                    this.reset(cx);
                }
            })
            .detach();
            fields[0].update(cx, |field, cx| field.focus(window, cx));
            Search {
                panel: panel.downgrade(),
                generation,
                fields,
                recursive: true,
                worker: None,
                note: String::new(),
                hits: Vec::new(),
                scroll: VirtualListScrollHandle::new(),
            }
        });
        window.open_dialog(cx, move |dialog, window, cx| {
            dialog
                .title(tr("Find files", "Найти файлы"))
                .w(metrics::scaled(680., cx).min(window.viewport_size().width * 0.94))
                .child(view.clone())
        });
    }
}

impl Search {
    fn source(&self, cx: &App) -> Option<Entity<FilePanel>> {
        let panel = self.panel.upgrade()?;
        let source = panel.read(cx);
        (source.generation == self.generation
            && source.state.read(cx).is_unlocked()
            && source.is_ready())
        .then_some(panel)
    }

    fn query(&self, cx: &App) -> Option<Query> {
        let panel = self.source(cx)?;
        let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
        let fields = self
            .fields
            .each_ref()
            .map(|field| field.read(cx).value().to_string());
        Query::parse(
            fields.each_ref().map(String::as_str),
            panel.read(cx).show_hidden,
            self.recursive,
            now,
        )
    }

    fn reset(&mut self, cx: &mut Context<Self>) {
        self.worker = None;
        self.note.clear();
        self.hits.clear();
        cx.notify();
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        if self.worker.is_some() {
            return;
        }
        let (Some(panel), Some(query)) = (self.source(cx), self.query(cx)) else {
            return;
        };
        let source = panel.read(cx);
        let stop = Arc::new(AtomicBool::new(false));
        let walk = Walk::new(query, source.path().to_owned(), stop.clone());
        let (work, abort) = if source.is_local() {
            (cx.background_spawn(async move { walk.local() }), None)
        } else if let (Some(sftp), Some(handle)) = (source.sftp(), source.handle()) {
            let job = handle.spawn(async move {
                tokio::time::timeout(TIME_LIMIT, walk.remote(&sftp))
                    .await
                    .unwrap_or_else(|_| Err(shellpp_ssh::SftpError::Timeout.to_string()))
            });
            let abort = job.abort_handle();
            (
                cx.background_spawn(async move {
                    job.await
                        .unwrap_or_else(|_| Err(shellpp_ssh::SftpError::ConnectionLost.to_string()))
                }),
                Some(abort),
            )
        } else {
            return;
        };
        self.reset(cx);
        let task = cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.worker = None;
                if this.source(cx).is_none() {
                    return;
                }
                this.note = match result {
                    Ok(found) => {
                        this.hits = found.hits;
                        this.scroll.scroll_to_item(0, gpui::ScrollStrategy::Top);
                        format!(
                            "{} {} · {} {} · {} {}{}",
                            tr("Found", "Найдено"),
                            this.hits.len(),
                            tr("Checked", "Проверено"),
                            found.visited,
                            tr("Skipped", "Пропущено"),
                            found.skipped,
                            if found.limited {
                                tr(" · Limit reached", " · Достигнут лимит")
                            } else {
                                ""
                            }
                        )
                    }
                    Err(reason) => strings::failed(tr("Search", "Поиск"), &reason),
                };
                cx.notify();
            });
        });
        self.worker = Some(Worker {
            stop,
            abort,
            _task: task,
        });
        cx.notify();
    }

    fn reveal(&self, hit: &Hit, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = self.source(cx) else { return };
        let filter = panel.read(cx).filter.clone();
        filter.update(cx, |field, cx| field.set_value("", window, cx));
        panel.update(cx, |panel, cx| {
            panel.go(&hit.parent, cx);
            panel.reveal = Some(hit.name.clone());
        });
        window.close_dialog(cx);
    }
}

impl Render for Search {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(panel) = self.source(cx) else {
            return div()
                .child(tr(
                    "Folder changed. Start a new search.",
                    "Папка изменилась. Начните новый поиск.",
                ))
                .into_any_element();
        };
        let source = panel.read(cx);
        let location = format!(
            "{} · {}",
            display_name(&source.title()),
            display_name(source.path())
        );
        let valid = self.query(cx).is_some();
        let running = self.worker.is_some();
        let field = |index: usize, id: &'static str, label: &'static str| {
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(metrics::SPACE_1)
                .child(div().text_size(metrics::FONT_SIZE_DENSE).child(label))
                .child(widgets::text_input(
                    &self.fields[index],
                    id,
                    !valid && index > 0,
                    window,
                    cx,
                ))
        };
        let height = metrics::to_px(metrics::HEIGHT_CONTROL, cx);
        let style = source.style;
        let rows = v_virtual_list(
            cx.entity(),
            "sftp-search-results",
            Rc::new(vec![size(px(1.), height); self.hits.len()]),
            move |this, range, _, cx| {
                range
                    .filter_map(|index| {
                        let hit = this.hits.get(index)?;
                        let path = join(&hit.parent, &hit.name, style);
                        let title = display_name(&path);
                        let label = format!(
                            "{} · {}",
                            listing::human_size(hit.size),
                            date_text(hit.modified)
                        );
                        let id = SharedString::from(format!("sftp-search-result-{path}"));
                        Some(
                            Button::new(id)
                                .ghost()
                                .w_full()
                                .h(metrics::HEIGHT_CONTROL)
                                .accessibility_label(title.clone())
                                .tooltip(title)
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .child(display_name(&hit.name)),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(display_name(&hit.parent)),
                                )
                                .child(
                                    div()
                                        .text_size(metrics::FONT_SIZE_CAPTION)
                                        .text_color(cx.theme().muted_foreground)
                                        .child(label),
                                )
                                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    if let Some(hit) = this.hits.get(index)
                                        && join(&hit.parent, &hit.name, style) == path
                                    {
                                        this.reveal(hit, window, cx);
                                    }
                                }))
                                .into_any_element(),
                        )
                    })
                    .collect::<Vec<_>>()
            },
        )
        .track_scroll(&self.scroll)
        .size_full();
        v_flex().id("sftp-search").test_support().gap(metrics::SPACE_3)
            .child(div().truncate().text_color(cx.theme().muted_foreground).child(location))
            .child(field(0, "sftp-search-name", tr("Name contains", "Часть имени")))
            .child(h_flex().gap(metrics::SPACE_2)
                .child(field(1, "sftp-search-min", tr("Min bytes", "От, байт")))
                .child(field(2, "sftp-search-max", tr("Max bytes", "До, байт")))
                .child(field(3, "sftp-search-days", tr("Modified in last N days", "Изменён за N дней"))))
            .when(!valid, |view| view.child(widgets::error_text(
                tr("Use whole numbers, a minimum up to the maximum and at most 36500 days.",
                    "Введите целые числа. Минимум не должен превышать максимум. Предел — 36500 дней."), cx)))
            .child(h_flex().gap(metrics::SPACE_2)
                .child(Checkbox::new("sftp-search-recursive").checked(self.recursive)
                    .label(tr("Include subfolders", "Включая подпапки"))
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.recursive = *checked;
                        this.reset(cx);
                    })))
                .child(div().flex_1())
                .child(ControlButton::new("sftp-search-close", ControlKind::Ghost)
                    .label(tr("Close", "Закрыть")).on_click(|_, window, cx| window.close_dialog(cx)))
                .child(ControlButton::new("sftp-search-start", if running {ControlKind::Neutral} else {ControlKind::Accent})
                    .label(if running {tr("Stop", "Остановить")} else {tr("Search", "Найти")})
                    .disabled(!valid)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if running {
                            this.reset(cx);
                            this.note = tr("Search stopped", "Поиск остановлен").into();
                        } else {
                            this.start(cx);
                        }
                    }))))
            .child(div().id("sftp-search-status").test_support().text_size(metrics::FONT_SIZE_DENSE).text_color(cx.theme().muted_foreground)
                .child(if running {tr("Searching…", "Поиск…").to_owned()} else if !self.note.is_empty() {self.note.clone()} else if source.show_hidden {
                    tr("Includes hidden files. Links are skipped.", "Включая скрытые файлы. Ссылки пропускаются.").to_owned()
                } else {
                    tr("Hidden items and links are skipped.", "Скрытые объекты и ссылки пропускаются.").to_owned()
                }))
            .when(!self.hits.is_empty(), |view| view.child(v_flex().relative()
                .h((height * self.hits.len() as f32).min(window.viewport_size().height * 0.28))
                .child(rows)
                .child(Scrollbar::vertical(&self.scroll))))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_honors_caps_name_size_age_and_cancel() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("docs");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("Example.LOG"), b"abcd").unwrap();
        std::fs::write(dir.join("tiny.log"), b"a").unwrap();
        std::fs::write(dir.join("other.txt"), b"abcd").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&dir, root.path().join("loop")).unwrap();
        let walk = |recursive, now| {
            Walk::new(
                Query::parse([".log", "2", "4", "1"], false, recursive, now).unwrap(),
                root.path().to_str().unwrap().into(),
                Arc::default(),
            )
        };
        let results = walk(true, 0).local().unwrap();
        assert_eq!(results.hits.len(), 1);
        assert_eq!(results.hits[0].name, "Example.LOG");
        assert!(walk(true, u64::MAX).local().unwrap().hits.is_empty());
        assert!(walk(false, 0).local().unwrap().hits.is_empty());
        let cancelled = walk(true, 0);
        cancelled.stop.store(true, Ordering::Relaxed);
        assert_eq!(cancelled.local().unwrap().visited, 0);
        let mut capped = walk(true, 0);
        capped.found.visited = MAX_VISITS;
        assert!(capped.local().unwrap().limited);
        assert!(Query::parse(["", "5", "2", ""], false, false, 0).is_none());
        assert!(Query::parse(["", "", "", "-1"], false, false, 0).is_none());
    }
}
