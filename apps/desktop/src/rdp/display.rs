//! Preferred remote size, the size actually returned by the server, and
//! local window state have separate lifetimes. Input always uses the frame
//! painted by Screen, including while a display-control request is pending.
use std::cell::Cell;
use std::rc::Rc;

use gpui::{AnyWindowHandle, Bounds, Div, Pixels, Size, px, relative};
use gpui_kit::component::IconName;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};

use super::*;

type Resolution = (u16, u16);

const PRESETS: [Option<Resolution>; 7] = [
    None,
    Some((1280, 720)),
    Some((1366, 768)),
    Some((1600, 900)),
    Some((1920, 1080)),
    Some((2560, 1440)),
    Some((3840, 2160)),
];

#[derive(Default)]
pub(super) struct Display {
    fixed: Option<Resolution>,
    tab: Rc<Cell<Option<Size<Pixels>>>>,
    requested: Rc<Cell<Option<Resolution>>>,
    actual: Option<Resolution>,
}

/// The GPUI layout is already scaled for interface zoom. Only apply the
/// monitor's pixel density, excluding the one-pixel focus ring on each edge.
fn fit(area: Size<Pixels>, dpi: f32, border: Pixels) -> Option<Resolution> {
    let width = (area.width - border * 2.).as_f32() * dpi;
    let height = (area.height - border * 2.).as_f32() * dpi;
    if width <= 0. || height <= 0. {
        return None;
    }
    // Keep portrait screens useful and limit the framebuffer to the same
    // number of pixels as a 4096 × 2160 desktop. RDP requires an even width.
    let scale = 1_f32
        .min(4096. / width.max(height))
        .min(2160. / width.min(height));
    Some((
        ((width * scale) as u16).max(200) & !1,
        ((height * scale) as u16).max(200),
    ))
}

fn label(resolution: Option<Resolution>) -> SharedString {
    match resolution {
        Some((width, height)) => format!("{width} × {height}").into(),
        None => tr("Fit to tab", "По размеру").into(),
    }
}

impl Display {
    pub(super) fn observe_tab(&self) -> impl FnOnce(Bounds<Pixels>, &mut Window, &mut App) + use<> {
        let tab = self.tab.clone();
        move |bounds, _, _| tab.set(Some(bounds.size))
    }

    pub(super) fn dimensions(&self, window: &Window, cx: &App) -> Resolution {
        self.fixed.unwrap_or_else(|| {
            // Direct activation from Hosts can precede the tab's first paint.
            let mut area = self.tab.get().unwrap_or_else(|| {
                let mut area = window.viewport_size();
                area.height -= metrics::to_px(metrics::HEIGHT_TOP_BAR, cx);
                area
            });
            area.height -= metrics::to_px(metrics::HEIGHT_TAB + metrics::SPACE_2, cx) + px(1.);
            fit(area, window.scale_factor(), screen::border(window)).unwrap_or((1280, 720))
        })
    }

    pub(super) fn frame_size(&mut self, width: u16, height: u16) -> bool {
        self.actual.replace((width, height)) != Some((width, height))
    }

    pub(super) fn reset_screen(&mut self) {
        self.actual = None;
        self.requested.set(None);
    }

    pub(super) fn surface(
        &self,
        screen: Entity<Screen>,
        generation: u64,
        cx: &Context<RdpTab>,
    ) -> Div {
        let tab = cx.weak_entity();
        let fixed = self.fixed;
        let requested = self.requested.clone();
        div()
            .relative()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .on_prepaint(move |bounds, window, cx| {
                let Some(size) = fixed
                    .or_else(|| fit(bounds.size, window.scale_factor(), screen::border(window)))
                else {
                    return;
                };
                if requested.replace(Some(size)) == Some(size) {
                    return;
                }
                window.defer(cx, move |_, cx| {
                    if let Some(tab) = tab.upgrade() {
                        let tab = tab.read(cx);
                        if tab.generation == generation
                            && let Some(attempt) = &tab.attempt
                            && matches!(attempt.stage, Stage::Online { .. })
                        {
                            attempt.connection.resize(size.0, size.1);
                        }
                    }
                });
            })
            .child(screen)
    }

