//! Numeric values are authoritative. Sparklines plot one peak per time bucket,
//! leaving missing samples blank rather than drawing a false zero.
use gpui::prelude::*;
use gpui::{
    App, Bounds, Context, Div, IntoElement, Window, canvas, div, fill, point, relative, size,
};
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};

use super::{COLUMNS, Dismiss, Monitor, OpenRequest, PANEL, Phase};
use crate::{language::tr, shell, theme::metrics};

fn bytes(mut value: f64) -> String {
    for unit in ["B", "KiB", "MiB", "GiB", "TiB", "PiB"] {
        if value < 1024.0 {
            return format!("{value:.1} {unit}");
        }
        value /= 1024.0;
    }
    format!("{value:.1} EiB")
}

fn capacity(used: u64, total: u64) -> String {
    if total == 0 {
        return tr("Off", "Нет").to_owned();
    }
    format!(
        "{} / {}",
        bytes(used as f64 * 1024.),
        bytes(total as f64 * 1024.)
    )
}

fn reading(value: Option<f64>, format: impl FnOnce(f64) -> String) -> String {
    value.map_or_else(|| "—".to_owned(), format)
}

fn row(label: &'static str, text: String, cx: &App) -> Div {
    h_flex()
        .w_full()
        .flex_wrap()
        .justify_between()
        .gap(metrics::SPACE_1)
        .child(div().text_color(cx.theme().muted_foreground).child(label))
        .child(div().font_weight(metrics::FONT_WEIGHT_MEDIUM).child(text))
}

type Series = [Option<f64>; COLUMNS];

fn chart(series: Series, scale: f64, cx: &App) -> impl IntoElement {
    let color = cx.theme().primary;
    let track = cx.theme().muted;
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            window.paint_quad(fill(bounds, track));
            let stride = bounds.size.width / COLUMNS as f32;
            for (ix, sample) in series.into_iter().enumerate() {
                let Some(value) = sample else { continue };
                let fraction = (value / scale).clamp(0.0, 1.0) as f32;
                let height = bounds.size.height * fraction;
                if height > gpui::px(0.) {
                    let x = bounds.origin.x + stride * (COLUMNS - ix - 1) as f32;
                    let y = bounds.origin.y + bounds.size.height - height;
                    window.paint_quad(fill(
                        Bounds::new(point(x, y), size(stride * 0.8, height)),
                        color,
                    ));
                }
            }
        },
    )
    .w_full()
    .h(metrics::SPACE_5)
}

