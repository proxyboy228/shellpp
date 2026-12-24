//! The app side of the terminal benchmarks ([`super::bench`]): the demo
//! profile with a host for the test server, GPUI with the session layer
//! (no key files, no agent: only the test server's password is used) and
//! the drivers of the three modes.
//!
//! - `--bench-sessions N`: the app's main window with N real session tabs
//!   (the shell's `open_session`, the same panes, terminal views and session
//!   layer as a Connect); after `bench: ready` the app idles until a `quit`
//!   line arrives on stdin (`scripts/measure-terminal.ps1` sends it; closing
//!   the window asks first while sessions run, UI 4.6) or the window closes.
//! - `--bench-splits`: the same main window with 4 session tabs of 4 panes
//!   each (the tab's pane group splits its panes and opens the session in
//!   the new pane, as Ctrl+Shift+D / Ctrl+Shift+E and Enter in the new
//!   pane's host list do); then the same idle.
//! - `--bench-flood`: one session tab in the main window; its terminal gets
//!   the flood command typed again and again (`TerminalHandle::send_input`,
//!   the path of typed input) until the time is up, with the sample lines
//!   the script reads the memory at; then the scrollback check and the
//!   same idle.
//! - `--bench-output`, `--bench-latency`: a benchmark window that shows one
//!   terminal view (the tabs' view and session layer) and a probe. The
//!   session layer's local backend is the app's PTY backend plus one extra
//!   shell id, [`DIRECT_SHELL_ID`], that starts `seq` itself as the program
//!   (`--bench-output`'s `local-direct` run). The `bare-*` runs of
//!   `--bench-output` ([`super::bench_pty`]) use no window and no terminal;
//!   their PTY has the size of the benchmark window's terminal grid.
//!
//! Timing ends at the terminal's paint, before platform presentation.
//! The probe checks the shaped rows from this frame's prepaint, including
//! cache hits. The window is activated first.
//! While a measurement runs, every frame and every wait between frames
//! checks that the window is active and shown (not minimized): an inactive
//! window may be throttled by the platform, and a minimized one draws no
//! frames at all. A run that saw the window otherwise even once is printed
//! as invalid.

use std::cell::RefCell;
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::{
    AnyWindowHandle, App, AppContext as _, AsyncApp, Context, Entity, IntoElement, Keystroke,
    ParentElement as _, Render, Styled as _, Window, WindowBounds, WindowOptions, div, px, size,
};
use shellpp_term_local::{LocalError, ShellInfo, ShellSpec};

use super::bench::{
    BenchArgs, BenchMode, FLOOD_LINES, FloodShell, LocalSeq, OutputKind, SPLIT_PANES, SPLIT_TABS,
    ScrollbackCheck, Sequence, latency_char, latency_line_start, local_seq, millis, percentile,
    seq_direct_finished, seq_finished, seq_shell_finished, shows_marker,
};
use super::bench_pty::{self, BareRun, GridSize};
use super::demo;
use super::test_server::DevServer;
use crate::app::{self, RootView};
use crate::panes::{Direction, PaneGroup, PaneId};
use crate::session_ui::{HostKeyAsk, HostKeyReply, Phase, SessionPane};
use crate::sessions::transport::TermParts;
use crate::sessions::{
    HostKeyChoice, KeySources, LocalBackend, ManagerOptions, OpenRequest, PromptKind, PromptReply,
    PtyBackend, SessionHandle, SessionState, SessionTarget,
};
use crate::shell::{SessionId, SessionKind, SessionRequest, Shell};
use crate::state::AppState;
use crate::terminal::render::{PaintObserver, PaintSample};
use crate::terminal::{TerminalHandle, TerminalOptions, TerminalView};
use crate::theme;

/// Connecting and the shell's first prompt.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(60);
/// One flood run (15 MB of output through the terminal; about 1.5 s on
/// OpenSSH in Docker in stage 2a's numbers).
const FLOOD_RUN_TIMEOUT: Duration = Duration::from_secs(300);
/// How often the flood checks the screen.
const FLOOD_POLL: Duration = Duration::from_millis(100);
/// One echoed keystroke.
const KEY_TIMEOUT: Duration = Duration::from_secs(10);
/// One diagnostic refresh after a stall. Such a run is marked invalid.
const STALLED: Duration = Duration::from_secs(1);
/// The whole output benchmark of one terminal.
const OUTPUT_TIMEOUT: Duration = Duration::from_secs(900);
/// The screen must stay unchanged this long to count as settled.
const SETTLE: Duration = Duration::from_millis(400);
/// Pause between keystrokes (no pipelining of echoes).
const KEY_GAP: Duration = Duration::from_millis(30);
/// The benchmark window (the app's default window size).
const WINDOW_WIDTH: f32 = 1280.;
const WINDOW_HEIGHT: f32 = 800.;
/// The local shell id that starts `seq 1 <N>` itself (no shell).
const DIRECT_SHELL_ID: &str = "bench-seq-direct";

#[allow(clippy::print_stdout)]
pub(super) fn say(line: &str) {
    println!("bench: {line}");
}

/// Runs one benchmark and returns the process exit code.
/// `SHELLPP_BENCH_HIGHLIGHT_RULES=<n>`: n custom keyword highlighting
/// rules of the kind people write (words, a date, ids), for the measurement
/// of their cost (plan of run 4, item 5.5; D77).
pub const HIGHLIGHT_RULES_ENV: &str = "SHELLPP_BENCH_HIGHLIGHT_RULES";

/// `SHELLPP_BENCH_RECORD_OUTPUT=1`: sessions record their output (the
/// setting `logs.record_output`, D75), for the measurement of its cost.
pub const RECORD_OUTPUT_ENV: &str = "SHELLPP_BENCH_RECORD_OUTPUT";

const BENCH_PATTERNS: [&str; 10] = [
    "timeout",
    "refused",
    "denied",
    "panic",
    "segfault",
    "out of memory",
    "[0-9]{4}-[0-9]{2}-[0-9]{2}",
    "\\bpid=[0-9]+",
    "WARN(ING)?",
    "0x[0-9a-f]{8}",
];

fn install_bench_rules() {
    let count: usize = std::env::var(HIGHLIGHT_RULES_ENV)
        .ok()
        .and_then(|value| value.trim().parse().ok())
        .unwrap_or(0);
    if count == 0 {
        return;
    }
    let views: Vec<shellpp_core::service::snippets::HighlightRuleView> = BENCH_PATTERNS
        .iter()
        .cycle()
        .take(count)
        .map(
            |pattern| shellpp_core::service::snippets::HighlightRuleView {
                record: shellpp_core::service::dto::RecordRef {
                    vault_id: uuid::Uuid::nil(),
                    record_id: uuid::Uuid::now_v7(),
                },
                kind: "custom".into(),
                category: None,
                pattern: Some((*pattern).to_owned()),
                case_insensitive: true,
                color_dark: crate::theme::highlight::hex(crate::theme::highlight::PALETTE[6][0]),
                color_light: None,
                enabled: true,
            },
        )
        .collect();
    let rules = crate::terminal::highlight::Rules::from_views(&views);
    say(&format!("highlight rules: {}", rules.custom_count()));
    crate::terminal::highlight::install(rules);
}

