//! The Settings window (UI 12.1): a modal window over the app (kit dialog,
//! `--bg-overlay`, radius 12, `--shadow-modal`), opened with Ctrl+, or the
//! Settings item of the app menu, closed with X or Esc. Navigation on the
//! left, the section on the right; both scroll on their own. Changes apply
//! at once. A custom interface palette has an explicit draft and preview.

mod appearance;
mod data;
mod diagnostics;
pub mod generation;
pub mod highlight_rules;
mod interface;
mod layout;
mod preferences;
mod rdp;
mod shortcuts;
pub mod strings;
pub mod terminal;

#[cfg(test)]
mod tests;

use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Entity, IntoElement, ParentElement as _,
    Render, ScrollHandle, SharedString, Styled as _, Task, Window, div, prelude::*,
};
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::scroll::{Scrollbar, ScrollbarMode};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, WindowExt as _, h_flex, v_flex};

use crate::lock::{NoticeKind, notice};
use crate::panels::widgets;
use crate::shell::placeholder;
use crate::state::AppState;
use crate::state::security::AUTO_LOCK_CHOICES;
use crate::theme::{self, metrics};

/// Sections of UI 12.1, top to bottom.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    AccountSync,
    Security,
    SshId,
    Team,
    Appearance,
    Terminal,
    Sftp,
    Logs,
    Shortcuts,
    Updates,
    Diagnostics,
}

impl Section {
    pub const ALL: [Section; 11] = [
        Section::AccountSync,
        Section::Security,
        Section::SshId,
        Section::Team,
        Section::Appearance,
        Section::Terminal,
        Section::Sftp,
        Section::Logs,
        Section::Shortcuts,
        Section::Updates,
        Section::Diagnostics,
    ];

    pub fn label(self) -> &'static str {
        crate::language::label(match self {
            Section::AccountSync => strings::ACCOUNT_SYNC,
            Section::Security => strings::SECURITY,
            Section::SshId => strings::SSH_ID,
            Section::Appearance => "Appearance",
            Section::Team => strings::TEAM,
            Section::Terminal => strings::TERMINAL,
            Section::Sftp => strings::SFTP,
            Section::Logs => strings::LOGS,
            Section::Shortcuts => strings::SHORTCUTS,
            Section::Updates => strings::UPDATES,
            Section::Diagnostics => crate::language::tr("Diagnostics", "Диагностика"),
        })
    }

    /// Element id of its navigation item.
    pub fn nav_id(self) -> &'static str {
        match self {
            Section::AccountSync => "settings-nav-account",
            Section::Security => "settings-nav-security",
            Section::SshId => "settings-nav-ssh-id",
            Section::Appearance => "settings-nav-appearance",
            Section::Team => "settings-nav-team",
            Section::Terminal => "settings-nav-terminal",
            Section::Sftp => "settings-nav-sftp",
            Section::Logs => "settings-nav-logs",
            Section::Shortcuts => "settings-nav-shortcuts",
            Section::Updates => "settings-nav-updates",
            Section::Diagnostics => "settings-nav-diagnostics",
        }
    }

    /// The sections with their content (stage 6 adds Account & Sync, SFTP
    /// and Logs, D67).
    pub fn is_built(self) -> bool {
        matches!(
            self,
            Section::AccountSync
                | Section::Appearance
                | Section::Security
                | Section::Terminal
                | Section::Sftp
                | Section::Logs
                | Section::Shortcuts
                | Section::Updates
                | Section::Diagnostics
        )
    }

    /// SSH ID and Team stay hidden until accounts and teams (stages 7-8,
    /// plan of run 3, section 9).
    pub fn is_shown(self) -> bool {
        !matches!(self, Section::SshId | Section::Team)
    }
}