    pub(super) fn picker(
        &self,
        generation: Option<u64>,
        cx: &Context<RdpTab>,
    ) -> impl IntoElement + use<> {
        let selected = self.fixed;
        let tab = cx.weak_entity();
        ControlButton::new("rdp-resolution", ControlKind::Neutral)
            .when(generation.is_none(), ControlButton::select_field)
            .height(if generation.is_some() {
                metrics::HEIGHT_TAB
            } else {
                metrics::HEIGHT_CONTROL
            })
            .label(label(self.actual.or(selected)))
            .trailing_icon(gpui_kit::assets::IconName::ChevronDown)
            .tooltip(tr(
                "Resolution · Reconnect to apply changes if the server doesn't support live resizing.",
                "Разрешение · Если сервер не поддерживает изменение на лету, переподключитесь.",
            ))
            .dropdown_menu(move |mut menu, _, cx| {
                menu = menu.scrollable(true).min_w(metrics::scaled(180., cx));
                for choice in PRESETS {
                    let tab = tab.clone();
                    menu = menu.item(
                        PopupMenuItem::new(label(choice))
                            .checked(selected == choice)
                            .on_click(move |_, _, cx| {
                                let _ = tab.update(cx, |tab, cx| {
                                    let active = match generation {
                                        Some(g) => g == tab.generation && tab.is_online(),
                                        None => !tab.is_connected(),
                                    };
                                    if active && tab.form.route.state.read(cx).is_unlocked() {
                                        tab.form.display.fixed = choice;
                                        cx.notify();
                                    }
                                });
                            }),
                    );
                }
                menu
            })
    }
}

pub(super) struct Fullscreen {
    window: AnyWindowHandle,
    restore: bool,
}

impl Fullscreen {
    fn enter(window: &mut Window) -> Self {
        let restore = !window.is_fullscreen();
        if restore {
            window.toggle_fullscreen();
        }
        Self {
            window: window.window_handle(),
            restore,
        }
    }
}

impl RdpTab {
    pub(crate) fn is_fullscreen(&self) -> bool {
        self.fullscreen.is_some()
    }

    pub(super) fn leave_fullscreen(&mut self, cx: &mut App) {
        if let Some(mode) = self.fullscreen.take()
            && mode.restore
        {
            // Lock, switching tabs and dropping the view can all happen
            // outside update_in, or with this same window already borrowed.
            cx.defer(move |cx| {
                let _ = mode.window.update(cx, |_, window, _| {
                    if window.is_fullscreen() {
                        window.toggle_fullscreen();
                    }
                });
            });
        }
    }

    pub(super) fn fullscreen_button(&self, exit: bool, cx: &Context<Self>) -> ControlButton {
        let generation = self.generation;
        let (id, icon, tooltip) = if exit {
            (
                "rdp-exit-fullscreen",
                IconName::Minimize,
                tr(
                    "Exit full screen · Ctrl+Alt+Home",
                    "Выйти из полноэкранного режима · Ctrl+Alt+Home",
                ),
            )
        } else {
            (
                "rdp-fullscreen",
                IconName::Maximize,
                tr(
                    "Full screen · Ctrl+Alt+Home to exit",
                    "На весь экран · Ctrl+Alt+Home для выхода",
                ),
            )
        };
        ControlButton::new(id, ControlKind::Neutral)
            .height(metrics::HEIGHT_TAB)
            .icon(icon)
            .tooltip(tooltip)
            .on_click(cx.listener(move |tab, _: &ClickEvent, window, cx| {
                if tab.generation != generation
                    || exit != tab.is_fullscreen()
                    || !tab.form.route.state.read(cx).is_unlocked()
                {
                    return;
                }
                let Some(Stage::Online { screen, .. }) = tab.attempt.as_ref().map(|a| &a.stage)
                else {
                    return;
                };
                let screen = screen.clone();
                screen.update(cx, |screen, cx| screen.deactivate(cx));
                if exit {
                    tab.leave_fullscreen(cx);
                } else {
                    tab.fullscreen = Some(Fullscreen::enter(window));
                }
                window.focus(&screen.focus_handle(cx), cx);
                cx.notify();
            }))
    }