pub fn run(args: BenchArgs) -> ExitCode {
    let server = match DevServer::start(args.server_json.as_deref()) {
        Ok(server) => server,
        Err(error) => {
            say(&format!("failed test server: {error}"));
            return ExitCode::from(1);
        }
    };
    say(&format!("server {}", server.kind.label()));
    // Only the test server's own host keys are accepted.
    let fingerprints: Rc<[String]> = server.host_key_fingerprints.clone().into();
    let profile = match demo::create_profile() {
        Ok(profile) => profile,
        Err(error) => {
            say(&format!("failed {error}"));
            return ExitCode::from(1);
        }
    };
    crate::logging::init(&profile.dirs().logs);
    let memory = std::env::var("SHELLPP_BENCH_MEMORY").ok().filter(|value| {
        matches!(args.mode, BenchMode::Sessions(1)) && matches!(value.as_str(), "fresh" | "seeded")
    });
    let setup = if memory.as_deref() == Some("fresh") {
        demo::open_fresh(profile, demo::FreshStage::Unlocked).map(|opened| (opened, 0))
    } else {
        demo::open(profile).map(|(opened, summary)| (opened, summary.hosts))
    };
    let (opened, hosts) = match setup {
        Ok(opened) => opened,
        Err(error) => {
            say(&format!("failed {error}"));
            return ExitCode::from(1);
        }
    };
    say(&format!("demo profile with {hosts} hosts"));
    say(&format!("parser batch target {} KiB", batch_bytes() / 1024));
    say(&format!(
        "visible burst delay {} ms",
        crate::terminal::view::wake_delay_ms()
    ));
    if std::env::var(RECORD_OUTPUT_ENV).is_ok_and(|value| value.trim() == "1") {
        let set = opened
            .core
            .settings_set(shellpp_core::service::dto::SettingsSetInput {
                values: [("logs.record_output".to_owned(), serde_json::json!(true))]
                    .into_iter()
                    .collect(),
                reset: Vec::new(),
            });
        match set {
            Ok(_) => say("output recording: on"),
            Err(error) => {
                say(&format!(
                    "failed turning on output recording: {}",
                    error.code()
                ));
                return ExitCode::from(1);
            }
        }
    }
    let server = Rc::new(server);
    let prepare = |core: &shellpp_core::Core, server: &DevServer| {
        server
            .save_host(core, "Benchmark server")
            .map(|(vault_id, record_id)| SessionTarget::Host {
                vault_id,
                record_id,
            })
    };
    let target = match memory
        .is_none()
        .then(|| prepare(&opened.core, &server))
        .transpose()
    {
        Ok(target) => target,
        Err(error) => {
            say(&format!("failed saving the test server host: {error}"));
            return ExitCode::from(1);
        }
    };

    let outcome: Rc<RefCell<Option<Result<(), String>>>> = Rc::new(RefCell::new(None));
    let outcome_in_app = outcome.clone();
    let mode = args.mode.clone();
    let appearance = args.appearance;
    let seq = local_seq();
    let real_shell = server.has_real_shell();
    let memory_server = server.clone();
    let flood_shell = if server.has_real_shell() {
        FloodShell::Bash
    } else {
        FloodShell::Russh
    };
    let direct = match &mode {
        BenchMode::Output { lines } => seq.direct_program().map(|program| ShellSpec {
            id: Some(DIRECT_SHELL_ID.to_owned()),
            label: "seq".to_owned(),
            program: program.to_path_buf(),
            args: vec!["1".to_owned(), lines.to_string()],
        }),
        BenchMode::Sessions(_)
        | BenchMode::Splits
        | BenchMode::Flood { .. }
        | BenchMode::Soak { .. }
        | BenchMode::Latency { .. } => None,
    };
    gpui_kit::application()
        .with_assets(app::assets::AppAssets)
        .run(move |cx: &mut App| {
            gpui_kit::init(cx);
            theme::install(appearance, cx);
            app::root::bind_keys(cx);
            crate::terminal::init(cx);
            install_bench_rules();
            let state = cx.new(|cx| {
                let mut state = AppState::new(opened, cx);
                if memory.is_some() {
                    // The plain --demo idle run includes periodic retention.
                    state.start_tick(cx);
                }
                state
            });
            // Never the user's ~/.ssh or agent: the host has a password.
            let options = ManagerOptions {
                local: Arc::new(BenchLocal {
                    pty: PtyBackend::new(),
                    direct,
                }),
                ..crate::sessions::ui::options(KeySources::none())
            };
            let installed = crate::sessions::ui::install(&state, options, cx);
            let windows: Rc<RefCell<Windows>> = Rc::new(RefCell::new(Windows::default()));
            let quit_state = state.clone();
            let quit_windows = windows.clone();
            cx.on_app_quit(move |cx| {
                release_sessions(&quit_windows.borrow(), cx);
                // The core is no longer shared: its files close and the
                // demo profile is deleted.
                quit_state.update(cx, |state, _| state.shutdown());
                async {}
            })
            .detach();
            // Closing a window ends the run.
            cx.on_window_closed(|cx, _| cx.quit()).detach();
            if !installed {
                *outcome_in_app.borrow_mut() = Some(Err("the session layer did not start".into()));
                cx.quit();
                return;
            }
            if in_main_window(&mode) {
                let Ok((window, root)) = app::open_main_window(state.clone(), cx) else {
                    *outcome_in_app.borrow_mut() = Some(Err("the main window did not open".into()));
                    cx.quit();
                    return;
                };
                windows.borrow_mut().main = Some(root.clone());
                let (connect, quit) = stdin_commands();
                cx.activate(true);
                cx.spawn(async move |cx: &mut AsyncApp| {
                    // Measure a genuinely empty or 300-host unlocked profile.
                    // Add the test host only after the parent sampled RSS.
                    let soak_target = if let Some(target) = target {
                        target
                    } else {
                        say("memory before");
                        if connect.recv().await.is_err() {
                            *outcome_in_app.borrow_mut() =
                                Some(Err("memory measurement cancelled".into()));
                            cx.update(|cx| cx.quit());
                            return;
                        }
                        let target = cx.update(|cx| {
                            state
                                .read(cx)
                                .core()
                                .ok_or_else(|| "profile was closed".to_owned())
                                .and_then(|core| prepare(core, &memory_server))
                        });
                        match target {
                            Ok(target) => target,
                            Err(error) => {
                                *outcome_in_app.borrow_mut() = Some(Err(error));
                                cx.update(|cx| cx.quit());
                                return;
                            }
                        }
                    };
                    let SessionTarget::Host { record_id, .. } = soak_target else {
                        unreachable!("the benchmark target is a saved host");
                    };
                    let result = match mode {
                        BenchMode::Sessions(count) => {
                            session_tabs(cx, window, &root, count, record_id, &fingerprints).await
                        }
                        BenchMode::Splits => {
                            split_tabs(cx, window, &root, record_id, &fingerprints).await
                        }
                        BenchMode::Soak { minutes } => {
                            super::soak::run(
                                cx,
                                window,
                                &root,
                                soak_target,
                                &fingerprints,
                                minutes,
                                real_shell,
                            )
                            .await
                        }
                        BenchMode::Flood {
                            seconds,
                            sample_seconds,
                        } => {
                            let plan = FloodPlan {
                                shell: flood_shell,
                                duration: Duration::from_secs(seconds),
                                every: Duration::from_secs(sample_seconds),
                            };
                            flood(cx, window, &root, record_id, &fingerprints, plan).await
                        }
                        BenchMode::Output { .. } | BenchMode::Latency { .. } => {
                            Err("not a main window benchmark".to_owned())
                        }
                    };
                    let ready = result.is_ok();
                    *outcome_in_app.borrow_mut() = Some(result);
                    if ready && quit.recv().await.is_err() {
                        // No stdin to listen to: the window ends the run.
                        futures::future::pending::<()>().await;
                    }
                    close_tabs(cx, &root);
                    // The closed tabs let go of their sessions first.
                    sleep(cx, Duration::from_millis(300)).await;
                    cx.update(|cx| cx.quit());
                })
                .detach();
                return;
            }
            let bench = match open_bench_window(cx) {
                Ok(bench) => bench,
                Err(error) => {
                    *outcome_in_app.borrow_mut() = Some(Err(error));
                    cx.quit();
                    return;
                }
            };
            windows.borrow_mut().bench = Some(bench.root.clone());
            cx.activate(true);
            cx.spawn(async move |cx: &mut AsyncApp| {
                let result = match target {
                    Some(target) => drive(cx, &bench, &mode, target, &fingerprints, &seq).await,
                    None => Err("benchmark host was not prepared".into()),
                };
                *outcome_in_app.borrow_mut() = Some(result);
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
    drop(server);
    let result = outcome.borrow_mut().take();
    match result {
        Some(Ok(())) => ExitCode::SUCCESS,
        Some(Err(error)) => {
            say(&format!("failed {error}"));
            ExitCode::from(1)
        }
        None => {
            say("failed the run ended early");
            ExitCode::from(1)
        }
    }
}

/// The benchmarks that run in the app's main window (real tabs and panes)
/// and idle until `quit` once ready.
fn in_main_window(mode: &BenchMode) -> bool {
    matches!(
        mode,
        BenchMode::Sessions(_)
            | BenchMode::Splits
            | BenchMode::Flood { .. }
            | BenchMode::Soak { .. }
    )
}

/// The local backend of the benchmarks: the app's PTY backend, plus
/// [`DIRECT_SHELL_ID`] for `seq` as the program of `--bench-output`'s
/// `local-direct` run.
struct BenchLocal {
    pty: PtyBackend,
    direct: Option<ShellSpec>,
}

impl LocalBackend for BenchLocal {
    fn shells(&self, refresh: bool) -> Vec<ShellInfo> {
        self.pty.shells(refresh)
    }

    fn default_id(&self, shells: &[ShellInfo]) -> Option<String> {
        self.pty.default_id(shells)
    }

    fn resolve(
        &self,
        requested: Option<&str>,
        setting: Option<&str>,
        shells: &[ShellInfo],
    ) -> Result<ShellSpec, LocalError> {
        if requested == Some(DIRECT_SHELL_ID) {
            return self.direct.clone().ok_or(LocalError::NoShell);
        }
        self.pty.resolve(requested, setting, shells)
    }

    fn spawn(
        &self,
        spec: &ShellSpec,
        cols: u16,
        rows: u16,
        term: &str,
    ) -> Result<TermParts, LocalError> {
        self.pty.spawn(spec, cols, rows, term)
    }
}

/// The run's windows, for the release at quit.
#[derive(Default)]
struct Windows {
    /// The main window of `--bench-sessions`.
    main: Option<Entity<RootView>>,
    /// The benchmark window of `--bench-output` and `--bench-latency`.
    bench: Option<Entity<BenchRoot>>,
}

/// Ends every session and lets go of everything that shares the core (the
/// session manager, the sessions' handles in the terminals' sinks), so that
/// the app state can close the core and delete the demo profile: Windows
/// cannot delete an open database.
fn release_sessions(windows: &Windows, cx: &mut App) {
    if let Some(root) = &windows.main
        && let Some(shell) = root.read(cx).shell().cloned()
    {
        shell.update(cx, |shell, cx| shell.shutdown_sessions(cx));
    }
    crate::sessions::ui::shutdown(cx);
    if let Some(root) = &windows.bench {
        let terminals = root.read(cx).terminals.clone();
        for terminal in terminals {
            terminal.read(cx).handle().set_sink(None);
        }
    }
    if cx.has_global::<crate::sessions::ui::Sessions>() {
        drop(cx.remove_global::<crate::sessions::ui::Sessions>());
    }
}

/// The script sends `connect` after the optional baseline and `quit`
/// after the last sample. Both channels close on EOF.
fn stdin_commands() -> (async_channel::Receiver<()>, async_channel::Receiver<()>) {
    let (connect, start) = async_channel::bounded(1);
    let (sender, receiver) = async_channel::bounded(1);
    let spawned = std::thread::Builder::new()
        .name("bench-stdin".to_owned())
        .spawn(move || {
            use std::io::BufRead as _;
            for line in std::io::stdin().lock().lines() {
                match line {
                    Ok(line) if line.trim() == "connect" => {
                        let _ = connect.try_send(());
                    }
                    Ok(line) if line.trim() == "quit" => {
                        let _ = sender.send_blocking(());
                        return;
                    }
                    Ok(_) => {}
                    Err(_) => return,
                }
            }
        });
    if spawned.is_err() {
        say("stdin is not read; close the window to end the run");
    }
    (start, receiver)
}

type Check = Box<dyn Fn(&[String]) -> bool>;

/// One observer per benchmark terminal. Durations before enqueue include
/// the input path, peer processing, transport and any queue backpressure.
/// Queue and parser aggregates use constant space on long ConPTY runs.
#[derive(Default)]
struct Pipeline {
    armed: Option<Instant>,
    first_chunk: bool,
    to_queue: Vec<Duration>,
    queue_peak: usize,
    queue_time: Duration,
    chunks: u64,
    parse_wait: Duration,
    parse_time: Duration,
    slices: u64,
    output: Option<(u64, Sequence)>,
}

#[derive(Default)]
struct Timings(Mutex<Pipeline>);

fn batch_bytes() -> usize {
    use crate::terminal::model::{BATCH_BYTES, CHUNK_BYTES};
    static BATCH: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *BATCH.get_or_init(|| {
        std::env::var("SHELLPP_BENCH_BATCH_KIB")
            .ok()
            .and_then(|value| value.parse::<usize>().ok())
            .and_then(|kib| kib.checked_mul(1024))
            .filter(|bytes| (CHUNK_BYTES..=BATCH_BYTES).contains(bytes))
            .unwrap_or(BATCH_BYTES)
    })
}

impl crate::terminal::model::ParserObserver for Timings {
    fn dequeued(&self, queued: Instant, depth: usize, bytes: &[u8]) {
        let age = queued.elapsed();
        let mut stats = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(start) = stats.armed else {
            // The first frame containing the final number stops the clock,
            // even if its line ending arrives in a later PTY read.
            if let Some((last, sequence)) = &mut stats.output
                && sequence.pending_last_line(*last)
            {
                sequence.feed(bytes);
            }
            return;
        };
        if queued < start {
            return;
        }
        if !stats.first_chunk {
            stats.first_chunk = true;
            stats.to_queue.push(queued.duration_since(start));
        }
        stats.queue_peak = stats.queue_peak.max(depth);
        stats.queue_time += age;
        stats.chunks += 1;
        if let Some((_, sequence)) = &mut stats.output {
            sequence.feed(bytes);
        }
    }

    fn parsed(&self, wait: Duration, elapsed: Duration) {
        let mut stats = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if stats.armed.is_some() {
            stats.parse_wait += wait;
            stats.parse_time += elapsed;
            stats.slices += 1;
        }
    }
}

/// Only paints while a measurement is armed count towards the timing stats.
#[derive(Default)]
struct Probe {
    timings: Arc<Timings>,
    prepare: Vec<Duration>,
    paint: Vec<Duration>,
    first_line: Option<Duration>,
    lock_waits: Vec<Duration>,
    resizes: Vec<Duration>,
    last_paint: Option<Instant>,
    forced: usize,
    /// Completed parser slices of the hidden terminal at key dispatch.
    background: Option<usize>,
    overlaps: usize,
    check: Option<Check>,
    hit: Option<Instant>,
    /// First reason the measurements since the last report are invalid.
    lapse: Option<&'static str>,
}

impl Probe {
    fn pending_last_line(&self) -> bool {
        self.timings
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .output
            .is_some_and(|(last, sequence)| sequence.pending_last_line(last))
    }

    fn observe(&self, handle: &TerminalHandle, lines: Option<u64>) {
        handle.set_benchmark_batch_bytes(batch_bytes());
        self.timings
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .output = lines.map(|lines| (lines, Sequence::default()));
        handle.observe_parser(self.timings.clone());
    }

    fn painted(&mut self, frame: PaintSample) {
        if self.check.is_none() {
            return;
        }
        self.watch(frame.active, frame.visible);
        self.last_paint = Some(frame.at);
        self.lock_waits.push(frame.lock_wait);
        self.resizes.push(frame.resize_time);
        self.prepare.push(frame.prepare_time);
        self.paint.push(frame.paint_time);
        if self.first_line.is_none() {
            let stats = self
                .timings
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some((last, _)) = stats.output
                && let Some(start) = stats.armed
                && frame.rows.iter().any(|row| {
                    row.trim_end()
                        .parse::<u64>()
                        .is_ok_and(|n| (1..=last).contains(&n))
                })
            {
                self.first_line = Some(frame.at.saturating_duration_since(start));
            }
        }
        if self.check.as_ref().is_some_and(|check| check(&frame.rows)) {
            if let (Some(before), Some(after)) = (self.background, frame.background_sequence)
                && after != before
            {
                self.overlaps += 1;
            }
            self.hit = Some(frame.at);
            self.timings
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .armed = None;
            self.check = None;
        }
    }

    fn stalled(&mut self, start: Instant, now: Instant) -> bool {
        // Loaded samples must rely exclusively on normal notifications.
        if self.background.is_some()
            || now.duration_since(self.last_paint.unwrap_or(start)) < STALLED
        {
            return false;
        }
        self.forced += 1;
        self.lapse
            .get_or_insert("forced refresh after a paint stall");
        true
    }

    /// Records the window's state while a measurement runs; the first lapse
    /// is kept.
    fn watch(&mut self, active: bool, visible: bool) {
        if self.lapse.is_some() {
            return;
        }
        if !visible {
            self.lapse = Some("the window was hidden or minimized");
        } else if !active {
            self.lapse = Some("the window was not active");
        }
    }
}

/// The benchmark window's view: only the active terminal is on screen.
struct BenchRoot {
    terminals: Vec<Entity<TerminalView>>,
    active: Option<usize>,
}

impl Render for BenchRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let terminal = self
            .active
            .and_then(|index| self.terminals.get(index).cloned());
        div().size_full().relative().children(terminal)
    }
}

/// The benchmark window and its view.
struct Bench {
    window: AnyWindowHandle,
    root: Entity<BenchRoot>,
    probe: Rc<RefCell<Probe>>,
}

fn open_bench_window(cx: &mut App) -> Result<Bench, String> {
    let probe = Rc::new(RefCell::new(Probe::default()));
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::centered(
            size(px(WINDOW_WIDTH), px(WINDOW_HEIGHT)),
            cx,
        )),
        ..WindowOptions::default()
    };
    let (window, root) = gpui_kit::open_window(options, cx, move |_, cx| {
        cx.new(|_| BenchRoot {
            terminals: Vec::new(),
            active: None,
        })
    })
    .map_err(|_| "the benchmark window did not open".to_owned())?;
    Ok(Bench {
        window,
        root,
        probe,
    })
}

