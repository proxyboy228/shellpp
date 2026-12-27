//! Compare the two loaded listings. A separate confirmation can queue only
//! regular files absent from the chosen destination.
use super::*;
use crate::language::tr;
use crate::sftp::display_name;
use crate::sftp::screen::SftpScreen;
use gpui::WeakEntity;
use gpui_kit::component::{
    WindowExt as _,
    button::{Button, ButtonVariants as _},
};
use std::collections::BTreeMap;

const MAX_ENTRIES: usize = 50_000;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Item {
    Missing,
    File(u64),
    Folder,
    Excluded,
}

impl Item {
    fn label(self) -> String {
        match self {
            Self::Missing | Self::Excluded => "—".into(),
            Self::File(bytes) => format!("{bytes} {}", tr("B", "Б")),
            Self::Folder => tr("Folder", "Папка").into(),
        }
    }
}

struct Difference {
    name: String,
    sides: [Item; 2],
}

impl Difference {
    fn missing_file(&self, from: usize, windows_target: bool) -> Option<u64> {
        match (self.sides[from], self.sides[1 - from]) {
            (Item::File(size), Item::Missing)
                if !windows_target
                    || shellpp_ssh::local_names::windows_safe_name(&self.name).is_none() =>
            {
                Some(size)
            }
            _ => None,
        }
    }

    fn group(&self) -> usize {
        match self.sides {
            [_, Item::Missing] => 0,
            [Item::Missing, _] => 1,
            _ => 2,
        }
    }
}

fn differences(entries: [&[Entry]; 2], hidden: [bool; 2]) -> (Vec<Difference>, usize) {
    // Index the complete listings. A hidden or ambiguous counterpart must
    // never turn a name into a candidate for copying to the other panel.
    let mut names = BTreeMap::new();
    for (side, entries) in entries.into_iter().enumerate() {
        for entry in entries {
            let item = &mut names
                .entry(entry.name.as_str())
                .or_insert([Item::Missing; 2])[side];
            *item = if *item != Item::Missing
                || (entry.hidden && !hidden[side])
                || !valid_name(&entry.name)
                || entry.name.contains(char::REPLACEMENT_CHARACTER)
            {
                Item::Excluded
            } else {
                match entry.kind {
                    Kind::File => Item::File(entry.size),
                    Kind::Folder => Item::Folder,
                    _ => Item::Excluded,
                }
            };
        }
    }
    let mut skipped = 0;
    let rows = names
        .into_iter()
        .filter_map(|(name, sides)| {
            if sides.contains(&Item::Excluded) {
                skipped += 1;
                return None;
            }
            (sides[0] != sides[1]).then(|| Difference {
                name: name.to_owned(),
                sides,
            })
        })
        .collect();
    (rows, skipped)
}

struct Comparison {
    screen: WeakEntity<SftpScreen>,
    panels: [WeakEntity<FilePanel>; 2],
    channels: [Option<std::sync::Weak<Sftp>>; 2],
    generations: [u64; 2],
    hidden: [bool; 2],
    rows: Vec<Difference>,
    skipped: usize,
    counts: [usize; 3],
    files: [usize; 2],
    bytes: [u64; 2],
    copy_from: Option<usize>,
    scroll: VirtualListScrollHandle,
}

impl FilePanel {
    fn can_compare(&self, cx: &App) -> bool {
        self.is_ready()
            && !self.path().is_empty()
            && self.load == Load::Idle
            && self.state.read(cx).is_unlocked()
    }

    pub(in crate::sftp) fn compare_folders(
        panels: [&Entity<Self>; 2],
        screen: WeakEntity<SftpScreen>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let sources = panels.map(|p| p.read(cx));
        if !sources.iter().all(|p| p.can_compare(cx)) {
            return crate::shell::show_toast(
                tr(
                    "Open a folder in each panel first",
                    "Сначала откройте папку в каждой панели",
                ),
                window,
                cx,
            );
        }
        if sources
            .iter()
            .any(|p| !p.filter.read(cx).value().trim().is_empty())
        {
            return crate::shell::show_toast(
                tr(
                    "Clear both folder filters before comparing",
                    "Перед сравнением очистите фильтры обеих панелей",
                ),
                window,
                cx,
            );
        }
        if sources.iter().any(|p| p.entries.len() > MAX_ENTRIES) {
            return crate::shell::show_toast(
                tr(
                    "Compare up to 50,000 entries per panel",
                    "Для сравнения доступно до 50 000 объектов в каждой панели",
                ),
                window,
                cx,
            );
        }
        let hidden = sources.map(|p| p.show_hidden);
        let channels = sources.map(|p| p.sftp().map(|s| Arc::downgrade(&s)));
        let generations = sources.map(|p| p.generation);
        let (rows, skipped) = differences(sources.map(|p| p.entries.as_slice()), hidden);
        let mut counts = [0; 3];
        let mut files = [0; 2];
        let mut bytes = [0_u64; 2];
        for row in &rows {
            counts[row.group()] += 1;
            for from in 0..2 {
                if let Some(size) =
                    row.missing_file(from, cfg!(windows) && sources[1 - from].is_local())
                {
                    files[from] += 1;
                    bytes[from] = bytes[from].saturating_add(size);
                }
            }
        }
        let view = cx.new(|cx| {
            for panel in panels {
                cx.observe(panel, |_, _, cx| cx.notify()).detach();
            }
            Comparison {
                screen,
                panels: panels.map(Entity::downgrade),
                channels,
                generations,
                hidden,
                rows,
                skipped,
                counts,
                files,
                bytes,
                copy_from: None,
                scroll: VirtualListScrollHandle::new(),
            }
        });
        window.open_dialog(cx, move |dialog, window, cx| {
            dialog
                .title(tr("Compare folders", "Сравнение папок"))
                .w(metrics::scaled(700., cx).min(window.viewport_size().width * 0.94))
                .child(view.clone())
        });
    }