    pub(super) fn fullscreen_view(&self, surface: Div, cx: &Context<Self>) -> Div {
        v_flex().relative().size_full().child(surface).child(
            div()
                .absolute()
                .top_0()
                .left(relative(0.5))
                .ml(-metrics::SPACE_4)
                .occlude()
                .child(self.fullscreen_button(true, cx)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rdp::tests::{close, open};
    use gpui::{TestAppContext, size};
    use gpui_kit::test::TestWindowExt as _;

    #[test]
    fn measured_size_honours_dpi_protocol_and_framebuffer_limits() {
        assert_eq!(
            fit(size(px(1920.), px(1080.)), 1., Pixels::ZERO),
            Some((1920, 1080))
        );
        let measure = |w, h, dpi| fit(size(px(w), px(h)), dpi, px(1.));
        assert_eq!(measure(0., 500., 1.), None);
        assert_eq!(measure(1000., 2., 1.), None);
        assert_eq!(measure(101., 91., 1.), Some((200, 200)));
        assert_eq!(measure(1025., 769., 1.), Some((1022, 767)));
        assert_eq!(measure(962., 542., 2.), Some((1920, 1080)));
        assert_eq!(measure(3842., 2162., 2.), Some((3840, 2160)));
        assert_eq!(measure(2162., 3842., 2.), Some((2160, 3840)));
        assert_eq!(measure(8194., 2050., 1.), Some((4096, 1024)));
    }

    #[gpui_kit::test]
    fn form_uses_measured_tab_and_retains_fixed_size_across_disconnect(cx: &mut TestAppContext) {
        let (handle, tab) = open("desktop.example", cx);
        cx.update_window(handle, |_, window, cx| {
            assert!(window.find("rdp-resolution").visible());
            tab.update(cx, |tab, cx| {
                let display = &mut tab.form.display;
                let mut area = display.tab.get().unwrap();
                area.height -= metrics::to_px(metrics::HEIGHT_TAB + metrics::SPACE_2, cx) + px(1.);
                assert_eq!(
                    display.dimensions(window, cx),
                    fit(area, window.scale_factor(), screen::border(window)).unwrap()
                );
                display.fixed = Some((1920, 1080));
                assert!(display.frame_size(1600, 900));
                assert!(!display.frame_size(1600, 900));
                display.reset_screen();
                assert_eq!(display.actual, None);
                assert_eq!(display.dimensions(window, cx), (1920, 1080));
            });
            close(&tab, window, cx);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn leaving_the_tab_restores_the_original_window_mode(cx: &mut TestAppContext) {
        let (handle, tab) = open("", cx);
        for already_fullscreen in [false, true] {
            cx.update_window(handle, |_, window, cx| {
                if already_fullscreen {
                    window.toggle_fullscreen();
                }
                tab.update(cx, |tab, cx| {
                    tab.fullscreen = Some(Fullscreen::enter(window));
                    assert!(window.is_fullscreen());
                    assert!(tab.is_fullscreen());
                    tab.deactivate(cx);
                    assert!(!tab.is_fullscreen());
                });
            })
            .unwrap();
            cx.update_window(handle, |_, window, _| {
                assert_eq!(window.is_fullscreen(), already_fullscreen);
            })
            .unwrap();
        }
        cx.update_window(handle, |_, window, cx| close(&tab, window, cx))
            .unwrap();
    }
}
