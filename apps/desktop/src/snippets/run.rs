//! Running a snippet on its targets (UI 9.4; D66): the form of the values
//! of its `{{name}}` variables, the confirmation that lists the hosts when
//! there are two or more, and the results table.
//!
//! Every run goes through exec channels of the session layer
//! (`SessionManager::run_on_hosts`: saved credentials and known host keys
//! only, at most 8 hosts at once, each with [`RUN_TIMEOUT`]). The table
//! shows each host's status, exit code and, on click, its output; the
//! split tab of UI 9.4 for up to four hosts is not built yet (D66).

use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    App, ClickEvent, Context, Entity, FontWeight, IntoElement, Render, SharedString, Subscription,
    Task, Window, div,
};
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, WindowExt as _, h_flex, v_flex};
use shellpp_core::service::dto::RecordRef;
use shellpp_core::service::snippets::SnippetView;
use shellpp_ssh::batch::{BatchEvent, TargetOutcome};
use uuid::Uuid;

use super::strings;
use crate::hosts::controls::{ControlButton, ControlKind};
use crate::panels::widgets;
use crate::theme::metrics;

/// How long each host has to connect and run the script.
pub const RUN_TIMEOUT: Duration = Duration::from_secs(60);

const DIALOG_WIDTH: gpui::Rems = metrics::rpx(440.);
const RESULTS_WIDTH: gpui::Rems = metrics::rpx(720.);

/// Output as text: control characters other than new lines and tabs (and
/// so escape sequences and bidirectional overrides) are shown as `·`.
pub fn output_text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .chars()
        .map(|c| {
            let bidi = matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}');
            if (c.is_control() && c != '\n' && c != '\t') || bidi {
                '·'
            } else {
                c
            }
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq)]
enum ValueType {
    Text,
    Number,
    Port,
    Ip,
}
impl ValueType {
    fn next(self) -> Self {
        match self {
            Self::Text => Self::Number,
            Self::Number => Self::Port,
            Self::Port => Self::Ip,
            Self::Ip => Self::Text,
        }
    }
    fn label(self) -> &'static str {
        use crate::language::tr;
        match self {
            Self::Text => tr("Text", "Текст"),
            Self::Number => tr("Integer", "Целое"),
            Self::Port => tr("Port", "Порт"),
            Self::Ip => "IP",
        }
    }
    fn accepts(self, value: &str) -> bool {
        match self {
            Self::Text => true,
            Self::Number => value.parse::<i64>().is_ok(),
            Self::Port => {
                value.bytes().all(|b| b.is_ascii_digit())
                    && value.parse::<std::num::NonZeroU16>().is_ok()
            }
            Self::Ip => value.parse::<std::net::IpAddr>().is_ok(),
        }
    }
}

type VariableInputs = Rc<Vec<(String, Entity<InputState>, std::cell::Cell<ValueType>)>>;

fn filled_script(
    script: &str,
    inputs: &VariableInputs,
    cx: &App,
) -> Result<String, shellpp_core::snippet::FillError> {
    for (name, input, kind) in inputs.iter() {
        if !kind.get().accepts(&input.read(cx).value()) {
            return Err(shellpp_core::snippet::FillError::Missing(name.clone()));
        }
    }
    let values: HashMap<String, String> = inputs
        .iter()
        .map(|(name, input, _)| (name.clone(), input.read(cx).value().to_string()))
        .collect();
    shellpp_core::snippet::fill(script, &values)
}

struct ScriptPreview {
    script: Rc<str>,
    inputs: VariableInputs,
    _subscriptions: Vec<Subscription>,
}

impl Render for ScriptPreview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let text = match filled_script(&self.script, &self.inputs, cx) {
            Ok(script) => output_text(script.as_bytes()),
            Err(shellpp_core::snippet::FillError::TooLarge) => crate::language::tr(
                "The expanded script exceeds 64 KiB",
                "После подстановки размер скрипта превышает 64 КиБ",
            )
            .to_owned(),
            Err(shellpp_core::snippet::FillError::Missing(name)) => format!(
                "{} · {}",
                name,
                crate::language::label(strings::VARIABLES_INVALID)
            ),
        };
        v_flex()
            .gap(metrics::SPACE_1)
            .child(widgets::caption(
                crate::language::label(strings::VARIABLES_PREVIEW),
                cx,
            ))
            .child(
                div()
                    .id("snippet-command-preview")
                    .test_support()
                    .max_h(metrics::rpx(100.))
                    .overflow_y_scroll()
                    .on_scroll_wheel(widgets::contain_scroll)
                    .text_size(metrics::FONT_SIZE_BODY)
                    .child(text),
            )
    }
}

