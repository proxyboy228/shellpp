//! No network. A valid form is consumed just before Connection::start.
use super::*;
use gpui::{
    AnyWindowHandle, Bounds, ScrollDelta, TestAppContext, WindowBounds, WindowOptions, point, px,
    size,
};
use gpui_kit::test::TestWindowExt as _;
use secrecy::ExposeSecret as _;
use serde_json::json;

pub(super) fn open(host: &str, cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<RdpTab>) {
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
        dialog::bind_keys(cx);
        let state =
            cx.new(|cx| AppState::new(crate::testing::TestProfile::new().into_unlocked(), cx));
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                Default::default(),
                size(px(1024.), px(height)),
            ))),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, |window, cx| {
            cx.new(|cx| RdpTab::new(state, Some(host.to_owned()), window, cx))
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

pub(super) fn close(tab: &Entity<RdpTab>, window: &mut Window, cx: &mut App) {
    let state = tab.read(cx).form.route.state.clone();
    state.update(cx, |state, _| state.shutdown());
    window.remove_window();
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
            assert!(!config.clipboard);
            assert!(!config.clipboard_images);
            assert!(!config.clipboard_files);
            assert!(tab.form.route.resolve(cx).unwrap().is_none());
            assert_eq!(config.username, "alex");
            assert_eq!(config.domain.as_deref(), Some("EXAMPLE"));
            assert!(config.password.expose_secret() == " test value ");
            assert!(tab.password_is_empty(cx));
            assert!(tab.form.take_config(window, cx).is_none());
            assert!(!tab.is_connected());
        });
        window.press("secondary-z", cx);
        assert!(tab.read(cx).password_is_empty(cx));
        close(&tab, window, cx);
    })
    .unwrap();
}

#[gpui_kit::test]
fn locking_discards_an_unsubmitted_password_and_its_undo_history(cx: &mut TestAppContext) {
    let (handle, tab) = open("desktop.example", cx);
    cx.update_window(handle, |_, window, cx| {
        window.input("alex", cx);
        window.click("rdp-clipboard", cx);
        window.click("rdp-allow-tls-only", cx);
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
        window.input("temporary", cx);
        tab.update(cx, |tab, cx| {
            let config = tab.form.take_config(window, cx).unwrap();
            assert!(!config.clipboard);
            assert!(!config.allow_tls_only);
        });
        close(&tab, window, cx);
    })
    .unwrap();
}

#[gpui_kit::test]
fn images_and_files_require_separate_opt_in_and_switch_off_with_text_sharing(
    cx: &mut TestAppContext,
) {
    let (handle, tab) = open_at_height("desktop.example", 800., cx);
    cx.update_window(handle, |_, window, cx| {
        window.input("alex", cx);
        assert!(window.try_find("rdp-clipboard-images").is_none());
        assert!(window.try_find("rdp-clipboard-files").is_none());
        window.click("rdp-clipboard", cx);
        window.click("rdp-clipboard-images", cx);
        window.click("rdp-clipboard-files", cx);
        window.click("rdp-password", cx);
        window.input("temporary", cx);
        tab.update(cx, |tab, cx| {
            let config = tab.form.take_config(window, cx).unwrap();
            assert!(config.clipboard && config.clipboard_images && config.clipboard_files);
        });
        window.click("rdp-clipboard", cx);
        window.render_frame(cx);
        assert!(window.try_find("rdp-clipboard-images").is_none());
        assert!(window.try_find("rdp-clipboard-files").is_none());
        window.click("rdp-clipboard", cx);
        window.click("rdp-password", cx);
        window.input("temporary", cx);
        tab.update(cx, |tab, cx| {
            let config = tab.form.take_config(window, cx).unwrap();
            assert!(config.clipboard && !config.clipboard_images && !config.clipboard_files);
        });
        close(&tab, window, cx);
    })
    .unwrap();
}

