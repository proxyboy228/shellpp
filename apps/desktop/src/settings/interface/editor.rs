//! A draft belongs to this Settings view. Its sample can change while the
//! surrounding controls remain readable, even during incomplete HEX input.
use gpui::{AnyElement, App, ClickEvent, Context, Entity, Subscription, Window, div, prelude::*};
use gpui_kit::TestSupportExt as _;
use gpui_kit::assets::IconName;
use gpui_kit::base::actions::Confirm;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, h_flex,
    input::{Input, InputEvent, InputState},
    slider::{Slider, SliderEvent, SliderState},
    v_flex,
};

use super::{CustomColors, Selection, SettingsView, check, interface, option, swatch};
use crate::hosts::controls::{ControlButton, ControlKind};
use crate::language::tr;
use crate::panels::widgets;
use crate::theme::{metrics, palette::Token, scheme};

const ACCENT: usize = 4;
const ROLES: [&str; 5] = ["background", "sidebar", "surface", "text", "accent"];

fn role_label(role: usize) -> &'static str {
    [
        tr("Background", "Фон окна"),
        tr("Sidebar", "Боковая панель"),
        tr("Surface", "Рабочая область"),
        tr("Text", "Текст"),
        tr("Accent", "Акцент"),
    ][role]
}

pub(in crate::settings) struct Editor {
    dark: bool,
    initial: [Token; 5],
    draft: CustomColors,
    role: usize,
    pub(in crate::settings) choosing_role: bool,
    hex: Entity<InputState>,
    invalid_hex: bool,
    sliders: [Entity<SliderState>; 3],
    _subscriptions: Vec<Subscription>,
}

impl Editor {
    pub(super) fn new(window: &mut Window, cx: &mut Context<SettingsView>) -> Self {
        let selection = Selection::current(cx);
        let dark = cx.theme().is_dark();
        // A preset seeds a new palette only. Editing an existing custom
        // palette always starts with the user's own colors.
        let draft = selection
            .custom()
            .unwrap_or_else(|| CustomColors::from_preset(selection.id()));
        let initial = draft.colors(dark);
        let color = initial[ACCENT];
        let hex = cx.new(|cx| InputState::new(window, cx).default_value(color.hex()));
        let mut subscriptions = vec![cx.subscribe_in(
            &hex,
            window,
            |view, input, event: &InputEvent, window, cx| {
                if let Some(editor) = &mut view.palette_editor
                    && matches!(event, InputEvent::Change)
                {
                    let next = Token::parse_hex(&input.read(cx).value());
                    editor.invalid_hex = next.is_none();
                    if let Some(next) = next {
                        editor.draft.set(editor.dark, editor.role, next);
                        editor.sync_sliders(window, cx);
                    }
                    cx.notify();
                }
            },
        )];
        let sliders = color.channels().map(|value| {
            cx.new(|_| {
                SliderState::new()
                    .min(0.)
                    .max(255.)
                    .step(1.)
                    .default_value(f32::from(value))
            })
        });
        for (ix, slider) in sliders.iter().enumerate() {
            subscriptions.push(cx.subscribe_in(
                slider,
                window,
                move |view, _, event, window, cx| {
                    if let Some(editor) = &mut view.palette_editor
                        && let SliderEvent::Change(value) = event
                    {
                        let mut rgb = editor.color().channels();
                        rgb[ix] = value.start().round() as u8;
                        editor
                            .draft
                            .set(editor.dark, editor.role, Token::from_channels(rgb));
                        editor.sync_hex(window, cx);
                        cx.notify();
                    }
                },
            ));
        }
        hex.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        Self {
            dark,
            initial,
            draft,
            role: ACCENT,
            choosing_role: false,
            hex,
            invalid_hex: false,
            sliders,
            _subscriptions: subscriptions,
        }
    }

    fn color(&self) -> Token {
        self.draft.colors(self.dark)[self.role]
    }

    fn sync_hex(&mut self, window: &mut Window, cx: &mut Context<SettingsView>) {
        self.invalid_hex = false;
        let value = self.color().hex();
        self.hex
            .update(cx, |input, cx| input.set_value(value, window, cx));
    }