/// One terminal of the benchmark: its view and session.
struct BenchTerminal {
    view: Entity<TerminalView>,
    session: SessionHandle,
    events: futures::channel::mpsc::UnboundedReceiver<crate::sessions::SessionEvent>,
}

impl BenchTerminal {
    fn screen(&self, cx: &mut AsyncApp) -> Vec<String> {
        cx.update(|cx| self.view.read(cx).handle().screen_text())
    }
}

pub(super) async fn sleep(cx: &mut AsyncApp, duration: Duration) {
    cx.background_executor().timer(duration).await;
}

/// Opens a terminal view in the benchmark window, makes it the visible one
/// and opens `request` on it.
async fn open_terminal(
    cx: &mut AsyncApp,
    bench: &Bench,
    request: OpenRequest,
) -> Result<BenchTerminal, String> {
    let view = add_view(cx, bench).await?;
    open_session(cx, view, request)
}

/// A new terminal view in the benchmark window, visible, focused and laid
/// out (its grid has the window's size), without a session.
async fn add_view(cx: &mut AsyncApp, bench: &Bench) -> Result<Entity<TerminalView>, String> {
    let view = cx
        .update_window(bench.window, |_, window, cx| {
            cx.new(|cx| TerminalView::new(TerminalOptions::default(), window, cx))
        })
        .map_err(|_| "the benchmark window closed".to_owned())?;
    cx.update(|cx| {
        let probe = bench.probe.clone();
        cx.set_global(PaintObserver {
            target: view.read(cx).handle().term().clone(),
            background: None,
            painted: Box::new(move |frame| probe.borrow_mut().painted(frame)),
        });
        bench.root.update(cx, |root, cx| {
            root.terminals.push(view.clone());
            root.active = Some(root.terminals.len() - 1);
            cx.notify();
        });
    });
    // The first layout gives the grid its real size.
    cx.update_window(bench.window, |_, window, cx| {
        view.update(cx, |view, cx| view.focus(window, cx));
        window.refresh();
    })
    .map_err(|_| "the benchmark window closed".to_owned())?;
    sleep(cx, Duration::from_millis(100)).await;
    Ok(view)
}