    fn select_comparison(&mut self, names: BTreeSet<String>, cx: &mut Context<Self>) {
        self.area = None;
        self.selecting = false;
        self.selected = names;
        let first = self
            .rows
            .iter()
            .position(|row| self.selected.contains(&row.name));
        self.cursor = first.map(|ix| self.rows[ix].name.clone());
        self.anchor = self.cursor.clone();
        if let Some(ix) = first {
            let parent = usize::from(listing::parent(self.path(), self.style).is_some());
            self.scroll
                .scroll_to_item(ix + parent, gpui::ScrollStrategy::Nearest);
        }
        cx.notify();
        cx.emit(PanelEvent::Changed);
    }
}

impl Comparison {
    fn current(&self, cx: &App) -> Option<[Entity<FilePanel>; 2]> {
        self.screen.upgrade()?;
        let panels = [self.panels[0].upgrade()?, self.panels[1].upgrade()?];
        for (i, panel) in panels.iter().enumerate() {
            let p = panel.read(cx);
            if !p.can_compare(cx)
                || p.generation != self.generations[i]
                || p.show_hidden != self.hidden[i]
                || !p.is_local()
                    && !self.channels[i].as_ref().is_some_and(|original| {
                        p.sftp()
                            .is_some_and(|s| original.ptr_eq(&Arc::downgrade(&s)))
                    })
                || !p.filter.read(cx).value().trim().is_empty()
            {
                return None;
            }
        }
        Some(panels)
    }

    fn select(&self, include: impl Fn(&Difference) -> bool, window: &mut Window, cx: &mut App) {
        let Some(panels) = self.current(cx) else {
            return;
        };
        for (side, panel) in panels.iter().enumerate() {
            let names = self
                .rows
                .iter()
                .filter(|row| include(row) && row.sides[side] != Item::Missing)
                .map(|row| row.name.clone())
                .collect();
            panel.update(cx, |p, cx| p.select_comparison(names, cx));
        }
        window.close_dialog(cx);
    }

    fn confirm(&self, from: usize, window: &mut Window, cx: &mut App) {
        if self.copy_from != Some(from) || self.files[from] == 0 {
            return;
        }
        let Some(panels) = self.current(cx) else {
            return;
        };
        let source = panels[from].read(cx);
        let target = panels[1 - from].read(cx);
        let windows_target = cfg!(windows) && target.is_local();
        let names: BTreeMap<_, _> = self
            .rows
            .iter()
            .filter_map(|row| {
                row.missing_file(from, windows_target)
                    .map(|size| (row.name.as_str(), size))
            })
            .collect();
        let entries = source
            .rows
            .iter()
            .filter(|entry| {
                entry.kind == Kind::File && names.get(entry.name.as_str()) == Some(&entry.size)
            })
            .cloned()
            .collect::<Vec<_>>();
        if entries.len() != self.files[from]
            || target
                .entries
                .iter()
                .any(|entry| names.contains_key(entry.name.as_str()))
        {
            return crate::shell::show_toast(
                tr("Compare these folders again.", "Повторите сравнение папок."),
                window,
                cx,
            );
        }
        let side = source.side;
        window.close_dialog(cx);
        let _ = self.screen.update(cx, |screen, cx| {
            screen.copy_to_other(side, entries, true, window, cx);
        });
    }