/// Opens the Settings window on the Security section. Only while unlocked:
/// settings are written by the unlocked core.
pub fn open(state: Entity<AppState>, window: &mut Window, cx: &mut App) {
    open_section(state, Section::Security, window, cx);
}
pub fn open_terminal(state: Entity<AppState>, window: &mut Window, cx: &mut App) {
    open_section(state, Section::Terminal, window, cx);
}
/// Palette entries have stable, non-sensitive ids. Never store the query.
pub(crate) const TARGETS: &[(&str, Section, &str, &str)] = &[
    (
        "pref-theme",
        Section::Appearance,
        "Interface theme",
        "Тема интерфейса",
    ),
    (
        "pref-zoom",
        Section::Appearance,
        "Interface size and zoom",
        "Размер и масштаб интерфейса",
    ),
    (
        "pref-density",
        Section::Appearance,
        "List density",
        "Плотность списков",
    ),
    (
        "pref-workspace",
        Section::Appearance,
        "Restore sessions after unlock",
        "Восстановление сессий после разблокировки",
    ),
    ("pref-language", Section::Appearance, "Language", "Язык"),
    (
        "pref-transfer",
        Section::Appearance,
        "Transfer preferences · Export and import",
        "Перенос настроек · Экспорт и импорт",
    ),
    (
        "pref-animation",
        Section::Appearance,
        "Animations",
        "Анимации",
    ),
    (
        "pref-font",
        Section::Terminal,
        "Font size and line height",
        "Шрифт и межстрочный интервал",
    ),
    (
        "pref-terminal-theme",
        Section::Terminal,
        "Change terminal theme",
        "Сменить тему терминала",
    ),
    (
        "pref-keepalive",
        Section::Terminal,
        "Keepalive interval",
        "Интервал keepalive",
    ),
    (
        "pref-generation",
        Section::Terminal,
        "Script generation",
        "Генерация скриптов",
    ),
];

pub(crate) fn open_section(
    state: Entity<AppState>,
    section: Section,
    window: &mut Window,
    cx: &mut App,
) {
    open_target(state, section, None, window, cx);
}

pub(crate) fn open_target(
    state: Entity<AppState>,
    section: Section,
    target: Option<&'static str>,
    window: &mut Window,
    cx: &mut App,
) {
    if !state.read(cx).is_unlocked() {
        return;
    }
    let view = cx.new(|cx| SettingsView::new(state, window, cx));
    if section != Section::Security {
        view.update(cx, |v, cx| v.set_section(section, cx));
    }
    if let Some(target) = target {
        view.update(cx, |v, cx| {
            v.target = Some(target);
            v.terminal.update(cx, |term, cx| {
                term.target = Some(target);
                cx.notify();
            });
        });
    }
    layout::open(view, window, cx);
}

/// The content of the Settings window.
pub struct SettingsView {
    target: Option<&'static str>,
    nav_open: bool,
    pane_focus: gpui::FocusHandle,
    nav_scroll: ScrollHandle,
    section_scroll: ScrollHandle,
    diagnosis: Option<diagnostics::Snapshot>,
    diagnostic_job: Option<gpui::Task<()>>,
    state: Entity<AppState>,
    section: Section,
    auto_lock_open: bool,
    palette_editor: Option<interface::Editor>,
    transfer_notice: Option<preferences::Notice>,
    customize_focus: gpui::FocusHandle,
    forgetting_rdp: Option<crate::rdp::trust::Pin>,
    /// A keychain call of "Remember on this device" is running.
    remember_busy: bool,
    /// Turned on in this window: the explanation becomes a warning (13.4).
    remember_turned_on: bool,
    error: Option<SharedString>,
    work: Option<Task<()>>,
    /// The Terminal section (UI 12.4).
    terminal: Entity<terminal::TerminalSection>,
    /// SFTP: the program for Open.
    open_program: Entity<gpui_kit::component::input::InputState>,
    /// Updates: the update source (empty: the default), whether the text
    /// is not an https:// address.
    manifest_url: Entity<gpui_kit::component::input::InputState>,
    manifest_url_invalid: bool,
    /// Logs: how many entries "Clear the log" removed.
    cleared: Option<usize>,
    /// Shortcuts: the action whose keys are being recorded, and the focus
    /// that takes the keys.
    recording: Option<&'static str>,
    shortcut_search: Entity<gpui_kit::component::input::InputState>,
    shortcut_conflicts_only: bool,
    shortcuts_focus: gpui::FocusHandle,
    _subscriptions: Vec<gpui::Subscription>,
}

