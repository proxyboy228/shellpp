use super::*;
use crate::rdp::tests::{close, open};
use gpui::TestAppContext;
use gpui_kit::test::TestWindowExt as _;

// Drive the real tab events with a transport that never opens a socket.
fn begin(tab: &Entity<RdpTab>, window: &mut Window, cx: &mut App) {
    tab.update(cx, |tab, cx| {
        let saved = tab.form.uses_saved_password(cx);
        let config = tab.form.take_config(window, cx).unwrap();
        let password_offer = tab.form.password_offer(&config, saved, cx);
        let target = trust::Target::new(&config.host, config.port, None);
        let endpoint = endpoint(&config.host, config.port).into();
        let transport = std::future::pending::<Result<tokio::io::DuplexStream, Failure>>();
        let connection = Connection::start_over(config, transport).unwrap();
        tab.generation += 1;
        tab.attempt = Some(Attempt {
            target,
            endpoint,
            connection,
            password_offer,
            gateway: None,
            tunnel: None,
            clipboard: Clipboard::Off,
            clipboard_images: false,
            clipboard_files: false,
            files_ready: false,
            reconnect: saved.then(reconnect::Policy::default),
            _events: cx.spawn(async |_, _| std::future::pending::<()>().await),
            stage: Stage::Connecting,
        });
        window.focus(&tab.focus, cx);
        tab.on_event(Event::Authenticating, window, cx);
    });
    window.render_frame(cx);
    assert!(window.try_find("rdp-password-save").is_none());
    assert!(tab.read(cx).password_is_empty(cx));
}

fn connected(tab: &Entity<RdpTab>, window: &mut Window, cx: &mut App) {
    begin(tab, window, cx);
    tab.update(cx, |tab, cx| tab.on_event(Event::Connected, window, cx));
    window.render_frame(cx);
    assert!(tab.read(cx).is_online());
    assert!(tab.focus_handle(cx).is_focused(window));
}

#[gpui_kit::test]
fn first_login_requires_consent_and_saved_logins_skip_the_offer(cx: &mut TestAppContext) {
    let (handle, tab) = open("desktop.office", cx);
    cx.update_window(handle, |_, window, cx| {
        let state = tab.read(cx).form.route.state.clone();
        window.input("alex", cx);
        window.click("rdp-domain", cx);
        window.input("OFFICE", cx);
        window.click("rdp-password", cx);
        window.input(" temporary ", cx);
        connected(&tab, window, cx);
        assert!(window.find("rdp-password-offer").visible());
        window.press("enter", cx);
        assert!(read(state.read(cx)).unwrap().is_empty());
        window.click("rdp-password-save", cx);
        window.render_frame(cx);
        assert!(window.try_find("rdp-password-save").is_none());
        assert!(tab.focus_handle(cx).is_focused(window));
        let list = read(state.read(cx)).unwrap();
        assert_eq!(list.len(), 1);
        assert!(list[0].saved_password());
        assert_eq!(list[0].details.domain, "OFFICE");
        assert!(!serde_json::to_string(&list).unwrap().contains("temporary"));
        assert!(
            tab.read(cx)
                .form
                .saved_password(cx)
                .unwrap()
                .expose_secret()
                == " temporary "
        );
        window.click("rdp-disconnect", cx);
        window.render_frame(cx);
        connected(&tab, window, cx);
        assert!(window.try_find("rdp-password-save").is_none());
        assert!(window.find("rdp-disconnect").visible());
        close(&tab, window, cx);
    })
    .unwrap();
}

#[gpui_kit::test]
fn an_unanswered_offer_expires_without_saving_or_disconnecting(cx: &mut TestAppContext) {
    let (handle, tab) = open("desktop.office", cx);
    cx.update_window(handle, |_, window, cx| {
        window.input("alex", cx);
        window.click("rdp-password", cx);
        window.input("temporary", cx);
        connected(&tab, window, cx);
        assert!(window.find("rdp-password-offer").visible());
    })
    .unwrap();
    cx.executor().run_until_parked();
    cx.executor().advance_clock(Duration::from_secs(121));
    cx.executor().run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("rdp-password-offer").is_none());
        assert!(window.find("rdp-disconnect").visible());
        assert!(
            read(tab.read(cx).form.route.state.read(cx))
                .unwrap()
                .is_empty()
        );
        close(&tab, window, cx);
    })
    .unwrap();
}