/// Asks the values of the snippet's variables and hands the filled script
/// to `then` (a snippet without variables: at once; the screen does not
/// call this then, as `then` updates the screen).
pub fn ask_values(
    snippet: &SnippetView,
    window: &mut Window,
    cx: &mut App,
    then: impl Fn(String, &mut Window, &mut App) + 'static,
) {
    if snippet.variables.is_empty() {
        then(snippet.script.clone(), window, cx);
        return;
    }
    ask_script_values(snippet.script.clone(), &snippet.variables, window, cx, then);
}

/// The values form for `script` and its `variables` (a host's startup
/// snippet too, UI 3.1).
pub fn ask_script_values(
    script: String,
    variables: &[String],
    window: &mut Window,
    cx: &mut App,
    then: impl Fn(String, &mut Window, &mut App) + 'static,
) {
    let inputs: Vec<_> = variables
        .iter()
        .map(|name| {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(name.clone()));
            (name.clone(), input, std::cell::Cell::new(ValueType::Text))
        })
        .collect();
    if let Some((_, first, _)) = inputs.first() {
        first.update(cx, |input, cx| input.focus(window, cx));
    }
    let inputs = Rc::new(inputs);
    let script: Rc<str> = script.into();
    let preview = cx.new(|cx| ScriptPreview {
        script: script.clone(),
        inputs: inputs.clone(),
        _subscriptions: inputs
            .iter()
            .map(|(_, input, _)| {
                cx.subscribe(input, |_: &mut ScriptPreview, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        cx.notify();
                    }
                })
            })
            .collect(),
    });
    let then = Rc::new(then);
    window.open_dialog(cx, move |dialog, window, cx| {
        let submit = {
            let inputs = inputs.clone();
            let script = script.clone();
            let then = then.clone();
            move |window: &mut Window, cx: &mut App| match filled_script(&script, &inputs, cx) {
                Ok(filled) => {
                    window.close_dialog(cx);
                    then(filled, window, cx);
                }
                Err(_) => tracing::warn!("snippet variables could not be filled"),
            }
        };
        let submit = Rc::new(submit);
        let on_ok = submit.clone();
        dialog
            .w(metrics::to_px(DIALOG_WIDTH, cx))
            .bg(cx.theme().popover)
            .rounded(metrics::RADIUS_OVERLAY)
            .close_button(false)
            .title(
                div()
                    .text_size(metrics::FONT_SIZE_TITLE)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(crate::language::label(strings::VARIABLES_TITLE)),
            )
            .child(
                v_flex()
                    .id("snippet-variables-form")
                    .test_support()
                    .gap(metrics::SPACE_3)
                    .child(widgets::caption(
                        crate::language::label(strings::VARIABLES_NOTE),
                        cx,
                    ))
                    .max_h(metrics::rpx(390.)).overflow_y_scroll()
                    .on_scroll_wheel(widgets::contain_scroll)
                    .children(inputs.iter().enumerate().map(|(ix,(name, input,kind))| {
                        let kinds=inputs.clone();
                        let refresh=preview.clone();
                        let invalid=!kind.get().accepts(&input.read(cx).value());
                        widgets::field(
                            name.clone(),
                            h_flex().gap(metrics::SPACE_2)
                                .child(div().min_w_0().flex_1().child(widgets::text_input(
                                    input,
                                    SharedString::from(format!("snippet-variable-{name}")),
                                    invalid,
                                    window,
                                    cx,
                                )))
                                .child(ControlButton::new(SharedString::from(format!("snippet-type-{name}")),ControlKind::Neutral)
                                    .label(kind.get().label())
                                    .tooltip(crate::language::tr("Change validation for this run · Text / Integer / Port / IP","Проверка на этот запуск · Текст / Целое / Порт / IP"))
                                    .on_click(move|_:&ClickEvent,window,cx|{
                                        let cell=&kinds[ix].2;
                                        cell.set(cell.get().next());
                                        refresh.update(cx,|_,cx|cx.notify());
                                        window.refresh();
                                    })),
                            None,
                            cx,
                        )
                    }))
                    .child(preview.clone()),
            )
            .on_ok(move |_, window, cx| {
                on_ok(window, cx);
                false
            })
            .footer(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap(metrics::SPACE_2)
                    .child(
                        ControlButton::new("snippet-variables-cancel", ControlKind::Neutral)
                            .label(crate::language::label(strings::CANCEL))
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        ControlButton::new("snippet-variables-run", ControlKind::Accent)
                            .label(crate::language::label(strings::RUN))
                            .on_click(move |_, window, cx| submit(window, cx)),
                    ),
            )
    });
}

