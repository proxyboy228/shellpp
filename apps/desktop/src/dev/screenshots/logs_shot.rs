//! The stage 6 states of the screenshot run (UI 11, 12.6; D67): the Logs
//! screen with the demo's connection log and an entry's details, and the
//! Security, Logs, Shortcuts and Appearance sections of the Settings window.
//!
//! The log entries are written into the demo profile for the run (as the
//! session layer writes them); nothing connects.

use gpui::{AnyWindowHandle, AppContext as _, AsyncApp, Entity, ScrollDelta, point, px};
use gpui_kit::test::TestWindowExt as _;
use shellpp_core::service::dto::{RecordRef, SettingsSetInput};
use shellpp_core::service::host_api::{ConnectionEndReason, ConnectionLogStart};

use super::{ScreenshotError, ShotState, settle, shell_of};
use crate::app::RootView;
use crate::shell::{Section, TopTab};
use crate::state::AppState;
use crate::theme::{interface, zoom};

/// The states of this module.
pub const STATES: [ShotState; 8] = [
    ShotState::Logs,
    ShotState::SettingsLogs,
    ShotState::SettingsSecurity,
    ShotState::SettingsShortcuts,
    ShotState::SettingsAppearance,
    ShotState::SettingsThemeEditor,
    ShotState::SettingsThemeNord,
    ShotState::SettingsZoom,
];

fn not_reached(state: ShotState, reason: &str) -> ScreenshotError {
    ScreenshotError::state(state, reason)
}

/// A few sessions of the demo's hosts, once: ended, dropped, one still
/// open and one saved.
fn seed(state: &Entity<AppState>, cx: &mut gpui::App) -> Option<()> {
    let core = state.read(cx).core()?.clone();
    if !core.connection_log_list().ok()?.is_empty() {
        return Some(());
    }
    let hosts: Vec<(RecordRef, String, String)> = state
        .read(cx)
        .hosts()
        .iter()
        .take(4)
        .map(|host| {
            (
                RecordRef {
                    vault_id: host.vault_id,
                    record_id: host.record_id,
                },
                host.title().to_owned(),
                host.address.clone(),
            )
        })
        .collect();
    let ends = [
        Some((ConnectionEndReason::Closed, None)),
        Some((ConnectionEndReason::ExitStatus, Some(1))),
        Some((ConnectionEndReason::Dropped, None)),
        None,
    ];
    let mut first = None;
    for ((host, title, address), end) in hosts.into_iter().zip(ends) {
        let id = core
            .connection_log_start(ConnectionLogStart {
                host: Some(host),
                host_label: Some(title),
                address,
                port: 22,
                username: Some("deploy".into()),
                os: None,
            })
            .ok()?;
        first.get_or_insert(id);
        if let Some((reason, status)) = end {
            core.connection_log_end(id, reason, status);
        }
    }
    core.connection_log_set_saved(first?, true).ok()
}

/// From the reset demo window: the state's own steps.
pub async fn reach(
    cx: &mut AsyncApp,
    handle: AnyWindowHandle,
    root: &Entity<RootView>,
    state: &Entity<AppState>,
    shot: ShotState,
) -> Result<(), ScreenshotError> {
    if matches!(
        shot,
        ShotState::SettingsSecurity
            | ShotState::SettingsAppearance
            | ShotState::SettingsThemeEditor
            | ShotState::SettingsThemeNord
            | ShotState::SettingsZoom
    ) {
        return settings(cx, handle, state, shot).await;
    }
    let shell = shell_of(cx, root, shot)?;
    cx.update(|cx| seed(state, cx))
        .ok_or_else(|| not_reached(shot, "the demo log could not be written"))?;
    cx.update(|cx| {
        shell.update(cx, |shell, cx| {
            shell.set_top_tab(TopTab::Vaults, cx);
            shell.set_section(Section::Logs, cx);
        })
    });
    let screen = cx.update(|cx| shell.read(cx).logs_screen().clone());
    cx.update(|cx| screen.update(cx, |screen, cx| screen.reload(cx)));
    settle(cx, handle).await?;
    match shot {
        ShotState::Logs => {
            let first =
                cx.update(|cx| screen.read(cx).shown().first().map(|entry| entry.record_id));
            let first = first.ok_or_else(|| not_reached(shot, "the log is empty"))?;
            cx.update(|cx| screen.update(cx, |screen, cx| screen.select(Some(first), cx)));
            settle(cx, handle).await
        }
        ShotState::SettingsLogs | ShotState::SettingsShortcuts => {
            cx.update(|cx| screen.update(cx, |screen, cx| screen.select(None, cx)));
            settings(cx, handle, state, shot).await
        }
        _ => Err(not_reached(shot, "not a stage 6 state")),
    }
}

/// A partially clipped button can have its click point outside the scroll area.
fn reveal(
    cx: &mut AsyncApp,
    handle: AnyWindowHandle,
    container: &'static str,
    target: &'static str,
) -> Result<(), ScreenshotError> {
    cx.update_window(handle, |_, window, cx| {
        for step in 0..40 {
            window.render_frame(cx);
            let Some(viewport) = window.try_find(container).map(|el| el.bounds()) else {
                return Err(ScreenshotError::State(format!(
                    "{container} is not in view"
                )));
            };
            if let Some(item) = window.try_find(target)
                && item.visible()
                && item.bounds().top() >= viewport.top()
                && item.bounds().bottom() <= viewport.bottom()
            {
                return Ok(());
            }
            let delta = if step == 0 { 20_000. } else { -80. };
            window.scroll(container, ScrollDelta::Pixels(point(px(0.), px(delta))), cx);
        }
        Err(ScreenshotError::State(format!("{target} is not in view")))
    })
    .map_err(|_| ScreenshotError::WindowClosed)?
}