    fn sync_sliders(&self, window: &mut Window, cx: &mut Context<SettingsView>) {
        for (slider, value) in self.sliders.iter().zip(self.color().channels()) {
            slider.update(cx, |state, cx| {
                state.set_value(f32::from(value), window, cx)
            });
        }
    }

    fn pick(&mut self, color: Token, window: &mut Window, cx: &mut Context<SettingsView>) {
        self.draft.set(self.dark, self.role, color);
        self.sync_hex(window, cx);
        self.sync_sliders(window, cx);
        cx.notify();
    }

    fn roles(&self, single: bool, cx: &Context<SettingsView>) -> impl IntoElement {
        let colors = self.draft.colors(self.dark);
        let show = !single || self.choosing_role;
        v_flex()
            .flex_1()
            .min_w(metrics::rpx(230.))
            .gap(metrics::SPACE_2)
            .when(single, |role| {
                role.child(
                    widgets::select_trigger(
                        "palette-choose-role",
                        Some(swatch(self.color(), cx).into_any_element()),
                        role_label(self.role),
                        self.choosing_role,
                        cx,
                    )
                    .on_click(cx.listener(|view, _: &ClickEvent, _, cx| {
                        if let Some(editor) = &mut view.palette_editor {
                            editor.choosing_role = !editor.choosing_role;
                            cx.notify();
                        }
                    })),
                )
            })
            .children(
                ROLES
                    .iter()
                    .enumerate()
                    .filter(|_| show)
                    .map(|(role, key)| {
                        let selected = role == self.role;
                        let label = role_label(role);
                        option(format!("palette-role-{key}").into(), label, selected, cx)
                            .h(metrics::HEIGHT_CONTROL)
                            .child(swatch(colors[role], cx))
                            .child(div().flex_1().child(label))
                            .when(selected, |v| v.child(check(cx)))
                            .child(
                                div()
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .text_size(metrics::FONT_SIZE_DENSE)
                                    .text_color(cx.theme().muted_foreground)
                                    .child(colors[role].hex()),
                            )
                            .on_click(cx.listener(move |view, _: &ClickEvent, window, cx| {
                                if let Some(editor) = &mut view.palette_editor {
                                    editor.role = role;
                                    editor.choosing_role = false;
                                    editor.sync_hex(window, cx);
                                    editor.sync_sliders(window, cx);
                                    editor.hex.update(cx, |input, cx| {
                                        input.focus(window, cx);
                                        input.select_all(window, cx);
                                    });
                                    cx.notify();
                                }
                            }))
                    }),
            )
    }

