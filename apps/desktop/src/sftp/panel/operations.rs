//! Explicit, bounded operations on the selected folder and regular files.
use gpui::prelude::*;
use gpui::{App, Context, Entity, Window, div};
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{Disableable as _, WindowExt as _, h_flex, v_flex};
use shellpp_ssh::{EntryKind, Sftp, SftpError};
use std::collections::BTreeSet;
use std::path::Path;
use std::rc::Rc;

use super::{FilePanel, Kind, listing, strings, valid_name};
use crate::hosts::controls::{ControlButton, ControlKind};
use crate::language::tr;
use crate::panels::widgets;
use crate::sftp::display_name;
use crate::theme::metrics;

/// A server may return a directory cycle or a pathological tree. Never
/// follow symbolic links or count directories as regular file data.
const LIMIT: usize = 250_000;
#[derive(Default, Debug, PartialEq, Eq)]
struct Total {
    files: usize,
    folders: usize,
    bytes: u64,
    skipped: usize,
}
impl Total {
    fn bounded(&self, queued: usize) -> Result<(), String> {
        if self.files + self.folders + self.skipped + queued > LIMIT {
            return Err(tr("Over 250,000 entries", "Больше 250 000 объектов").into());
        }
        Ok(())
    }
    fn add(&mut self, len: u64) -> Result<(), String> {
        self.files += 1;
        self.bytes = self
            .bytes
            .checked_add(len)
            .ok_or_else(|| crate::language::label(strings::LIST_FAILED).to_owned())?;
        Ok(())
    }
    fn text(&self) -> String {
        format!(
            "{} · {} {} · {} {} · {} {}",
            listing::human_size(self.bytes),
            self.files,
            tr("files", "файлов"),
            self.folders,
            tr("folders", "папок"),
            self.skipped,
            tr("skipped", "пропущено")
        )
    }
}
fn local_size(root: &Path) -> Result<Total, String> {
    let io = |e: std::io::Error| e.to_string();
    let mut total = Total::default();
    let mut stack = vec![root.to_owned()];
    while let Some(dir) = stack.pop() {
        let meta = std::fs::symlink_metadata(&dir).map_err(io)?;
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt as _;
            if meta.file_attributes() & 0x400 != 0 {
                total.skipped += 1;
                continue;
            }
        }
        if !meta.is_dir() {
            total.skipped += 1;
            continue;
        }
        total.folders += 1;
        for item in std::fs::read_dir(dir).map_err(io)? {
            let item = item.map_err(io)?;
            let attrs = item.metadata().map_err(io)?;
            if attrs.is_dir() {
                stack.push(item.path());
            } else if attrs.is_file() {
                total.add(attrs.len())?;
            } else {
                total.skipped += 1;
            }
            total.bounded(stack.len())?;
        }
    }
    Ok(total)
}
async fn remote_size(sftp: &Sftp, root: String) -> Result<Total, String> {
    let io = |e: SftpError| e.to_string();
    let mut total = Total::default();
    let mut stack = vec![root];
    while let Some(dir) = stack.pop() {
        if sftp.stat(&dir).await.map_err(io)?.kind != EntryKind::Dir {
            total.skipped += 1;
            continue;
        }
        total.folders += 1;
        for item in sftp.list(&dir).await.map_err(io)? {
            match item.kind {
                EntryKind::Dir if valid_name(&item.name) && dir.len() + item.name.len() < 4096 => {
                    stack.push(shellpp_ssh::sftp::join(&dir, &item.name))
                }
                EntryKind::File => total.add(item.size)?,
                _ => total.skipped += 1,
            }
            total.bounded(stack.len())?;
        }
    }
    Ok(total)
}

