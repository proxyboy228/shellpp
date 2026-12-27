//! Only geometry and monitor placement are needed before unlock. Navigation
//! and the other windows' layouts live in the encrypted session record.
use super::*;
use gpui::{Bounds, WindowBounds, point, size};
use serde::{Deserialize, Serialize};
use shellpp_core::service::dto::SettingsSetInput;
use std::time::Duration;

const GEOMETRY: &str = "workspace.geometry";
type Rect = (f32, f32, f32, f32, bool);
/// Older local checkpoints omit the trailing tab orientation.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Navigation(String, bool, f32, #[serde(default)] bool);

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Geometry {
    rect: Rect,
    // Preserve the offset from the same monitor if the monitors change order.
    monitor: Option<(String, f32, f32)>,
}

impl Geometry {
    pub(super) fn capture(window: &Window, cx: &App) -> Option<Self> {
        let bounds = window.window_bounds();
        let b = bounds.get_bounds();
        if b.size.width < px(320.) || b.size.height < px(240.) {
            return None;
        }
        let monitor = window.display(cx).and_then(|display| {
            let origin = display.visible_bounds().origin;
            Some((
                display.uuid().ok()?.to_string(),
                origin.x.into(),
                origin.y.into(),
            ))
        });
        Some(Self {
            rect: (
                b.origin.x.into(),
                b.origin.y.into(),
                b.size.width.into(),
                b.size.height.into(),
                matches!(bounds, WindowBounds::Maximized(_)),
            ),
            monitor,
        })
    }

    pub(super) fn fit(&self, cx: &App) -> Option<WindowBounds> {
        let (x, y, w, h, max) = self.rect;
        if !(320.0..=32768.).contains(&w) || !(240.0..=32768.).contains(&h) {
            return None;
        }
        let displays = cx.displays();
        let mut requested = Bounds::new(point(px(x), px(y)), size(px(w), px(h)));
        let screen = if let Some((id, old_x, old_y)) = &self.monitor
            && let Some(display) = displays
                .iter()
                .find(|display| display.uuid().is_ok_and(|uuid| uuid.to_string() == *id))
        {
            let screen = display.visible_bounds();
            requested.origin = screen.origin + point(px(x - old_x), px(y - old_y));
            screen
        } else {
            // Legacy coordinates or unplugged monitor. Use the display with
            // the most overlap, falling back to the primary work area.
            let area = |screen: Bounds<Pixels>| {
                let intersection = screen.intersect(&requested);
                f32::from(intersection.size.width).max(0.)
                    * f32::from(intersection.size.height).max(0.)
            };
            displays
                .iter()
                .map(|d| d.visible_bounds())
                .filter(|screen| area(*screen) > 0.)
                .max_by(|a, b| area(*a).total_cmp(&area(*b)))
                .or_else(|| cx.primary_display().map(|d| d.visible_bounds()))?
        };
        let w = px(w).min(screen.size.width);
        let h = px(h).min(screen.size.height);
        if w <= px(0.) || h <= px(0.) {
            return None;
        }
        let fitted = Bounds::new(
            point(
                requested.left().min(screen.right() - w).max(screen.left()),
                requested.top().min(screen.bottom() - h).max(screen.top()),
            ),
            size(w, h),
        );
        Some(if max {
            WindowBounds::Maximized(fitted)
        } else {
            WindowBounds::Windowed(fitted)
        })
    }

    pub(super) fn persist(&self, core: &shellpp_core::Core) -> Result<(), shellpp_core::CoreError> {
        let value = serde_json::json!(self).to_string();
        if core.settings_get()?.get(GEOMETRY).and_then(|v| v.as_str()) != Some(value.as_str()) {
            core.settings_set(SettingsSetInput {
                values: [(GEOMETRY.to_owned(), value.into())].into(),
                reset: vec![],
            })?;
        }
        Ok(())
    }
}

pub(crate) fn bounds(state: &Entity<AppState>, cx: &App) -> Option<WindowBounds> {
    let settings = state.read(cx).core()?.settings_get().ok()?;
    let value = settings.get(GEOMETRY)?.as_str()?;
    serde_json::from_str::<Geometry>(value)
        .or_else(|_| {
            serde_json::from_str::<Rect>(value).map(|rect| Geometry {
                rect,
                monitor: None,
            })
        })
        .ok()?
        .fit(cx)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct WindowState {
    pub(super) geometry: Option<Geometry>,
    navigation: Navigation,
}

#[derive(Debug, Serialize, Deserialize)]
pub(super) struct SavedPlacement {
    pub(super) main: Navigation,
    pub(super) windows: Vec<WindowState>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) rdp_windows: Vec<super::restore::RdpWindow>,
}

fn navigation(
    Navigation(id, visible, width, vertical): Navigation,
) -> (Section, bool, Pixels, bool) {
    let section = Section::ITEMS
        .into_iter()
        .find(|s| s.element_id().as_ref() == id)
        .unwrap_or_default();
    (section, visible, details::clamp_width(px(width)), vertical)
}

pub(super) fn layout(state: &Entity<AppState>, cx: &App) -> (Section, bool, Pixels, bool) {
    let stored = state
        .read(cx)
        .core()
        .and_then(|c| c.device_preference("window_state").ok().flatten())
        .and_then(|v| serde_json::from_value(v.get("main").cloned().unwrap_or(v)).ok());
    stored.map(navigation).unwrap_or_else(|| {
        (
            Section::Hosts,
            true,
            metrics::at_100(metrics::WIDTH_DETAILS),
            false,
        )
    })
}

impl Shell {
    pub(super) fn navigation(&self) -> Navigation {
        Navigation(
            self.section.element_id().to_string(),
            self.sidebar_visible,
            self.details_width.into(),
            self.vertical_tabs,
        )
    }

    pub(super) fn window_state(&self) -> WindowState {
        WindowState {
            geometry: self.geometry.clone(),
            navigation: self.navigation(),
        }
    }

    pub(super) fn apply_window_state(&mut self, saved: WindowState) {
        (
            self.section,
            self.sidebar_visible,
            self.details_width,
            self.vertical_tabs,
        ) = navigation(saved.navigation);
    }

    pub(super) fn persist_layout(&self, cx: &mut Context<Self>) {
        restore::save_from(self, cx);
    }

    pub(super) fn queue_layout(&mut self, cx: &mut Context<Self>) {
        self.layout_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(400))
                .await;
            let _ = this.update(cx, |this, cx| this.persist_layout(cx));
        }));
    }

    pub(super) fn queue_geometry(&mut self, window: &Window, cx: &mut Context<Self>) {
        if let Some(geometry) = Geometry::capture(window, cx) {
            self.geometry = Some(geometry);
            self.queue_layout(cx);
        }
    }
}

pub(super) fn checkpoints(cx: &mut Context<Shell>) -> gpui::Task<()> {
    cx.spawn(async move |this, cx| {
        loop {
            cx.background_executor()
                .timer(Duration::from_secs(60))
                .await;
            if this
                .update(cx, |shell, cx| {
                    if all_shells(cx)
                        .first()
                        .is_some_and(|first| first.entity_id() == cx.entity_id())
                    {
                        restore::save_from(shell, cx);
                    }
                })
                .is_err()
            {
                break;
            }
        }
    })
}
