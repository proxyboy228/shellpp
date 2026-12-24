//! Restore (UI 6; lead decision L5): the windows, tabs, pane trees and the
//! titles set with Rename of the previous launch come back. Layout mode
//! waits for an explicit start. An unstarted tab keeps that requirement
//! across checkpoints, even when automatic restore is enabled. The first
//! saved window adds its tabs to the window where Restore was chosen.
//! The remaining windows open separately.
//!
//! The app checkpoints every minute, when it exits (`crate::app::run`),
//! when a window closes ([`super::windows::before_close`]) and before it locks
//! (the keys are needed, so a quit while locked keeps what the lock saved)
//! [decision for the lock]. It holds only structure and targets (host
//! record ids, quick-connect `user@host:port`, local shell ids, custom
//! titles, the pane trees with their shares), never secrets or terminal
//! content, in the core's encrypted `last_session` record, which is never
//! synced (docs/data-model.md, section 16.3).
//!
//! What Restore offers is read once, at the first unlock of the run
//! ([`load_previous_launch`]): the saves of this run replace the record,
//! not that copy. Each tab can be restored once per launch.

mod review;
pub(crate) use review::{Review, ReviewedWorkspace};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui::{App, BorrowAppContext as _, Context, Entity, EntityId, Global, Subscription, Window};
use shellpp_core::service::last_session::{
    LastSession, MAX_PANES, MAX_TABS, MAX_WINDOWS, SavedPane, SavedTab, SavedWindow, check_tab,
};

use super::{
    Shell, all_shells, placement::SavedPlacement, placement::WindowState, sessions, strings,
    windows,
};
use crate::panes::{Layout, PaneGroup, PaneStatus, PaneTarget};
use crate::session_ui::SessionPane;
use crate::state::AppState;

// Count individual handshakes across all windows, including all leaves in
// a split. The reservation spans the deferred launch and ends on the first
// successful connection, failure or close. Ordinary tabs never reserve a slot.
const PARALLEL: usize = 3;

#[derive(Default)]
struct Connections {
    pending: HashSet<EntityId>,
    active: HashMap<EntityId, Subscription>,
    paused: HashSet<EntityId>,
    reviews: HashMap<EntityId, Rc<Review>>,
    changed: HashSet<EntityId>,
}

impl Global for Connections {}

pub(super) fn enqueue(group: &Entity<PaneGroup>, review: Option<&Rc<Review>>, cx: &mut App) {
    let sessions: Vec<_> = group.read(cx).sessions().into_iter().cloned().collect();
    for session in sessions {
        let id = session.entity_id();
        let queue = cx.default_global::<Connections>();
        queue.pending.insert(id);
        if let Some(review) = review {
            queue.reviews.insert(id, review.clone());
        }
        cx.observe_release(&session, move |_, cx| finished(id, cx))
            .detach();
    }
}

pub(super) fn has_pending(cx: &App) -> bool {
    cx.try_global::<Connections>()
        .is_some_and(|queue| !queue.pending.is_empty())
}

fn wake_windows(cx: &mut App) {
    for shell in all_shells(cx) {
        cx.notify(shell.entity_id());
    }
}

pub(crate) fn finished(id: EntityId, cx: &mut App) {
    if !cx.has_global::<Connections>() {
        return;
    }
    let queue = cx.default_global::<Connections>();
    queue.pending.remove(&id);
    queue.paused.remove(&id);
    queue.reviews.remove(&id);
    queue.changed.remove(&id);
    if queue.active.remove(&id).is_some() && !queue.pending.is_empty() {
        wake_windows(cx);
    }
}

/// Check again in the deferred callback. A stale launch gives up its slot,
/// keeps its tab and cannot be resumed with a single click.
pub(crate) fn validate_launch(
    session: &Entity<SessionPane>,
    state: &Entity<AppState>,
    cx: &mut App,
) -> bool {
    let id = session.entity_id();
    let Some(review) = cx
        .try_global::<Connections>()
        .and_then(|queue| queue.reviews.get(&id))
    else {
        return true;
    };
    if review.current(session.read(cx).request(), state.read(cx)) {
        return true;
    }
    let queue = cx.default_global::<Connections>();
    queue.active.remove(&id);
    queue.paused.insert(id);
    queue.changed.insert(id);
    wake_windows(cx);
    false
}