impl Monitor {
    /// All SSH panes in this window. Only cached connection status and SSH
    /// keepalive timing are used, including for inactive tabs and splits.
    fn sessions(&self, window: &Window, cx: &mut Context<Self>) -> Option<Div> {
        let owner = shell::shell_for(window, cx)?;
        let shell = owner.read(cx);
        let mut rows = Vec::new();
        let mut count = 0;
        for tab in shell.sessions().tabs() {
            let Some(group) = shell.group(tab.id()) else {
                continue;
            };
            for session in group.read(cx).sessions() {
                let pane = session.read(cx);
                if !matches!(pane.request(), OpenRequest::Ssh(_)) || pane.closed {
                    continue;
                }
                count += 1;
                if !self.overview {
                    continue;
                }
                let id = session.entity_id();
                let current = self.pane == *session;
                let status = match pane.phase() {
                    Phase::Running => pane.ssh_stats().0.map_or_else(
                        || tr("Connected", "Подключено").to_owned(),
                        |rtt| format!("{:.1} {}", rtt.as_secs_f64() * 1000., tr("ms", "мс")),
                    ),
                    Phase::Reconnecting(_) => tr("Reconnecting", "Переподключение").to_owned(),
                    Phase::Connecting(_) => tr("Connecting", "Подключение").to_owned(),
                    Phase::Dropped(_) | Phase::Failed(_) => {
                        tr("Offline", "Нет соединения").to_owned()
                    }
                    _ => tr("Ended", "Завершено").to_owned(),
                };
                let title = pane.info().title().clone();
                rows.push(
                    Button::new(("linux-monitor-session", id.as_u64()))
                        .ghost()
                        .small()
                        .w_full()
                        .selected(current)
                        .tooltip(title.clone())
                        .child(
                            h_flex()
                                .flex_1()
                                .min_w_0()
                                .gap(metrics::SPACE_2)
                                .child(div().flex_1().min_w_0().truncate().child(title))
                                .child(div().flex_none().child(status)),
                        )
                        .on_click(move |_, window, cx| {
                            if let Some(shell) = shell::shell_for(window, cx) {
                                shell.update(cx, |shell, cx| shell.visit_monitor_session(id, cx));
                            }
                        }),
                );
            }
        }
        (count > 1).then(|| {
            v_flex()
                .gap(metrics::SPACE_1)
                .child(
                    Button::new("linux-monitor-sessions")
                        .small()
                        .ghost()
                        .selected(self.overview)
                        .label(format!("{} · {count}", tr("SSH sessions", "Сессии SSH")))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.overview = !this.overview;
                            cx.notify();
                        })),
                )
                .children(rows)
        })
    }

    fn controls(&self, cx: &mut Context<Self>) -> Div {
        let status = if self.loading {
            tr("Reading…", "Обновление…")
        } else if self.paused {
            tr("Paused", "Пауза")
        } else if self.history.interrupted {
            tr("Waiting", "Ожидание")
        } else {
            tr("Live", "Активно")
        };
        let pause = if self.paused {
            tr("Resume", "Продолжить")
        } else {
            tr("Pause", "Пауза")
        };
        v_flex()
            .gap(metrics::SPACE_2)
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(metrics::SPACE_2)
                    .child(
                        div()
                            .flex_1()
                            .font_weight(metrics::FONT_WEIGHT_SEMIBOLD)
                            .text_size(metrics::FONT_SIZE_BODY)
                            .child(tr("Linux monitor", "Мониторинг Linux")),
                    )
                    .child(
                        Button::new("linux-monitor-close")
                            .ghost()
                            .small()
                            .label(tr("Close", "Закрыть"))
                            .on_click(cx.listener(|this, _, _, cx| this.dismiss(cx))),
                    ),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(metrics::SPACE_1)
                    .child(
                        Button::new("linux-monitor-pause")
                            .small()
                            .label(pause)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.toggle_pause(window, cx)),
                            ),
                    )
                    .child(
                        Button::new("linux-monitor-refresh")
                            .small()
                            .label(tr("Refresh", "Обновить"))
                            .disabled(self.loading)
                            .on_click(cx.listener(|this, _, window, cx| this.refresh(window, cx))),
                    )
                    .child(div().text_color(cx.theme().muted_foreground).child(status)),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(metrics::SPACE_1)
                    .child(
                        div()
                            .text_color(cx.theme().muted_foreground)
                            .child(tr("Interval", "Интервал")),
                    )
                    .children([1u64, 2, 5, 10, 30].into_iter().map(|seconds| {
                        Button::new(("linux-monitor-interval", seconds))
                            .ghost()
                            .xsmall()
                            .label(format!("{seconds} {}", tr("s", "с")))
                            .selected(self.interval == seconds)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.interval = seconds;
                                this.next(window, cx);
                                cx.notify();
                            }))
                    })),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(metrics::SPACE_1)
                    .child(
                        div()
                            .text_color(cx.theme().muted_foreground)
                            .child(tr("History", "История")),
                    )
                    .children([1u64, 5, 15].into_iter().map(|minutes| {
                        Button::new(("linux-monitor-history", minutes))
                            .ghost()
                            .xsmall()
                            .label(format!("{minutes} {}", tr("min", "мин")))
                            .selected(self.minutes == minutes)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.minutes = minutes;
                                cx.notify();
                            }))
                    })),
            )
    }

    fn metric(
        &self,
        label: &'static str,
        text: String,
        scale: f64,
        series: Series,
        cx: &App,
    ) -> Div {
        v_flex()
            .gap(metrics::SPACE_1)
            .child(row(label, text, cx))
            .child(chart(series, scale, cx))
    }

    fn readings(&self, cx: &App) -> Div {
        let Some(sample) = self.history.last else {
            return div()
                .text_color(cx.theme().muted_foreground)
                .child(if self.failed {
                    tr("No samples", "Нет данных")
                } else {
                    tr("Waiting for the first sample", "Ожидание первого замера")
                });
        };
        let latest = self.history.points.back().map(|p| p.1).unwrap_or_default();
        let [one, five, fifteen] = sample.load;
        let rx = self
            .history
            .series(self.minutes, |p| p.network.map(|v| v.0));
        let tx = self
            .history
            .series(self.minutes, |p| p.network.map(|v| v.1));
        let rtt = self.history.series(self.minutes, |p| p.rtt_ms);
        let net_scale = rx.iter().chain(&tx).flatten().copied().fold(1., f64::max);
        let rtt_scale = rtt.iter().flatten().copied().fold(1., f64::max);
        let rate = |value| format!("{}/{}", bytes(value), tr("s", "с"));
        let disk_read = self
            .history
            .series(self.minutes, |p| p.disk_io.map(|v| v.0));
        let disk_write = self
            .history
            .series(self.minutes, |p| p.disk_io.map(|v| v.1));
        let disk_scale = disk_read
            .iter()
            .chain(&disk_write)
            .flatten()
            .copied()
            .fold(1.0_f64, f64::max);
        let uptime = sample.uptime_seconds;
        let uptime = format!(
            "{} {} {:02} {} {:02} {}",
            uptime / 86400,
            tr("d", "д"),
            uptime / 3600 % 24,
            tr("h", "ч"),
            uptime / 60 % 60,
            tr("min", "мин")
        );
        v_flex()
            .gap(metrics::SPACE_3)
            .child(row(tr("Uptime", "Время работы"), uptime, cx))
            .child(row(
                tr("CPUs · runnable / tasks", "ЦП · готовы / задач"),
                format!(
                    "{} · {} / {}",
                    sample.logical_cpus, sample.runnable_tasks, sample.total_tasks
                ),
                cx,
            ))
            .child(row(
                tr("Load · 1 / 5 / 15 min", "Нагрузка · 1 / 5 / 15 мин"),
                format!("{one:.2} / {five:.2} / {fifteen:.2}"),
                cx,
            ))
            .child(self.metric(
                "CPU",
                reading(latest.cpu, |v| format!("{v:.1}%")),
                100.,
                self.history.series(self.minutes, |p| p.cpu),
                cx,
            ))
            .child(self.metric(
                tr("RAM used", "Занято ОЗУ"),
                capacity(
                    sample.memory_total_kib - sample.memory_available_kib,
                    sample.memory_total_kib,
                ),
                100.,
                self.history.series(self.minutes, |p| Some(p.ram)),
                cx,
            ))
            .child(self.metric(
                tr("Swap used", "Подкачка"),
                capacity(
                    sample.swap_total_kib - sample.swap_free_kib,
                    sample.swap_total_kib,
                ),
                100.,
                self.history.series(self.minutes, |p| p.swap),
                cx,
            ))
            .child(self.metric(
                tr("Disk / used", "Занято на /"),
                capacity(sample.root_used_kib, sample.root_total_kib),
                100.,
                self.history.series(self.minutes, |p| Some(p.disk)),
                cx,
            ))
            .child(self.metric(
                tr("Read /", "Чтение /"),
                reading(latest.disk_io.map(|p| p.0), rate),
                disk_scale,
                disk_read,
                cx,
            ))
            .child(self.metric(
                tr("Write /", "Запись /"),
                reading(latest.disk_io.map(|p| p.1), rate),
                disk_scale,
                disk_write,
                cx,
            ))
            .child(self.metric(
                tr("Receive", "Приём"),
                reading(latest.network.map(|p| p.0), rate),
                net_scale,
                rx,
                cx,
            ))
            .child(self.metric(
                tr("Send", "Отправка"),
                reading(latest.network.map(|p| p.1), rate),
                net_scale,
                tx,
                cx,
            ))
            .child(self.metric(
                "SSH RTT",
                reading(latest.rtt_ms, |ms| format!("{ms:.1} {}", tr("ms", "мс"))),
                rtt_scale,
                rtt,
                cx,
            ))
            .child(
                div()
                    .text_color(cx.theme().muted_foreground)
                    .text_size(metrics::FONT_SIZE_CAPTION)
                    .child(tr(
                        "Bars show peaks. Network rates share a scale.",
                        "Столбцы показывают пики. Приём и отправка в одном масштабе.",
                    )),
            )
    }
}