/// Opens `request` on the terminal `view`.
fn open_session(
    cx: &mut AsyncApp,
    view: Entity<TerminalView>,
    request: OpenRequest,
) -> Result<BenchTerminal, String> {
    let opened = cx.update(|cx| {
        let handle = view.read(cx).handle();
        let size = handle.size();
        let manager = crate::sessions::ui::manager(cx).ok_or("no session manager")?;
        manager
            .open(
                request,
                (size.cols, size.rows),
                Arc::new(crate::sessions::ui::ViewTerminal(handle)),
            )
            .map_err(|error| error.message().to_owned())
    })?;
    Ok(BenchTerminal {
        view,
        session: opened.handle,
        events: opened.events,
    })
}

/// Waits until the session is connected, answering the first-connection
/// dialog with "Accept and save" only for one of the test server's own
/// keys (`fingerprints`); any other key ends the run.
async fn wait_connected(
    cx: &mut AsyncApp,
    terminal: &mut BenchTerminal,
    fingerprints: &[String],
) -> Result<(), String> {
    let deadline = Instant::now() + CONNECT_TIMEOUT;
    loop {
        while terminal.events.try_recv().is_ok() {}
        let view = terminal.session.view();
        match view.state {
            SessionState::Connected => return Ok(()),
            SessionState::Failed | SessionState::Ended | SessionState::Closed => {
                return Err(format!(
                    "the session did not connect: {}",
                    view.message().unwrap_or_default()
                ));
            }
            _ => {}
        }
        if let Some(prompt) = &view.prompt {
            let reply = match &prompt.kind {
                PromptKind::HostKeyUnknown { key } => {
                    check_host_key(&key.fingerprint, fingerprints)?;
                    PromptReply::HostKey(HostKeyChoice::AcceptAndSave)
                }
                other => return Err(format!("unexpected {} prompt", other.name())),
            };
            let _ = terminal.session.reply(prompt.id, reply);
        }
        if Instant::now() > deadline {
            return Err("timeout while connecting".to_owned());
        }
        sleep(cx, Duration::from_millis(10)).await;
    }
}

/// Waits until the screen shows something and stays unchanged for
/// [`SETTLE`] (the shell's prompt after its start-up output). Returns the
/// last non-empty row (the prompt).
async fn wait_prompt(cx: &mut AsyncApp, terminal: &BenchTerminal) -> Result<String, String> {
    let deadline = Instant::now() + CONNECT_TIMEOUT;
    let mut last: Vec<String> = Vec::new();
    let mut since = Instant::now();
    loop {
        let screen = terminal.screen(cx);
        if screen != last {
            last = screen;
            since = Instant::now();
        } else if since.elapsed() >= SETTLE
            && let Some(prompt) = last.iter().rev().find(|row| !row.trim().is_empty())
        {
            return Ok(prompt.clone());
        }
        if Instant::now() > deadline {
            return Err("no shell prompt".to_owned());
        }
        sleep(cx, Duration::from_millis(20)).await;
    }
}

/// Arms the probe with `check` and waits for the frame that passes it.
async fn measure_frame(
    cx: &mut AsyncApp,
    bench: &Bench,
    timeout: Duration,
    check: Check,
    start: impl FnOnce(&mut AsyncApp) -> Result<Instant, String>,
) -> Result<Duration, String> {
    {
        let mut probe = bench.probe.borrow_mut();
        probe.hit = None;
        probe.last_paint = None;
        probe.check = Some(check);
        let mut stats = probe
            .timings
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        stats.armed = Some(Instant::now());
        stats.first_chunk = false;
    }
    let t0 = match start(cx) {
        Ok(t0) => t0,
        Err(error) => {
            bench.probe.borrow_mut().check = None;
            return Err(error);
        }
    };
    let deadline = t0 + timeout;
    let mut forced = false;
    loop {
        if let Some(hit) = bench.probe.borrow().hit {
            return Ok(hit.saturating_duration_since(t0));
        }
        // A minimized window draws no frame to check it on.
        let (active, visible) = cx
            .update_window(bench.window, |_, window, _| {
                (window.is_window_active(), window.is_visible())
            })
            .map_err(|_| "the benchmark window closed".to_owned())?;
        bench.probe.borrow_mut().watch(active, visible);
        if Instant::now() > deadline {
            bench.probe.borrow_mut().check = None;
            return Err("timeout waiting for the frame".to_owned());
        }
        // Let normal notifications drive paint. One rescue attempt exposes
        // missed notifications without silently shortening the measurement.
        if !forced && bench.probe.borrow_mut().stalled(t0, Instant::now()) {
            forced = true;
            cx.update_window(bench.window, |_, window, _| window.refresh())
                .map_err(|_| "the benchmark window closed".to_owned())?;
        }
        sleep(cx, Duration::from_millis(50)).await;
    }
}

async fn drive(
    cx: &mut AsyncApp,
    bench: &Bench,
    mode: &BenchMode,
    target: SessionTarget,
    fingerprints: &[String],
    seq: &LocalSeq,
) -> Result<(), String> {
    cx.update_window(bench.window, |_, window, _| window.activate_window())
        .map_err(|_| "the benchmark window closed".to_owned())?;
    match mode {
        BenchMode::Sessions(_)
        | BenchMode::Splits
        | BenchMode::Flood { .. }
        | BenchMode::Soak { .. } => Err("this benchmark runs in the main window".to_owned()),
        BenchMode::Output { lines } => {
            output_runs(cx, bench, target, fingerprints, seq, *lines).await
        }
        BenchMode::Latency {
            keys,
            background_output,
        } => {
            let mut background = if *background_output {
                // Adding the foreground view below leaves this session alive,
                // with its normal reader and parser, but no visible grid.
                let mut terminal =
                    open_terminal(cx, bench, OpenRequest::Ssh(target.clone())).await?;
                wait_connected(cx, &mut terminal, fingerprints).await?;
                wait_prompt(cx, &terminal).await?;
                let handle = cx.update(|cx| {
                    let view = terminal.view.read(cx);
                    view.watch_output(true, false);
                    view.handle()
                });
                handle.set_benchmark_batch_bytes(batch_bytes());
                let progress = Arc::new(BackgroundProgress::default());
                handle.observe_parser(progress.clone());
                Some(BackgroundOutput {
                    baseline: handle.traffic().0,
                    progress,
                    handle,
                    terminal,
                    started: false,
                })
            } else {
                None
            };
            let mut local = open_terminal(cx, bench, OpenRequest::Local { shell_id: None }).await?;
            wait_connected(cx, &mut local, fingerprints).await?;
            let mut samples = latency(cx, bench, &local, *keys, background.as_mut()).await?;
            report_latency("local", &mut samples, bench);
            local.session.close();

            let mut ssh = open_terminal(cx, bench, OpenRequest::Ssh(target)).await?;
            wait_connected(cx, &mut ssh, fingerprints).await?;
            let mut samples = latency(cx, bench, &ssh, *keys, background.as_mut()).await?;
            report_latency("ssh", &mut samples, bench);
            ssh.session.close();
            if let Some(background) = background {
                background.terminal.session.close();
            }
            Ok(())
        }
    }
}

/// Keep the timing prefix stable for the script. Report only completed
/// measurements and start the next terminal with fresh diagnostics.
fn frame_note(bench: &Bench) -> String {
    let mut probe = std::mem::take(&mut *bench.probe.borrow_mut());
    let validity = match probe.lapse {
        Some(why) => format!(" (invalid: {why})"),
        None => String::new(),
    };
    let p95_us = |samples: &mut [Duration]| {
        percentile(samples, 95.0).unwrap_or_default().as_secs_f64() * 1_000_000.0
    };
    let mut stats = probe
        .timings
        .0
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let output = stats.output.map_or_else(String::new, |(last, sequence)| {
        let first = probe
            .first_line
            .map_or_else(|| "unobserved".to_owned(), millis);
        format!(" (first_numeric_frame_ms={first}){}", sequence.note(last))
    });
    let mean_us = |total: Duration, n: u64| total.as_secs_f64() * 1_000_000.0 / n.max(1) as f64;
    format!(
        " (frames={}, forced_refreshes={}, grid_lock_p95={:.2} us, resize_p95={:.2} us, prepare_p95={:.2} us, paint_p95={:.2} us, to_queue_p95={:.2} us, queue_peak={}, queue_mean={:.2} us, parser_lock_mean={:.2} us, parse_mean={:.2} us){output}{validity}",
        probe.lock_waits.len(),
        probe.forced,
        p95_us(&mut probe.lock_waits),
        p95_us(&mut probe.resizes),
        p95_us(&mut probe.prepare),
        p95_us(&mut probe.paint),
        p95_us(&mut stats.to_queue),
        stats.queue_peak,
        mean_us(stats.queue_time, stats.chunks),
        mean_us(stats.parse_wait, stats.slices),
        mean_us(stats.parse_time, stats.slices),
    )
}