    fn confirmation(
        &self,
        from: usize,
        panels: &[Entity<FilePanel>; 2],
        cx: &Context<Self>,
    ) -> AnyElement {
        let directions = [
            (
                "sftp-compare-to-right",
                tr("Left → right", "Слева → вправо"),
            ),
            ("sftp-compare-to-left", tr("Right → left", "Справа → влево")),
        ];
        let choose = h_flex().flex_wrap().gap(metrics::SPACE_2).children(
            directions.into_iter().enumerate().map(|(i, (id, label))| {
                let kind = if from == i {
                    ControlKind::Accent
                } else {
                    ControlKind::Neutral
                };
                ControlButton::new(id, kind)
                    .label(format!("{label} · {}", self.files[i]))
                    .disabled(self.files[i] == 0)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.copy_from = Some(i);
                        cx.notify();
                    }))
            }),
        );
        let muted = cx.theme().muted_foreground;
        let locations = [(from, tr("From", "Откуда")), (1 - from, tr("To", "Куда"))];
        let route = locations.map(|(i, label)| {
            let panel = panels[i].read(cx);
            let host = match panel.handle() {
                Some(handle) => {
                    let view = handle.view();
                    crate::shell::display_address(
                        view.username.as_deref(),
                        view.address.as_deref().unwrap_or(&view.title),
                        view.port,
                    )
                }
                None => panel.title().to_string(),
            };
            let path = format!("{} · {}", display_name(&host), display_name(panel.path()));
            v_flex()
                .child(
                    div()
                        .text_size(metrics::FONT_SIZE_DENSE)
                        .text_color(muted)
                        .child(label),
                )
                .child(div().child(path))
        });
        let summary = format!(
            "{} {} · {}",
            tr("Files", "Файлов"),
            self.files[from],
            listing::human_size(self.bytes[from])
        );
        let note = tr(
            "Only regular files at this level. No replacements or deletions. A name conflict stops that file.",
            "Только обычные файлы в текущей папке. Без замены и удаления. При совпадении имён остановится только этот файл.",
        );
        let back = ControlButton::new("sftp-compare-back", ControlKind::Ghost)
            .label(tr("Back", "Назад"))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.copy_from = None;
                cx.notify();
            }));
        let enqueue = ControlButton::new("sftp-compare-enqueue", ControlKind::Neutral)
            .label(tr("Add to queue", "Добавить в очередь"))
            .on_click(
                cx.listener(move |this, _: &ClickEvent, window, cx| this.confirm(from, window, cx)),
            );
        v_flex()
            .id("sftp-compare-confirm")
            .test_support()
            .gap(metrics::SPACE_3)
            .child(div().child(tr("Copy missing files", "Копирование недостающих файлов")))
            .child(choose)
            .children(route)
            .child(div().child(summary))
            .child(
                div()
                    .text_size(metrics::FONT_SIZE_DENSE)
                    .text_color(muted)
                    .child(note),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(metrics::SPACE_2)
                    .justify_end()
                    .child(back)
                    .child(enqueue),
            )
            .into_any_element()
    }
}