impl Render for Monitor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let controls = self.controls(cx);
        let sessions = self.sessions(window, cx);
        let readings = self.readings(cx);
        div()
            .id("linux-monitor").test_support()
            .key_context(PANEL)
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &Dismiss, _, cx| this.dismiss(cx)))
            .w(metrics::rpx(320.)).max_w(relative(0.60)).h_full().min_w_0()
            .flex_none().overflow_y_scroll()
            .border_l_1().border_color(cx.theme().border)
            .text_size(metrics::FONT_SIZE_DENSE)
            .text_color(cx.theme().foreground)
            .bg(cx.theme().background)
            .child(v_flex().p(metrics::SPACE_3).gap(metrics::SPACE_3)
                .child(controls)
                .children(sessions)
                .when(self.failed, |panel| panel.child(div()
                    .id("linux-monitor-error").test_support()
                    .text_color(cx.theme().danger)
                    .child(tr(
                        "Could not read metrics. Check SSH exec access and Linux /proc, then refresh.",
                        "Нет данных. Проверьте доступ к SSH exec и /proc в Linux, затем обновите."
                    ))))
                .child(readings))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn units_and_unavailable_samples_are_distinct() {
        assert_eq!(bytes(1024.), "1.0 KiB");
        assert_eq!(capacity(1024, 2048), "1.0 MiB / 2.0 MiB");
        assert_eq!(reading(None, bytes), "—");
        assert_eq!(reading(Some(0.), bytes), "0.0 B");
    }
}