    fn picker(
        &self,
        error: Option<&'static str>,
        window: &Window,
        cx: &Context<SettingsView>,
    ) -> impl IntoElement {
        let color = self.color();
        let channels = color.channels();
        let input = widgets::text_input_with(
            Input::new(&self.hex).aria_label(format!("{} (HEX)", role_label(self.role))),
            &self.hex,
            "palette-hex",
            self.invalid_hex,
            window,
            cx,
        );
        let reset = self.initial[self.role];
        v_flex()
            .flex_1()
            .min_w(metrics::rpx(252.))
            .gap(metrics::SPACE_2)
            .child(
                h_flex()
                    .gap(metrics::SPACE_2)
                    .child(
                        div()
                            .size(metrics::HEIGHT_CONTROL)
                            .rounded(metrics::RADIUS_CONTROL)
                            .border_1()
                            .border_color(cx.theme().input)
                            .bg(color.hsla()),
                    )
                    .child("HEX")
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(input)
                            .on_action(|_: &Confirm, _, _| {}),
                    )
                    .child(
                        ControlButton::new("palette-revert", ControlKind::Neutral)
                            .border_1()
                            .border_color(cx.theme().border)
                            .label(tr("Revert", "Вернуть"))
                            .disabled(color == reset && !self.invalid_hex)
                            .on_click(cx.listener(move |view, _: &ClickEvent, window, cx| {
                                if let Some(editor) = &mut view.palette_editor {
                                    editor.pick(reset, window, cx);
                                }
                            })),
                    ),
            )
            .when_some(error, |v, message| {
                v.child(
                    widgets::hit("palette-error")
                        .text_size(metrics::FONT_SIZE_CAPTION)
                        .text_color(cx.theme().danger)
                        .child(message),
                )
            })
            .children(self.sliders.iter().enumerate().map(|(ix, slider)| {
                let channel = ["R", "G", "B"][ix];
                h_flex()
                    .gap(metrics::SPACE_3)
                    .h(metrics::HEIGHT_CONTROL)
                    .child(div().w(metrics::SPACE_4).child(channel))
                    .child(
                        widgets::hit(format!("palette-slider-{channel}"))
                            .flex_1()
                            .min_w_0()
                            .aria_label(channel)
                            .child(Slider::new(slider)),
                    )
                    .child(
                        div()
                            .w(metrics::SPACE_6)
                            .text_right()
                            .font_family(cx.theme().mono_font_family.clone())
                            .child(channels[ix].to_string()),
                    )
            }))
            .child(
                h_flex()
                    .gap(metrics::SPACE_2)
                    .flex_wrap()
                    .children(scheme::PRESETS.iter().map(|&id| {
                        let value = scheme::colors(&scheme::preset(id, self.dark))[self.role];
                        let selected = color == value && !self.invalid_hex;
                        let label = format!("{} · {}", super::name(id), value.hex());
                        widgets::pressable(
                            format!("palette-sample-{id}"),
                            true,
                            cx.theme().popover,
                            cx,
                        )
                        .role(gpui::Role::Button)
                        .aria_label(label.clone())
                        .size(metrics::HEIGHT_CONTROL)
                        .rounded(metrics::RADIUS_CONTROL)
                        .border_2()
                        .border_color(if selected {
                            cx.theme().ring
                        } else {
                            cx.theme().input
                        })
                        .bg(value.hsla())
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .when(selected, |v| {
                            v.child(
                                Icon::new(IconName::Check)
                                    .small()
                                    .text_color(scheme::on_swatch(value).hsla()),
                            )
                        })
                        .tooltip(move |window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(label.clone())
                                .build(window, cx)
                        })
                        .on_click(cx.listener(
                            move |view, _: &ClickEvent, window, cx| {
                                if let Some(editor) = &mut view.palette_editor {
                                    editor.pick(value, window, cx);
                                }
                            },
                        ))
                    })),
            )
    }

    pub(in crate::settings) fn render(
        &self,
        window: &Window,
        cx: &Context<SettingsView>,
    ) -> AnyElement {
        let resolved = self.draft.resolve(self.dark);
        let disabled = self.invalid_hex || resolved.is_none();
        let title = if self.dark {
            tr("Custom theme · Dark", "Своя тема · Тёмная")
        } else {
            tr("Custom theme · Light", "Своя тема · Светлая")
        };
        let error = if self.invalid_hex {
            Some(tr(
                "Enter a six-digit HEX color (#RRGGBB).",
                "Укажите цвет из шести цифр HEX (#RRGGBB).",
            ))
        } else if resolved.is_none() {
            Some(if self.dark {
                tr(
                    "Choose darker backgrounds or lighter text for readable contrast.",
                    "Сделайте фон темнее или текст светлее, чтобы улучшить контраст.",
                )
            } else {
                tr(
                    "Choose lighter backgrounds or darker text for readable contrast.",
                    "Сделайте фон светлее или текст темнее, чтобы улучшить контраст.",
                )
            })
        } else {
            None
        };
        let mut sample = self.draft.colors(self.dark);
        let adjusted = resolved.is_some_and(|tokens| tokens.accent != sample[ACCENT]);
        if let Some(tokens) = resolved {
            sample = scheme::colors(&tokens);
        }
        let single = crate::settings::layout::single_pane(window, cx);
        v_flex()
            .id("palette-editor")
            .test_support()
            .gap(metrics::SPACE_2)
            .text_size(metrics::FONT_SIZE_BODY)
            .child(crate::settings::layout::heading(title, cx))
            .when(!single, |v| v.child(preview(sample, cx)))
            .child(
                h_flex()
                    .items_start()
                    .flex_wrap()
                    .gap(if single {
                        metrics::SPACE_2
                    } else {
                        metrics::SPACE_4
                    })
                    .child(self.roles(single, cx))
                    .child(self.picker(error, window, cx)),
            )
            .when(single, |v| v.child(preview(sample, cx)))
            .when(adjusted, |v| {
                v.child(widgets::caption(
                    tr(
                        "Accent brightness adjusted for contrast.",
                        "Яркость акцента скорректирована для контраста.",
                    ),
                    cx,
                ))
            })
            .child(
                h_flex()
                    .justify_end()
                    .flex_wrap()
                    .gap(metrics::SPACE_2)
                    .child(super::transfer::export_button(
                        (!disabled).then_some(self.draft),
                        true,
                        cx,
                    ))
                    .child(
                        ControlButton::new("palette-cancel", ControlKind::Neutral)
                            .border_1()
                            .border_color(cx.theme().border)
                            .label(tr("Cancel", "Отмена"))
                            .on_click(cx.listener(|view, _: &ClickEvent, window, cx| {
                                view.close_palette_editor(window, cx)
                            })),
                    )
                    .child(
                        ControlButton::new("palette-save", ControlKind::Accent)
                            .label(tr("Save and apply", "Сохранить и применить"))
                            .disabled(disabled)
                            .on_click(cx.listener(|view, _: &ClickEvent, window, cx| {
                                view.save_palette(window, cx)
                            })),
                    ),
            )
            .into_any_element()
    }
}