impl Render for Comparison {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(panels) = self.current(cx) else {
            return div()
                .child(tr(
                    "The listings changed. Compare again.",
                    "Списки изменились. Повторите сравнение.",
                ))
                .into_any_element();
        };
        if let Some(from) = self.copy_from {
            return self.confirmation(from, &panels, cx);
        }
        let height = metrics::to_px(metrics::HEIGHT_CONTROL, cx);
        let rows = v_virtual_list(
            cx.entity(),
            "sftp-compare-rows",
            Rc::new(vec![size(px(1.), height); self.rows.len()]),
            move |this, range, _, cx| {
                range
                    .filter_map(|index| {
                        let row = this.rows.get(index)?;
                        let name = display_name(&row.name);
                        let [left, right] = row.sides.map(Item::label);
                        let label = format!("{name} · {left} / {right}");
                        Some(
                            Button::new(SharedString::from(format!(
                                "sftp-compare-row-{}",
                                row.name
                            )))
                            .ghost()
                            .w_full()
                            .h(metrics::HEIGHT_CONTROL)
                            .accessibility_label(label.clone())
                            .tooltip(label)
                            .child(div().flex_1().min_w_0().truncate().child(name))
                            .children([left, right].map(|s| {
                                div()
                                    .w(gpui::relative(0.27))
                                    .truncate()
                                    .text_right()
                                    .text_size(metrics::FONT_SIZE_DENSE)
                                    .child(s)
                            }))
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                if let Some(selected) = this.rows.get(index) {
                                    this.select(|row| row.name == selected.name, window, cx);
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
        let muted = cx.theme().muted_foreground;
        let headings = [tr("Left", "Слева"), tr("Right", "Справа")];
        let actions = [
            ("sftp-compare-left", tr("Only on left", "Только слева")),
            ("sftp-compare-right", tr("Only on right", "Только справа")),
            ("sftp-compare-different", tr("Different", "Различаются")),
        ];
        let locations = panels.iter().enumerate().map(|(i, panel)| {
            let p = panel.read(cx);
            let path = format!(
                "{} · {} · {}",
                headings[i],
                display_name(&p.title()),
                display_name(p.path())
            );
            div().truncate().child(path)
        });
        let note = tr(
            "Exact names, types and file sizes in these folders only. Contents are not read.",
            "Сравниваются имена с учётом регистра, типы и размеры файлов. Содержимое файлов и вложенных папок не проверяется.",
        );
        let body = v_flex()
            .id("sftp-compare")
            .test_support()
            .gap(metrics::SPACE_3)
            .child(
                v_flex()
                    .text_size(metrics::FONT_SIZE_DENSE)
                    .children(locations),
            )
            .child(
                div()
                    .text_size(metrics::FONT_SIZE_DENSE)
                    .text_color(muted)
                    .child(note),
            )
            .when(self.skipped > 0, |view| {
                let skipped = tr(
                    "Skipped hidden, special or ambiguous names",
                    "Пропущено скрытых, особых или неоднозначных имён",
                );
                view.child(
                    div()
                        .text_size(metrics::FONT_SIZE_DENSE)
                        .text_color(muted)
                        .child(format!("{skipped} · {}", self.skipped)),
                )
            });
        if self.rows.is_empty() {
            return body
                .child(div().child(tr("No differences found", "Различий не найдено")))
                .into_any_element();
        }
        let header = h_flex()
            .px(metrics::SPACE_3)
            .text_size(metrics::FONT_SIZE_DENSE)
            .text_color(muted)
            .child(div().flex_1().child(tr("Name", "Имя")))
            .children(headings.map(|s| div().w(gpui::relative(0.27)).text_right().child(s)));
        let table = v_flex()
            .relative()
            .h((height * self.rows.len() as f32).min(window.viewport_size().height * 0.27))
            .child(rows)
            .child(Scrollbar::vertical(&self.scroll));
        let select = h_flex().flex_wrap().gap(metrics::SPACE_2).children(
            actions.into_iter().enumerate().map(|(i, (id, label))| {
                ControlButton::new(id, ControlKind::Neutral)
                    .label(format!("{label} · {}", self.counts[i]))
                    .disabled(self.counts[i] == 0)
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.select(|row| row.group() == i, window, cx);
                    }))
            }),
        );
        let hint = tr(
            "Select a row or a group in the panels",
            "Выделить строку или группу на панелях",
        );
        body.child(header)
            .child(table)
            .child(
                div()
                    .text_size(metrics::FONT_SIZE_DENSE)
                    .text_color(muted)
                    .child(hint),
            )
            .child(select)
            .when(self.files != [0, 0], |view| {
                let copy = ControlButton::new("sftp-compare-copy", ControlKind::Neutral)
                    .label(tr("Copy missing files…", "Копировать недостающие файлы…"))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.copy_from = Some(usize::from(this.files[0] == 0));
                        cx.notify();
                    }));
                view.child(h_flex().justify_end().child(copy))
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, size: u64) -> Entry {
        Entry {
            name: name.into(),
            kind: Kind::File,
            size,
            modified: None,
            permissions: None,
            local_path: None,
            hidden: false,
        }
    }

    #[test]
    fn comparison_is_case_sensitive_skips_ambiguous_pairs_and_ignores_folder_sizes() {
        let left = [
            file("a", 0),
            file("same", 11),
            file("hidden", 2),
            file("duplicate", 3),
            file("link", 1),
            file("type", 20),
            Entry {
                kind: Kind::Folder,
                ..file("folder", 123)
            },
        ];
        let right = [
            file("A", 0),
            file("same", 11),
            Entry {
                hidden: true,
                ..file("hidden", 1)
            },
            file("duplicate", 4),
            file("duplicate", 3),
            Entry {
                kind: Kind::Link { to_folder: false },
                ..file("link", 8)
            },
            Entry {
                kind: Kind::Folder,
                ..file("type", 20)
            },
            Entry {
                kind: Kind::Folder,
                ..file("folder", 456)
            },
        ];
        let (rows, skipped) = differences([&left, &right], [true, false]);
        assert_eq!(skipped, 3);
        assert_eq!(
            rows.iter()
                .map(|r| (r.name.as_str(), r.group()))
                .collect::<Vec<_>>(),
            [("A", 1), ("a", 0), ("type", 2)]
        );
        let (rows, skipped) = differences([&left, &right], [true; 2]);
        assert_eq!(skipped, 2);
        assert!(rows.iter().any(|r| r.name == "hidden" && r.group() == 2));
    }
}