#[gpui_kit::test]
fn tls_without_nla_and_clipboard_are_opt_in_for_one_endpoint(cx: &mut TestAppContext) {
    let (handle, tab) = open("desktop.example", cx);
    cx.update_window(handle, |_, window, cx| {
        assert!(window.find("rdp-host").visible());
        assert!(window.find("rdp-connect").visible());
        window.input("alex", cx);
        window.click("rdp-password", cx);
        window.input("temporary", cx);
        window.click("rdp-clipboard", cx);
        window.scroll(
            "rdp-form-scroll",
            ScrollDelta::Pixels(point(px(0.), px(-1000.))),
            cx,
        );
        window.render_frame(cx);
        assert!(window.find("rdp-connect").visible());
        window.click("rdp-clipboard-files", cx);
        window.click("rdp-allow-tls-only", cx);
        tab.update(cx, |tab, cx| {
            let config = tab.form.take_config(window, cx).unwrap();
            assert!(config.allow_tls_only);
            assert!(config.clipboard);
            assert!(config.clipboard_files);
        });
        window.scroll(
            "rdp-form-scroll",
            ScrollDelta::Pixels(point(px(0.), px(1000.))),
            cx,
        );
        window.render_frame(cx);
        window.click("rdp-host", cx);
        window.input("x", cx);
    })
    .unwrap();
    cx.update_window(handle, |_, window, cx| {
        window.click("rdp-password", cx);
        window.input("temporary", cx);
        tab.update(cx, |tab, cx| {
            let config = tab.form.take_config(window, cx).unwrap();
            assert!(!config.allow_tls_only);
            assert!(!config.clipboard);
            assert!(!config.clipboard_files);
        });
        close(&tab, window, cx);
    })
    .unwrap();
}

fn save_gateway(state: &Entity<AppState>, cx: &mut TestAppContext) -> crate::state::HostItem {
    state.update(cx, |state, cx| {
        let host = json!({
            "address": "192.0.2.54",
            "label": "Office relay",
            "ssh": { "username": "gateway", "port": 2200 },
        });
        state
            .save_host(None, host.as_object().unwrap().clone(), cx)
            .unwrap()
    })
}

