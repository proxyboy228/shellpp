use super::*;
use ironrdp::input::{Database, MouseButton, Scancode};
use tokio::io::AsyncReadExt;

fn config() -> Config {
    Config {
        host: "rdp.example.test".to_owned(),
        port: 3389,
        username: r"EXAMPLE\alice".to_owned(),
        domain: None,
        password: "example-secret".into(),
        certificate_sha256: None,
        allow_tls_only: false,
        clipboard: false,
        clipboard_images: false,
        clipboard_files: false,
        width: 1280,
        height: 720,
    }
}

#[test]
fn normalizes_domain_and_ipv6_without_logging_private_data() {
    let mut cfg = config();
    cfg.host = " [::1] ".to_owned();
    cfg.validate().unwrap();
    assert_eq!(cfg.host, "::1");
    assert_eq!(cfg.username, "alice");
    assert_eq!(cfg.domain.as_deref(), Some("EXAMPLE"));
    let debug = format!("{cfg:?}");
    assert!(!debug.contains("alice") && !debug.contains("secret"));
    let event = Input::Unicode {
        ch: 'Ж',
        down: true,
    };
    assert!(!format!("{event:?}").contains('Ж'));
}

#[test]
fn refuses_ambiguous_endpoints_before_any_network_io() {
    for host in [
        "",
        "http://host",
        "[host]",
        "host:3389",
        "@127.0.0.1",
        "a..b",
        "a\nb",
    ] {
        let mut cfg = config();
        cfg.host = host.to_owned();
        assert_eq!(Connection::start(cfg).unwrap_err(), Failure::InvalidAddress);
    }
    let mut cfg = config();
    cfg.domain = Some("different".to_owned());
    assert_eq!(cfg.validate(), Err(Failure::InvalidAddress));
    assert!(!valid_size(u16::MAX, u16::MAX));
    assert!(!valid_size(0, 100));
    assert!(valid_size(3840, 2160));
}

#[test]
fn coalesces_frames_until_the_ui_takes_the_latest() {
    let (events, rx) = async_channel::unbounded();
    let worker = Worker {
        shared: Arc::default(),
        events,
        input: async_channel::bounded(1).1,
        focus: watch::channel(0).1,
        display: watch::channel(None).1,
    };
    for n in 0..=255 {
        worker
            .publish(Frame {
                width: 1,
                height: 1,
                bgra: vec![n, 0, 0, 255],
            })
            .unwrap();
    }
    assert!(matches!(rx.try_recv(), Ok(Event::FrameReady)));
    assert!(rx.is_empty());
    assert_eq!(
        worker.shared.frame.lock().unwrap().take().unwrap().bgra[0],
        255
    );
}

#[test]
fn overflow_may_skip_motion_but_never_silently_loses_key_releases() {
    let (tx, _rx) = async_channel::bounded(1);
    let (cancel, shutdown) = async_channel::bounded(1);
    let sender = InputSender::new(tx, cancel, watch::channel(0).0);
    assert!(sender.send(Input::MouseMove { x: 1, y: 1 }));
    assert!(!sender.send(Input::MouseMove { x: 2, y: 3 }));
    assert!(!shutdown.is_closed());
    assert!(!sender.send(Input::ReleaseAll));
    assert!(shutdown.is_closed());
}

#[test]
fn motion_during_a_paste_cannot_crowd_out_key_up_or_blur() {
    let (tx, _rx) = async_channel::bounded(256);
    let (cancel, shutdown) = async_channel::bounded(1);
    let (focus, epoch) = watch::channel(0);
    let sender = InputSender::new(tx, cancel, focus);
    for x in 0..300 {
        sender.send(Input::MouseMove { x, y: 1 });
    }
    for _ in 0..4 {
        assert!(sender.share_text("test".into(), None));
    }
    assert!(!sender.share_text("overflow".into(), None));
    assert!(sender.send(Input::Key {
        code: 0x1d,
        extended: false,
        down: false
    }));
    assert!(sender.send(Input::ReleaseAll));
    assert_eq!(*epoch.borrow(), 1);
    assert!(!shutdown.is_closed());
}