/// What "Run in split tab" does (D81).
pub type SplitRun = Rc<dyn Fn(&mut Window, &mut App)>;

/// "Run on these hosts?" with the list (9.4: two or more hosts); `split`
/// (two to four hosts) offers "Run in split tab" beside Run (D81).
pub fn confirm(
    title: String,
    hosts: Vec<(Uuid, String)>,
    window: &mut Window,
    cx: &mut App,
    start: impl Fn(&mut Window, &mut App) + 'static,
    split: Option<SplitRun>,
) {
    let start = Rc::new(start);
    let body: SharedString = strings::confirm_body(&title, hosts.len()).into();
    let hosts = Rc::new(hosts);
    window.open_dialog(cx, move |dialog, _, cx| {
        let theme = cx.theme();
        let run = start.clone();
        let on_ok = start.clone();
        dialog
            .w(metrics::to_px(DIALOG_WIDTH, cx))
            .bg(theme.popover)
            .rounded(metrics::RADIUS_OVERLAY)
            .close_button(false)
            .title(
                div()
                    .text_size(metrics::FONT_SIZE_TITLE)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(crate::language::label(strings::CONFIRM_TITLE)),
            )
            .child(
                v_flex()
                    .id("snippet-confirm")
                    .test_support()
                    .gap(metrics::SPACE_2)
                    .child(
                        div()
                            .text_size(metrics::FONT_SIZE_BODY)
                            .text_color(theme.muted_foreground)
                            .child(body.clone()),
                    )
                    .child(
                        v_flex()
                            .id("snippet-confirm-hosts")
                            .max_h(metrics::rpx(240.))
                            .overflow_y_scroll()
                            .on_scroll_wheel(widgets::contain_scroll)
                            .gap(metrics::SPACE_1)
                            .children(hosts.iter().map(|(_, title)| {
                                div()
                                    .truncate()
                                    .text_size(metrics::FONT_SIZE_BODY)
                                    .child(format!("• {title}"))
                            })),
                    ),
            )
            // Enter: closed before the run opens its results, so the close
            // takes this dialog, not the results.
            .on_ok(move |_, window, cx| {
                window.close_dialog(cx);
                on_ok(window, cx);
                false
            })
            .footer(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap(metrics::SPACE_2)
                    .child(
                        ControlButton::new("snippet-confirm-cancel", ControlKind::Neutral)
                            .label(crate::language::label(strings::CANCEL))
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .children(split.clone().map(|split| {
                        ControlButton::new("snippet-confirm-split", ControlKind::Neutral)
                            .label(crate::language::label(strings::RUN_IN_SPLIT_TAB))
                            .tooltip(crate::language::label(strings::RUN_IN_SPLIT_TAB_HINT))
                            .on_click(move |_, window, cx| {
                                window.close_dialog(cx);
                                split(window, cx);
                            })
                    }))
                    .child(
                        ControlButton::new("snippet-confirm-run", ControlKind::Accent)
                            .label(crate::language::label(strings::RUN))
                            .on_click(move |_, window, cx| {
                                window.close_dialog(cx);
                                run(window, cx);
                            }),
                    ),
            )
    });
}

/// Where a host's run is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunState {
    Waiting,
    Running,
    Done(TargetOutcome),
    /// The session layer is not running (tests, a failed start).
    Unavailable,
    /// Waiting ended without a final result. Do not retry implicitly.
    Stopped,
}

/// One host of a run.
#[derive(Clone, Debug)]
pub struct RunRow {
    pub host: Uuid,
    pub title: String,
    pub state: RunState,
    pub expanded: bool,
}

impl RunRow {
    /// The status words and whether they mean failure.
    pub fn status(&self) -> (String, bool) {
        match &self.state {
            RunState::Waiting => (crate::language::label(strings::WAITING).to_owned(), false),
            RunState::Running => (crate::language::label(strings::RUNNING).to_owned(), false),
            RunState::Stopped => ("Stopped".to_owned(), false),
            RunState::Unavailable => (crate::language::label(strings::FAILED).to_owned(), true),
            RunState::Done(outcome) if outcome.succeeded() => {
                (crate::language::label(strings::SUCCESS).to_owned(), false)
            }
            RunState::Done(TargetOutcome::TimedOut(_)) => {
                (crate::language::label(strings::TIMED_OUT).to_owned(), true)
            }
            RunState::Done(_) => (crate::language::label(strings::FAILED).to_owned(), true),
        }
    }