async fn settings(
    cx: &mut AsyncApp,
    handle: AnyWindowHandle,
    state: &Entity<AppState>,
    shot: ShotState,
) -> Result<(), ScreenshotError> {
    use crate::settings::{Section as SettingsSection, open_section};
    // The command palette opens the section directly. Navigation itself
    // is exercised at all zoom levels by the settings layout tests.
    let section = match shot {
        ShotState::SettingsSecurity => SettingsSection::Security,
        ShotState::SettingsLogs => SettingsSection::Logs,
        ShotState::SettingsShortcuts => SettingsSection::Shortcuts,
        _ => SettingsSection::Appearance,
    };
    cx.update_window(handle, |_, window, cx| {
        open_section(state.clone(), section, window, cx)
    })
    .map_err(|_| ScreenshotError::WindowClosed)?;
    settle(cx, handle).await?;
    match shot {
        ShotState::SettingsThemeEditor | ShotState::SettingsThemeNord => {
            reveal(cx, handle, "settings-section", "palette-nord")?;
            super::click(cx, handle, "palette-nord")?;
            settle(cx, handle).await?;
            if shot == ShotState::SettingsThemeEditor {
                reveal(cx, handle, "settings-section", "palette-edit")?;
                super::click(cx, handle, "palette-edit")?;
            } else {
                super::press(cx, handle, "escape")?;
            }
        }
        ShotState::SettingsZoom => {
            // Zoom changes re-read the device language from the demo profile.
            if crate::language::selected() != "en" {
                cx.update(|cx| {
                    let core = state
                        .read(cx)
                        .core()
                        .ok_or_else(|| not_reached(shot, "no demo profile"))?;
                    core.settings_set(SettingsSetInput {
                        values: [(
                            "appearance.language".to_owned(),
                            crate::language::selected().into(),
                        )]
                        .into(),
                        ..Default::default()
                    })
                    .map_err(|_| not_reached(shot, "could not preserve the run's language"))
                })?;
            }
            for _ in zoom::STEPS {
                let current = cx.update(|cx| zoom::nearest(zoom::current(cx)));
                if current == 1.25 {
                    break;
                }
                let button = if current < 1.25 {
                    "zoom-more"
                } else {
                    "zoom-less"
                };
                reveal(cx, handle, "settings-section", button)?;
                super::click(cx, handle, button)?;
                settle(cx, handle).await?;
            }
            reveal(cx, handle, "settings-section", "zoom-normal")?;
        }
        _ => {}
    }
    Ok(())
}

/// Only these shots change a device preference. Restore it after each theme,
/// including a failed capture or a retry. The run's zoom is a launch override.
pub(super) fn restore_appearance(
    cx: &mut AsyncApp,
    state: &Entity<AppState>,
    shot: ShotState,
) -> Result<(), ScreenshotError> {
    let input = match shot {
        ShotState::SettingsThemeEditor | ShotState::SettingsThemeNord => SettingsSetInput {
            reset: vec![interface::PALETTE.to_owned()],
            ..Default::default()
        },
        ShotState::SettingsZoom => SettingsSetInput {
            values: [(
                zoom::SETTING.to_owned(),
                (f64::from(super::run_zoom()) / 100.).into(),
            )]
            .into(),
            ..Default::default()
        },
        _ => return Ok(()),
    };
    cx.update(|cx| {
        let core = state
            .read(cx)
            .core()
            .ok_or_else(|| not_reached(shot, "no demo profile"))?;
        let values = core
            .settings_set(input)
            .map_err(|_| not_reached(shot, "could not restore the demo settings"))?;
        if shot == ShotState::SettingsZoom {
            zoom::set(super::run_zoom() as f32 / 100., cx);
        } else {
            interface::apply_stored(&values, cx);
        }
        Ok(())
    })
}

/// Checks that the window shows `shot`.
pub fn check(
    cx: &mut AsyncApp,
    handle: AnyWindowHandle,
    shot: ShotState,
) -> Result<(), ScreenshotError> {
    let wanted: &[&str] = match shot {
        ShotState::Logs => &["log-rows", "log-panel"],
        ShotState::SettingsLogs => &["settings-logs"],
        ShotState::SettingsSecurity => &["settings-security", "settings-auto-lock"],
        ShotState::SettingsAppearance => &["zoom-current", "zoom-normal"],
        ShotState::SettingsThemeEditor => &["palette-editor"],
        ShotState::SettingsThemeNord => &[super::HOSTS_SCREEN],
        ShotState::SettingsZoom => &["zoom-less", "zoom-current", "zoom-more", "zoom-normal"],
        ShotState::SettingsShortcuts => &["settings-shortcuts"],
        _ => return Err(not_reached(shot, "not a stage 6 state")),
    };
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        for id in wanted {
            if !super::visible(window, id) {
                return Err(not_reached(shot, &format!("{id} is not shown")));
            }
        }
        if matches!(
            shot,
            ShotState::SettingsThemeEditor | ShotState::SettingsThemeNord
        ) && interface::Selection::current(cx).id() != "nord"
        {
            return Err(not_reached(shot, "Nord was not applied"));
        }
        if shot == ShotState::SettingsThemeNord && super::visible(window, "settings") {
            return Err(not_reached(shot, "Settings is still open"));
        }
        if shot == ShotState::SettingsZoom && window.find("zoom-current").label() != Some("125%") {
            return Err(not_reached(shot, "the current zoom is not 125%"));
        }
        Ok(())
    })
    .map_err(|_| ScreenshotError::WindowClosed)?
}