fn report_latency(name: &str, samples: &mut [Duration], bench: &Bench) {
    let p50 = percentile(samples, 50.0).unwrap_or_default();
    let p95 = percentile(samples, 95.0).unwrap_or_default();
    let p99 = percentile(samples, 99.0).unwrap_or_default();
    let (suffix, coverage) = {
        let mut probe = bench.probe.borrow_mut();
        if probe.background.is_some() {
            if probe.overlaps != samples.len() {
                probe
                    .lapse
                    .get_or_insert("incomplete overlap with background traffic");
            }
            (
                "-loaded",
                format!(", overlap={}/{}", probe.overlaps, samples.len()),
            )
        } else {
            ("", String::new())
        }
    };
    say(&format!(
        "latency {name}{suffix} p50={} ms p95={} ms p99={} ms (n={}{coverage}){}",
        millis(p50),
        millis(p95),
        millis(p99),
        samples.len(),
        frame_note(bench)
    ));
}

/// `--bench-sessions`: N session tabs in the main window, opened one after
/// the other as a Connect does (the first answers the first-connection
/// dialog with "Accept and save"); then every terminal waits at its prompt
/// and `bench: ready` is printed.
async fn session_tabs(
    cx: &mut AsyncApp,
    window: AnyWindowHandle,
    root: &Entity<RootView>,
    count: usize,
    host: uuid::Uuid,
    fingerprints: &[String],
) -> Result<(), String> {
    let started = Instant::now();
    let shell = main_shell(cx, root, host).await?;
    let mut panes = Vec::with_capacity(count);
    for _ in 0..count {
        let (_, pane) = open_host_tab(cx, window, &shell, host, fingerprints).await?;
        panes.push(pane);
    }
    let connected_ms = started.elapsed().as_millis();
    settle_all(cx, &panes).await?;
    say(&format!("sessions connected {count} in {connected_ms} ms"));
    say("ready");
    Ok(())
}

/// The shell of the main window, once the app state knows the benchmark
/// host (it learns about it through the core's events).
pub(super) async fn main_shell(
    cx: &mut AsyncApp,
    root: &Entity<RootView>,
    host: uuid::Uuid,
) -> Result<Entity<Shell>, String> {
    let shell = cx
        .update(|cx| root.read(cx).shell().cloned())
        .ok_or("the main window shows no shell")?;
    let deadline = Instant::now() + CONNECT_TIMEOUT;
    while cx.update(|cx| root.read(cx).state().read(cx).host(host).is_none()) {
        if Instant::now() > deadline {
            return Err("the benchmark host did not appear".to_owned());
        }
        sleep(cx, Duration::from_millis(20)).await;
    }
    Ok(shell)
}

/// Opens a session tab to the saved host as a Connect does and waits until
/// its session runs.
pub(super) async fn open_host_tab(
    cx: &mut AsyncApp,
    window: AnyWindowHandle,
    shell: &Entity<Shell>,
    host: uuid::Uuid,
    fingerprints: &[String],
) -> Result<(SessionId, Entity<SessionPane>), String> {
    let id = cx.update(|cx| {
        shell.update(cx, |shell, cx| {
            shell.open_session(SessionRequest::new(SessionKind::Ssh).host(host), cx)
        })
    });
    // The pane's session starts at the shell's next frame.
    refresh(cx, window)?;
    let pane = cx
        .update(|cx| shell.read(cx).pane(id).cloned())
        .ok_or("the tab has no session pane")?;
    wait_running(cx, &pane, fingerprints).await?;
    Ok((id, pane))
}

/// Asks the window for a frame (new panes start their sessions when drawn).
fn refresh(cx: &mut AsyncApp, window: AnyWindowHandle) -> Result<(), String> {
    cx.update_window(window, |_, window, _| window.refresh())
        .map_err(|_| "the main window closed".to_owned())
}

/// `--bench-splits`: [`SPLIT_TABS`] session tabs, each split into a 2 x 2
/// grid of [`SPLIT_PANES`] panes with a session to the benchmark host in
/// every pane; then every terminal waits at its prompt and `bench: ready`
/// is printed.
async fn split_tabs(
    cx: &mut AsyncApp,
    window: AnyWindowHandle,
    root: &Entity<RootView>,
    host: uuid::Uuid,
    fingerprints: &[String],
) -> Result<(), String> {
    let started = Instant::now();
    let shell = main_shell(cx, root, host).await?;
    let mut panes = Vec::with_capacity(SPLIT_TABS * SPLIT_PANES);
    for _ in 0..SPLIT_TABS {
        let (id, first) = open_host_tab(cx, window, &shell, host, fingerprints).await?;
        let group = cx
            .update(|cx| shell.read(cx).group(id).cloned())
            .ok_or("the tab has no panes")?;
        let first_id = cx.update(|cx| group.read(cx).active_pane());
        panes.push(first);
        // The first pane keeps the top left; a pane to its right, one
        // below it, one below the right one.
        let (right, pane) =
            split_pane(cx, window, &group, first_id, Direction::Row, fingerprints).await?;
        panes.push(pane);
        let (_, pane) = split_pane(
            cx,
            window,
            &group,
            first_id,
            Direction::Column,
            fingerprints,
        )
        .await?;
        panes.push(pane);
        let (_, pane) =
            split_pane(cx, window, &group, right, Direction::Column, fingerprints).await?;
        panes.push(pane);
        let count = cx.update(|cx| group.read(cx).pane_count());
        if count != SPLIT_PANES {
            return Err(format!("a tab has {count} panes, not {SPLIT_PANES}"));
        }
    }
    let connected_ms = started.elapsed().as_millis();
    settle_all(cx, &panes).await?;
    say(&format!(
        "splits connected {} sessions ({SPLIT_TABS} tabs x {SPLIT_PANES} panes) in {} ms",
        panes.len(),
        connected_ms
    ));
    say("ready");
    Ok(())
}

/// Splits pane `from` of `group` in `direction` and opens a session to the
/// same target in the new pane (the new pane's host list offers it first;
/// Enter opens it), then waits until it runs.
async fn split_pane(
    cx: &mut AsyncApp,
    window: AnyWindowHandle,
    group: &Entity<PaneGroup>,
    from: PaneId,
    direction: Direction,
    fingerprints: &[String],
) -> Result<(PaneId, Entity<SessionPane>), String> {
    let new = cx
        .update(|cx| {
            group.update(cx, |group, cx| {
                group.activate(from, cx);
                let target = group.target(from, cx)?;
                let new = group.split(direction, cx)?;
                group.open_in(new, &target, cx);
                Some(new)
            })
        })
        .ok_or("a pane could not be split")?;
    refresh(cx, window)?;
    let pane = cx
        .update(|cx| group.read(cx).session(new).cloned())
        .ok_or("the new pane has no session")?;
    wait_running(cx, &pane, fingerprints).await?;
    Ok((new, pane))
}

/// What `--bench-flood` runs.
#[derive(Clone, Copy, Debug)]
struct FloodPlan {
    shell: FloodShell,
    duration: Duration,
    every: Duration,
}

/// The memory sample lines of the flood: `bench: flood sample <phase>
/// <seconds>`, at the start, every [`FloodPlan::every`] and at the end.
struct Samples {
    started: Instant,
    every: Duration,
    next: Duration,
}

impl Samples {
    fn start(every: Duration) -> Self {
        say("flood sample start 0");
        Self {
            started: Instant::now(),
            every,
            next: every,
        }
    }

    fn elapsed(&self) -> Duration {
        self.started.elapsed()
    }

    /// Prints the samples that are due.
    fn tick(&mut self) {
        let elapsed = self.elapsed();
        if elapsed >= self.next {
            say(&format!("flood sample run {}", elapsed.as_secs()));
            while self.next <= elapsed {
                self.next += self.every;
            }
        }
    }

    fn end(&self) {
        say(&format!("flood sample end {}", self.elapsed().as_secs()));
    }
}

/// `--bench-flood`: one session tab; the flood command again and again
/// until the time is up (the last run goes on to its end), the sample lines
/// meanwhile; then the scrollback against its cap and `bench: ready`.
async fn flood(
    cx: &mut AsyncApp,
    window: AnyWindowHandle,
    root: &Entity<RootView>,
    host: uuid::Uuid,
    fingerprints: &[String],
    plan: FloodPlan,
) -> Result<(), String> {
    let shell = main_shell(cx, root, host).await?;
    let (_, pane) = open_host_tab(cx, window, &shell, host, fingerprints).await?;
    wait_settled(cx, &pane).await?;
    let handle = cx
        .update(|cx| {
            pane.read(cx)
                .terminal()
                .map(|terminal| terminal.read(cx).handle())
        })
        .ok_or("the tab has no terminal")?;
    handle.set_benchmark_batch_bytes(batch_bytes());
    say(&format!(
        "flood {} for {} s, a memory sample every {} s",
        plan.shell.label(),
        plan.duration.as_secs(),
        plan.every.as_secs()
    ));
    let mut samples = Samples::start(plan.every);
    let mut runs: u64 = 0;
    while samples.elapsed() < plan.duration {
        let run = runs + 1;
        type_line(&handle, &plan.shell.command(run));
        let shell = plan.shell;
        wait_screen(cx, &handle, &mut samples, move |rows| {
            shell.output_finished(rows, run)
        })
        .await
        .map_err(|()| format!("flood run {run} did not end"))?;
        if let Some(mark) = plan.shell.mark_command(run) {
            type_line(&handle, &mark);
            wait_screen(cx, &handle, &mut samples, move |rows| {
                shows_marker(rows, run)
            })
            .await
            .map_err(|()| format!("flood run {run} has no end marker"))?;
        }
        runs = run;
    }
    let elapsed = samples.elapsed();
    samples.end();
    say(&format!(
        "flood runs {runs} in {} s ({} lines)",
        elapsed.as_secs(),
        runs * FLOOD_LINES
    ));
    // Session terminals keep the default scrollback (`TerminalOptions`).
    let cap = crate::terminal::DEFAULT_SCROLLBACK;
    let lines = handle.history_size();
    let check = ScrollbackCheck::of(lines, cap);
    say(&format!(
        "flood scrollback {lines} lines, cap {cap} ({})",
        check.label()
    ));
    if check == ScrollbackCheck::Over {
        return Err(format!(
            "the scrollback holds {lines} lines, more than its cap {cap}"
        ));
    }
    say("ready");
    Ok(())
}