    /// The exit code, or why there is none.
    pub fn detail(&self) -> String {
        let reason = |kind| {
            crate::session_ui::bridge::failure_of(crate::sessions::SessionError::Ssh(kind))
                .text()
                .to_owned()
        };
        match &self.state {
            RunState::Done(TargetOutcome::Finished(output)) => output
                .exit_status
                .map(strings::exit_code)
                .unwrap_or_default(),
            RunState::Done(TargetOutcome::ConnectFailed(error))
            | RunState::Done(TargetOutcome::ExecFailed(error)) => reason(error.kind),
            RunState::Stopped => "No result. Check the server before running again.".to_owned(),
            RunState::Unavailable => crate::language::label(strings::NOT_CONNECTED).to_owned(),
            _ => String::new(),
        }
    }

    /// The output kept, as text.
    pub fn output(&self) -> Option<(String, bool)> {
        match &self.state {
            RunState::Done(TargetOutcome::Finished(output))
            | RunState::Done(TargetOutcome::TimedOut(output)) => {
                Some((output_text(&output.stdout), output.truncated))
            }
            _ => None,
        }
    }
}

/// The results table of one run.
pub struct RunResults {
    title: String,
    rows: Vec<RunRow>,
    failed_only: bool,
    retry: Option<(gpui::WeakEntity<super::SnippetsScreen>, Uuid)>,
    stop: Option<tokio::task::AbortHandle>,
    _run: Option<Task<()>>,
}

impl std::fmt::Debug for RunResults {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RunResults")
            .field("rows", &self.rows.len())
            .finish_non_exhaustive()
    }
}

impl RunResults {
    /// Starts the run of `script` on `targets` (host id, title).
    pub fn start(
        title: String,
        script: String,
        vault_id: Uuid,
        targets: Vec<(Uuid, String)>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut rows: Vec<RunRow> = targets
            .iter()
            .map(|(host, title)| RunRow {
                host: *host,
                title: title.clone(),
                state: RunState::Waiting,
                expanded: false,
            })
            .collect();
        let mut stop = None;
        let run = match crate::sessions::ui::manager(cx) {
            None => {
                for row in &mut rows {
                    row.state = RunState::Unavailable;
                }
                None
            }
            Some(manager) => {
                let (events, mut received) = tokio::sync::mpsc::unbounded_channel();
                let hosts = targets
                    .iter()
                    .map(|(host, _)| RecordRef {
                        vault_id,
                        record_id: *host,
                    })
                    .collect();
                let (handle, done) = manager.start_batch(script, hosts, RUN_TIMEOUT, Some(events));
                stop = Some(handle);
                tracing::info!(targets = targets.len(), "snippet run started");
                Some(cx.spawn(async move |this, cx| {
                    while let Some(event) = received.recv().await {
                        if this
                            .update(cx, |results, cx| results.apply(event, cx))
                            .is_err()
                        {
                            return;
                        }
                    }
                    let outcomes = done.await;
                    let _ = this.update(cx, |results, cx| {
                        for (row, outcome) in results.rows.iter_mut().zip(outcomes) {
                            row.state = RunState::Done(outcome);
                        }
                        results.stop = None;
                        for row in &mut results.rows {
                            if matches!(row.state, RunState::Waiting | RunState::Running) {
                                row.state = RunState::Stopped;
                            }
                        }
                        let succeeded = results.succeeded();
                        tracing::info!(succeeded, total = results.rows.len(), "snippet run ended");
                        cx.notify();
                    });
                }))
            }
        };
        Self {
            title,
            rows,
            failed_only: false,
            retry: None,
            stop,
            _run: run,
        }
    }

    pub(super) fn with_retry(
        mut self,
        screen: gpui::WeakEntity<super::SnippetsScreen>,
        id: Uuid,
    ) -> Self {
        self.retry = Some((screen, id));
        self
    }

    /// Results shown as they are, with no run behind them (the screenshot
    /// run: nothing connects).
    pub fn preview(title: String, rows: Vec<RunRow>) -> Self {
        Self {
            title,
            rows,
            failed_only: false,
            retry: None,
            stop: None,
            _run: None,
        }
    }