#[gpui_kit::test]
fn save_reopen_edit_and_delete_a_desktop_with_its_ssh_route(cx: &mut TestAppContext) {
    let (handle, tab) = open_at_height("desktop.internal", 820., cx);
    let state = cx.update(|cx| tab.read(cx).form.route.state.clone());
    let gateway = save_gateway(&state, cx);
    cx.update_window(handle, |_, window, cx| {
        window.input("alex", cx);
        window.click("rdp-domain", cx);
        window.input("OFFICE", cx);
        window.click("rdp-password", cx);
        window.input("discard-on-route-change", cx);
        window.click("rdp-route", cx);
        window.click(
            SharedString::from(format!("rdp-gateway-{}", gateway.record_id)),
            cx,
        );
        assert!(tab.read(cx).password_is_empty(cx));
        window.click("rdp-password", cx);
        window.press("secondary-z", cx);
        assert!(tab.read(cx).password_is_empty(cx));
        window.input("temporary", cx);
        window.click("rdp-clipboard", cx);
        window.click("rdp-allow-tls-only", cx);
        window.click("rdp-save-profile", cx);
        window.click("rdp-profile-confirm", cx);
        let value = state
            .read(cx)
            .core()
            .unwrap()
            .device_preference("rdp_profiles_v1")
            .unwrap()
            .unwrap();
        assert_eq!(value.as_array().unwrap().len(), 1);
        assert_eq!(value[0]["details"]["username"], "alex");
        assert_eq!(value[0]["details"]["domain"], "OFFICE");
        for forbidden in [
            "temporary",
            "password",
            "clipboard",
            "certificate",
            "allow_tls_only",
        ] {
            assert!(!value.to_string().contains(forbidden));
        }
        window.click("rdp-profiles", cx);
        window.click("rdp-profile-new", cx);
        assert_eq!(tab.read(cx).host_value(cx), "");
        window.click("rdp-profiles", cx);
        window.input("OFFICE", cx);
    })
    .unwrap();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("rdp-profile-0", cx);
        window.render_frame(cx);
        assert_eq!(tab.read(cx).host_value(cx), "desktop.internal");
        assert!(tab.read(cx).password_is_empty(cx));
        assert_eq!(window.find("rdp-password").focused(), Some(true));
        window.input("temporary", cx);
        tab.update(cx, |tab, cx| {
            assert_eq!(
                tab.form.route.resolve(cx).unwrap().unwrap().0.id.record_id,
                gateway.record_id
            );
            let config = tab.form.take_config(window, cx).unwrap();
            assert!(!config.clipboard && !config.allow_tls_only);
            assert_eq!(config.username, "alex");
            assert_eq!(config.domain.as_deref(), Some("OFFICE"));
        });
        window.click("rdp-save-profile", cx);
        window.input(" edited", cx);
        window.click("rdp-profile-confirm", cx);
        let saved = state
            .read(cx)
            .core()
            .unwrap()
            .device_preference("rdp_profiles_v1")
            .unwrap()
            .unwrap();
        assert_eq!(saved.as_array().unwrap().len(), 1);
        assert!(saved[0]["name"].as_str().unwrap().contains("edited"));
    })
    .unwrap();
    state.update(cx, |state, cx| {
        state.delete_records(vec![gateway.record_id], cx).unwrap()
    });
    cx.update_window(handle, |_, window, cx| {
        let reopened =
            cx.new(|cx| RdpTab::new(state.clone(), Some("desktop.internal".into()), window, cx));
        assert_eq!(
            reopened.read(cx).form.route.resolve(cx),
            Err(Failure::Tunnel)
        );
        window.click("rdp-profiles", cx);
        window.click("rdp-profile-delete-0", cx);
        assert!(
            state
                .read(cx)
                .core()
                .unwrap()
                .device_preference("rdp_profiles_v1")
                .unwrap()
                .is_some()
        );
        window.click("rdp-profile-delete-0", cx);
        assert!(
            state
                .read(cx)
                .core()
                .unwrap()
                .device_preference("rdp_profiles_v1")
                .unwrap()
                .is_none()
        );
        close(&tab, window, cx);
    })
    .unwrap();
}

fn seed_desktops(tab: &Entity<RdpTab>, count: usize, cx: &App) {
    let state = tab.read(cx).form.route.state.read(cx);
    let profiles: Vec<_> = (0..count)
        .map(|i| {
            json!({
                "id": uuid::Uuid::new_v4(),
                "name": format!("Desktop {i}"),
                "details": {
                    "host": "desktop.example", "port": 3389, "username": "alex", "domain": ""
                },
                "via": null,
            })
        })
        .collect();
    state
        .core()
        .unwrap()
        .save_device_preference("rdp_profiles_v1", json!(profiles))
        .unwrap();
}