#[test]
fn secure_attention_and_focus_loss_release_all_input() {
    let mut db = Database::new();
    input::translate(
        &mut db,
        Input::Key {
            code: 0x1d,
            extended: false,
            down: true,
        },
    );
    input::translate(
        &mut db,
        Input::MouseButton {
            button: 2,
            x: 14,
            y: 12,
            down: true,
        },
    );
    assert!(db.is_mouse_button_pressed(MouseButton::Right));
    assert!(db.is_key_pressed(Scancode::from_u8(false, 0x1d)));
    assert_eq!(input::translate(&mut db, Input::CtrlAltDel).len(), 8);
    assert!(input::translate(&mut db, Input::ReleaseAll).is_empty());
}

#[tokio::test]
async fn failed_tunnel_does_not_fall_back_to_tcp() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut cfg = config();
    cfg.host = "127.0.0.1".into();
    cfg.port = listener.local_addr().unwrap().port();
    let conn = Connection::start_over(cfg, async {
        Err::<tokio::io::DuplexStream, _>(Failure::Tunnel)
    })
    .unwrap();
    let events = conn.events();
    tokio::select! {
        event = events.recv() => assert!(matches!(event, Ok(Event::Failed(Failure::Tunnel)))),
        _ = listener.accept() => panic!("unexpected local TCP connection"),
        _ = tokio::time::sleep(std::time::Duration::from_secs(5)) => panic!("missing tunnel failure"),
    }
}

#[tokio::test]
async fn expired_prompt_cannot_write_trust_and_store_errors_block_login() {
    let connection = Connection::start_over(
        config(),
        std::future::pending::<Result<tokio::io::DuplexStream, Failure>>(),
    )
    .unwrap();
    let (tx, rx) = oneshot::channel();
    drop(rx);
    *connection.shared.prompt.lock().unwrap() = Some(tx);
    assert_eq!(
        connection.accept_certificate_if(|| panic!("must not save after timeout")),
        Err(Failure::Closed)
    );
    let (tx, rx) = oneshot::channel();
    *connection.shared.prompt.lock().unwrap() = Some(tx);
    assert_eq!(
        connection.accept_certificate_if(|| Err(Failure::CertificateStore)),
        Err(Failure::CertificateStore)
    );
    assert!(rx.await.unwrap().await.is_err());
}

#[tokio::test]
async fn closing_while_ssh_is_waiting_for_a_prompt_drops_the_transport_future() {
    let (started, wait) = oneshot::channel();
    let (mut probe, future) = oneshot::channel::<tokio::io::DuplexStream>();
    let connection = Connection::start_over(config(), async move {
        let _ = started.send(());
        future.await.map_err(|_| Failure::Tunnel)
    })
    .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        wait.await.unwrap();
        drop(connection);
        probe.closed().await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn no_credentials_in_cleartext_and_drop_cancels_stalled_negotiation() {
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut cfg = config();
        cfg.host = "127.0.0.1".into();
        cfg.port = listener.local_addr().unwrap().port();
        let connection = Connection::start(cfg).unwrap();
        let events = connection.events();
        assert!(!connection.accept_certificate());
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut header = [0; 4];
        socket.read_exact(&mut header).await.unwrap();
        let len = usize::from(u16::from_be_bytes([header[2], header[3]]));
        let mut request = vec![0; len - 4];
        socket.read_exact(&mut request).await.unwrap();
        let text = String::from_utf8_lossy(&request);
        for private in ["Cookie", "mstshash", "alice", "example-secret"] {
            assert!(!text.contains(private));
        }
        drop(connection);
        assert!(matches!(
            events.recv().await,
            Ok(Event::Failed(Failure::Closed))
        ));
        assert_eq!(socket.read(&mut header).await.unwrap(), 0);
    })
    .await
    .unwrap();
}
