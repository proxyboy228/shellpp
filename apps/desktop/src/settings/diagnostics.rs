//! The clipboard receives exactly the preview. No logs, names or paths.
use super::SettingsView;
use crate::{
    hosts::controls::{ControlButton, ControlKind},
    language::tr,
    theme::metrics,
};
use gpui::{
    AnyElement, ClickEvent, Context, IntoElement, ParentElement as _, Styled as _, Window, div,
};
use gpui_kit::component::{h_flex, v_flex};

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
fn bytes(path: &std::path::Path, depth: u8) -> Option<u64> {
    let metadata = match path.symlink_metadata() {
        Ok(v) => v,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Some(0),
        _ => return None,
    };
    if metadata.is_symlink() {
        return Some(0);
    }
    if metadata.is_file() {
        return Some(metadata.len());
    }
    if depth == 0 {
        return None;
    }
    let mut size = 0u64;
    for entry in path.read_dir().ok()? {
        size = size.checked_add(bytes(&entry.ok()?.path(), depth - 1)?)?;
    }
    Some(size)
}
/// Short fingerprint of the installed binary. No machine or profile identifiers.
fn build_id() -> Option<String> {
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

impl SettingsView {
    pub(super) fn collect_diagnostics(&mut self, cx: &mut Context<Self>) {
        self.diagnosis = None;
        let state = self.state.read(cx);
        let dirs = state.diagnostic_dirs();
        let sync = state
            .sync_status()
            .map(|s| {
                format!(
                    "signed in = {}, pending = {}, failed = {}",
                    s.signed_in, s.pending, s.failed
                )
            })
            .unwrap_or_else(|| "local".to_owned());
        let sessions: usize = crate::shell::all_shells(cx)
            .iter()
            .map(|s| s.read(cx).active_sessions(cx))
            .sum();
        let transfers: usize = crate::shell::all_shells(cx)
            .iter()
            .map(|s| s.read(cx).transfers_active(cx))
            .sum();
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
                    let build = if cfg!(debug_assertions) {
                        "debug"
                    } else {
                        "release"
                    };
                    let id = build_id().unwrap_or_else(|| "—".into());
                    format!(
                        concat!(
                            "Shell++ {} · {} · {}\n{} / {}\nRSS  {}\nSessions  {}\n",
                            "Transfers  {}\nSync  {}\nDatabase  {}\nLogs  {}\nRecordings  {}"
                        ),
                        env!("CARGO_PKG_VERSION"),
                        build,
                        id,
                        std::env::consts::OS,
                        std::env::consts::ARCH,
                        mib(resident()),
                        sessions,
                        transfers,
                        sync,
                        mib(db),
                        mib(logs),
                        mib(records)
                    )
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.diagnosis = Some(report);
                cx.notify();
            });
        }));
        cx.notify();
    }
    pub(super) fn render_diagnostics(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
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
            Some(spec) if spec.is_software_emulated => "software",
            Some(_) => "hardware",
            None => "unknown",
        };
        let mut view = v_flex()
            .gap(metrics::SPACE_3)
            .child(super::label(tr("Diagnostics", "Диагностика"), cx));
        if let Some(data) = &self.diagnosis {
            let report = format!(
                "{data}\nGPUI  {backend} · {gpu}\nZoom  {:.0}%",
                crate::theme::zoom::current(cx) * 100.
            );
            view = view.child(div().child(report.clone())).child(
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
