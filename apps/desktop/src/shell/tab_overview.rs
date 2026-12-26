//! Transient, per-window tab information. Read only the title already on
//! display, pane geometry and status flags, never the terminal or its history.

use super::*;
use crate::language::{label, tr};
use gpui_kit::component::{Icon, Sizable as _, tooltip::Tooltip};

#[derive(Default)]
pub(super) struct Switcher {
    delay: Option<gpui::Task<()>>,
    visible: bool,
}

impl Switcher {
    pub(super) fn is_visible(&self) -> bool {
        self.visible
    }
}

impl Shell {
    pub(super) fn tab_marks(&self, tab: &SessionTab, cx: &App) -> title_bar::TabMarks {
        let id = tab.id();
        title_bar::TabMarks {
            unread: self.unread_output.contains(&id),
            pinned: self.pinned.contains(&id),
            marked: self.tab_color(tab, cx),
            command_result: self.command_results.get(&id).copied(),
            countdown: self
                .group(id)
                .and_then(|g| g.read(cx).active_session()?.read(cx).reconnect_countdown()),
            state: self.tab_status(id, cx),
            asks_signature: self.tab_asks_signature(id, cx),
            broadcasting: self.broadcast_tabs.contains(&id),
        }
    }

    pub(super) fn tab_menu_label(&self, tab: &SessionTab, cx: &App) -> SharedString {
        let marks = self.tab_marks(tab, cx);
        if marks.unread
            || marks.command_result.is_some()
            || marks.state == Some(PaneStatus::Dropped)
        {
            format!("{} · {}", tab.title(), marks.summary()).into()
        } else {
            tab.title().clone()
        }
    }

    fn tab_summary(&self, tab: &SessionTab, cx: &App) -> String {
        if self.sleeping.contains(&tab.id()) {
            return tr("Not started", "Сеанс не запущен").to_owned();
        }
        self.tab_marks(tab, cx).summary()
    }

    pub(super) fn hide_tab_switcher(&mut self, cx: &mut Context<Self>) {
        self.tab_switcher.delay = None;
        if std::mem::take(&mut self.tab_switcher.visible) {
            cx.notify();
        }
    }

    /// Selection happens on key-down as usual. Only the visual guide waits
    /// for a hold. Never rebind Tab or intercept unassigned shortcuts.
    pub(super) fn cycle_with_switcher(
        &mut self,
        step: isize,
        action: &dyn gpui::Action,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.cycle_tab(step, cx);
        let modifiers = window.modifiers();
        if !modifiers.control || modifiers.alt || modifiers.platform {
            self.hide_tab_switcher(cx);
            return;
        }
        if self.tab_switcher.visible || self.tab_switcher.delay.is_some() {
            return;
        }
        let chord = [gpui::Keystroke {
            key: "tab".into(),
            key_char: None,
            modifiers,
        }];
        if !window
            .bindings_for_action_in(action, &self.focus)
            .iter()
            .any(|b| b.match_keystrokes(&chord) == Some(false))
        {
            return;
        }
        let timer = cx.background_executor().timer(metrics::DURATION_NORMAL);
        self.tab_switcher.delay = Some(cx.spawn_in(window, async move |this, cx| {
            timer.await;
            let _ = this.update_in(cx, |shell, window, cx| {
                shell.tab_switcher.delay = None;
                if window.modifiers().control
                    && shell.state.read(cx).is_unlocked()
                    && !window.has_active_dialog(cx)
                    && shell.search.is_none()
                {
                    shell.tab_switcher.visible = true;
                    cx.notify();
                }
            });
        }));
    }