/// Validate the actual initial SSH/Telnet configuration. A sync update can
/// land even between the deferred callback and the session layer's read.
pub(crate) fn config_guard(
    id: EntityId,
    cx: &App,
) -> impl Fn(&shellpp_core::service::host_api::SessionConfig) -> bool + Send + Sync + 'static + use<>
{
    let review = cx
        .try_global::<Connections>()
        .and_then(|queue| queue.reviews.get(&id))
        .map(|r| r.as_ref().clone());
    move |config| review.as_ref().is_none_or(|r| r.accepts(config))
}

pub(crate) fn review_required(id: EntityId, cx: &App) -> bool {
    cx.try_global::<Connections>()
        .is_some_and(|queue| queue.changed.contains(&id))
}

/// Called only for a not-yet-started pane, from either rendering path.
pub(crate) fn allow_start(session: &Entity<SessionPane>, cx: &mut App) -> bool {
    let Some(queue) = cx.try_global::<Connections>() else {
        return true;
    };
    let id = session.entity_id();
    if !queue.pending.contains(&id) {
        return !queue.paused.contains(&id);
    }
    if queue.active.len() >= PARALLEL {
        return false;
    }
    let watch = cx.observe(session, move |session, cx| {
        if PaneStatus::of(session.read(cx).phase()) != Some(PaneStatus::Connecting) {
            finished(id, cx);
        }
    });
    let queue = cx.default_global::<Connections>();
    queue.pending.remove(&id);
    queue.active.insert(id, watch);
    true
}

pub(super) fn cancel_pending(cx: &mut App) {
    let queue = cx.default_global::<Connections>();
    queue.paused.extend(queue.pending.drain());
    wake_windows(cx);
}

pub(crate) fn paused(id: EntityId, cx: &App) -> bool {
    cx.try_global::<Connections>()
        .is_some_and(|queue| queue.paused.contains(&id))
}

pub(crate) fn resume(id: EntityId, cx: &mut App) {
    let queue = cx.default_global::<Connections>();
    if !queue.changed.contains(&id) && queue.paused.remove(&id) {
        queue.pending.insert(id);
        wake_windows(cx);
    }
}

/// One window's tabs for Restore: each tab's pane tree and its title set
/// with Rename.
pub use shellpp_core::service::last_session::TabStyle;
pub type TabSnapshot = (Layout<PaneTarget>, Option<String>, TabStyle);
pub type WindowSnapshot = Vec<TabSnapshot>;

/// The session of the previous launch, read at the first unlock.
#[derive(Debug, Default)]
struct PreviousLaunch {
    vault: Option<uuid::Uuid>,
    session: Option<LastSession>,
    placements: Vec<WindowState>,
    // Keep indices stable when two windows have the menu open at once.
    selected: HashSet<(usize, usize)>,
    checkpointed: bool,
}

impl Global for PreviousLaunch {}

/// Returns true only on the first unlock. Changing the mode while using
/// the app must not trigger automatic connections on opening a new window.
pub fn load_previous_launch(state: &Entity<AppState>, cx: &mut App) -> bool {
    let vault = state.read(cx).vault_id();
    if cx
        .try_global::<PreviousLaunch>()
        .is_some_and(|previous| previous.vault == vault && vault.is_some())
    {
        return false;
    }
    let Some(core) = state.read(cx).core().cloned() else {
        return false;
    };
    if !state.read(cx).is_unlocked() {
        return false;
    }
    let session = if restore_mode(&core) == "never" {
        None
    } else {
        match core.last_session() {
            Ok(session) => session.filter(LastSession::has_tabs),
            Err(error) => {
                tracing::warn!(code = error.code(), "last session not read");
                None
            }
        }
    };
    let placements = core
        .device_preference("window_state")
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_value::<SavedPlacement>(v).ok())
        .filter(|saved| {
            session
                .as_ref()
                .is_some_and(|s| s.windows.len() == saved.windows.len())
        })
        .map(|saved| saved.windows)
        .unwrap_or_default();
    cx.set_global(PreviousLaunch {
        vault,
        session,
        placements,
        ..Default::default()
    });
    true
}