/// The test window is just the RDP tab. Reserve the scaled top bar of
/// the actual shell before checking the form, list and certificate.
#[gpui_kit::test]
fn rdp_panels_at_large_zoom(cx: &mut TestAppContext) {
    let (handle, tab) = open("", cx);
    cx.update(|cx| seed_desktops(&tab, 2, cx));
    for language in ["ru", "en"] {
        for zoom in [1.5, 2.] {
            let toolbar = cx.update(|cx| {
                crate::language::apply(language, cx);
                crate::theme::zoom::set(zoom, cx);
                metrics::to_px(metrics::HEIGHT_TOP_BAR, cx)
            });
            cx.simulate_window_resize(handle, size(px(960.), px(600.) - toolbar));
            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                for id in ["rdp-host", "rdp-port"] {
                    assert!(
                        dialog::fully_within(window, "rdp-form-scroll", id),
                        "{language} {zoom} {id}"
                    );
                }
                window.click("rdp-profiles", cx);
                window.render_frame(cx);
                for id in ["rdp-profile-0", "rdp-profile-1"] {
                    assert!(
                        dialog::fully_within(window, "rdp-picker-scroll", id),
                        "{language} {zoom} {id}"
                    );
                }
                window.click("rdp-profile-back", cx);
                tab.update(cx, |tab, cx| tab.preview_certificate(cx));
                let focus = tab.read(cx).focus.clone();
                window.focus(&focus, cx);
                window.render_frame(cx);
                assert!(
                    dialog::fully_within(window, "rdp-pending-scroll", "rdp-fingerprint"),
                    "{language} {zoom}"
                );
                assert_eq!(
                    window
                        .find("rdp-fingerprint")
                        .label()
                        .unwrap()
                        .split(':')
                        .count(),
                    32
                );
                for id in ["rdp-cancel", "rdp-accept", "rdp-remember"] {
                    assert!(
                        dialog::fully_within(window, "rdp-pending", id),
                        "{language} {zoom} {id}"
                    );
                }
                window.press("enter", cx);
                assert!(window.find("rdp-pending").visible());
                window.press("escape", cx);
                window.render_frame(cx);
                assert!(window.try_find("rdp-pending").is_none());
            })
            .unwrap();
        }
    }
    cx.update_window(handle, |_, window, cx| close(&tab, window, cx))
        .unwrap();
}

#[gpui_kit::test]
fn wheel_over_saved_desktops_leaves_the_picker_header_in_place(cx: &mut TestAppContext) {
    let (handle, tab) = open_at_height("", 400., cx);
    cx.update_window(handle, |_, window, cx| {
        seed_desktops(&tab, 12, cx);
        window.click("rdp-profiles", cx);
        window.render_frame(cx);
        let header = window.find("rdp-profile-back").bounds();
        let first = window.find("rdp-profile-0").bounds();
        let down = ScrollDelta::Pixels(point(px(0.), px(-36.)));
        window.scroll("rdp-profile-0", down, cx);
        assert_eq!(window.find("rdp-profile-back").bounds(), header);
        assert!(window.find("rdp-profile-0").bounds().top() < first.top());
        window.scroll("rdp-profile-back", down, cx);
        assert!(window.find("rdp-profile-back").bounds().top() < header.top());
        close(&tab, window, cx);
    })
    .unwrap();
}

