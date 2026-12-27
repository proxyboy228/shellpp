//! The clipboard receives exactly the preview. No logs, names or paths.
use super::SettingsView;
use crate::{
    hosts::controls::{ControlButton, ControlKind},
    language::tr,
    theme::metrics,
};
use gpui::{
    AnyElement, ClickEvent, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    Styled as _, Window, div,
};
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::{h_flex, v_flex};
use std::path::Path;

#[cfg(windows)]
#[allow(unsafe_code)]
fn resident() -> Option<u64> {
    use windows_sys::Win32::System::{
        ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
        Threading::GetCurrentProcess,
    };
    let mut counters = PROCESS_MEMORY_COUNTERS::default();
    let size = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    // SAFETY: pseudo-handle for this process only. The writable structure lives through the call.
    let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, size) };
    (ok != 0).then_some(counters.WorkingSetSize as u64)
}
#[cfg(not(windows))]
fn resident() -> Option<u64> {
    std::fs::read_to_string("/proc/self/status")
        .ok()?
        .lines()
        .find_map(|line| {
            line.strip_prefix("VmRSS:")?
                .split_whitespace()
                .next()?
                .parse::<u64>()
                .ok()?
                .checked_mul(1024)
        })
}
fn is_link(metadata: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    metadata.is_symlink()
}

/// One budget per displayed total, shared by every branch. An incomplete
/// count is unavailable rather than a misleading partial measurement.
fn bytes(path: &Path, depth: u8) -> Option<u64> {
    // Check from the root down, including the profile directory itself.
    let parents = path.ancestors().skip(1).collect::<Vec<_>>();
    for parent in parents
        .into_iter()
        .rev()
        .filter(|p| !p.as_os_str().is_empty())
    {
        if is_link(&parent.symlink_metadata().ok()?) {
            return None;
        }
    }
    let mut budget = 8192;
    count_bytes(path, depth, &mut budget)
}

fn count_bytes(path: &Path, depth: u8, budget: &mut usize) -> Option<u64> {
    *budget = budget.checked_sub(1)?;
    let metadata = match path.symlink_metadata() {
        Ok(v) => v,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Some(0),
        _ => return None,
    };
    if is_link(&metadata) {
        return Some(0);
    }
    if metadata.is_file() {
        return Some(metadata.len());
    }
    if depth == 0 || !metadata.is_dir() {
        return None;
    }
    let mut size = 0u64;
    for entry in path.read_dir().ok()? {
        size = size.checked_add(count_bytes(&entry.ok()?.path(), depth - 1, budget)?)?;
    }
    Some(size)
}
/// Short fingerprint of the installed binary. No machine or profile identifiers.
fn build_id() -> Option<String> {
    static ID: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    ID.get_or_init(hash_binary).clone()
}

fn hash_binary() -> Option<String> {
    use blake2::{Blake2s256, Digest as _};
    use std::io::Read as _;
    let mut file = std::fs::File::open(std::env::current_exe().ok()?).ok()?;
    let mut digest = Blake2s256::new();
    let mut buf = vec![0u8; 65536];
    loop {
        let n = file.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        digest.update(&buf[..n]);
    }
    let id = u64::from_be_bytes(digest.finalize()[..8].try_into().ok()?);
    Some(format!("{id:016x}"))
}

fn mib(v: Option<u64>) -> String {
    v.map(|n| format!("{:.2} MiB", n as f64 / 1048576.))
        .unwrap_or_else(|| "—".into())
}

/// Allowlist only. Even the last error and timestamp are arbitrary strings.
fn sync_summary(status: Option<&shellpp_core::service::SyncStatus>) -> String {
    let Some(s) = status else {
        return "—".into();
    };
    let mode = if !s.bound {
        tr("local", "локально")
    } else if s.signed_in {
        tr("signed in", "вход выполнен")
    } else {
        tr("signed out", "вход не выполнен")
    };
    format!(
        "{mode} · {} {} · {} {}\n{} {} · {} {}",
        tr("pending", "в очереди"),
        s.pending,
        tr("rejected", "отклонено"),
        s.failed,
        tr("Conflicts", "Конфликты"),
        s.conflicts,
        tr("integrity warnings", "предупреждения о целостности"),
        s.integrity_warnings
    )
}

#[derive(Default)]
pub(super) struct Snapshot {
    build_id: Option<String>,
    rss: Option<u64>,
    sessions: usize,
    transfers: usize,
    sync: String,
    db: Option<u64>,
    logs: Option<u64>,
    recordings: Option<u64>,
}