impl std::fmt::Debug for SettingsView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SettingsView")
            .field("section", &self.section)
            .finish_non_exhaustive()
    }
}

impl SettingsView {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        let terminal = cx.new(|cx| terminal::TerminalSection::new(state.clone(), window, cx));
        let shortcut_search = cx.new(|cx| {
            gpui_kit::component::input::InputState::new(window, cx).placeholder(
                crate::language::tr("Search actions or keys", "Поиск по действию или клавишам"),
            )
        });
        let shortcut_subscription =
            cx.subscribe(&shortcut_search, |this: &mut Self, _, event, cx| {
                use gpui_kit::component::input::InputEvent;
                if matches!(event, InputEvent::Focus | InputEvent::Change) {
                    this.recording = None;
                }
                cx.notify();
            });
        let program = state
            .read(cx)
            .core()
            .and_then(|core| core.settings_get().ok())
            .and_then(|values| {
                values
                    .get("sftp.open_program")
                    .and_then(|value| value.as_str())
                    .map(str::to_owned)
            })
            .unwrap_or_default();
        let open_program = cx.new(|cx| {
            gpui_kit::component::input::InputState::new(window, cx)
                .default_value(program)
                .placeholder(crate::language::label(strings::OPEN_PROGRAM_PLACEHOLDER))
        });
        let subscription = cx.subscribe(
            &open_program,
            |this: &mut Self, _, event: &gpui_kit::component::input::InputEvent, cx| {
                if matches!(event, gpui_kit::component::input::InputEvent::Change) {
                    this.open_program_changed(cx);
                }
            },
        );
        let source = state
            .read(cx)
            .core()
            .and_then(|core| core.settings_get().ok())
            .and_then(|values| {
                values
                    .get(crate::updates::MANIFEST_URL)
                    .and_then(|value| value.as_str())
                    .map(str::to_owned)
            })
            .unwrap_or_default();
        let manifest_url = cx.new(|cx| {
            gpui_kit::component::input::InputState::new(window, cx)
                .default_value(source)
                .placeholder(crate::language::tr(
                    "GitHub (default)",
                    "GitHub (по умолчанию)",
                ))
        });
        let source_subscription = cx.subscribe(
            &manifest_url,
            |this: &mut Self, _, event: &gpui_kit::component::input::InputEvent, cx| {
                if matches!(event, gpui_kit::component::input::InputEvent::Change) {
                    this.manifest_url_changed(cx);
                }
            },
        );
        Self {
            state,
            section: Section::Security,
            palette_editor: None,
            transfer_notice: None,
            customize_focus: cx.focus_handle().tab_stop(true),
            nav_open: false,
            pane_focus: cx.focus_handle(),
            target: None,
            nav_scroll: ScrollHandle::new(),
            section_scroll: ScrollHandle::new(),
            diagnosis: None,
            diagnostic_job: None,
            auto_lock_open: false,
            forgetting_rdp: None,
            remember_busy: false,
            remember_turned_on: false,
            error: None,
            work: None,
            terminal,
            open_program,
            manifest_url,
            manifest_url_invalid: false,
            cleared: None,
            recording: None,
            shortcut_search,
            shortcut_conflicts_only: false,
            shortcuts_focus: cx.focus_handle(),
            _subscriptions: vec![
                subscription,
                source_subscription,
                shortcut_subscription,
                cx.observe_global::<crate::updates::flow::Operation>(|_, cx| cx.notify()),
                cx.observe_global::<crate::updates::Found>(|_, cx| cx.notify()),
            ],
        }
    }

    pub fn section(&self) -> Section {
        self.section
    }

    /// The Terminal section (UI 12.4).
    pub fn terminal(&self) -> &Entity<terminal::TerminalSection> {
        &self.terminal
    }

    pub fn set_section(&mut self, section: Section, cx: &mut Context<Self>) {
        self.nav_open = false;
        if self.target.take().is_some() {
            self.terminal.update(cx, |term, cx| {
                term.target = None;
                cx.notify();
            });
        }
        if self.section != section {
            self.section_scroll.set_offset(Default::default());
            self.palette_editor = None;
            self.transfer_notice = None;
        }
        self.section = section;
        self.forgetting_rdp = None;
        if section == Section::Diagnostics {
            self.collect_diagnostics(cx);
        }
        self.recording = None;
        self.auto_lock_open = false;
        cx.notify();
    }

    /// Opens or closes the auto-lock list.
    pub fn toggle_auto_lock_list(&mut self, cx: &mut Context<Self>) {
        self.auto_lock_open = !self.auto_lock_open;
        cx.notify();
    }

    /// "Forward the system agent while locked" (D194).
    pub fn set_system_agent_while_locked(&mut self, on: bool, cx: &mut Context<Self>) {
        let result = self
            .state
            .update(cx, |state, cx| state.set_system_agent_while_locked(on, cx));
        self.error = match result {
            Ok(()) => None,
            Err(error) => {
                tracing::warn!(code = error.code(), "system agent setting not saved");
                Some(crate::language::label(strings::FAILED).into())
            }
        };
        cx.notify();
    }

    /// Sets the auto-lock interval (`None`: Never).
    pub fn set_auto_lock(&mut self, minutes: Option<u64>, cx: &mut Context<Self>) {
        self.auto_lock_open = false;
        let result = self
            .state
            .update(cx, |state, cx| state.set_auto_lock_minutes(minutes, cx));
        self.error = match result {
            Ok(()) => None,
            Err(error) => {
                tracing::warn!(code = error.code(), "auto-lock not saved");
                Some(crate::language::label(strings::FAILED).into())
            }
        };
        cx.notify();
    }

    /// Turns "Remember on this device" on or off (the keychain call runs in
    /// the background).
    pub fn set_remember(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.remember_busy {
            return;
        }
        self.remember_busy = true;
        self.error = None;
        let task = self
            .state
            .update(cx, |state, cx| state.set_remember_device(enabled, cx));
        self.work = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.remember_busy = false;
                match result {
                    Ok(status) => {
                        this.remember_turned_on = enabled && status.remember_device_enabled;
                    }
                    Err(error) => {
                        tracing::warn!(code = error.code(), "remember on this device not changed");
                        this.error = Some(crate::language::label(strings::FAILED).into());
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn toggle_navigation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.nav_open = !self.nav_open;
        if self.nav_open {
            self.nav_scroll.set_offset(Default::default());
        }
        self.pane_focus.focus(window, cx);
        cx.notify();
    }

    fn render_nav(&self, compact: bool, single: bool, cx: &mut Context<Self>) -> impl IntoElement {
        use gpui_kit::component::{Icon, tooltip::Tooltip};

        let theme = cx.theme();
        let tokens = theme::tokens(cx);
        let active_bg = tokens.accent_subtle.hsla();
        let hover = theme.accent;
        let items: Vec<AnyElement> = Section::ALL
            .iter()
            .filter(|section| section.is_shown())
            .map(|&section| {
                let active = section == self.section;
                widgets::pressable(section.nav_id(), true, theme.popover, cx)
                    .role(gpui::Role::Button)
                    .aria_label(section.label())
                    .aria_selected(active)
                    .flex_none()
                    .h(metrics::HEIGHT_CONTROL)
                    .flex()
                    .items_center()
                    .gap(metrics::GAP_NAV_ICON)
                    .rounded(metrics::RADIUS_CONTROL)
                    .text_size(metrics::FONT_SIZE_BODY)
                    .cursor_pointer()
                    .map(|this| {
                        if active {
                            this.bg(active_bg)
                                .font_weight(metrics::FONT_WEIGHT_MEDIUM)
                                .text_color(theme.popover_foreground)
                        } else {
                            this.text_color(theme.muted_foreground)
                                .hover(move |style| style.bg(hover))
                        }
                    })
                    .child(Icon::new(section.icon()).size(metrics::rpx(16.)))
                    .when(compact, |this| {
                        this.justify_center().tooltip(move |window, cx| {
                            Tooltip::new(section.label()).build(window, cx)
                        })
                    })
                    .when(!compact, |this| {
                        this.px(metrics::SPACE_3)
                            .child(div().flex_1().min_w_0().truncate().child(section.label()))
                    })
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        if this.nav_open {
                            this.pane_focus.focus(window, cx);
                        }
                        this.set_section(section, cx)
                    }))
                    .into_any_element()
            })
            .collect();
        v_flex()
            .id("settings-nav")
            .test_support()
            .flex_none()
            .when(!single, |v| {
                v.w(layout::nav_width(compact))
                    .border_r_1()
                    .border_color(theme.border)
            })
            .when(single, |v| v.w_full())
            .h_full()
            .gap(metrics::SPACE_1)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(
                        v_flex()
                            .id("settings-nav-items")
                            .test_support()
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.nav_scroll)
                            .pr(metrics::SPACE_3)
                            .gap(metrics::SPACE_1)
                            .children(items),
                    )
                    .child(Scrollbar::vertical(&self.nav_scroll).mode(ScrollbarMode::Always)),
            )
            .when(!compact && !single, |this| {
                this.child(layout::version(cx).px(metrics::SPACE_3))
            })
    }

    fn render_security(&self, single: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let state = self.state.read(cx);
        let minutes = state.auto_lock_minutes();
        let available = state.remember_available();
        let remembered = state.remember_enabled();
        let remember_lost = state.remember_lost() && !remembered;
        // Show and Reissue only with a sync account (UI 13.4; D29).
        let bound = state.sync_status().is_some_and(|status| status.bound);
        let system_agent = state.system_agent_while_locked();
        let trigger = widgets::select_trigger(
            "settings-auto-lock",
            None,
            strings::auto_lock_label(minutes),
            self.auto_lock_open,
            cx,
        )
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_auto_lock_list(cx)));
        let list = self.auto_lock_open.then(|| {
            widgets::dropdown_list("settings-auto-lock-list", cx).children(
                AUTO_LOCK_CHOICES.iter().map(|&choice| {
                    let id = SharedString::from(format!(
                        "settings-auto-lock-{}",
                        choice.map_or("never".to_owned(), |minutes| minutes.to_string())
                    ));
                    widgets::dropdown_item(
                        id,
                        None,
                        strings::auto_lock_label(choice),
                        None,
                        choice == minutes,
                        cx,
                    )
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| this.set_auto_lock(choice, cx),
                    ))
                }),
            )
        });
        let lock_width = metrics::rpx(if single { 150. } else { 240. });
        let auto_lock = v_flex()
            .id("settings-auto-lock-row")
            .test_support()
            .gap(metrics::SPACE_2)
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(metrics::SPACE_2)
                    .justify_between()
                    .child(label(strings::AUTO_LOCK, cx))
                    .child(div().w(lock_width).child(trigger)),
            )
            .children(list.map(|list| {
                h_flex()
                    .justify_end()
                    .child(div().w(lock_width).child(list))
            }))
            .child(widgets::caption(
                crate::language::label(strings::AUTO_LOCK_HINT),
                cx,
            ));
        // D194: off by default; forwarded agents sign nothing while locked.
        let system_agent = v_flex()
            .id("settings-system-agent-row")
            .test_support()
            .gap(metrics::SPACE_2)
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap(metrics::SPACE_3)
                    .child(label(strings::SYSTEM_AGENT_WHILE_LOCKED, cx))
                    .child(
                        Switch::new("settings-system-agent")
                            .checked(system_agent)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.set_system_agent_while_locked(*checked, cx)
                            })),
                    ),
            )
            .child(widgets::caption(
                crate::language::label(strings::SYSTEM_AGENT_WHILE_LOCKED_HINT),
                cx,
            ));
        let remember = available.then(|| {
            let explanation = if self.remember_turned_on && remembered {
                notice(
                    "settings-remember-warning",
                    NoticeKind::Warning,
                    crate::language::label(strings::REMEMBER_DEVICE_HINT),
                    cx,
                )
                .into_any_element()
            } else {
                widgets::caption(crate::language::label(strings::REMEMBER_DEVICE_HINT), cx)
                    .into_any_element()
            };
            v_flex()
                .id("settings-remember-row")
                .test_support()
                .gap(metrics::SPACE_2)
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .gap(metrics::SPACE_3)
                        .child(label(strings::REMEMBER_DEVICE, cx))
                        .child(
                            Switch::new("settings-remember")
                                .checked(remembered)
                                .disabled(self.remember_busy)
                                .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                    this.set_remember(*checked, cx)
                                })),
                        ),
                )
                .child(explanation)
                .when(remember_lost, |this| {
                    this.child(notice(
                        "settings-remember-lost",
                        NoticeKind::Warning,
                        crate::language::label(strings::REMEMBER_DEVICE_LOST),
                        cx,
                    ))
                })
        });
        let recovery = bound.then(|| {
            let show = self.state.clone();
            let reissue = self.state.clone();
            v_flex()
                .id("settings-recovery-key")
                .test_support()
                .gap(metrics::SPACE_2)
                .child(label(crate::sync_ui::strings::RECOVERY_KEY_SECTION, cx))
                .child(widgets::caption(
                    crate::language::label(crate::sync_ui::strings::RECOVERY_KEY_HINT),
                    cx,
                ))
                .child(
                    h_flex()
                        .gap(metrics::SPACE_2)
                        .child(
                            crate::hosts::controls::ControlButton::new(
                                "settings-recovery-show",
                                crate::hosts::controls::ControlKind::Neutral,
                            )
                            .label(crate::language::label(crate::sync_ui::strings::KEY_SHOW))
                            .on_click(move |_, window, cx| {
                                window.close_dialog(cx);
                                crate::sync_ui::open_recovery_key(
                                    show.clone(),
                                    crate::sync_ui::RecoveryKeyMode::Show,
                                    window,
                                    cx,
                                );
                            }),
                        )
                        .child(
                            crate::hosts::controls::ControlButton::new(
                                "settings-recovery-reissue",
                                crate::hosts::controls::ControlKind::Neutral,
                            )
                            .label(crate::language::label(crate::sync_ui::strings::KEY_REISSUE))
                            .on_click(move |_, window, cx| {
                                window.close_dialog(cx);
                                crate::sync_ui::open_recovery_key(
                                    reissue.clone(),
                                    crate::sync_ui::RecoveryKeyMode::Reissue,
                                    window,
                                    cx,
                                );
                            }),
                        ),
                )
        });
        v_flex()
            .id("settings-security")
            .test_support()
            .gap(metrics::SPACE_4)
            .child(layout::heading(Section::Security.label(), cx))
            .child(auto_lock)
            .child(widgets::divider(cx))
            .child(system_agent)
            .when_some(remember, |this, remember| {
                this.child(widgets::divider(cx)).child(remember)
            })
            // Stage 7 (UI 13.4): the master password, with "My old password
            // may be compromised" (through the server when bound).
            .child(widgets::divider(cx))
            .child(
                h_flex().child(
                    crate::hosts::controls::ControlButton::new(
                        "settings-change-password",
                        crate::hosts::controls::ControlKind::Neutral,
                    )
                    .label(crate::language::label(
                        crate::sync_ui::strings::CHANGE_PASSWORD,
                    ))
                    .on_click({
                        let state = self.state.clone();
                        move |_, window, cx| {
                            window.close_dialog(cx);
                            crate::sync_ui::open_password_change(state.clone(), None, window, cx);
                        }
                    }),
                ),
            )
            .when_some(recovery, |this, recovery| {
                this.child(widgets::divider(cx)).child(recovery)
            })
            .child(widgets::divider(cx))
            .child(self.rdp_trust(cx))
            .children(self.error.clone().map(|error| {
                div()
                    .id("settings-error")
                    .test_support()
                    .text_size(metrics::FONT_SIZE_CAPTION)
                    .text_color(theme.danger)
                    .child(error)
            }))
    }
}