#[gpui_kit::test]
fn host_menu_requires_an_explicit_choice_among_matching_desktops(cx: &mut TestAppContext) {
    let (handle, tab) = open_at_height("", 820., cx);
    let state = cx.update(|cx| tab.read(cx).form.route.state.clone());
    let gateway = save_gateway(&state, cx);
    let profile = |host: &str, user: &str, via: serde_json::Value| {
        json!({
            "id": uuid::Uuid::new_v4(),
            "name": user,
            "details": { "host": host, "port": 3389, "username": user, "domain": "" },
            "via": via,
        })
    };
    let direct = profile("DESKTOP.INTERNAL", "guest", json!(null));
    let other = profile("other.internal", "desktop.internal", json!(null));
    let via = profile(
        "desktop.internal",
        "operator",
        json!([
            { "record_id": gateway.record_id, "vault_id": gateway.vault_id },
            gateway.address, 2200
        ]),
    );
    cx.update_window(handle, |_, window, cx| {
        let open_for_host = |list, window: &mut Window, cx: &mut App| {
            state
                .read(cx)
                .core()
                .unwrap()
                .save_device_preference("rdp_profiles_v1", list)
                .unwrap();
            tab.update(cx, |tab, cx| {
                tab.form = Form::new(state.clone(), "desktop.internal".into(), window, cx);
                window.focus(&tab.focus_handle(cx), cx);
                cx.notify();
            });
            window.render_frame(cx);
        };
        open_for_host(json!([other, direct, via]), window, cx);
        assert!(window.find("rdp-profile-0").visible());
        assert!(window.find("rdp-profile-1").visible());
        assert!(window.try_find("rdp-profile-2").is_none());
        assert!(window.try_find("rdp-connect").is_none());
        window.press("enter", cx);
        tab.update(cx, |tab, cx| tab.lock(cx));
        window.render_frame(cx);
        assert!(window.try_find("rdp-connect").is_none());
        window.click("rdp-profile-1", cx);
        assert_eq!(
            tab.read(cx)
                .form
                .route
                .resolve(cx)
                .unwrap()
                .unwrap()
                .0
                .id
                .record_id,
            gateway.record_id
        );
        assert_eq!(window.find("rdp-username").value(), Some("operator"));
        assert!(tab.read(cx).password_is_empty(cx));
        open_for_host(json!([other, via]), window, cx);
        assert_eq!(window.find("rdp-username").value(), Some("operator"));
        assert!(tab.read(cx).form.route.resolve(cx).unwrap().is_some());
        open_for_host(json!({"invalid": true}), window, cx);
        assert!(window.find("rdp-profile-read-error").visible());
        assert!(window.try_find("rdp-connect").is_none());
        window.click("rdp-profile-retry", cx);
        assert!(window.find("rdp-profile-read-error").visible());
        state
            .read(cx)
            .core()
            .unwrap()
            .save_device_preference("rdp_profiles_v1", json!([direct, via]))
            .unwrap();
        window.render_frame(cx);
        assert!(window.find("rdp-profile-1").visible());
        window.click("rdp-profile-back", cx);
        assert_eq!(tab.read(cx).host_value(cx), "");
        close(&tab, window, cx);
    })
    .unwrap();
}

#[gpui_kit::test]
fn trust_is_bound_to_the_route_and_stale_tabs_cannot_replace_it(cx: &mut TestAppContext) {
    let (handle, tab) = open("desktop.internal", cx);
    let state = cx.update(|cx| tab.read(cx).form.route.state.clone());
    let gateway = save_gateway(&state, cx);
    cx.update_window(handle, |_, window, cx| {
        window.click("rdp-route", cx);
        window.click(
            SharedString::from(format!("rdp-gateway-{}", gateway.record_id)),
            cx,
        );
        let (gateway, _) = tab.read(cx).form.route.resolve(cx).unwrap().unwrap();
        let state = state.read(cx);
        let target = trust::Target::new("Server.LAN", 3389, None);
        let baseline = state.core().unwrap().local_only_data().unwrap().records;
        target.confirm(state, [1; 32], false).unwrap();
        assert!(trust::list(state).unwrap().is_empty());
        target.confirm(state, [1; 32], true).unwrap();
        assert_eq!(
            state.core().unwrap().local_only_data().unwrap().records,
            baseline + 1
        );
        assert_eq!(
            trust::Target::new("server.lan", 3389, None).lookup(state),
            Ok(Some([1; 32]))
        );
        assert_eq!(
            trust::Target::new("server.lan", 3390, None).lookup(state),
            Ok(None)
        );
        assert_eq!(
            trust::Target::new("server.lan", 3389, Some(&gateway)).lookup(state),
            Ok(None)
        );
        for remember in [true, false] {
            assert_eq!(
                target.confirm(state, [2; 32], remember),
                Err(Failure::CertificatePinMismatch)
            );
        }
        assert_eq!(
            target.recheck(state, None),
            Err(Failure::CertificatePinMismatch)
        );
        target.recheck(state, Some([1; 32])).unwrap();
        let old = trust::list(state).unwrap().pop().unwrap();
        old.forget(state).unwrap();
        assert_eq!(
            state.core().unwrap().local_only_data().unwrap().records,
            baseline
        );
        assert_eq!(
            target.recheck(state, Some([1; 32])),
            Err(Failure::CertificatePinMismatch)
        );
        target.confirm(state, [2; 32], true).unwrap();
        assert_eq!(old.forget(state), Err(Failure::CertificatePinMismatch));
        assert_eq!(target.lookup(state), Ok(Some([2; 32])));
        state
            .core()
            .unwrap()
            .save_device_preference("rdp_certificates_v1", json!([{}]))
            .unwrap();
        assert_eq!(target.lookup(state), Err(Failure::CertificateStore));
        assert_eq!(
            target.confirm(state, [1; 32], true),
            Err(Failure::CertificateStore)
        );
        close(&tab, window, cx);
    })
    .unwrap();
}