impl SettingsView {
    pub(super) fn collect_diagnostics(&mut self, cx: &mut Context<Self>) {
        if self.diagnostic_job.is_some() {
            return;
        }
        self.diagnosis = None;
        let state = self.state.read(cx);
        let dirs = state.diagnostic_dirs();
        let sync = sync_summary(state.sync_status());
        let shells = crate::shell::all_shells(cx);
        let sessions: usize = shells.iter().map(|s| s.read(cx).active_sessions(cx)).sum();
        let transfers: usize = shells.iter().map(|s| s.read(cx).transfers_active(cx)).sum();
        self.diagnostic_job = Some(cx.spawn(async move |this, cx| {
            let report = cx
                .background_executor()
                .spawn(async move {
                    let (db, logs, records) = if let Some(d) = dirs {
                        (
                            bytes(&d.data.join("shellpp.db"), 0),
                            bytes(&d.logs, 3),
                            bytes(&d.data.join("recordings"), 4),
                        )
                    } else {
                        (None, None, None)
                    };
                    Snapshot {
                        build_id: build_id(),
                        rss: resident(),
                        sessions,
                        transfers,
                        sync,
                        db,
                        logs,
                        recordings: records,
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.diagnosis = Some(report);
                this.diagnostic_job = None;
                cx.notify();
            });
        }));
        cx.notify();
    }
}

impl Snapshot {
    pub(super) fn preview(&self, window: &Window, cx: &gpui::App) -> String {
        // The pinned GPUI Windows platform owns DirectXRenderer. The Linux
        // wgpu adapter does not expose the selected API via GpuSpecs.
        let backend = if cfg!(target_os = "windows") {
            "DirectX"
        } else if cfg!(target_os = "linux") {
            "wgpu"
        } else {
            "GPUI"
        };
        let gpu = match window.gpu_specs() {
            Some(spec) if spec.is_software_emulated => tr("software", "программный"),
            Some(_) => tr("hardware", "аппаратный"),
            None => tr("unknown", "неизвестно"),
        };
        let build = if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        };
        format!(
            concat!(
                "Shell++ {} · {} · {}\n{} / {}\nRSS  {}\n{}  {} · {}  {}\n",
                "{}  {}\n{}  {}\n{}  {}\n{}  {}\nGPUI  {} · {}\n{}  {:.0}%"
            ),
            env!("CARGO_PKG_VERSION"),
            build,
            self.build_id.as_deref().unwrap_or("—"),
            std::env::consts::OS,
            std::env::consts::ARCH,
            mib(self.rss),
            tr("Sessions", "Сессии"),
            self.sessions,
            tr("Transfers", "Передачи"),
            self.transfers,
            tr("Sync", "Синхронизация"),
            self.sync,
            tr("Database", "База данных"),
            mib(self.db),
            tr("Logs", "Журналы"),
            mib(self.logs),
            tr("Recordings", "Записи сессий"),
            mib(self.recordings),
            backend,
            gpu,
            tr("Zoom", "Масштаб"),
            crate::theme::zoom::current(cx) * 100.
        )
    }
}

impl SettingsView {
    pub(super) fn render_diagnostics(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let mut view = v_flex()
            .gap(metrics::SPACE_3)
            .child(super::layout::heading(tr("Diagnostics", "Диагностика"), cx))
            .child(crate::panels::widgets::caption(tr(
                "Only the report below is copied. It excludes names, paths, server addresses and log contents.",
                "Копируется только отчёт ниже. В нём нет имён, путей, адресов серверов и содержимого журналов.",
            ), cx));
        if let Some(data) = &self.diagnosis {
            let report = data.preview(window, cx);
            view = view
                .child(
                    div()
                        .id("diagnostics-preview")
                        .test_support()
                        .text_size(metrics::FONT_SIZE_BODY)
                        .child(report.clone()),
                )
                .child(
                    h_flex()
                        .flex_wrap()
                        .gap(metrics::SPACE_2)
                        .child(
                            ControlButton::new("diagnostics-copy", ControlKind::Accent)
                                .label(tr("Copy report", "Скопировать отчёт"))
                                .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                        report.clone(),
                                    ))
                                })),
                        )
                        .child(
                            ControlButton::new("diagnostics-refresh", ControlKind::Neutral)
                                .label(tr("Refresh", "Обновить"))
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.collect_diagnostics(cx)
                                })),
                        ),
                );
        } else {
            view = view.child(tr("Collecting…", "Сбор данных…"));
        }
        view.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_summary_contains_only_counts_and_account_state() {
        let private = "private.example.org".to_owned();
        let status = shellpp_core::service::SyncStatus {
            bound: true,
            signed_in: true,
            pending: 7,
            failed: 3,
            conflicts: 2,
            integrity_warnings: 1,
            email: Some(format!("me@{private}")),
            server_url: Some(format!("https://{private}")),
            last_error: Some(private.clone()),
            last_sync_at: Some(private),
            user_id: Some(uuid::Uuid::nil()),
            ..Default::default()
        };
        assert_eq!(
            sync_summary(Some(&status)),
            "signed in · pending 7 · rejected 3\nConflicts 2 · integrity warnings 1"
        );
        assert_eq!(sync_summary(None), "—");
        assert!(sync_summary(Some(&Default::default())).starts_with("local"));
    }

    #[test]
    fn directory_totals_have_a_shared_entry_limit_and_depth_limit() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        for folder in ["a", "b"] {
            let folder = root.join(folder);
            std::fs::create_dir(&folder).unwrap();
            std::fs::write(folder.join("test"), b"abc").unwrap();
        }
        assert_eq!(count_bytes(root, 2, &mut 5), Some(6));
        assert_eq!(count_bytes(root, 1, &mut 5), None);
        assert_eq!(count_bytes(root, 2, &mut 4), None);
    }

    #[cfg(unix)]
    #[test]
    fn links_and_cycles_never_contribute_to_directory_sizes() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        std::fs::write(root.join("test"), b"abc").unwrap();
        std::os::unix::fs::symlink(root, root.join("loop")).unwrap();
        std::os::unix::fs::symlink(root.join("test"), root.join("alias")).unwrap();
        assert_eq!(count_bytes(root, 1, &mut 4), Some(3));
        assert_eq!(bytes(&root.join("loop/test"), 0), None);
    }
}