/// Whether Restore has something to bring back (UI 6: the button is
/// disabled otherwise).
pub fn can_restore(cx: &App) -> bool {
    cx.try_global::<PreviousLaunch>()
        .is_some_and(|previous| previous.session.is_some())
}

/// Takes the previous launch's session for Restore (once).
fn take_previous_launch(cx: &mut App) -> Option<(LastSession, Vec<WindowState>)> {
    if !can_restore(cx) {
        return None;
    }
    let previous = cx.global_mut::<PreviousLaunch>();
    let mut session = previous.session.take()?;
    for (w, window) in session.windows.iter_mut().enumerate() {
        for i in (0..window.tabs.len()).rev() {
            if previous.selected.contains(&(w, i)) {
                window.tabs.remove(i);
                if !window.styles.is_empty() {
                    window.styles.remove(i);
                }
            }
        }
    }
    Some((session, std::mem::take(&mut previous.placements)))
}

/// The saved form of a pane tree (the shapes are the same:
/// docs/data-model.md, section 12).
fn saved_pane(layout: &Layout<PaneTarget>) -> Option<SavedPane> {
    let value = serde_json::to_value(layout).ok()?;
    serde_json::from_value(value).ok()
}

/// The pane tree of a saved tab without the saved hosts removed since
/// (UI 6: they are not opened; their siblings take the space). `None` when
/// no pane is left.
fn layout_of(pane: &SavedPane, state: &AppState) -> Option<Layout<PaneTarget>> {
    let value = serde_json::to_value(pane).ok()?;
    let layout: Layout<PaneTarget> = serde_json::from_value(value).ok()?;
    layout.filter_map(&mut |target| match target {
        PaneTarget::Host { record_id, .. } | PaneTarget::Telnet { record_id, .. }
            if state.host(*record_id).is_none() =>
        {
            None
        }
        _ => Some(target.clone()),
    })
}

/// The tabs of this window a workspace keeps (UI 4.5; data-model 12):
/// saved hosts and local terminals; a tab with a quick connection (not a
/// host link) is left out.
pub(super) fn workspace_tabs(snapshot: WindowSnapshot) -> SavedWindow {
    let (tabs, styles) = saved_windows(vec![snapshot])
        .into_iter()
        .flat_map(|window| window.tabs.into_iter().zip(window.styles))
        .filter(|(tab, _)| {
            !tab.root.sessions().iter().any(|session| {
                matches!(
                    session,
                    shellpp_core::service::last_session::SavedSession::Quick { .. }
                )
            })
        })
        .take(shellpp_core::model::workspace::MAX_TABS)
        .unzip();
    SavedWindow { tabs, styles }
}

/// Opens the tabs of a workspace in `shell` (hosts removed since are left
/// out, as Restore does). Returns the number of tabs opened.
pub(super) fn open_workspace(
    shell: &mut Shell,
    workspace: ReviewedWorkspace,
    dormant: bool,
    cx: &mut Context<Shell>,
) -> usize {
    let state = shell.state.clone();
    let saved = workspace.window;
    let layouts: WindowSnapshot = saved
        .tabs
        .into_iter()
        .enumerate()
        .filter_map(|(i, tab)| {
            Some((
                layout_of(&tab.root, state.read(cx))?,
                tab.title,
                saved.styles.get(i).copied().unwrap_or_default(),
            ))
        })
        .collect();
    let opened = layouts.len();
    if opened > 0 {
        shell.restore_reviewed_tabs(layouts, dormant, Some(&workspace.review), cx);
    }
    opened
}