    /// This is a read-only indicator. The selected tab keeps keyboard focus.
    pub(super) fn render_tab_switcher(&self, window: &Window, cx: &App) -> Option<AnyElement> {
        if !self.tab_switcher.visible || self.search.is_some() || !self.state.read(cx).is_unlocked()
        {
            return None;
        }
        let order = self.tab_order();
        let current = order.iter().position(|tab| *tab == self.top_tab)?;
        let height = metrics::unscaled(window.viewport_size().height, cx).as_f32();
        let rows = ((height / metrics::design_px(metrics::HEIGHT_CONTROL)) as usize)
            .saturating_sub(3)
            .clamp(1, 7)
            .min(order.len());
        let start = current.saturating_sub(rows / 2).min(order.len() - rows);
        let theme = cx.theme();
        let panel = v_flex()
            .id("tab-switcher")
            .test_support()
            .role(gpui::Role::Status)
            .occlude()
            .w(metrics::rpx(456.))
            .max_w(gpui::relative(0.9))
            .rounded(metrics::RADIUS_OVERLAY)
            .border_1()
            .border_color(theme.border)
            .shadow(theme::shadow_overlay(cx))
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .p(metrics::SPACE_2)
            .child(
                h_flex()
                    .justify_between()
                    .px(metrics::SPACE_2)
                    .h(metrics::HEIGHT_TAB)
                    .text_size(metrics::FONT_SIZE_CAPTION)
                    .text_color(theme.muted_foreground)
                    .child(tr("Switch tabs", "Переключение вкладок"))
                    .child(format!("{} / {}", current + 1, order.len())),
            )
            .children(order[start..start + rows].iter().map(|tab| {
                let selected = self.top_tab == *tab;
                let (id, icon, name, summary) = match *tab {
                    TopTab::Vaults => (
                        "vaults".to_owned(),
                        Lucide::Vault,
                        SharedString::from(label(i18n::top_bar::VAULTS)),
                        String::new(),
                    ),
                    TopTab::Sftp => (
                        "sftp".to_owned(),
                        Lucide::FolderOpen,
                        SharedString::from(i18n::top_bar::SFTP),
                        String::new(),
                    ),
                    TopTab::Session(id) => {
                        let tab = self.sessions.get(id).expect("tab from current order");
                        (
                            id.to_string(),
                            tab.icon(),
                            tab.title().clone(),
                            self.tab_summary(tab, cx),
                        )
                    }
                };
                h_flex()
                    .id(SharedString::from(format!("tab-switcher-{id}")))
                    .test_support()
                    .role(gpui::Role::ListBoxOption)
                    .aria_label(name.clone())
                    .aria_description(summary.clone())
                    .aria_selected(selected)
                    .h(metrics::HEIGHT_CONTROL)
                    .px(metrics::SPACE_2)
                    .gap(metrics::SPACE_2)
                    .rounded(metrics::RADIUS_CONTROL)
                    .text_size(metrics::FONT_SIZE_BODY)
                    .when(selected, |row| {
                        row.bg(theme::tokens(cx).accent_subtle.hsla())
                            .font_weight(metrics::FONT_WEIGHT_SEMIBOLD)
                    })
                    .child(Icon::new(icon).small())
                    .child(div().min_w_0().flex_1().truncate().child(name))
                    .when(!summary.is_empty(), |row| {
                        row.child(
                            div()
                                .max_w(gpui::relative(0.55))
                                .truncate()
                                .text_size(metrics::FONT_SIZE_CAPTION)
                                .text_color(theme.muted_foreground)
                                .child(summary),
                        )
                    })
            }));
        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .child(panel)
                .into_any_element(),
        )
    }
}

/// Resolve the stable tab id only when the tooltip is shown. Neither
/// retained text nor a session handle survives closing or moving a tab.
pub(super) fn preview(shell: WeakEntity<Shell>, id: SessionId) -> Tooltip {
    Tooltip::element(move |_, cx| {
        let Some(owner) = shell.upgrade() else {
            return div().into_any_element();
        };
        let shell = owner.read(cx);
        let Some(tab) = shell
            .sessions
            .get(id)
            .filter(|_| shell.state.read(cx).is_unlocked())
        else {
            return div().into_any_element();
        };
        let group = shell.group(id).map(|group| group.read(cx));
        let summary = shell.tab_summary(tab, cx);
        let kind = label(tab.kind().default_title());
        let mut detail = v_flex().min_w_0().flex_1().gap(metrics::SPACE_1).child(
            div()
                .truncate()
                .font_weight(metrics::FONT_WEIGHT_SEMIBOLD)
                .child(tab.title().clone()),
        );
        if tab.title().as_ref() != kind {
            detail = detail.child(div().text_color(cx.theme().muted_foreground).child(kind));
        }
        if !summary.is_empty() {
            detail = detail.child(
                div()
                    .text_size(metrics::FONT_SIZE_CAPTION)
                    .child(summary.clone()),
            );
        }
        div()
            .id("session-tab-preview")
            .test_support()
            .role(gpui::Role::Tooltip)
            .aria_label(format!("{} · {kind} · {summary}", tab.title()))
            .w(metrics::rpx(300.))
            .py(metrics::SPACE_2)
            .flex()
            .items_center()
            .gap(metrics::SPACE_3)
            .when_some(group, |row, group| {
                row.child(
                    div()
                        .relative()
                        .flex_none()
                        .w(metrics::rpx(96.))
                        .h(metrics::rpx(60.))
                        .children(group.layout().rects().into_iter().map(|(pane, rect)| {
                            let active = *pane == group.active_pane();
                            div()
                                .id(SharedString::from(format!("tab-preview-pane-{pane}")))
                                .test_support()
                                .absolute()
                                .left(gpui::relative(rect.x))
                                .top(gpui::relative(rect.y))
                                .w(gpui::relative(rect.w))
                                .h(gpui::relative(rect.h))
                                .border_1()
                                .border_color(cx.theme().popover)
                                .bg(cx.theme().muted)
                                .when(active, |pane| {
                                    pane.bg(theme::tokens(cx).accent_subtle.hsla())
                                        .border_color(cx.theme().primary)
                                })
                        })),
                )
            })
            .child(detail)
            .into_any_element()
    })
}
