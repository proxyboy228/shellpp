//! Device-only RDP tab references. Keep these out of SavedSession, which
//! also represents portable workspaces. window_state is encrypted and
//! written in the same transaction as the terminal snapshot.
use super::*;
use crate::shell::TabContent;
use serde::{Deserialize, Serialize};
use shellpp_core::service::dto::TagColor;
use uuid::Uuid;

/// Compact representation to keep even 16 × 32 tabs within the 64 KiB
/// window_state limit. No address, user-entered title or connection options.
/// Fields are tab position, profile ID, pin, colour and selection.
#[derive(Debug, Serialize, Deserialize)]
struct Desktop(usize, Uuid, bool, Option<TagColor>, bool);

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::shell) struct RdpWindow {
    index: usize,
    /// Windows with terminals already have their placement in windows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    placement: Option<WindowState>,
    tabs: Vec<Desktop>,
}

#[derive(Default)]
pub(super) struct Checkpoint {
    pub windows: Vec<SavedWindow>,
    pub states: Vec<WindowState>,
    pub rdp_windows: Vec<RdpWindow>,
}

impl Checkpoint {
    pub(super) fn capture(views: &[&Shell], cx: &App) -> Self {
        let mut result = Self::default();
        let mut panes = 0;
        let mut index = 0;
        for shell in views {
            if index == MAX_WINDOWS || panes == MAX_PANES {
                break;
            }
            let mut tabs = Vec::new();
            let mut styles = Vec::new();
            let mut desktops = Vec::new();
            for tab in shell.sessions.tabs() {
                let position = tabs.len() + desktops.len();
                if position == MAX_TABS || panes == MAX_PANES {
                    break;
                }
                let id = tab.id();
                if let Some(TabContent::Rdp {
                    view: Some((view, _)),
                    ..
                }) = shell.content(id)
                {
                    if let Some(profile) = view.read(cx).restore_profile_id(cx) {
                        let style = shell.tab_style(id);
                        desktops.push(Desktop(
                            position,
                            profile,
                            style.pinned,
                            style.color,
                            style.selected,
                        ));
                        panes += 1;
                    }
                    continue;
                }
                let Some(layout) = shell
                    .group(id)
                    .and_then(|group| group.read(cx).snapshot(cx))
                else {
                    continue;
                };
                if panes + layout.leaf_count() > MAX_PANES {
                    break;
                }
                if let Some(saved) = save_tab(
                    &layout,
                    tab.custom_title().map(|title| title.as_ref()),
                    &mut panes,
                ) {
                    tabs.push(saved);
                    styles.push(shell.saved_tab_style(id, cx));
                }
            }
            if tabs.is_empty() && desktops.is_empty() {
                continue;
            }
            if !desktops.is_empty() {
                result.rdp_windows.push(RdpWindow {
                    index,
                    placement: tabs.is_empty().then(|| shell.window_state()),
                    tabs: desktops,
                });
            }
            if !tabs.is_empty() {
                result.windows.push(SavedWindow { tabs, styles });
                result.states.push(shell.window_state());
            }
            index += 1;
        }
        result
    }

    pub(super) fn first_placement(&self) -> Option<&WindowState> {
        self.rdp_windows
            .first()
            .filter(|w| w.index == 0)
            .and_then(|w| w.placement.as_ref())
            .or_else(|| self.states.first())
    }
}

#[derive(Debug)]
pub(super) struct LaunchWindow {
    pub tabs: Vec<LaunchTab>,
    pub placement: Option<WindowState>,
}

#[derive(Debug)]
pub(super) enum LaunchTab {
    Terminal(SavedTab, TabStyle),
    Desktop(Uuid, TabStyle),
}

/// Merge only well-formed placements. Old snapshots contain no RDP entries.
/// A malformed device preference must not hide a valid terminal layout.
pub(super) fn merge(windows: Vec<SavedWindow>, saved: Option<SavedPlacement>) -> Vec<LaunchWindow> {
    let saved = saved.filter(|p| p.windows.len() == windows.len());
    let mut launch: Vec<_> = windows
        .into_iter()
        .enumerate()
        .map(|(index, window)| LaunchWindow {
            tabs: window
                .tabs
                .into_iter()
                .enumerate()
                .map(|(i, tab)| {
                    LaunchTab::Terminal(tab, window.styles.get(i).copied().unwrap_or_default())
                })
                .collect(),
            placement: saved.as_ref().map(|p| p.windows[index].clone()),
        })
        .collect();
    if let Some(saved) = saved {
        let mut next = 0;
        for desktop in saved.rdp_windows {
            let index = desktop.index;
            if index < next || index > launch.len() || desktop.tabs.is_empty() {
                continue;
            }
            if let Some(placement) = desktop.placement {
                if launch.len() >= MAX_WINDOWS {
                    continue;
                }
                launch.insert(
                    index,
                    LaunchWindow {
                        tabs: Vec::new(),
                        placement: Some(placement),
                    },
                );
            }
            let Some(window) = launch.get_mut(index) else {
                continue;
            };
            next = index + 1;
            let mut after = 0;
            for Desktop(at, id, pinned, color, selected) in desktop.tabs {
                if at >= after && at <= window.tabs.len() && window.tabs.len() < MAX_TABS {
                    window.tabs.insert(
                        at,
                        LaunchTab::Desktop(
                            id,
                            TabStyle {
                                pinned,
                                color,
                                selected,
                                dormant: true,
                            },
                        ),
                    );
                    after = at + 1;
                }
            }
        }
    }
    launch
}

pub(super) enum Resolved {
    Terminal(TabSnapshot),
    Desktop(crate::rdp::Profile, TabStyle),
}

impl LaunchTab {
    pub(super) fn resolve(&self, state: &AppState) -> Option<Resolved> {
        match self {
            Self::Terminal(tab, style) => Some(Resolved::Terminal((
                layout_of(&tab.root, state)?,
                tab.title.clone(),
                *style,
            ))),
            Self::Desktop(id, style) => {
                let profile = state.rdp_profiles().iter().find(|p| p.id == *id)?.clone();
                Some(Resolved::Desktop(profile, *style))
            }
        }
    }

    pub(super) fn choice(&self, state: &AppState) -> (String, bool) {
        let unavailable = || crate::language::tr("Unavailable", "Недоступно").to_string();
        match self {
            Self::Desktop(id, _) => {
                let profiles = state.rdp_profiles();
                let name = profiles
                    .iter()
                    .find(|p| p.id == *id)
                    .map(|p| p.name.as_str());
                (
                    format!(
                        "RDP · {}",
                        name.map(str::to_owned).unwrap_or_else(unavailable)
                    ),
                    name.is_some(),
                )
            }
            Self::Terminal(tab, _) => {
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
                    .unwrap_or_else(unavailable);
                (title, layout.is_some())
            }
        }
    }
}

pub(super) fn open(
    shell: &mut Shell,
    tabs: Vec<Resolved>,
    dormant: bool,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> usize {
    shell.restore_ordered(
        tabs,
        |shell, tab, cx| {
            match tab {
                Resolved::Terminal(tab) => Some(shell.restore_terminal(tab, dormant, None, cx)),
                Resolved::Desktop(profile, style) => {
                    // Explicitly open the form even in auto mode. Never enqueue
                    // this tab as a terminal or activate its saved password.
                    shell
                        .open_rdp_profile(profile, false, window, cx)
                        .map(|id| (id, style))
                }
            }
        },
        cx,
    )
}
