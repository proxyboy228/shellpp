//! No network. A valid form is consumed just before Connection::start.
use super::*;
use gpui::{
    AnyWindowHandle, Bounds, ScrollDelta, TestAppContext, WindowBounds, WindowOptions, point, px,
    size,
};
use gpui_kit::test::TestWindowExt as _;
use secrecy::ExposeSecret as _;

fn open(host: &str, cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<RdpTab>) {
    // Reserve room for the shell in an 800 px tall window.
    open_at_height(host, 640., cx)
}

fn open_at_height(
    host: &str,
    height: f32,
    cx: &mut TestAppContext,
) -> (AnyWindowHandle, Entity<RdpTab>) {
    let (handle, tab) = cx.update(|cx| {
        crate::testing::init_ui(cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                Default::default(),
                size(px(1024.), px(height)),
            ))),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, |window, cx| {
            cx.new(|cx| RdpTab::new(Some(host.to_owned()), window, cx))
        })
        .unwrap()
    });
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.focus(&tab.focus_handle(cx), cx);
        window.render_frame(cx);
    })
    .unwrap();
    (handle, tab)
}

#[gpui_kit::test]
fn direct_form_takes_a_secret_once_and_preserves_a_passwords_spaces(cx: &mut TestAppContext) {
    let (handle, tab) = open("[2001:db8::1]", cx);
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(tab.read(cx).host_value(cx), "[2001:db8::1]");
        assert!(tab.read(cx).focus_handle(cx).is_focused(window));
        window.input("alex", cx);
        window.click("rdp-domain", cx);
        window.input("EXAMPLE", cx);
        window.click("rdp-password", cx);
        window.input(" test value ", cx);
        assert_ne!(window.find("rdp-password").value(), Some(" test value "));
        tab.update(cx, |tab, cx| {
            let config = tab.form.take_config(window, cx).unwrap();
            assert_eq!(config.host, "2001:db8::1");
            assert_eq!(config.port, 3389);
            assert!(!config.allow_tls_only);
            assert_eq!(config.username, "alex");
            assert_eq!(config.domain.as_deref(), Some("EXAMPLE"));
            assert!(config.password.expose_secret() == " test value ");
            assert!(tab.password_is_empty(cx));
            assert!(tab.form.take_config(window, cx).is_none());
            assert!(!tab.is_connected());
        });
        window.press("secondary-z", cx);
        assert!(tab.read(cx).password_is_empty(cx));
        window.remove_window();
    })
    .unwrap();
}

#[gpui_kit::test]
fn locking_discards_an_unsubmitted_password_and_its_undo_history(cx: &mut TestAppContext) {
    let (handle, tab) = open("desktop.example", cx);
    cx.update_window(handle, |_, window, cx| {
        window.click("rdp-password", cx);
        window.input("temporary", cx);
        assert!(!tab.read(cx).password_is_empty(cx));
        tab.update(cx, |tab, cx| tab.lock(cx));
        assert!(tab.read(cx).password_is_empty(cx));
        window.render_frame(cx);
        window.click("rdp-password", cx);
        window.press("secondary-z", cx);
        assert!(tab.read(cx).password_is_empty(cx));
        assert_eq!(tab.read(cx).host_value(cx), "desktop.example");
        window.remove_window();
    })
    .unwrap();
}

#[gpui_kit::test]
fn tls_without_nla_is_opt_in_for_one_endpoint(cx: &mut TestAppContext) {
    let (handle, tab) = open("desktop.example", cx);
    cx.update_window(handle, |_, window, cx| {
        assert!(window.find("rdp-host").visible());
        assert!(window.find("rdp-connect").visible());
        window.input("alex", cx);
        window.click("rdp-password", cx);
        window.input("temporary", cx);
        window.click("rdp-allow-tls-only", cx);
        tab.update(cx, |tab, cx| {
            assert!(tab.form.take_config(window, cx).unwrap().allow_tls_only);
        });
        window.click("rdp-host", cx);
        window.input("x", cx);
    })
    .unwrap();
    cx.update_window(handle, |_, window, cx| {
        window.click("rdp-password", cx);
        window.input("temporary", cx);
        tab.update(cx, |tab, cx| {
            assert!(!tab.form.take_config(window, cx).unwrap().allow_tls_only);
        });
        window.remove_window();
    })
    .unwrap();
}

#[gpui_kit::test]
fn short_windows_can_scroll_to_the_connect_button(cx: &mut TestAppContext) {
    let (handle, _) = open_at_height("", 300., cx);
    cx.update_window(handle, |_, window, cx| {
        assert!(window.find("rdp-host").visible());
        window.scroll(
            "rdp-tab",
            ScrollDelta::Pixels(point(px(0.), px(-1000.))),
            cx,
        );
        window.render_frame(cx);
        assert!(window.find("rdp-connect").visible());
        window.remove_window();
    })
    .unwrap();
}

#[gpui_kit::test]
fn invalid_endpoint_stays_in_the_form(cx: &mut TestAppContext) {
    let (handle, tab) = open("desktop.example:3389", cx);
    cx.update_window(handle, |_, window, cx| {
        window.click("rdp-connect", cx);
        window.render_frame(cx);
        assert_eq!(window.find("rdp-host").focused(), Some(true));
        assert!(!tab.read(cx).is_connected());
        window.remove_window();
    })
    .unwrap();
}

#[gpui_kit::test]
fn enter_rejects_an_ambiguous_domain_before_connecting(cx: &mut TestAppContext) {
    let (handle, tab) = open("desktop.example", cx);
    cx.update_window(handle, |_, window, cx| {
        window.input(r"EXAMPLE\alex", cx);
        window.click("rdp-domain", cx);
        window.input("OTHER", cx);
        window.click("rdp-password", cx);
        window.press("enter", cx);
    })
    .unwrap();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("rdp-domain").focused(), Some(true));
        assert!(!tab.read(cx).is_connected());
        window.remove_window();
    })
    .unwrap();
}

#[test]
fn fingerprint_preserves_every_byte_in_order() {
    let fingerprint = (0..32)
        .map(|n| format!("{n:02X}"))
        .collect::<Vec<_>>()
        .join(":");
    let display = fingerprint_lines(&fingerprint);
    assert_eq!(display.lines().count(), 4);
    assert_eq!(display.replace('\n', ":"), fingerprint);
}
