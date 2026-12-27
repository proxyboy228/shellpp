//! One operation across every Settings dialog and the Help menu.
//! Downloading can outlive a view. Only a separate, explicit action can
//! commit the staged package, even when automatic checks are enabled.

use std::process::{ChildStdin, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{App, Global};
use shellpp_core::Core;

use super::download::{self, DownloadError};
use super::{CheckError, Found, Outcome, install};

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) enum Status {
    #[default]
    Idle,
    Checking,
    Current,
    CheckFailed(CheckError),
    Downloading(u64, u64),
    Preparing,
    Ready,
    Failed(Failure),
    Restarting,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Failure {
    Network,
    Invalid,
    Unsupported,
    Location,
    Files,
    Busy,
}

#[derive(Default)]
pub(crate) struct Operation {
    status: Status,
    cancel: Option<Arc<AtomicBool>>,
    staged: Option<install::Staged>,
    restart: Option<ChildStdin>,
}

impl Global for Operation {}

pub(crate) fn status(cx: &App) -> Status {
    cx.try_global::<Operation>()
        .map(|o| o.status)
        .unwrap_or_default()
}

impl Status {
    pub(crate) fn busy(self) -> bool {
        matches!(
            self,
            Self::Checking
                | Self::Downloading(..)
                | Self::Preparing
                | Self::Ready
                | Self::Restarting
                | Self::Failed(Failure::Busy)
        )
    }
}

fn begin(status: Status, cx: &mut App) -> Arc<AtomicBool> {
    let cancel = Arc::new(AtomicBool::new(false));
    cx.set_global(Operation {
        status,
        cancel: Some(cancel.clone()),
        ..Default::default()
    });
    cancel
}

fn finish(status: Status, cx: &mut App) {
    cx.set_global(Operation {
        status,
        ..Default::default()
    });
}

#[cfg(test)]
pub(crate) fn simulate(status: Status, cx: &mut App) {
    finish(status, cx);
}

pub(crate) fn cancel(cx: &mut App) {
    if status(cx) == Status::Restarting {
        return;
    }
    if let Some(flag) = cx
        .try_global::<Operation>()
        .and_then(|op| op.cancel.as_ref())
    {
        flag.store(true, Ordering::Release);
    }
    finish(Status::Idle, cx);
}

pub(crate) fn source_changed(cx: &mut App) {
    cancel(cx);
    cx.set_global(Found(None));
}

fn source(core: Option<&Core>) -> String {
    let values = core
        .and_then(|core| core.settings_get().ok())
        .unwrap_or_default();
    super::manifest_url(&values.into_iter().collect())
}

pub(crate) fn check_now(
    core: Option<Arc<Core>>,
    cx: &mut App,
    notify: impl FnOnce(Result<Outcome, CheckError>, &mut App) + 'static,
) {
    if status(cx).busy() {
        return;
    }
    let url = source(core.as_deref());
    let cancel = begin(Status::Checking, cx);
    let task = cx.background_executor().spawn(async move {
        let result = super::check(&url, super::current_version());
        (url, result)
    });
    cx.spawn(async move |cx| {
        let (url, result) = task.await;
        cx.update(|cx| {
            if cancel.load(Ordering::Acquire) {
                return;
            }
            if url != source(core.as_deref()) {
                source_changed(cx);
                return;
            }
            super::remember(&result, core.as_deref(), cx);
            finish(
                match &result {
                    Ok(Outcome::UpToDate) => Status::Current,
                    Ok(Outcome::Newer { .. }) => Status::Idle,
                    Err(error) => Status::CheckFailed(*error),
                },
                cx,
            );
            notify(result, cx);
        });
    })
    .detach();
}

pub(crate) fn start_download(core: &Core, cx: &mut App) {
    let Some((version, _)) = super::found(cx) else {
        return;
    };
    if status(cx).busy() {
        return;
    }
    let url = source(Some(core));
    let url = if url == super::DEFAULT_MANIFEST_URL {
        super::release_manifest(&version)
    } else {
        url
    };
    let flag = begin(Status::Downloading(0, 0), cx);
    let cancel = flag.clone();
    let (progress, updates) = async_channel::bounded(1);
    let task = cx.background_executor().spawn(async move {
        let bytes = download::download(&url, &version, &flag, |read, total| {
            // Coalesce updates while the UI is painting a previous frame.
            let _ = progress.try_send((read, total));
        })
        .map_err(|why| match why {
            DownloadError::Network | DownloadError::Cancelled => Failure::Network,
            DownloadError::Invalid => Failure::Invalid,
            DownloadError::Unsupported => Failure::Unsupported,
        })?;
        if flag.load(Ordering::Acquire) {
            return Err(Failure::Network);
        }
        let _ = progress.send((0, 0)).await;
        install::stage(&bytes, &version).map_err(|err| {
            tracing::warn!(kind = ?err.kind(), "could not prepare update");
            match err.kind() {
                std::io::ErrorKind::PermissionDenied => Failure::Location,
                std::io::ErrorKind::InvalidData => Failure::Invalid,
                _ => Failure::Files,
            }
        })
    });
    cx.spawn(async move |cx| {
        while let Ok((read, total)) = updates.recv().await {
            if cancel.load(Ordering::Acquire) {
                return;
            }
            cx.update(|cx| {
                cx.global_mut::<Operation>().status = if total == 0 {
                    Status::Preparing
                } else {
                    Status::Downloading(read, total)
                };
            });
        }
        let result = task.await;
        cx.update(|cx| {
            if cancel.load(Ordering::Acquire) {
                return;
            }
            match result {
                Ok(staged) => cx.set_global(Operation {
                    status: Status::Ready,
                    staged: Some(staged),
                    ..Default::default()
                }),
                Err(why) => finish(Status::Failed(why), cx),
            }
        });
    })
    .detach();
}

/// A confirmed restart affects all windows. Never stop an active SFTP queue.
pub(crate) fn install_and_restart(cx: &mut App) {
    if !matches!(status(cx), Status::Ready | Status::Failed(Failure::Busy)) {
        return;
    }
    if crate::shell::all_shells(cx)
        .iter()
        .any(|s| s.read(cx).transfers_active(cx) > 0)
    {
        cx.global_mut::<Operation>().status = Status::Failed(Failure::Busy);
        return;
    }
    let Some(staged) = cx.global_mut::<Operation>().staged.take() else {
        return;
    };
    // Read before replacing the running image (/proc/self/exe will change).
    // Keep the new process waiting on a pipe until the old profile has
    // shut down. A spawn error is still inside the rollback boundary.
    let mut restart = None;
    let applied = std::env::current_exe().and_then(|exe| {
        staged.apply(|| {
            let child = Command::new(exe)
                .arg("--after-update")
                .stdin(Stdio::piped())
                .spawn()?;
            restart = child.stdin;
            Ok(())
        })
    });
    match applied {
        Ok(()) => {
            cx.set_global(Operation {
                status: Status::Restarting,
                restart,
                ..Default::default()
            });
            cx.quit();
        }
        Err(err) => {
            tracing::warn!(kind = ?err.kind(), "could not apply update");
            finish(Status::Failed(Failure::Files), cx);
        }
    }
}

/// Run after saving all windows, closing sessions and shutting down the
/// profile. Regular quit discards a pending download without installing.
pub(crate) fn on_shutdown(cx: &mut App) {
    if !cx.has_global::<Operation>() {
        return;
    }
    let op = cx.remove_global::<Operation>();
    if let Some(cancel) = op.cancel {
        cancel.store(true, Ordering::Release);
    }
    // EOF also releases the new process if the old one exits abnormally.
    drop(op.restart);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui_kit::test]
    fn changing_source_invalidates_a_pending_update(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            cx.set_global(Found(Some(("9.0.0".into(), "https://example.org".into()))));
            let old = begin(Status::Downloading(0, 100), cx);
            assert!(status(cx).busy());
            source_changed(cx);
            assert!(old.load(Ordering::Acquire));
            assert!(super::super::found(cx).is_none());
            assert_eq!(status(cx), Status::Idle);
            let new = begin(Status::Checking, cx);
            assert!(!new.load(Ordering::Acquire));
            on_shutdown(cx);
            assert!(new.load(Ordering::Acquire));
            assert_eq!(status(cx), Status::Idle);
        });
    }
}