/// A setting's name: 14 px, 500, `--text-primary`.
fn label(text: &'static str, cx: &App) -> impl IntoElement {
    div()
        .text_size(metrics::FONT_SIZE_BODY)
        .font_weight(metrics::FONT_WEIGHT_MEDIUM)
        .text_color(cx.theme().popover_foreground)
        .child(crate::language::label(text))
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let single = layout::single_pane(window, cx);
        let compact = !single && layout::compact(window, cx);
        if !single {
            self.nav_open = false;
        }
        let body = h_flex()
            .id("settings")
            .test_support()
            .track_focus(&self.pane_focus)
            .size_full()
            .min_h_0()
            .items_start();
        if self.nav_open {
            return body
                .on_action(
                    cx.listener(|view, _: &gpui_kit::base::actions::Cancel, window, cx| {
                        view.toggle_navigation(window, cx);
                    }),
                )
                .child(self.render_nav(false, true, cx));
        }
        let section = match self.section {
            Section::Appearance => match &self.palette_editor {
                Some(editor) => editor.render(window, cx),
                None => self.render_appearance(single, cx),
            },
            Section::Terminal => self.terminal.clone().into_any_element(),
            Section::Security => self.render_security(single, cx).into_any_element(),
            Section::AccountSync => self.render_account(cx),
            Section::Sftp => self.render_sftp(window, cx),
            Section::Logs => self.render_logs(cx),
            Section::Shortcuts => self.render_shortcuts(window, cx),
            Section::Updates => self.render_updates(window, cx),
            Section::Diagnostics => self.render_diagnostics(window, cx),
            _ => placeholder::placeholder("settings-placeholder", self.section.label(), cx)
                .into_any_element(),
        };
        body.when(self.palette_editor.is_some(), |this| {
            this.on_action(
                cx.listener(|view, _: &gpui_kit::base::actions::Cancel, window, cx| {
                    if let Some(editor) = &mut view.palette_editor
                        && editor.choosing_role
                    {
                        editor.choosing_role = false;
                        cx.notify();
                    } else {
                        view.close_palette_editor(window, cx);
                    }
                }),
            )
        })
        .gap(if compact {
            metrics::SPACE_3
        } else {
            metrics::SPACE_5
        })
        .when(!single, |v| v.child(self.render_nav(compact, false, cx)))
        .child(
            div()
                .relative()
                .flex_1()
                .min_w_0()
                .h_full()
                .child(
                    div()
                        .id("settings-section")
                        .test_support()
                        .size_full()
                        .overflow_y_scroll()
                        .track_scroll(&self.section_scroll)
                        .pr(if single {
                            metrics::SPACE_3
                        } else {
                            metrics::SPACE_4
                        })
                        .when(self.target.is_some(), |this| {
                            this.border_l_2()
                                .border_color(cx.theme().primary)
                                .pl(metrics::SPACE_2)
                        })
                        .child(section),
                )
                .child(Scrollbar::vertical(&self.section_scroll).mode(ScrollbarMode::Always)),
        )
    }
}