/// Types `line` and Enter into the terminal (the sink of typed input).
pub(super) fn type_line(handle: &TerminalHandle, line: &str) {
    let mut bytes = line.as_bytes().to_vec();
    bytes.push(b'\r');
    handle.send_input(bytes);
}

/// Polls the screen until `done` holds, printing the samples that fall
/// due; gives up after [`FLOOD_RUN_TIMEOUT`].
async fn wait_screen(
    cx: &mut AsyncApp,
    handle: &TerminalHandle,
    samples: &mut Samples,
    done: impl Fn(&[String]) -> bool,
) -> Result<(), ()> {
    let deadline = Instant::now() + FLOOD_RUN_TIMEOUT;
    loop {
        samples.tick();
        if done(&handle.screen_text()) {
            return Ok(());
        }
        if Instant::now() > deadline {
            return Err(());
        }
        sleep(cx, FLOOD_POLL).await;
    }
}

/// Waits until the tab's session runs, answering the first-connection
/// dialog with "Accept and save" only for one of the test server's own
/// keys (`fingerprints`).
async fn wait_running(
    cx: &mut AsyncApp,
    pane: &Entity<SessionPane>,
    fingerprints: &[String],
) -> Result<(), String> {
    let deadline = Instant::now() + CONNECT_TIMEOUT;
    loop {
        let (phase, ask) = cx.update(|cx| {
            let pane = pane.read(cx);
            (pane.phase().clone(), pane.host_key().cloned())
        });
        match phase {
            Phase::Running => return Ok(()),
            Phase::Failed(failure) => {
                return Err(format!("the session did not connect ({})", failure.code()));
            }
            Phase::Closed | Phase::Ended(_) | Phase::Dropped(_) => {
                return Err("the session ended".to_owned());
            }
            Phase::Connecting(_) | Phase::Reconnecting(_) => {}
        }
        match ask {
            Some(HostKeyAsk::Unknown(key)) => {
                check_host_key(&key.fingerprint, fingerprints)?;
                cx.update(|cx| {
                    pane.update(cx, |pane, cx| {
                        pane.answer_host_key(HostKeyReply::AcceptAndSave, cx)
                    })
                });
            }
            Some(HostKeyAsk::Changed { .. }) => {
                return Err("the test server's host key changed".to_owned());
            }
            None => {}
        }
        if Instant::now() > deadline {
            return Err("timeout while connecting".to_owned());
        }
        sleep(cx, Duration::from_millis(10)).await;
    }
}

/// Whether `fingerprint` is one of the test server's own host keys; the
/// benchmark never trusts any other server.
fn check_host_key(fingerprint: &str, fingerprints: &[String]) -> Result<(), String> {
    if fingerprints.iter().any(|known| known == fingerprint) {
        Ok(())
    } else {
        Err("the server presented a host key that is not the test server's".to_owned())
    }
}

/// Waits until the tab's terminal shows something and stays unchanged for
/// [`SETTLE`] (the shell's prompt after its start-up output).
pub(super) async fn wait_settled(
    cx: &mut AsyncApp,
    pane: &Entity<SessionPane>,
) -> Result<(), String> {
    settle_all(cx, std::slice::from_ref(pane)).await
}

/// Start the quiet interval for every prompt in the same pass. Cached
/// terminal text is not proof that the corresponding SSH session is alive.
async fn settle_all(cx: &mut AsyncApp, panes: &[Entity<SessionPane>]) -> Result<(), String> {
    let deadline = Instant::now() + CONNECT_TIMEOUT;
    let mut previous = vec![Vec::<String>::new(); panes.len()];
    let mut since = Instant::now();
    loop {
        let changed = cx.update(|cx| {
            let mut changed = false;
            for (pane, last) in panes.iter().zip(&mut previous) {
                let pane = pane.read(cx);
                check_live_prompt(pane.phase(), pane.ssh_stats().1)?;
                let screen = pane
                    .terminal()
                    .map(|terminal| terminal.read(cx).handle().screen_text())
                    .unwrap_or_default();
                if *last != screen {
                    *last = screen;
                    changed = true;
                }
            }
            Ok::<_, String>(changed)
        })?;
        if changed {
            since = Instant::now();
        } else if since.elapsed() >= SETTLE
            && previous
                .iter()
                .all(|screen| screen.iter().any(|row| !row.trim().is_empty()))
        {
            return Ok(());
        }
        if Instant::now() > deadline {
            return Err("no shell prompt".to_owned());
        }
        sleep(cx, Duration::from_millis(20)).await;
    }
}

