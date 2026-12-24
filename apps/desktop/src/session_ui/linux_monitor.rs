//! Opt-in inspector tied to one terminal and one SSH login. Only the panel
//! owns the timer. An outstanding SSH command has its own close deadline and
//! single-flight guard, even when the panel is closed and immediately reopened.
mod view;

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use gpui::{
    App, AppContext as _, Context, EntityId, FocusHandle, KeyBinding, Task, WeakEntity, Window,
};
use gpui_kit::component::WindowExt as _;

use super::{OpenRequest, Phase, SessionPane};
use crate::{sessions::LinuxSnapshot, shell};

pub(super) const CONTEXT: &str = "LinuxSession";
const PANEL: &str = "LinuxMonitor";
const LIMIT: usize = 15 * 60;
const COLUMNS: usize = 60;
const DEFAULT_INTERVAL: u64 = 5;

gpui_kit::actions!(linux_monitor, [Toggle, Dismiss]);

pub(super) fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-shift-m", Toggle, Some(CONTEXT)),
        KeyBinding::new("escape", Dismiss, Some(PANEL)),
    ]);
}

impl SessionPane {
    pub(crate) fn monitoring_linux(&self) -> bool {
        self.monitor.is_some()
    }

    pub(crate) fn toggle_linux_monitor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.monitor.take().is_some() {
            self.request_focus(cx);
            return;
        }
        let Some(terminal) = &self.terminal else {
            return;
        };
        if !matches!(self.request, OpenRequest::Ssh(_))
            || self.phase != Phase::Running
            || !self.active
            || self.closed
        {
            return;
        }
        let source = terminal.entity_id();
        let generation = self.displayed_generation;
        if generation != self.ssh_stats().1 {
            return;
        }
        let pane = cx.weak_entity();
        let monitor = cx.new(|cx| Monitor::new(pane, source, generation, window, cx));
        let focus = monitor.read(cx).focus.clone();
        self.monitor = Some(monitor);
        self.focus_request = false;
        cx.notify();
        window.defer(cx, move |window, cx| window.focus(&focus, cx));
    }
}

#[derive(Clone, Copy, Default)]
struct Point {
    cpu: Option<f64>,
    ram: f64,
    swap: Option<f64>,
    disk: f64,
    network: Option<(f64, f64)>,
    disk_io: Option<(f64, f64)>,
    rtt_ms: Option<f64>,
}

#[derive(Default)]
struct History {
    last: Option<LinuxSnapshot>,
    points: VecDeque<(Instant, Point)>,
    interrupted: bool,
}

impl History {
    fn record(&mut self, sample: LinuxSnapshot, rtt: Option<Duration>) {
        let previous = self.last.as_ref().filter(|_| !self.interrupted);
        let point = Point {
            cpu: previous.and_then(|prev| sample.cpu_percent_since(prev)),
            ram: percent(
                sample.memory_total_kib - sample.memory_available_kib,
                sample.memory_total_kib,
            ),
            swap: (sample.swap_total_kib > 0).then(|| {
                percent(
                    sample.swap_total_kib - sample.swap_free_kib,
                    sample.swap_total_kib,
                )
            }),
            disk: percent(sample.root_used_kib, sample.root_total_kib),
            disk_io: previous.and_then(|prev| sample.disk_bytes_per_second_since(prev)),
            network: previous.and_then(|prev| sample.network_bytes_per_second_since(prev)),
            rtt_ms: rtt.map(|duration| duration.as_secs_f64() * 1000.0),
        };
        self.interrupted = false;
        self.last = Some(sample);
        self.push(Instant::now(), point);
    }

    fn push(&mut self, now: Instant, point: Point) {
        while self.points.len() == LIMIT
            || self
                .points
                .front()
                .is_some_and(|(at, _)| now.duration_since(*at) >= Duration::from_secs(LIMIT as u64))
        {
            self.points.pop_front();
        }
        self.points.push_back((now, point));
    }

    // Anchor each window at the last read (pause freezes the display). Keep
    // the peak of each time bucket, preserving spikes and gaps without drawing
    // hundreds of subpixel bars in a narrow pane.
    fn series(
        &self,
        minutes: u64,
        value: impl Fn(&Point) -> Option<f64>,
    ) -> [Option<f64>; COLUMNS] {
        let mut columns = [None; COLUMNS];
        if let Some((latest, _)) = self.points.back() {
            for (at, sample) in self.points.iter().rev() {
                let slot = (latest.duration_since(*at).as_secs() / minutes) as usize;
                let Some(column) = columns.get_mut(slot) else {
                    break;
                };
                if let Some(reading) = value(sample) {
                    *column = Some(column.unwrap_or(0.0_f64).max(reading));
                }
            }
        }
        columns
    }
}

fn percent(used: u64, total: u64) -> f64 {
    100.0 * used as f64 / total as f64
}

pub(super) struct Monitor {
    pane: WeakEntity<SessionPane>,
    source: EntityId,
    pub(super) generation: u64,
    focus: FocusHandle,
    history: History,
    interval: u64,
    minutes: u64,
    overview: bool,
    paused: bool,
    loading: bool,
    failed: bool,
    timer: Option<Task<()>>,
    request: Option<Task<()>>,
}