#[gpui_kit::test]
fn failures_dismissal_lock_and_tls_compatibility_do_not_store_a_password(cx: &mut TestAppContext) {
    let (handle, tab) = open("desktop.office", cx);
    cx.update_window(handle, |_, window, cx| {
        let state = tab.read(cx).form.route.state.clone();
        window.input("alex", cx);
        window.click("rdp-save-profile", cx);
        window.click("rdp-profile-confirm", cx);
        let before = read(state.read(cx)).unwrap();
        assert_eq!(before.len(), 1);
        for action in ["failed", "later", "escape", "disconnect", "tls", "lock"] {
            window.render_frame(cx);
            if action == "tls" {
                window.click("rdp-allow-tls-only", cx);
            }
            window.click("rdp-password", cx);
            window.input("temporary", cx);
            if action == "failed" {
                begin(&tab, window, cx);
                tab.update(cx, |tab, cx| {
                    tab.on_event(Event::Failed(Failure::Authentication), window, cx)
                });
            } else {
                connected(&tab, window, cx);
                assert_eq!(
                    window.try_find("rdp-password-save").is_some(),
                    action != "tls"
                );
                match action {
                    "tls" => tab.update(cx, |tab, _| tab.form.allow_tls_only = false),
                    "escape" => window.press("escape", cx),
                    "later" => window.click("rdp-password-later", cx),
                    "disconnect" => {
                        tab.update(cx, |tab, cx| tab.on_event(Event::Disconnected, window, cx))
                    }
                    "lock" => tab.update(cx, |tab, cx| tab.lock(cx)),
                    _ => unreachable!(),
                }
                if matches!(action, "later" | "escape" | "tls") {
                    window.render_frame(cx);
                    assert!(tab.focus_handle(cx).is_focused(window));
                    window.click("rdp-disconnect", cx);
                }
            }
            assert!(!tab.read(cx).is_connected());
            assert!(read(state.read(cx)).unwrap() == before);
        }
        close(&tab, window, cx);
    })
    .unwrap();
}

#[gpui_kit::test]
fn updates_keep_the_selected_profile_and_cannot_overwrite_a_newer_password(
    cx: &mut TestAppContext,
) {
    let (handle, tab) = open("desktop.office", cx);
    cx.update_window(handle, |_, window, cx| {
        let state = tab.read(cx).form.route.state.clone();
        window.input("alex", cx);
        window.click("rdp-save-profile", cx);
        window.click("rdp-profile-favorite", cx);
        window.click("rdp-profile-confirm", cx);
        let id = state.read(cx).rdp_profiles()[0].id;
        for password in ["first", "first", "replacement", "stale"] {
            window.render_frame(cx);
            window.click("rdp-password", cx);
            window.input(password, cx);
            let unchanged = tab
                .read(cx)
                .form
                .saved_password(cx)
                .is_some_and(|p| p.expose_secret() == password);
            connected(&tab, window, cx);
            assert_eq!(window.try_find("rdp-password-save").is_some(), !unchanged);
            if password == "stale" {
                let state = state.read(cx);
                let current = read(state).unwrap();
                write(
                    state,
                    &current,
                    &current,
                    Some((id, Some(SecretString::from("newer")))),
                )
                .unwrap();
            }
            if !unchanged {
                window.click("rdp-password-save", cx);
                window.render_frame(cx);
            }
            let rows = read(state.read(cx)).unwrap();
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].id, id);
            assert!(rows[0].favorite());
            let saved = state
                .read(cx)
                .core()
                .unwrap()
                .rdp_password(
                    &serde_json::to_value(&rows[0]).unwrap(),
                    rows[0].revision.unwrap(),
                )
                .unwrap();
            assert!(
                saved.expose_secret()
                    == if password == "stale" {
                        "newer"
                    } else {
                        password
                    }
            );
            window.click("rdp-disconnect", cx);
        }
        close(&tab, window, cx);
    })
    .unwrap();
}