fn check_live_prompt(phase: &Phase, reconnects: u64) -> Result<(), String> {
    if !matches!(phase, Phase::Running) || reconnects != 0 {
        return Err("session closed or reconnected during measurement".into());
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn a_retained_prompt_must_not_hide_a_disconnect() {
    assert!(check_live_prompt(&Phase::Running, 0).is_ok());
    assert!(check_live_prompt(&Phase::Closed, 0).is_err());
    assert!(check_live_prompt(&Phase::Running, 1).is_err());
}

/// Closes every session tab of the main window (their sessions end).
fn close_tabs(cx: &mut AsyncApp, root: &Entity<RootView>) {
    cx.update(|cx| {
        if let Some(shell) = root.read(cx).shell().cloned() {
            shell.update(cx, |shell, cx| {
                let ids: Vec<_> = shell.sessions().tabs().iter().map(|tab| tab.id()).collect();
                for id in ids {
                    shell.close_session(id, cx);
                }
            });
        }
    });
}

/// `--bench-output`: the five runs of [`OutputKind`], in order, one output
/// line each.
async fn output_runs(
    cx: &mut AsyncApp,
    bench: &Bench,
    target: SessionTarget,
    fingerprints: &[String],
    seq: &LocalSeq,
    lines: u64,
) -> Result<(), String> {
    let numbers = format!("seq 1 {lines}");

    let mut ssh = open_terminal(cx, bench, OpenRequest::Ssh(target)).await?;
    wait_connected(cx, &mut ssh, fingerprints).await?;
    let size = cx.update(|cx| ssh.view.read(cx).handle().size());
    let grid = GridSize {
        cols: size.cols,
        rows: size.rows,
    };
    let finished = move |rows: &[String]| seq_finished(rows, lines);
    let elapsed = typed(cx, bench, &ssh, &numbers, lines, finished).await?;
    report_output(
        OutputKind::Ssh,
        lines,
        "typed into the SSH session; our terminal",
        elapsed,
        &frame_note(bench),
    );
    ssh.session.close();

    let bare_first = std::env::var("SHELLPP_BENCH_BARE_FIRST").as_deref() == Ok("1");
    if bare_first {
        bare_runs(cx, bench, seq, lines, grid).await?;
    }

    if seq.direct_program().is_some() {
        let elapsed = direct(cx, bench, lines).await?;
        report_output(
            OutputKind::LocalDirect,
            lines,
            &format!("{}; our terminal", seq.direct_label()),
            elapsed,
            &frame_note(bench),
        );
    } else {
        say(&format!(
            "output {} skipped: {}",
            OutputKind::LocalDirect.token(),
            seq.direct_label()
        ));
    }

    let mut local = open_terminal(cx, bench, OpenRequest::Local { shell_id: None }).await?;
    wait_connected(cx, &mut local, fingerprints).await?;
    let finished = move |rows: &[String]| seq_shell_finished(rows, lines);
    let elapsed = typed(cx, bench, &local, &seq.command(lines), lines, finished).await?;
    report_output(
        OutputKind::LocalShell,
        lines,
        &format!("{}; our terminal", seq.shell_label()),
        elapsed,
        &frame_note(bench),
    );
    local.session.close();
    if !bare_first {
        bare_runs(cx, bench, seq, lines, grid).await?;
    }
    Ok(())
}

async fn bare_runs(
    cx: &mut AsyncApp,
    bench: &Bench,
    seq: &LocalSeq,
    lines: u64,
    grid: GridSize,
) -> Result<(), String> {
    // Nothing of our terminal runs during the baselines.
    cx.update(|cx| {
        bench.root.update(cx, |root, cx| {
            root.active = None;
            cx.notify();
        });
    });

    if let Some(program) = seq.direct_program() {
        let program = program.to_path_buf();
        let run =
            bare(move || bench_pty::run_direct(&program, lines, grid, OUTPUT_TIMEOUT)).await?;
        report_bare(OutputKind::BareDirect, lines, seq.direct_label(), run);
    } else {
        say(&format!(
            "output {} skipped: {}",
            OutputKind::BareDirect.token(),
            seq.direct_label()
        ));
    }
    let shell_seq = seq.clone();
    let run = bare(move || bench_pty::run_shell(&shell_seq, lines, grid, OUTPUT_TIMEOUT)).await?;
    report_bare(OutputKind::BareShell, lines, seq.shell_label(), run);
    Ok(())
}

/// `bench: output <kind> seq 1 <N> (<how>): <seconds> s<note>`.
fn report_output(kind: OutputKind, lines: u64, how: &str, elapsed: Duration, note: &str) {
    say(&format!(
        "output {} seq 1 {lines} ({how}): {:.2} s{note}",
        kind.token(),
        elapsed.as_secs_f64()
    ));
}

fn report_bare(kind: OutputKind, lines: u64, how: &str, run: BareRun) {
    let read = if run.bytes < 1024 * 1024 {
        format!("{:.0} KB", run.bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", run.bytes as f64 / (1024.0 * 1024.0))
    };
    report_output(
        kind,
        lines,
        &format!("{how}; bare PTY reader, no terminal, {read} read"),
        run.elapsed,
        &run.sequence.note(lines),
    );
}

/// Runs a blocking baseline on a thread of its own.
async fn bare(
    run: impl FnOnce() -> Result<BareRun, String> + Send + 'static,
) -> Result<BareRun, String> {
    let (sender, receiver) = async_channel::bounded(1);
    std::thread::Builder::new()
        .name("bench-bare".to_owned())
        .spawn(move || {
            let _ = sender.send_blocking(run());
        })
        .map_err(|error| format!("baseline thread: {error}"))?;
    receiver
        .recv()
        .await
        .map_err(|_| "the baseline thread ended early".to_owned())?
}

/// Types `command` at the prompt and times it from Enter to the first frame
/// whose screen passes `finished`.
async fn typed(
    cx: &mut AsyncApp,
    bench: &Bench,
    terminal: &BenchTerminal,
    command: &str,
    lines: u64,
    finished: impl Fn(&[String]) -> bool + 'static,
) -> Result<Duration, String> {
    wait_prompt(cx, terminal).await?;
    write(&terminal.session, command.as_bytes())?;
    sleep(cx, Duration::from_millis(300)).await;
    let check = Box::new(finished);
    let handle = cx.update(|cx| terminal.view.read(cx).handle());
    bench.probe.borrow().observe(&handle, Some(lines));
    let session = terminal.session.clone();
    measure_frame(cx, bench, OUTPUT_TIMEOUT, check, move |_| {
        let t0 = Instant::now();
        write(&session, b"\r")?;
        Ok(t0)
    })
    .await
}

/// `local-direct`: a local terminal whose program is `seq 1 <lines>`; timed
/// from the session's start to the first frame that shows the last number.
async fn direct(cx: &mut AsyncApp, bench: &Bench, lines: u64) -> Result<Duration, String> {
    let view = add_view(cx, bench).await?;
    let check: Check = Box::new(move |rows| seq_direct_finished(rows, lines));
    let handle = cx.update(|cx| view.read(cx).handle());
    bench.probe.borrow().observe(&handle, Some(lines));
    let mut opened = None;
    let elapsed = measure_frame(cx, bench, OUTPUT_TIMEOUT, check, |cx| {
        let t0 = Instant::now();
        let request = OpenRequest::Local {
            shell_id: Some(DIRECT_SHELL_ID.to_owned()),
        };
        opened = Some(open_session(cx, view, request)?);
        Ok(t0)
    })
    .await;
    if let Some(terminal) = opened {
        // Give the reader and parser a bounded chance to verify the final
        // newline without extending the measured duration or forcing paint.
        // A missing newline remains an incomplete sequence in frame_note.
        let deadline = Instant::now() + Duration::from_secs(2);
        while elapsed.is_ok()
            && bench.probe.borrow().pending_last_line()
            && Instant::now() < deadline
        {
            sleep(cx, Duration::from_millis(5)).await;
        }
        // `seq` ended with 0 (the session closed itself) or is still running.
        terminal.session.close();
    }
    elapsed
}

fn write(session: &SessionHandle, bytes: &[u8]) -> Result<(), String> {
    session.write(bytes).map_err(|error| error.to_string())
}

/// Bytes removed from the queue are still in flight until the parser
/// publishes them in traffic(). This observer is installed at the idle
/// prompt, before starting the first burst. It never acquires the grid.
#[derive(Default)]
struct BackgroundProgress {
    dequeued: std::sync::atomic::AtomicU64,
    last_slice: Mutex<Option<(Instant, Duration)>>,
}

impl crate::terminal::model::ParserObserver for BackgroundProgress {
    fn dequeued(&self, _: Instant, _: usize, bytes: &[u8]) {
        self.dequeued
            .fetch_add(bytes.len() as u64, std::sync::atomic::Ordering::Relaxed);
    }

    fn parsed(&self, _: Duration, elapsed: Duration) {
        *self
            .last_slice
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((Instant::now(), elapsed));
    }
}

impl BackgroundProgress {
    fn ready(&self, parsed: u64, fresh: u64, now: Instant) -> bool {
        // Require both fresh *completed* output and another slice in flight.
        // For short SSH echoes, avoid dispatching right on a slice boundary.
        // The independent key-to-paint sequence check remains authoritative.
        let pending = self
            .dequeued
            .load(std::sync::atomic::Ordering::Relaxed)
            .saturating_sub(parsed);
        if fresh < 4096 || pending < 4096 {
            return false;
        }
        self.last_slice
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_some_and(|(at, elapsed)| {
                let age = now.saturating_duration_since(at);
                age >= elapsed / 2 && age < Duration::from_millis(50)
            })
    }
}

struct BackgroundOutput {
    terminal: BenchTerminal,
    handle: TerminalHandle,
    progress: Arc<BackgroundProgress>,
    baseline: u64,
    started: bool,
}

impl BackgroundOutput {
    /// Wait for actual parser progress immediately before each key. A batch
    /// is bounded and only restarted after its last number and prompt. This
    /// also covers pauses while connecting and clearing the foreground line.
    async fn prepare(&mut self, cx: &mut AsyncApp) -> Result<(), String> {
        const LINES: u64 = FLOOD_LINES;
        let deadline = Instant::now() + KEY_TIMEOUT;
        let mut before = self.handle.traffic().0;
        let mut last = before;
        let mut quiet_since = Instant::now();
        let mut sent = false;
        loop {
            let parsed = self.handle.traffic().0;
            let now = Instant::now();
            if self.progress.ready(
                parsed.saturating_sub(self.baseline),
                parsed.saturating_sub(before),
                now,
            ) {
                return Ok(());
            }
            if parsed != last {
                last = parsed;
                quiet_since = now;
            }
            // Reading screen_text() takes the grid lock, aligning the key
            // with the start of the next slice. Only read an idle terminal
            // to tell a completed burst from a temporary transport pause.
            if !sent
                && (!self.started
                    || (now.duration_since(quiet_since) >= Duration::from_millis(50)
                        && seq_finished(&self.handle.screen_text(), LINES)))
            {
                before = self.handle.traffic().0;
                write(
                    &self.terminal.session,
                    format!("seq 1 {LINES}\r").as_bytes(),
                )?;
                self.started = true;
                sent = true;
            }
            if Instant::now() >= deadline {
                return Err("no sustained background output".into());
            }
            sleep(cx, Duration::from_millis(1)).await;
        }
    }
}

/// `keys` keystrokes through the window (the platform input path of a
/// typed character), each timed from the key event to the frame that shows
/// it; after every 40 characters, Backspaces clear the line (not timed, no
/// command runs, nothing reaches the shell's history).
async fn latency(
    cx: &mut AsyncApp,
    bench: &Bench,
    terminal: &BenchTerminal,
    keys: usize,
    mut background: Option<&mut BackgroundOutput>,
) -> Result<Vec<Duration>, String> {
    let prompt = wait_prompt(cx, terminal).await?;
    let prompt = prompt.trim_end().to_owned();
    let handle = cx.update(|cx| terminal.view.read(cx).handle());
    bench.probe.borrow().observe(&handle, None);
    if let Some(load) = background.as_ref() {
        cx.update(|cx| cx.global_mut::<PaintObserver>().background = Some(load.handle.clone()));
    }
    cx.update_window(bench.window, |_, window, cx| {
        terminal.view.update(cx, |view, cx| view.focus(window, cx));
    })
    .map_err(|_| "the benchmark window closed".to_owned())?;
    let mut typed = String::new();
    let mut samples = Vec::with_capacity(keys);
    for index in 0..keys {
        if latency_line_start(index) && !typed.is_empty() {
            for _ in 0..typed.chars().count() {
                press(cx, bench, "backspace")?;
                sleep(cx, Duration::from_millis(5)).await;
            }
            typed.clear();
            wait_line(cx, &handle, &prompt, "").await?;
        }
        let character = latency_char(index);
        typed.push(character);
        let expected = typed.clone();
        let check_prompt = prompt.clone();
        let check: Check = Box::new(move |rows| line_shows(rows, &check_prompt, &expected));
        let key = character.to_string();
        let window = bench.window;
        if let Some(load) = background.as_deref_mut() {
            load.prepare(cx).await?;
        }
        let elapsed = measure_frame(cx, bench, KEY_TIMEOUT, check, |cx| {
            let t0 = Instant::now();
            if let Some(load) = background.as_ref() {
                bench.probe.borrow_mut().background = Some(load.handle.outbox().output_sequence());
            }
            cx.update_window(window, |_, window, cx| {
                window.dispatch_keystroke(
                    Keystroke::parse(&key).map_err(|_| "bad key".to_owned())?,
                    cx,
                );
                Ok::<(), String>(())
            })
            .map_err(|_| "the benchmark window closed".to_owned())??;
            Ok(t0)
        })
        .await?;
        samples.push(elapsed);
        sleep(cx, KEY_GAP).await;
    }
    Ok(samples)
}

fn press(cx: &mut AsyncApp, bench: &Bench, key: &str) -> Result<(), String> {
    let keystroke = Keystroke::parse(key).map_err(|_| "bad key".to_owned())?;
    cx.update_window(bench.window, |_, window, cx| {
        window.dispatch_keystroke(keystroke, cx);
    })
    .map_err(|_| "the benchmark window closed".to_owned())
}

/// Whether the last row that starts with the prompt shows `typed` right
/// after it (anything after `typed`, such as a suggestion, is ignored).
fn line_shows(rows: &[String], prompt: &str, typed: &str) -> bool {
    prompt_rest(rows, prompt).is_some_and(|rest| rest.trim_start().starts_with(typed))
}

/// The text after the prompt on the last row that starts with it.
fn prompt_rest<'a>(rows: &'a [String], prompt: &str) -> Option<&'a str> {
    rows.iter().rev().find_map(|row| row.strip_prefix(prompt))
}

async fn wait_line(
    cx: &mut AsyncApp,
    handle: &crate::terminal::TerminalHandle,
    prompt: &str,
    typed: &str,
) -> Result<(), String> {
    let deadline = Instant::now() + KEY_TIMEOUT;
    loop {
        let rows = handle.screen_text();
        let shown = prompt_rest(&rows, prompt).is_some_and(|rest| rest.trim() == typed);
        if shown {
            return Ok(());
        }
        if Instant::now() > deadline {
            return Err("the line was not cleared".to_owned());
        }
        sleep(cx, Duration::from_millis(10)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::{Duration, Instant, PaintSample, Probe, STALLED, line_shows};

    fn frame(active: bool, visible: bool) -> PaintSample {
        PaintSample {
            at: Instant::now(),
            background_sequence: None,
            rows: vec!["$ ".into()],
            lock_wait: Duration::from_micros(2),
            resize_time: Duration::from_micros(3),
            prepare_time: Duration::from_micros(6),
            paint_time: Duration::from_micros(4),
            active,
            visible,
        }
    }

    fn armed() -> Probe {
        Probe {
            check: Some(Box::new(|_| false)),
            ..Probe::default()
        }
    }

    #[test]
    fn only_completed_parser_slices_during_the_key_to_paint_interval_count() {
        let mut probe = Probe {
            background: Some(12),
            check: Some(Box::new(|_| true)),
            ..Probe::default()
        };
        probe.painted(PaintSample {
            background_sequence: Some(12),
            ..frame(true, true)
        });
        assert_eq!(probe.overlaps, 0);
        probe.check = Some(Box::new(|_| true));
        probe.painted(PaintSample {
            background_sequence: Some(13),
            ..frame(true, true)
        });
        assert_eq!(probe.overlaps, 1);
        let start = Instant::now();
        assert!(!probe.stalled(start, start + STALLED * 2));
        assert_eq!(probe.forced, 0);
    }

    #[test]
    fn loaded_keys_require_fresh_output_and_unfinished_parser_work() {
        use crate::terminal::model::ParserObserver as _;
        let progress = super::BackgroundProgress::default();
        let at = Instant::now();
        progress.dequeued(at, 1, &[0; 8192]);
        *progress.last_slice.lock().unwrap() = Some((at, Duration::from_millis(4)));
        let ready = at + Duration::from_millis(3);
        assert!(!progress.ready(4096, 0, ready), "no fresh output");
        assert!(!progress.ready(8192, 8192, ready), "batch drained");
        assert!(!progress.ready(4096, 4096, at), "at slice boundary");
        assert!(!progress.ready(4096, 4096, at + STALLED), "stale parser");
        assert!(progress.ready(4096, 4096, ready));
    }

    #[test]
    fn final_line_can_finish_after_the_measured_paint() {
        let (handle, _woken) = crate::terminal::headless(40, 4);
        let mut probe = Probe {
            check: Some(Box::new(|rows| super::seq_direct_finished(rows, 3))),
            ..Probe::default()
        };
        probe.observe(&handle, Some(3));
        probe.timings.0.lock().unwrap().armed = Some(Instant::now());
        handle.feed_blocking(b"1\r\n2\r\n3").unwrap();
        handle.flush_blocking();
        let painted = PaintSample {
            rows: handle.screen_text(),
            ..frame(true, true)
        };
        let at = painted.at;
        probe.painted(painted);
        assert_eq!(probe.hit, Some(at));
        assert!(probe.pending_last_line());
        assert!(
            probe
                .timings
                .0
                .lock()
                .unwrap()
                .output
                .unwrap()
                .1
                .note(3)
                .contains("invalid")
        );
        handle.feed_blocking(b"\r").unwrap();
        handle.flush_blocking();
        assert!(probe.pending_last_line());
        handle.feed_blocking(b"\n").unwrap();
        handle.flush_blocking();
        probe.painted(frame(true, true));
        assert_eq!(probe.hit, Some(at));
        assert!(!probe.pending_last_line());
        let stats = probe.timings.0.lock().unwrap();
        assert!(!stats.output.unwrap().1.note(3).contains("invalid"));
        assert_eq!(stats.chunks, 1, "verification does not extend timing");
    }

    #[test]
    fn sequence_and_queue_samples_follow_the_real_parser_across_chunks() {
        let (handle, _woken) = crate::terminal::headless(40, 4);
        let mut probe = armed();
        handle.observe_parser(probe.timings.clone());
        let start = Instant::now();
        {
            let mut stats = probe.timings.0.lock().unwrap();
            stats.output = Some((3, Default::default()));
            stats.armed = Some(start);
        }
        handle.feed_blocking(b"1\r\n2\r").unwrap();
        handle.feed_blocking(b"\n3\r\n").unwrap();
        handle.flush_blocking();
        probe.painted(PaintSample {
            rows: handle.screen_text(),
            ..frame(true, true)
        });
        assert!(probe.first_line.is_some());
        let stats = probe.timings.0.lock().unwrap();
        assert_eq!(stats.to_queue.len(), 1);
        assert_eq!(stats.chunks, 2);
        assert!((1..=2).contains(&stats.queue_peak));
        assert!((1..=2).contains(&stats.slices));
        assert!(!stats.output.unwrap().1.note(3).contains("invalid"));
    }

    #[test]
    fn one_frame_of_an_inactive_window_makes_the_run_invalid() {
        let mut probe = armed();
        probe.painted(frame(true, true));
        assert_eq!(probe.lapse, None);
        probe.painted(frame(false, true));
        probe.painted(frame(true, true));
        assert_eq!(probe.lapse, Some("the window was not active"));
    }

    #[test]
    fn a_window_minimized_between_frames_is_seen_too() {
        let mut probe = armed();
        probe.watch(false, false);
        assert_eq!(probe.lapse, Some("the window was hidden or minimized"));
    }

    #[test]
    fn frames_outside_a_measurement_are_not_checked() {
        let mut probe = Probe::default();
        probe.painted(frame(false, false));
        assert_eq!(probe.lapse, None);
        assert!(probe.lock_waits.is_empty());
    }

    #[test]
    fn the_frame_that_ends_the_measurement_is_checked() {
        let mut probe = Probe {
            check: Some(Box::new(|_| true)),
            ..Probe::default()
        };
        probe.painted(frame(false, true));
        assert!(probe.hit.is_some());
        assert_eq!(probe.lapse, Some("the window was not active"));
    }

    #[test]
    fn only_the_first_painted_snapshot_with_the_echo_ends_the_sample() {
        let mut probe = Probe {
            check: Some(Box::new(|rows| line_shows(rows, "$", "x"))),
            ..Probe::default()
        };
        let (handle, _woken) = crate::terminal::headless(40, 4);
        handle.feed_blocking(b"$ ").unwrap();
        handle.flush_blocking();
        let first = PaintSample {
            rows: handle.screen_text(),
            ..frame(true, true)
        };
        // The parser advances after the first snapshot but before its paint.
        handle.feed_blocking(b"x").unwrap();
        handle.flush_blocking();
        let second = PaintSample {
            rows: handle.screen_text(),
            ..frame(true, true)
        };
        let expected = second.at;
        probe.painted(first);
        assert_eq!(probe.hit, None);
        probe.painted(second);
        probe.painted(frame(false, false));
        assert_eq!(probe.hit, Some(expected));
        assert_eq!(probe.lapse, None);
        assert_eq!(probe.lock_waits, [Duration::from_micros(2); 2]);
        assert_eq!(probe.resizes, [Duration::from_micros(3); 2]);
    }

    #[test]
    fn a_refresh_requires_a_stall_since_the_last_paint_and_invalidates_the_run() {
        let mut probe = armed();
        let start = Instant::now();
        let mut sample = frame(true, true);
        sample.at = start + STALLED / 2;
        probe.painted(sample);
        assert!(!probe.stalled(start, start + STALLED));
        assert_eq!(probe.forced, 0);
        assert!(probe.stalled(start, start + STALLED * 2));
        assert_eq!(probe.forced, 1);
        assert!(probe.lapse.is_some());
    }

    #[test]
    fn the_first_lapse_is_kept() {
        let mut probe = armed();
        probe.watch(false, true);
        probe.watch(true, false);
        assert_eq!(probe.lapse, Some("the window was not active"));
    }
}