impl SettingsView {
    fn save_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &self.palette_editor else {
            return;
        };
        if editor.invalid_hex || editor.draft.resolve(editor.dark).is_none() {
            return;
        }
        let Some(values) = self
            .state
            .read(cx)
            .core()
            .and_then(|core| core.settings_get().ok())
        else {
            return;
        };
        let latest = CustomColors::load(&values).filter(CustomColors::valid);
        let Some(colors) = editor.draft.merge(latest, editor.dark, editor.initial) else {
            let message = tr(
                "This theme changed in another window. Reopen the editor to see the new colors.",
                "Тема изменена в другом окне. Откройте редактор заново, чтобы увидеть новые цвета.",
            );
            crate::shell::show_toast(message.to_owned(), window, cx);
            return;
        };
        self.select_palette(interface::CUSTOM, Some(colors), window, cx);
    }
}

// A scaled-down, non-interactive host list. No draft color ever paints
// the actual editor controls or the messages needed to fix contrast.
pub(super) fn preview(
    [base, sidebar, surface, text, accent]: [Token; 5],
    cx: &App,
) -> impl IntoElement {
    let edge = cx.theme().border;
    let item = |icon, label| {
        h_flex()
            .gap(metrics::SPACE_2)
            .child(Icon::new(icon).small())
            .child(label)
    };
    v_flex()
        .border_1()
        .border_color(edge)
        .rounded(metrics::RADIUS_TILE)
        .text_color(text.hsla())
        .text_size(metrics::FONT_SIZE_DENSE)
        .child(
            h_flex()
                .bg(base.hsla())
                .rounded_t(metrics::RADIUS_TILE)
                .gap(metrics::SPACE_2)
                .py(metrics::SPACE_1)
                .px(metrics::SPACE_3)
                .child(
                    div()
                        .size(metrics::SPACE_2)
                        .rounded_full()
                        .bg(accent.hsla()),
                )
                .child("Shell++"),
        )
        .child(
            h_flex()
                .items_stretch()
                .child(
                    v_flex()
                        .gap(metrics::SPACE_2)
                        .px(metrics::SPACE_3)
                        .py(metrics::SPACE_2)
                        .bg(sidebar.hsla())
                        .rounded_bl(metrics::RADIUS_TILE)
                        .child(item(IconName::Server, tr("Hosts", "Хосты"))),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .justify_center()
                        .gap(metrics::SPACE_1)
                        .bg(surface.hsla())
                        .rounded_br(metrics::RADIUS_TILE)
                        .px(metrics::SPACE_3)
                        .py(metrics::SPACE_2)
                        .child(
                            h_flex()
                                .gap(metrics::SPACE_2)
                                .child(
                                    Icon::new(IconName::SquareTerminal)
                                        .text_color(accent.hsla())
                                        .small(),
                                )
                                .child("web-01")
                                .child(div().min_w_0().truncate().child("SSH · 192.0.2.10")),
                        ),
                ),
        )
}