#[gpui_kit::test]
fn gateway_popup_keeps_form_in_place_and_scrolls_independently(cx: &mut TestAppContext) {
    let (handle, tab) = open_at_height("desktop.internal", 400., cx);
    let state = cx.update(|cx| tab.read(cx).form.route.state.clone());
    for _ in 0..10 {
        save_gateway(&state, cx);
    }
    let gateway = cx.update(|cx| state.read(cx).hosts()[0].record_id);
    let id = SharedString::from(format!("rdp-gateway-{gateway}"));
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let host = window.find("rdp-host").bounds();
        let route = window.find("rdp-route").bounds();
        window.click("rdp-route", cx);
        window.render_frame(cx);
        let menu = window.find("rdp-route-list").bounds();
        assert_eq!(window.find("rdp-host").bounds(), host);
        assert_eq!(window.find("rdp-route").bounds(), route);
        assert!(menu.top() >= route.bottom());
        assert!(menu.bottom() <= window.viewport_size().height);
        assert!(menu.contains(&host.center()));
        assert!((menu.size.width - route.size.width).abs() <= px(1.));
        let row = window.find(id.clone()).bounds();
        assert!(row.size.height >= metrics::scaled(50., cx));
        window.scroll(
            "rdp-gateways",
            ScrollDelta::Pixels(point(px(0.), px(-60.))),
            cx,
        );
        window.render_frame(cx);
        assert!(window.find(id.clone()).bounds().top() < row.top());
        assert_eq!(window.find("rdp-host").bounds(), host);
        window.press("escape", cx);
        window.render_frame(cx);
        assert!(window.try_find("rdp-route-list").is_none());
        window.click("rdp-route", cx);
        window.click("rdp-route", cx);
        window.render_frame(cx);
        assert!(window.try_find("rdp-route-list").is_none());
        close(&tab, window, cx);
    })
    .unwrap();
}

#[gpui_kit::test]
fn gateway_popup_closes_on_outside_click_without_shifting_ssh_fields(cx: &mut TestAppContext) {
    let (handle, tab) = open("desktop.internal", cx);
    let state = cx.update(|cx| tab.read(cx).form.route.state.clone());
    let gateway = save_gateway(&state, cx);
    cx.update_window(handle, |_, window, cx| {
        window.click("rdp-route", cx);
        window.click(
            SharedString::from(format!("rdp-gateway-{}", gateway.record_id)),
            cx,
        );
        window.render_frame(cx);
        let host = window.find("rdp-host").bounds();
        window.click("rdp-route", cx);
        window.render_frame(cx);
        assert!(window.find("rdp-route-list").visible());
        assert_eq!(window.find("rdp-host").bounds(), host);
        window.click("rdp-password", cx);
        window.render_frame(cx);
        assert!(window.try_find("rdp-route-list").is_none());
        assert_eq!(window.find("rdp-password").focused(), Some(true));
        assert_eq!(window.find("rdp-host").bounds(), host);
        close(&tab, window, cx);
    })
    .unwrap();
}