    fn apply(&mut self, event: BatchEvent, cx: &mut Context<Self>) {
        match event {
            BatchEvent::Started(index) => {
                if let Some(row) = self.rows.get_mut(index) {
                    row.state = RunState::Running;
                }
            }
            BatchEvent::Finished(index, outcome) => {
                if let Some(row) = self.rows.get_mut(index) {
                    row.state = RunState::Done(outcome);
                }
            }
        }
        cx.notify();
    }

    pub fn rows(&self) -> &[RunRow] {
        &self.rows
    }

    /// Every host is done (or cannot run).
    pub fn finished(&self) -> bool {
        self.rows.iter().all(|row| {
            matches!(
                row.state,
                RunState::Done(_) | RunState::Unavailable | RunState::Stopped
            )
        })
    }

    pub fn succeeded(&self) -> usize {
        self.rows
            .iter()
            .filter(|row| matches!(&row.state, RunState::Done(outcome) if outcome.succeeded()))
            .count()
    }

    pub fn toggle(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(row) = self.rows.get_mut(index) {
            row.expanded = !row.expanded;
            cx.notify();
        }
    }

    /// Sets a row by hand (the screenshot run: nothing connects).
    pub fn show_row(
        &mut self,
        index: usize,
        state: RunState,
        expanded: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(row) = self.rows.get_mut(index) {
            row.state = state;
            row.expanded = expanded;
            cx.notify();
        }
    }
}

impl Render for RunResults {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let tokens = crate::theme::tokens(cx);
        let hover = theme.secondary_hover;
        let summary = if self.finished() {
            strings::summary(self.succeeded(), self.rows.len())
        } else {
            crate::language::label(strings::RUNNING).to_owned()
        };
        let failures = self.rows.iter().filter(|row| row.status().1).count();
        let rows = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| !self.failed_only || row.status().1)
            .map(|(index, row)| {
                let (status, failed) = row.status();
                let color = if failed {
                    theme.danger
                } else if status == crate::language::label(strings::SUCCESS) {
                    theme.success
                } else {
                    theme.muted_foreground
                };
                let output = row.expanded.then(|| row.output()).flatten();
                let output = output.map(|(text, cut)| {
                    let copy = ControlButton::new(
                        SharedString::from(format!("copy-result-{}", row.host)),
                        ControlKind::Neutral,
                    )
                    .label(crate::language::label("Copy output"))
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            if let Some((text, _)) = this.rows.get(index).and_then(RunRow::output) {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                            }
                        },
                    ));
                    v_flex()
                        .child(copy)
                        .id(SharedString::from(format!("snippet-output-{}", row.host)))
                        .test_support()
                        .w_full()
                        .gap(metrics::SPACE_1)
                        .child(
                            div()
                                .id(SharedString::from(format!(
                                    "snippet-output-text-{}",
                                    row.host
                                )))
                                .w_full()
                                .max_h(metrics::rpx(200.))
                                .overflow_y_scroll()
                                .on_scroll_wheel(widgets::contain_scroll)
                                .p(metrics::SPACE_2)
                                .rounded(metrics::RADIUS_CONTROL)
                                .bg(tokens.bg_input.hsla())
                                .border_1()
                                .border_color(theme.border)
                                .font_family(crate::terminal::fonts::JETBRAINS_MONO)
                                .text_size(metrics::FONT_SIZE_CAPTION)
                                .whitespace_normal()
                                .child(if text.is_empty() {
                                    crate::language::label(strings::NO_OUTPUT).to_owned()
                                } else {
                                    text
                                }),
                        )
                        .when(cut, |this| {
                            this.child(widgets::caption(
                                crate::language::label(strings::OUTPUT_CUT),
                                cx,
                            ))
                        })
                });
                v_flex()
                    .w_full()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        h_flex()
                            .id(SharedString::from(format!("snippet-result-{}", row.host)))
                            .test_support()
                            .w_full()
                            .h(crate::theme::list_height(metrics::HEIGHT_ROW, cx))
                            .px(metrics::SPACE_2)
                            .gap(metrics::SPACE_3)
                            .items_center()
                            .cursor_pointer()
                            .hover(move |style| style.bg(hover))
                            .child(
                                div()
                                    .flex_none()
                                    .w(metrics::rpx(240.))
                                    .truncate()
                                    .text_size(metrics::FONT_SIZE_BODY)
                                    .child(row.title.clone()),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .w(metrics::rpx(96.))
                                    .text_size(metrics::FONT_SIZE_CAPTION)
                                    .text_color(color)
                                    .child(status),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(metrics::FONT_SIZE_CAPTION)
                                    .text_color(theme.muted_foreground)
                                    .child(row.detail()),
                            )
                            .on_click(cx.listener(move |results, _: &ClickEvent, _, cx| {
                                results.toggle(index, cx)
                            })),
                    )
                    .children(output.map(|output| {
                        div()
                            .px(metrics::SPACE_2)
                            .pb(metrics::SPACE_2)
                            .child(output)
                    }))
            });
        v_flex()
            .id("snippet-results")
            .test_support()
            .w_full()
            .gap(metrics::SPACE_3)
            .child(
                h_flex()
                    .w_full()
                    .gap(metrics::SPACE_2)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(metrics::FONT_SIZE_BODY)
                            .font_weight(FontWeight::MEDIUM)
                            .child(self.title.clone()),
                    )
                    .child(
                        div()
                            .id("snippet-results-summary")
                            .test_support()
                            .text_size(metrics::FONT_SIZE_CAPTION)
                            .text_color(theme.muted_foreground)
                            .child(summary),
                    ),
            )
            .when(!self.finished() && self.stop.is_some(), |view| {
                view.child(
                    ControlButton::new("snippet-stop", ControlKind::Neutral)
                        .label(crate::language::label(
                            "Stop waiting and cancel queued hosts",
                        ))
                        .tooltip(crate::language::label(
                            "Already submitted commands may continue on the server",
                        ))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            if let Some(handle) = this.stop.take() {
                                handle.abort();
                            }
                            cx.notify();
                        })),
                )
            })
            .when(
                self.finished() && failures > 0 && self.retry.is_some(),
                |view| {
                    view.child(
                        ControlButton::new("snippet-retry", ControlKind::Neutral)
                            .label(crate::language::label("Retry failed..."))
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                let Some((screen, id)) = this.retry.clone() else {
                                    return;
                                };
                                let failed: Vec<_> = this
                                    .rows
                                    .iter()
                                    .filter(|row| row.status().1)
                                    .map(|row| row.host)
                                    .collect();
                                window.close_dialog(cx);
                                window.defer(cx, move |window, cx| {
                                    let _ = screen.update(cx, |screen, cx| {
                                        screen.retry_failed(id, &failed, window, cx)
                                    });
                                });
                            })),
                    )
                },
            )
            .when(failures > 0 || self.failed_only, |view| {
                view.child(
                    ControlButton::new("snippet-failed-only", ControlKind::Neutral)
                        .label(if self.failed_only {
                            "All results".to_owned()
                        } else {
                            format!("Failed ({failures})")
                        })
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.failed_only = !this.failed_only;
                            cx.notify();
                        })),
                )
            })
            .child(
                v_flex()
                    .id("snippet-results-rows")
                    .w_full()
                    .max_h(metrics::rpx(420.))
                    .overflow_y_scroll()
                    .on_scroll_wheel(widgets::contain_scroll)
                    .border_t_1()
                    .border_color(theme.border)
                    .children(rows),
            )
    }
}

