//! Device preferences. Session restoration stays opt-in after an import.
use super::{SettingsView, label};
use crate::hosts::controls::{ControlButton, ControlKind};
use crate::language::tr;
use crate::panels::widgets;
use crate::theme::{self, metrics};
use gpui::prelude::{FluentBuilder as _, StatefulInteractiveElement as _};
use gpui::{AnyElement, ClickEvent, Context, IntoElement, ParentElement as _, Styled as _, Window};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, h_flex, v_flex};
use shellpp_core::service::dto::SettingsSetInput;

#[derive(Clone, Copy)]
enum Choice {
    Theme(&'static str),
    Compact(bool),
    Comfortable,
    Motion(bool),
    Language(&'static str),
    Restore(&'static str),
    Zoom(Option<bool>),
    Reset,
}

impl SettingsView {
    fn choose(&mut self, choice: Choice, window: &mut Window, cx: &mut Context<Self>) {
        let Some(core) = self.state.read(cx).core().cloned() else {
            return;
        };
        let failed = |window: &mut Window, cx: &mut Context<Self>| {
            crate::shell::show_toast(
                crate::language::label(super::strings::FAILED).to_owned(),
                window,
                cx,
            )
        };
        let mut input = SettingsSetInput {
            values: Default::default(),
            reset: Vec::new(),
        };
        match choice {
            Choice::Zoom(up) => {
                theme::zoom::change(Some(&core), up, cx);
                self.section_scroll.set_offset(Default::default());
                cx.notify();
                return;
            }
            Choice::Reset => {
                input.reset = [
                    "appearance.ui_theme",
                    theme::interface::PALETTE,
                    "appearance.ui_zoom",
                    "appearance.compact_hosts",
                    "appearance.comfortable",
                    "appearance.reduce_motion",
                    "appearance.language",
                    "workspace.restore",
                ]
                .map(str::to_owned)
                .to_vec()
            }
            Choice::Theme(value) => {
                input
                    .values
                    .insert("appearance.ui_theme".to_owned(), value.into());
            }
            Choice::Motion(value) => {
                input
                    .values
                    .insert("appearance.reduce_motion".into(), value.into());
            }
            Choice::Language(value) => {
                input
                    .values
                    .insert("appearance.language".into(), value.into());
            }
            Choice::Comfortable => {
                input
                    .values
                    .insert("appearance.comfortable".into(), true.into());
                input
                    .values
                    .insert("appearance.compact_hosts".into(), false.into());
            }
            Choice::Compact(value) => {
                input
                    .values
                    .insert("appearance.comfortable".into(), false.into());
                input
                    .values
                    .insert("appearance.compact_hosts".to_owned(), value.into());
            }
            Choice::Restore(value) => {
                input
                    .values
                    .insert("workspace.restore".to_owned(), value.into());
            }
        }
        let Ok(values) = core.settings_set(input) else {
            failed(window, cx);
            return;
        };
        match choice {
            Choice::Theme(value) => {
                if let Some(mode) = theme::Appearance::parse(value) {
                    theme::set_appearance(mode, Some(window), cx);
                }
            }
            Choice::Motion(_) | Choice::Compact(_) | Choice::Comfortable | Choice::Language(_) => {
                theme::zoom::apply_stored(&core, cx)
            }
            Choice::Restore("never") => {
                crate::shell::restore::forget(cx);
                if core.last_session_save(Vec::new()).is_err() {
                    failed(window, cx);
                }
            }
            Choice::Reset => {
                theme::interface::apply_stored(&values, cx);
                theme::set_appearance(theme::Appearance::Auto, Some(window), cx);
                theme::zoom::apply_stored(&core, cx);
            }
            Choice::Restore(_) | Choice::Zoom(_) => {}
        }
        cx.notify();
    }

    pub(super) fn render_appearance(&self, single: bool, cx: &mut Context<Self>) -> AnyElement {
        let mode = self
            .state
            .read(cx)
            .core()
            .map(|core| crate::shell::restore::restore_mode(core))
            .unwrap_or_default();
        let button =
            |id: &'static str, name: &'static str, choice: Choice| {
                let active = match choice {
                    Choice::Theme(value) => {
                        theme::Appearance::parse(value) == Some(theme::appearance(cx))
                    }
                    Choice::Compact(value) => {
                        !theme::comfortable(cx) && value == theme::compact_hosts(cx)
                    }
                    Choice::Language(value) => value == crate::language::selected(),
                    Choice::Motion(value) => value == theme::motion::disabled(cx),
                    Choice::Comfortable => theme::comfortable(cx),
                    Choice::Restore(value) => value == mode,
                    _ => false,
                };
                ControlButton::new(
                    id,
                    if active {
                        ControlKind::Accent
                    } else {
                        ControlKind::Neutral
                    },
                )
                .border_1()
                .border_color(if active {
                    cx.theme().primary
                } else {
                    cx.theme().border
                })
                .label(crate::language::label(name))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.choose(choice, window, cx)
                }))
            };
        let row = || h_flex().flex_wrap().gap(metrics::SPACE_2);
        let themes = row()
            .child(button(
                "theme-auto",
                tr("System", "Системная"),
                Choice::Theme("auto"),
            ))
            .child(button("theme-light", "Light", Choice::Theme("light")))
            .child(button("theme-dark", "Dark", Choice::Theme("dark")));
        let zoom = theme::zoom::nearest(theme::zoom::current(cx));
        let percent = format!("{:.0}%", zoom * 100.);
        let reset = if single {
            button("zoom-normal", "100%", Choice::Zoom(None))
                .icon(gpui_kit::assets::IconName::RotateCcw)
                .tooltip(crate::language::label("Reset to 100%"))
        } else {
            button("zoom-normal", "Reset to 100%", Choice::Zoom(None))
        };
        let size = row()
            .child(
                h_flex()
                    .flex_none()
                    .gap(metrics::SPACE_2)
                    .child(
                        button("zoom-less", "Smaller", Choice::Zoom(Some(false)))
                            .disabled(theme::zoom::step(zoom, false) == zoom),
                    )
                    .child(
                        widgets::hit("zoom-current")
                            .role(gpui::Role::Status)
                            .aria_label(percent.clone())
                            .w(metrics::rpx(if single { 52. } else { 64. }))
                            .text_center()
                            .text_size(metrics::FONT_SIZE_HEADING)
                            .font_weight(metrics::FONT_WEIGHT_SEMIBOLD)
                            .text_color(cx.theme().popover_foreground)
                            .child(percent),
                    )
                    .child(
                        button("zoom-more", "Larger", Choice::Zoom(Some(true)))
                            .disabled(theme::zoom::step(zoom, true) == zoom),
                    ),
            )
            .child(reset.disabled(zoom == 1.));
        let density = row()
            .child(button(
                "hosts-standard",
                tr("Standard", "Обычная"),
                Choice::Compact(false),
            ))
            .child(button(
                "hosts-compact",
                tr("Compact", "Компактная"),
                Choice::Compact(true),
            ))
            .child(button(
                "hosts-comfortable",
                tr("Comfortable", "Просторная"),
                Choice::Comfortable,
            ));
        let workspace = row()
            .child(button(
                "restore-never",
                "Do not save",
                Choice::Restore("never"),
            ))
            .child(button(
                "restore-offer",
                "Offer restore",
                Choice::Restore("offer"),
            ))
            .child(button(
                "restore-auto",
                "Reconnect automatically",
                Choice::Restore("auto"),
            ))
            .child(button(
                "restore-layout",
                crate::language::tr("Layout only", "Только раскладка"),
                Choice::Restore("layout"),
            ));
        let show = |id| self.target.is_none_or(|target| target == id);
        let restore_help = crate::language::label(
            "Automatic restore starts terminals after the first unlock. RDP tabs wait for you to connect. Do not save clears the previous session.",
        );
        v_flex()
            .gap(if single {
                metrics::SPACE_2
            } else {
                metrics::SPACE_3
            })
            .when(show("pref-zoom"), |v| {
                v.child(super::layout::heading(
                    crate::language::label("Interface size"),
                    cx,
                ))
                .child(size)
            })
            .when(show("pref-theme"), |v| {
                v.child(label("Interface theme", cx))
                    .child(themes)
                    .child(self.palettes(cx))
            })
            .when(show("pref-density"), |v| {
                v.child(label(tr("List density", "Плотность списков"), cx))
                    .child(density)
            })
            .when(show("pref-workspace"), |v| {
                v.child(label("Workspace after unlock", cx))
                    .child(workspace)
                    .child(widgets::caption(restore_help, cx))
            })
            .when(self.target.is_none(), |v| {
                v.child(row().child(button(
                    "reset-appearance",
                    if single {
                        tr(
                            "Reset appearance and restore settings",
                            "Сбросить вид и восстановление",
                        )
                    } else {
                        "Reset appearance and restore preferences"
                    },
                    Choice::Reset,
                )))
            })
            .when(show("pref-language"), |v| {
                v.child(label("Language", cx)).child(
                    row()
                        .child(button("lang-en", "English", Choice::Language("en")))
                        .child(button("lang-ru", "Русский", Choice::Language("ru")))
                        .child(button("lang-system", "System", Choice::Language("system"))),
                )
            })
            .when(show("pref-animation"), |v| {
                v.child(label("Animations", cx)).child(
                    row()
                        .child(button(
                            "motion-system",
                            tr("System", "Как в системе"),
                            Choice::Motion(false),
                        ))
                        .child(button("motion-off", "Off", Choice::Motion(true))),
                )
            })
            .when(show("pref-transfer"), |v| {
                v.child(self.preference_transfer(cx))
            })
            .into_any_element()
    }
}