/// Opening a separate window defers the launch. Recheck the preview's
/// context before it can enqueue a connection or a startup snippet.
pub(super) fn workspace_in_new_window(
    state: Entity<AppState>,
    tabs: ReviewedWorkspace,
    dormant: bool,
    window: &Window,
    cx: &mut App,
) {
    let generation = state.read(cx).records_generation();
    let vault = state.read(cx).vault_id();
    windows::open_in_new_window(state, window, cx, move |shell, _, cx| {
        let current = shell.state.read(cx);
        if current.is_unlocked()
            && current.vault_id() == vault
            && current.records_generation() == generation
        {
            open_workspace(shell, tabs, dormant, cx);
        } else {
            shell.toast(
                crate::language::tr(
                    "Workspace changed. Review it again.",
                    "Данные изменились. Проверьте рабочее пространство ещё раз.",
                ),
                cx,
            );
        }
    });
}

/// The saved windows of the snapshots, within the limits of the record
/// (windows, tabs per window, panes in all). Titles are cleaned as Rename
/// keeps them, and a tab the core would refuse is left out, so one bad tab
/// does not lose the whole save.
pub(super) fn saved_windows(snapshots: Vec<WindowSnapshot>) -> Vec<SavedWindow> {
    let mut panes = 0;
    let mut windows = Vec::new();
    for snapshot in snapshots.into_iter().take(MAX_WINDOWS) {
        let mut tabs = Vec::new();
        let mut styles = Vec::new();
        for (layout, title, style) in snapshot {
            if tabs.len() == MAX_TABS || panes + layout.leaf_count() > MAX_PANES {
                break;
            }
            let Some(root) = saved_pane(&layout) else {
                tracing::warn!("a tab could not be saved for Restore");
                continue;
            };
            let tab = SavedTab {
                title: title.as_deref().and_then(sessions::clean_title),
                root,
            };
            match check_tab(&tab) {
                Ok(count) => {
                    panes += count;
                    tabs.push(tab);
                    styles.push(style);
                }
                Err(_) => tracing::warn!("a tab could not be saved for Restore"),
            }
        }
        windows.push(SavedWindow { tabs, styles });
    }
    windows
}

/// Commit a single snapshot of all windows. The current shell is borrowed
/// by its update, so use that borrow directly instead of reading its entity.
/// Compare with the last *committed* record on every retry.
pub fn save_last_session(
    state: &Entity<AppState>,
    own: Option<(EntityId, &Shell)>,
    cx: &mut App,
) -> bool {
    if !state.read(cx).is_unlocked() {
        return false;
    }
    let Some(core) = state.read(cx).core().cloned() else {
        return false;
    };
    let shells = all_shells(cx);
    let views: Vec<_> = shells
        .iter()
        .filter_map(|shell| {
            let view = match own {
                Some((id, current)) if shell.entity_id() == id => current,
                _ => shell.read(cx),
            };
            (&view.state == state).then_some(view)
        })
        .collect();
    let Some(first) = views.first() else {
        // Quit after the last window closed: its on-close save stands.
        return false;
    };
    let main = first.navigation();
    let fallback_geometry = first.geometry.clone();
    let never = restore_mode(&core) == "never";
    let mut windows = Vec::new();
    let mut states = Vec::new();
    if !never {
        let (snapshots, placements): (Vec<_>, Vec<_>) = views
            .iter()
            .filter_map(|view| {
                let snapshot = view.snapshot(cx);
                (!snapshot.is_empty()).then(|| (snapshot, view.window_state()))
            })
            .take(MAX_WINDOWS)
            .unzip();
        for (window, placement) in saved_windows(snapshots).into_iter().zip(placements) {
            if !window.tabs.is_empty() {
                windows.push(window);
                states.push(placement);
            }
        }
    }
    // The first surviving tab group will reuse the first application
    // window. Its placement may differ from that of an empty Vaults window.
    let geometry = states
        .first()
        .and_then(|state| state.geometry.clone())
        .or(fallback_geometry);
    // Leave the previous offer intact while the user is still on the
    // initial empty window. Once this run has saved tabs, closing the last
    // one must clear them even if the old offer is still open in memory.
    let preserve = !never
        && windows.is_empty()
        && cx
            .try_global::<PreviousLaunch>()
            .is_some_and(|p| p.session.is_some() && !p.checkpointed);
    let result = (|| -> Result<(), shellpp_core::CoreError> {
        let previous = core.device_preference("window_state")?;
        if preserve {
            let previous_windows = previous
                .as_ref()
                .and_then(|v| v.get("windows"))
                .cloned()
                .unwrap_or_else(|| serde_json::json!([]));
            core.save_device_preference(
                "window_state",
                serde_json::json!({"main":main, "windows":previous_windows}),
            )?;
        } else {
            let placement = serde_json::json!(SavedPlacement {
                main,
                windows: states
            });
            if previous.as_ref() != Some(&placement)
                || core
                    .last_session()?
                    .map_or(!windows.is_empty(), |last| last.windows != windows)
            {
                core.last_session_save_with_window_state(windows, placement)?;
            }
        }
        Ok(())
    })();
    if let Err(error) = result {
        tracing::warn!(code = error.code(), "window checkpoint failed; will retry");
        return false;
    }
    if !preserve
        && let Some(previous) = cx.try_global::<PreviousLaunch>()
        && !previous.checkpointed
    {
        cx.global_mut::<PreviousLaunch>().checkpointed = true;
    }
    if let Some(geometry) = geometry
        && let Err(error) = geometry.persist(&core)
    {
        tracing::warn!(code = error.code(), "window placement failed; will retry");
        return false;
    }
    true
}