/// The results dialog (its table updates as hosts finish).
pub fn open_results(results: Entity<RunResults>, window: &mut Window, cx: &mut App) {
    window.open_dialog(cx, move |dialog, _, cx| {
        dialog
            .w(metrics::to_px(RESULTS_WIDTH, cx))
            .bg(cx.theme().popover)
            .rounded(metrics::RADIUS_OVERLAY)
            .close_button(false)
            .title(
                div()
                    .text_size(metrics::FONT_SIZE_TITLE)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(crate::language::label(strings::RESULTS_TITLE)),
            )
            .child(results.clone())
            .footer(
                h_flex().w_full().justify_end().child(
                    ControlButton::new("snippet-results-close", ControlKind::Neutral)
                        .label(crate::language::label(strings::CLOSE))
                        .on_click(|_, window, cx| window.close_dialog(cx)),
                ),
            )
    });
}

#[test]
fn variable_validation_is_opt_in_and_does_not_rewrite_values() {
    assert!(ValueType::Text.accepts("raw value"));
    assert!(ValueType::Number.accepts("-123"));
    assert!(!ValueType::Number.accepts("1.2"));
    assert!(ValueType::Port.accepts("65535"));
    for s in ["0", "65536", "22;echo", "-1", ""] {
        assert!(!ValueType::Port.accepts(s));
    }
    assert!(ValueType::Ip.accepts("2001:db8::1"));
    assert!(ValueType::Ip.accepts("192.0.2.1"));
    assert!(!ValueType::Ip.accepts("192.0.2.256"));
}