/// Expand placeholders in the pattern only. Literal braces in the source
/// name must never be treated as placeholders in a second pass.
fn rename_plan(
    names: &[String],
    taken: &BTreeSet<String>,
    pattern: &str,
) -> Result<Vec<(String, String)>, &'static str> {
    if names.len() < 2 || names.len() > 500 || pattern.len() > 255 || pattern.trim().is_empty() {
        return Err(crate::language::label(strings::NAME_INVALID));
    }
    let mut planned = BTreeSet::new();
    let mut pairs = Vec::new();
    for (index, old) in names.iter().enumerate() {
        let new = pattern
            .replace("{n}", &(index + 1).to_string())
            .replace("{name}", old);
        if !valid_name(&new)
            || new.len() > 255
            || new.trim() != new
            || display_name(&new) != new
            || (cfg!(windows) && shellpp_ssh::local_names::windows_safe_name(&new).is_some())
        {
            return Err(crate::language::label(strings::NAME_INVALID));
        }
        if old == &new {
            continue;
        }
        let key = new.to_lowercase();
        if taken.contains(&key) || !planned.insert(key) {
            return Err(crate::language::label(strings::NAME_TAKEN));
        }
        pairs.push((old.clone(), new));
    }
    if pairs.is_empty() {
        return Err(tr("No changes", "Нет изменений"));
    }
    Ok(pairs)
}

fn partial(count: usize, reason: String) -> String {
    format!("{} {count}. {reason}", tr("Renamed", "Переименовано"))
}

fn move_file(old: &str, new: &str) -> Result<(), String> {
    let meta = std::fs::symlink_metadata(old).map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err(crate::language::label(strings::NAME_INVALID).into());
    }
    #[cfg(windows)]
    {
        super::rename_without_replace(old, new)
    }
    #[cfg(not(windows))]
    {
        // Exclusive creation even when another process creates the target
        // after the preview. If unlink fails the contents are still safe.
        std::fs::hard_link(old, new).map_err(|e| e.to_string())?;
        std::fs::remove_file(old).map_err(|e| e.to_string())
    }
}