pub(super) fn save_from(shell: &Shell, cx: &mut Context<Shell>) -> bool {
    save_last_session(&shell.state, Some((cx.entity_id(), shell)), cx)
}
/// Restore (UI 6): the previous launch's first window into `shell`, the
/// others as new windows. Only awake tabs may connect. Returns the number of
/// tabs opened in this window. A notification (UI 1.5: the notification
/// center and a toast) says when nothing could be restored.
pub fn restore_previous_launch(
    shell: &mut Shell,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> usize {
    let Some(dormant) = restore_dormant(shell.state.read(cx)) else {
        return 0;
    };
    let Some((session, placements)) = take_previous_launch(cx) else {
        return 0;
    };
    let state = shell.state.clone();
    let mut windows: Vec<(WindowSnapshot, Option<WindowState>)> = session
        .windows
        .into_iter()
        .enumerate()
        .map(|(index, saved)| {
            let tabs = saved
                .tabs
                .into_iter()
                .enumerate()
                .filter_map(|(i, tab)| {
                    Some((
                        layout_of(&tab.root, state.read(cx))?,
                        tab.title,
                        saved.styles.get(i).copied().unwrap_or_default(),
                    ))
                })
                .collect();
            (tabs, placements.get(index).cloned())
        })
        .collect();
    windows.retain(|(tabs, _)| !tabs.is_empty());
    let mut windows_left = windows.into_iter();
    let mut opened = 0;
    if let Some((first, placement)) = windows_left.next() {
        if let Some(saved) = placement {
            shell.apply_window_state(saved);
        }
        opened = first.len();
        shell.restore_tabs(first, dormant, cx);
    }
    let mut others = 0;
    for (step, (tabs, placement)) in windows_left.enumerate() {
        others += tabs.len();
        windows::open_in_new_window_at(
            shell.state.clone(),
            window,
            step + 1,
            placement
                .as_ref()
                .and_then(|p| p.geometry.as_ref()?.fit(cx)),
            cx,
            move |shell, _, cx| {
                if let Some(placement) = placement {
                    shell.apply_window_state(placement);
                }
                shell.restore_tabs(tabs, dormant, cx);
            },
        );
    }
    if opened + others == 0 {
        super::notify(strings::RESTORE_NOTHING, window, cx);
    }
    opened
}

fn restore_dormant(state: &AppState) -> Option<bool> {
    if !state.is_unlocked() {
        return None;
    }
    match restore_mode(state.core()?).as_str() {
        "never" => None,
        "layout" => Some(true),
        _ => Some(false),
    }
}

/// Tests: forget what was read, so the next unlock reads again (a new run).
#[cfg(test)]
pub(crate) fn forget_previous_launch(cx: &mut App) {
    cx.set_global(PreviousLaunch::default());
}

pub(crate) fn restore_mode(core: &shellpp_core::Core) -> String {
    core.settings_get()
        .ok()
        .and_then(|v| v.get("workspace.restore")?.as_str().map(str::to_owned))
        .unwrap_or_else(|| "offer".into())
}

pub(crate) fn forget(cx: &mut App) {
    cancel_pending(cx);
    if cx.try_global::<PreviousLaunch>().is_some() {
        cx.update_global::<PreviousLaunch, _>(|previous, _| previous.session = None);
    }
}

pub(super) fn choices(state: &AppState, cx: &App) -> Vec<(usize, usize, String, bool)> {
    let Some(previous) = cx.try_global::<PreviousLaunch>() else {
        return Vec::new();
    };
    let Some(session) = &previous.session else {
        return Vec::new();
    };
    let mut rows = Vec::new();
    for (w, window) in session.windows.iter().enumerate() {
        for (i, tab) in window.tabs.iter().enumerate() {
            if previous.selected.contains(&(w, i)) {
                continue;
            }
            let layout = layout_of(&tab.root, state);
            let title = tab
                .title
                .clone()
                .or_else(|| {
                    layout
                        .as_ref()?
                        .leaves()
                        .first()
                        .map(|target| target.session(state).0.title().to_string())
                })
                .unwrap_or_else(|| crate::language::tr("Unavailable", "Недоступно").to_string());
            rows.push((w, i, format!("{} · {}", w + 1, title), layout.is_some()));
        }
    }
    rows
}

pub(super) fn restore_one(shell: &mut Shell, w: usize, i: usize, cx: &mut Context<Shell>) {
    let Some(dormant) = restore_dormant(shell.state.read(cx)) else {
        return;
    };
    if !can_restore(cx) {
        return;
    }
    let entry = cx.update_global::<PreviousLaunch, _>(|previous, cx| {
        let session = previous.session.as_ref()?;
        let window = session.windows.get(w)?;
        let tab = window.tabs.get(i)?;
        let layout = layout_of(&tab.root, shell.state.read(cx))?;
        if !previous.selected.insert((w, i)) {
            return None;
        }
        let style = window.styles.get(i).copied().unwrap_or_default();
        let title = tab.title.clone();
        if previous.selected.len() == session.windows.iter().map(|w| w.tabs.len()).sum::<usize>() {
            previous.session = None;
        }
        Some((layout, title, style))
    });
    if let Some(tab) = entry {
        shell.restore_tabs(vec![tab], dormant, cx);
    }
}
#[cfg(test)]
mod tests {
    use shellpp_core::service::last_session::{MAX_TITLE, check_windows};

    use super::*;
    use crate::hosts::QuickTarget;

    fn local() -> Layout<PaneTarget> {
        Layout::leaf(PaneTarget::Local { shell_id: None })
    }

    /// One bad tab does not lose the save: titles are cleaned, and a tab the
    /// core refuses is left out while the others are kept.
    #[test]
    fn a_bad_tab_is_left_out_and_titles_are_cleaned() {
        let refused = Layout::leaf(PaneTarget::Quick(QuickTarget {
            username: None,
            host: "bad host".into(),
            port: None,
        }));
        let windows = saved_windows(vec![vec![
            (local(), Some("prod\tdb".to_owned()), TabStyle::default()),
            (
                local(),
                Some("t".repeat(MAX_TITLE + 5)),
                TabStyle::default(),
            ),
            (refused, Some("refused".to_owned()), TabStyle::default()),
            (local(), Some("\u{7}".to_owned()), TabStyle::default()),
        ]]);
        assert!(check_windows(&windows).is_ok());
        let titles: Vec<Option<usize>> = windows[0]
            .tabs
            .iter()
            .map(|tab| tab.title.as_ref().map(|title| title.chars().count()))
            .collect();
        assert_eq!(titles, vec![Some(6), Some(MAX_TITLE), None]);
        assert_eq!(windows[0].tabs[0].title.as_deref(), Some("proddb"));
    }
}