#[gpui_kit::test]
fn malformed_rdp_name_is_rejected_before_starting_ssh(cx: &mut TestAppContext) {
    // The full DNS validator rejects an empty label. There is deliberately
    // no SSH manager registered here, so starting SSH would fail as Tunnel.
    let (handle, tab) = open("desktop..internal", cx);
    let state = cx.update(|cx| tab.read(cx).form.route.state.clone());
    let gateway = save_gateway(&state, cx);
    cx.update_window(handle, |_, window, cx| {
        window.click("rdp-route", cx);
        window.click(
            SharedString::from(format!("rdp-gateway-{}", gateway.record_id)),
            cx,
        );
        assert!(tab.read(cx).form.route.resolve(cx).unwrap().is_some());
        window.click("rdp-username", cx);
        window.input("alex", cx);
        window.click("rdp-password", cx);
        window.input("temporary", cx);
        window.click("rdp-connect", cx);
        assert_eq!(tab.read(cx).failure, Some(Failure::InvalidAddress));
        assert!(tab.read(cx).password_is_empty(cx));
        assert!(!tab.read(cx).is_connected());
        close(&tab, window, cx);
    })
    .unwrap();
}

#[gpui_kit::test]
fn gateway_search_keeps_rdp_details_separate_and_fails_closed(cx: &mut TestAppContext) {
    let (handle, tab) = open("desktop.internal", cx);
    let state = cx.update(|cx| tab.read(cx).form.route.state.clone());
    let gateway = save_gateway(&state, cx);
    cx.update_window(handle, |_, window, cx| {
        window.input("desktop-user", cx);
        window.click("rdp-clipboard", cx);
        window.click("rdp-route", cx);
        window.input("RELAY", cx);
    })
    .unwrap();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click(
            SharedString::from(format!("rdp-gateway-{}", gateway.record_id)),
            cx,
        );
        let (selected, label) = tab.read(cx).form.route.resolve(cx).unwrap().unwrap();
        assert_eq!(selected.id.record_id, gateway.record_id);
        assert_eq!(selected.address, "192.0.2.54");
        assert_eq!(selected.port, 2200);
        assert!(label.contains("Office relay") && label.contains("192.0.2.54:2200"));
        window.click("rdp-password", cx);
        window.input("temporary", cx);
        tab.update(cx, |tab, cx| {
            let config = tab.form.take_config(window, cx).unwrap();
            assert_eq!(config.host, "desktop.internal");
            assert_eq!(config.username, "desktop-user");
            assert_eq!(config.port, 3389);
            assert!(!config.clipboard);
        });
    })
    .unwrap();
    state.update(cx, |state, cx| {
        let mut edited = gateway.data_map();
        edited.insert("address".into(), json!("192.0.2.55"));
        state
            .save_host(Some(gateway.record_id), edited, cx)
            .unwrap();
    });
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(tab.read(cx).form.route.resolve(cx), Err(Failure::Tunnel));
        window.click("rdp-route", cx);
        window.input("192.0.2.55", cx);
        window.press("enter", cx);
    })
    .unwrap();
    cx.update(|cx| assert!(tab.read(cx).form.route.resolve(cx).unwrap().is_some()));
    state.update(cx, |state, cx| {
        state.delete_records(vec![gateway.record_id], cx).unwrap();
    });
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(tab.read(cx).form.route.resolve(cx), Err(Failure::Tunnel));
        window.click("rdp-route", cx);
        window.click("rdp-direct", cx);
        assert!(tab.read(cx).form.route.resolve(cx).unwrap().is_none());
        close(&tab, window, cx);
    })
    .unwrap();
}

#[gpui_kit::test]
fn short_windows_can_scroll_to_the_connect_button(cx: &mut TestAppContext) {
    let (handle, tab) = open_at_height("", 300., cx);
    cx.update_window(handle, |_, window, cx| {
        assert!(window.find("rdp-host").visible());
        window.scroll(
            "rdp-tab",
            ScrollDelta::Pixels(point(px(0.), px(-1000.))),
            cx,
        );
        window.render_frame(cx);
        assert!(window.find("rdp-connect").visible());
        close(&tab, window, cx);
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
        close(&tab, window, cx);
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
        close(&tab, window, cx);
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