impl FilePanel {
    pub(crate) fn folder_size(&self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let path = self.child_path(name);
        let work = if self.is_local() {
            cx.background_spawn(async move { local_size(Path::new(&path)) })
        } else if let (Some(sftp), Some(handle)) = (self.sftp(), self.handle()) {
            let job = handle.spawn(async move { remote_size(&sftp, path).await });
            cx.background_spawn(async move {
                job.await.unwrap_or_else(|_| {
                    Err(crate::language::label(strings::LIST_FAILED).to_owned())
                })
            })
        } else {
            return;
        };
        let name = display_name(name);
        crate::shell::show_toast(
            tr("Calculating folder size…", "Вычисление размера папки…"),
            window,
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let text = match work.await {
                Ok(total) => total.text(),
                Err(e) => display_name(&e),
            };
            let _ = this.update_in(cx, |this, window, cx| {
                if this.state.read(cx).is_unlocked() {
                    crate::shell::show_toast(format!("{name} · {text}"), window, cx);
                }
            });
        })
        .detach();
    }

    fn rename_many(
        &mut self,
        generation: u64,
        pairs: &[(String, String)],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if generation != self.generation || !self.is_ready() {
            crate::shell::show_toast(
                tr(
                    "Folder changed. Review the names again.",
                    "Папка изменилась. Снова проверьте имена.",
                ),
                window,
                cx,
            );
            return;
        }
        let paths = pairs
            .iter()
            .map(|(old, new)| (self.child_path(old), self.child_path(new)))
            .collect::<Vec<_>>();
        let remote = paths.clone();
        self.operate(
            crate::language::label(strings::RENAME_FAILED),
            move || {
                for (i, (old, new)) in paths.iter().enumerate() {
                    move_file(old, new).map_err(|reason| partial(i, reason))?;
                }
                Ok(())
            },
            move |sftp| {
                Box::pin(async move {
                    for (i, (old, new)) in remote.iter().enumerate() {
                        if !matches!(sftp.stat(new).await, Err(SftpError::NotFound)) {
                            return Err(partial(
                                i,
                                crate::language::label(strings::NAME_TAKEN).into(),
                            ));
                        }
                        if !sftp
                            .stat(old)
                            .await
                            .is_ok_and(|e| e.kind == EntryKind::File)
                        {
                            return Err(partial(
                                i,
                                crate::language::label(strings::NAME_INVALID).into(),
                            ));
                        }
                        sftp.rename(old, new)
                            .await
                            .map_err(|e| partial(i, e.to_string()))?;
                    }
                    Ok(())
                })
            },
            window,
            cx,
        );
    }

    pub(crate) fn batch_dialog(panel: &Entity<Self>, window: &mut Window, cx: &mut App) {
        let source = panel.read(cx);
        let generation = source.generation;
        let entries = source.selection();
        if entries.len() < 2 || entries.len() > 500 || entries.iter().any(|e| e.kind != Kind::File)
        {
            return;
        }
        let names = entries.into_iter().map(|e| e.name).collect::<Vec<_>>();
        let taken = source
            .entries
            .iter()
            .map(|e| e.name.to_lowercase())
            .collect::<BTreeSet<_>>();
        let panel = panel.downgrade();
        let input = cx.new(|cx| InputState::new(window, cx).default_value("{n}-{name}"));
        input.update(cx, |field, cx| field.focus(window, cx));
        let subscription = window.subscribe(&input, cx, |_, event: &InputEvent, window, _| {
            if matches!(event, InputEvent::Change) {
                window.refresh();
            }
        });
        window.open_dialog(cx,move |dialog,window,cx|{
            let _=&subscription;
            let plan=rename_plan(&names,&taken,&input.read(cx).value());
            let error=plan.as_ref().err().copied();
            let pairs=Rc::new(plan.unwrap_or_default());
            let target=panel.clone();
            let title=format!("{} · {}",tr("Batch rename","Массовое переименование"),pairs.len());
            dialog.w(metrics::scaled(660.,cx)).title(title)
                .child(v_flex().gap(metrics::SPACE_2)
                    .child(tr("{n} number · {name} full file name","{n} номер · {name} полное имя файла"))
                    .child(widgets::text_input(&input,"sftp-batch-pattern",error.is_some(),window,cx))
                    .when_some(error,|this,msg|this.child(widgets::error_text(msg,cx)))
                    .child(v_flex().id("sftp-batch-preview").test_support()
                        .max_h(metrics::scaled(260., cx))
                        .overflow_y_scroll()
                        .on_scroll_wheel(widgets::contain_scroll)
                        .children(pairs.iter().map(|(a,b)|div().flex_none().text_size(metrics::FONT_SIZE_DENSE).child(format!("{} → {}",display_name(a),display_name(b))))))
                    .child(div().text_size(metrics::FONT_SIZE_DENSE).child(tr("Stops on the first error. Completed renames are kept.","При первой ошибке операция остановится. Уже изменённые имена сохранятся."))))
                .footer(h_flex().w_full().justify_end().gap(metrics::SPACE_2)
                    .child(ControlButton::new("sftp-batch-cancel",ControlKind::Neutral).label(crate::language::label(strings::CANCEL)).on_click(|_,w,cx|w.close_dialog(cx)))
                    .child(ControlButton::new("sftp-batch-submit",ControlKind::Accent).label(crate::language::label(strings::RENAME)).disabled(error.is_some())
                        .on_click(move |_,w,cx|{
                            let _=target.update(cx,|p,cx|p.rename_many(generation,&pairs,w,cx));
                            w.close_dialog(cx);
                        })))
        });
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preview_rejects_collisions_and_invalid_names() {
        let names = vec!["a".to_owned(), "b{n}".to_owned()];
        let taken = BTreeSet::from(["a".into(), "b{n}".into(), "1-a".into()]);
        for bad in ["../{name}", "same", "{n}-{name}", "{name}", "A"] {
            assert!(rename_plan(&names, &taken, bad).is_err());
        }
        let plan = rename_plan(&names, &taken, "{name}-{n}").unwrap();
        assert_eq!(plan[1].1, "b{n}-2");
    }
    #[test]
    fn recursive_sizes_and_safe_rename() {
        let root = tempfile::tempdir().unwrap();
        let a = root.path().join("a");
        let b = root.path().join("b");
        std::fs::create_dir(root.path().join("d")).unwrap();
        std::fs::write(&a, b"first").unwrap();
        std::fs::write(&b, b"second").unwrap();
        std::fs::write(root.path().join("d/c"), b"1234").unwrap();
        assert!(move_file(a.to_str().unwrap(), b.to_str().unwrap()).is_err());
        assert_eq!(std::fs::read(&b).unwrap(), b"second");
        let size = local_size(root.path()).unwrap();
        assert_eq!((size.folders, size.files, size.bytes), (2, 3, 15));
    }
}