impl Monitor {
    fn new(
        pane: WeakEntity<SessionPane>,
        source: EntityId,
        generation: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut panel = Self {
            pane,
            source,
            generation,
            focus: cx.focus_handle(),
            history: History::default(),
            interval: DEFAULT_INTERVAL,
            minutes: 5,
            overview: false,
            paused: false,
            loading: false,
            failed: false,
            timer: None,
            request: None,
        };
        // Defer the first read until both the shell and pane have finished
        // their command handlers and the new inspector has an owner.
        panel.schedule(Duration::ZERO, window, cx);
        panel
    }

    fn dismiss(&mut self, cx: &mut Context<Self>) {
        let id = cx.entity_id();
        let _ = self.pane.update(cx, |pane, cx| {
            if pane
                .monitor
                .as_ref()
                .is_some_and(|panel| panel.entity_id() == id)
            {
                pane.monitor = None;
                pane.request_focus(cx);
            }
        });
    }

    fn eligible(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !window.is_window_active()
            || !window.is_visible()
            || window.has_active_dialog(cx)
            || window.has_active_sheet(cx)
        {
            return false;
        }
        let Some(owner) = self.pane.upgrade() else {
            return false;
        };
        let pane = owner.read(cx);
        pane.monitor
            .as_ref()
            .is_some_and(|panel| panel.entity_id() == cx.entity_id())
            && pane.active
            && !pane.closed
            && pane.ask.is_none()
            && pane.paste.is_none()
            && pane.ssh_stats().1 == self.generation
            && shell::shell_for(window, cx)
                .is_some_and(|shell| shell.read(cx).terminal_actions(self.source, cx).snapshot)
    }

    fn schedule(&mut self, delay: Duration, window: &mut Window, cx: &mut Context<Self>) {
        self.timer = if self.paused || self.loading {
            None
        } else {
            Some(cx.spawn_in(window, async move |this, cx| {
                if !delay.is_zero() {
                    cx.background_executor().timer(delay).await;
                }
                let _ = this.update_in(cx, |this, window, cx| this.refresh(window, cx));
            }))
        };
    }

    fn next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.schedule(Duration::from_secs(self.interval), window, cx);
    }

    fn toggle_pause(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.paused = !self.paused;
        self.history.interrupted = true;
        self.schedule(Duration::ZERO, window, cx);
        cx.notify();
    }

    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.loading {
            return;
        }
        self.timer = None;
        if !self.eligible(window, cx) {
            self.history.interrupted = true;
            self.next(window, cx);
            return;
        }
        let read = self.pane.upgrade().and_then(|owner| {
            owner
                .read(cx)
                .control
                .as_ref()?
                .linux_snapshot(self.generation)
        });
        let Some(read) = read else {
            self.failure(cx);
            return;
        };
        self.loading = true;
        let manual = self.paused;
        self.request = Some(cx.spawn_in(window, async move |this, cx| {
            let result = read.await.ok().flatten();
            let _ = this.update_in(cx, |this, window, cx| {
                this.loading = false;
                if !this.eligible(window, cx) || (this.paused && !manual) {
                    this.history.interrupted = true;
                } else if let Some(sample) = result {
                    let rtt = this
                        .pane
                        .upgrade()
                        .and_then(|owner| owner.read(cx).ssh_stats().0);
                    this.history.record(sample, rtt);
                    this.failed = false;
                } else {
                    this.failure(cx);
                    return;
                }
                this.next(window, cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn failure(&mut self, cx: &mut Context<Self>) {
        // Unsupported shells and denied exec requests should not be retried
        // indefinitely. A manual read remains available while paused.
        self.failed = true;
        self.paused = true;
        self.history.interrupted = true;
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_evicts_oldest_samples() {
        let mut history = History::default();
        let start = Instant::now();
        for n in 0..LIMIT + 3 {
            history.push(
                start + Duration::from_secs(n as u64),
                Point {
                    ram: n as f64,
                    ..Point::default()
                },
            );
        }
        assert_eq!(history.points.len(), LIMIT);
        assert_eq!(history.points.front().unwrap().1.ram, 3.);
        assert_eq!(history.points.back().unwrap().1.ram, (LIMIT + 2) as f64);
        history.push(start + Duration::from_secs(2000), Point::default());
        assert_eq!(history.points.len(), 1);
    }

    #[test]
    fn history_windows_keep_peaks_and_gaps() {
        let mut history = History::default();
        let start = Instant::now();
        for (elapsed, ram) in [(0, 5.), (100, 25.), (101, 20.)] {
            history.push(
                start + Duration::from_secs(elapsed),
                Point {
                    ram,
                    ..Point::default()
                },
            );
        }
        let short = history.series(1, |point| Some(point.ram));
        assert_eq!(&short[..3], &[Some(20.), Some(25.), None]);
        assert_eq!(short.into_iter().flatten().count(), 2);
        let medium = history.series(5, |point| Some(point.ram));
        assert_eq!(medium[0], Some(25.));
        assert_eq!(medium[20], Some(5.));
        assert_eq!(history.series(15, |p| p.cpu), [None; COLUMNS]);
    }
}
