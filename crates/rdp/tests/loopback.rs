//! Exercise the real protocol on an ephemeral loopback socket. No Windows
//! account, installed RDP service or external network is required.

use std::{num::NonZeroUsize, sync::Arc, time::Duration};

use async_channel::Sender;
use ironrdp_server::{
    BitmapUpdate, Credentials, DesktopSize, DisplayContext, DisplayUpdate, KeyboardEvent,
    MouseEvent, PixelFormat, RdpServer, RdpServerDisplay, RdpServerDisplayUpdates,
    RdpServerInputHandler, ServerResult,
};
use rcgen::{
    BasicConstraints, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa, Issuer, KeyPair,
};
use rustls::{ServerConfig, pki_types::PrivatePkcs8KeyDer};
use sha2::{Digest, Sha256};
use shellpp_rdp::{Config, Connection, Event, Failure, Input, PasteKey};
use tokio::{net::TcpListener, time::timeout};
use tokio_rustls::TlsAcceptor;

#[path = "loopback/clipboard.rs"]
mod clipboard;
#[path = "loopback/ssh.rs"]
mod ssh;

const SIZE: DesktopSize = DesktopSize {
    width: 800,
    height: 600,
};

const RESIZED: DesktopSize = DesktopSize {
    width: 1024,
    height: 768,
};
struct Display {
    resize: async_channel::Receiver<()>,
    first: bool,
}

#[async_trait::async_trait]
impl RdpServerDisplay for Display {
    async fn size(&mut self) -> DesktopSize {
        SIZE
    }

    async fn updates(
        &mut self,
        _: DisplayContext,
    ) -> ServerResult<Box<dyn RdpServerDisplayUpdates>> {
        Ok(Box::new(Self {
            resize: self.resize.clone(),
            first: true,
        }))
    }
}

#[async_trait::async_trait]
impl RdpServerDisplayUpdates for Display {
    async fn next_update(&mut self) -> ServerResult<Option<DisplayUpdate>> {
        if !self.first {
            return Ok(self
                .resize
                .recv()
                .await
                .ok()
                .map(|()| DisplayUpdate::Resize(RESIZED)));
        }
        self.first = false;
        Ok(Some(DisplayUpdate::Bitmap(BitmapUpdate {
            x: 0,
            y: 0,
            width: 64.try_into().unwrap(),
            height: 64.try_into().unwrap(),
            stride: NonZeroUsize::new(64 * 4).unwrap(),
            format: PixelFormat::BgrA32,
            data: [24, 80, 196, 255].repeat(64 * 64).into(),
        })))
    }
}

struct Handler(Sender<&'static str>);

impl RdpServerInputHandler for Handler {
    fn keyboard(&mut self, event: KeyboardEvent) {
        let signal = match event {
            KeyboardEvent::Pressed { code: 0x1e, .. } => "down",
            KeyboardEvent::Released { code: 0x1e, .. } => "up",
            KeyboardEvent::Pressed { code: 0x2f, .. } => "paste-down",
            KeyboardEvent::Released { code: 0x2f, .. } => "paste-up",
            KeyboardEvent::Pressed { code: 0x1d, .. } => "ctrl-down",
            KeyboardEvent::Released { code: 0x1d, .. } => "ctrl-up",
            _ => return,
        };
        self.0.try_send(signal).unwrap();
    }
    fn mouse(&mut self, event: MouseEvent) {
        if let MouseEvent::Button {
            x: 51,
            y: 37,
            pressed: true,
            ..
        } = event
        {
            self.0.try_send("click").unwrap();
        }
    }
}

fn config(port: u16) -> Config {
    Config {
        host: "127.0.0.1".into(),
        port,
        username: "test-rdp".into(),
        domain: None,
        password: "local-fixture".into(),
        allow_tls_only: false,
        clipboard: false,
        width: SIZE.width,
        height: SIZE.height,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scenario {
    SshClipboard,
    TunnelClipboard,
    Connect,
    CancelPrompt,
    WrongName,
    WrongUsage,
    Expired,
    WrongPassword,
    TlsOnly,
    RejectTlsOnly,
}

async fn exercise(scenario: Scenario) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let name = if scenario == Scenario::WrongName {
        "other.invalid"
    } else if scenario == Scenario::TunnelClipboard {
        "desktop.private.invalid"
    } else if scenario == Scenario::SshClipboard {
        "localhost"
    } else {
        "127.0.0.1"
    };
    // Send only the leaf. An unknown issuer is distinct from a self-signed
    // certificate rejected by the platform's other policies (notably macOS).
    let mut ca = CertificateParams::default();
    ca.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    ca.distinguished_name
        .push(DnType::CommonName, "Shell++ loopback CA");
    let issuer = Issuer::new(ca, KeyPair::generate().unwrap());
    let key = KeyPair::generate().unwrap();
    let mut leaf = CertificateParams::new(vec![name.to_owned()]).unwrap();
    leaf.distinguished_name.push(DnType::CommonName, name);
    leaf.insert_extended_key_usage(if scenario == Scenario::WrongUsage {
        ExtendedKeyUsagePurpose::ClientAuth
    } else {
        ExtendedKeyUsagePurpose::ServerAuth
    });
    let now = time::OffsetDateTime::now_utc();
    leaf.not_before = now - time::Duration::days(2);
    leaf.not_after = now + time::Duration::days(if scenario == Scenario::Expired { -1 } else { 1 });
    let der = leaf.signed_by(&key, &issuer).unwrap().der().clone();
    let digest = Sha256::digest(der.as_ref())
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(":");
    let public = key.public_key_raw().to_vec();
    let private = PrivatePkcs8KeyDer::from(key.serialize_der());
    #[allow(deprecated, reason = "use the same ring provider as the client")]
    let provider = rustls::crypto::ring::default_provider();
    let tls = ServerConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![der], private.into())
        .unwrap();
    let acceptor = TlsAcceptor::from(Arc::new(tls));
    let builder = RdpServer::builder().with_addr(addr);
    let secure = if matches!(scenario, Scenario::TlsOnly | Scenario::RejectTlsOnly) {
        builder.with_tls(acceptor)
    } else {
        builder.with_hybrid(acceptor, public)
    };
    let (tx, inputs) = async_channel::unbounded();
    let (observed, copied) = async_channel::bounded(4);
    let (trigger_resize, resize) = async_channel::bounded(1);
    let mut server = secure
        .with_input_handler(Handler(tx))
        .with_display_handler(Display {
            resize,
            first: false,
        })
        .with_cliprdr_factory(Some(Box::new(clipboard::Peer::new(observed))))
        .build();
    server.set_credentials(Some(Credentials {
        username: "test-rdp".into(),
        password: "local-fixture".into(),
        domain: None,
    }));
    let mut settings = config(addr.port());
    settings.allow_tls_only = scenario == Scenario::TlsOnly;
    if scenario == Scenario::WrongPassword {
        settings.password = "incorrect".into();
    }
    let clipboard_sender = server.event_sender().clone();
    let sharing = matches!(scenario, Scenario::TunnelClipboard | Scenario::SshClipboard);
    settings.clipboard = sharing;
    let mut gateway = None;
    let connection = if scenario == Scenario::SshClipboard {
        settings.host = name.into();
        let (sshd, login) = ssh::gateway().await;
        let stream = login.open_direct_tcpip(name, addr.port()).await.unwrap();
        assert!(
            sshd.events()
                .contains(&shellpp_test_sshd::ServerEvent::DirectTcpip {
                    host: name.into(),
                    port: addr.port().into(),
                })
        );
        gateway = Some((sshd, login));
        Connection::start_over(settings, async move { Ok(stream) })
    } else if scenario == Scenario::TunnelClipboard {
        // The private name only exists on the other side. The TLS leaf is
        // issued to that name, not the socket address of either endpoint.
        settings.host = name.into();
        Connection::start_over(settings, async move {
            tokio::net::TcpStream::connect(addr)
                .await
                .map_err(|_| Failure::Tunnel)
        })
    } else {
        Connection::start(settings)
    }
    .unwrap();
    let events = connection.events();
    let (socket, _) = timeout(Duration::from_secs(5), listener.accept())
        .await
        .unwrap()
        .unwrap();
    let serving = async {
        // The client closes the socket on drop, including during negotiation.
        let _ = server.run_connection(socket).await;
    };
    let client = async {
        let first = events.recv().await.unwrap();
        if scenario == Scenario::RejectTlsOnly {
            assert!(
                matches!(first, Event::Failed(Failure::Protocol)),
                "{first:?}"
            );
            return;
        }
        let rejection = match scenario {
            Scenario::WrongName => Some(Failure::CertificateName),
            Scenario::WrongUsage => Some(Failure::CertificatePurpose),
            Scenario::Expired => Some(Failure::CertificateTime),
            _ => None,
        };
        if let Some(expected) = rejection {
            // Some system verifiers only report a generic policy rejection
            // for time or EKU failures. Neither case may prompt or log in.
            assert!(
                matches!(first, Event::Failed(reason) if reason == expected
                || (expected != Failure::CertificateName && reason == Failure::Certificate && !cfg!(windows))),
                "{first:?}"
            );
            return;
        }
        let Event::CheckingCertificate { sha256 } = first else {
            panic!("expected prompt, got {first:?}")
        };
        assert_eq!(sha256, digest);
        assert!(
            timeout(Duration::from_millis(100), events.recv())
                .await
                .is_err()
        );
        if scenario == Scenario::CancelPrompt {
            drop(connection);
            assert!(matches!(
                events.recv().await,
                Ok(Event::Failed(Failure::Closed))
            ));
            return;
        }
        assert!(connection.accept_certificate());
        assert!(!connection.accept_certificate());
        assert!(matches!(events.recv().await, Ok(Event::Authenticating)));
        let event = events.recv().await.unwrap();
        if scenario == Scenario::WrongPassword {
            assert!(
                matches!(event, Event::Failed(Failure::Authentication)),
                "{event:?}"
            );
            return;
        }
        assert!(matches!(event, Event::Connected), "{event:?}");
        let mut frame_ready = false;
        let mut clip_ready = !sharing;
        while !frame_ready || !clip_ready {
            match events.recv().await.unwrap() {
                Event::FrameReady => frame_ready = true,
                Event::ClipboardReady if !clip_ready => clip_ready = true,
                other => panic!("unexpected event {other:?}"),
            }
        }
        let frame = connection.take_frame().unwrap();
        assert_eq!((frame.width, frame.height), (SIZE.width, SIZE.height));
        let pixel = &frame.bgra[..4];
        assert!(
            pixel[0] < 50 && pixel[1].abs_diff(80) < 20 && pixel[2] > 170 && pixel[3] == 255,
            "{pixel:?}"
        );
        let input = connection.input();
        if sharing {
            use secrecy::ExposeSecret as _;
            assert_eq!(copied.recv().await.unwrap(), "empty at startup");
            let local = "Первая строка\n🖥".repeat(300);
            let ctrl = |down| Input::Key {
                code: 0x1d,
                extended: false,
                down,
            };
            assert!(input.send(ctrl(true)));
            assert!(input.share_text(local.clone().into(), Some(PasteKey::V)));
            assert!(input.send(ctrl(false)));
            for expected in ["ctrl-down", "paste-down", "paste-up", "ctrl-up"] {
                assert_eq!(inputs.recv().await.unwrap(), expected);
            }
            assert_eq!(copied.recv().await.unwrap(), local.replace('\n', "\r\n"));
            clipboard::announce(&clipboard_sender);
            assert!(
                timeout(Duration::from_millis(100), events.recv())
                    .await
                    .is_err()
            );
            assert!(input.expect_copy(42));
            // The input round trip proves that the worker has armed the copy.
            input.send(Input::Key {
                code: 0x1e,
                extended: false,
                down: true,
            });
            input.send(Input::Key {
                code: 0x1e,
                extended: false,
                down: false,
            });
            assert_eq!(inputs.recv().await.unwrap(), "down");
            assert_eq!(inputs.recv().await.unwrap(), "up");
            clipboard::announce(&clipboard_sender);
            let Event::ClipboardText { gesture: 42, text } = events.recv().await.unwrap() else {
                panic!("missing clipboard text")
            };
            assert_eq!(text.expose_secret(), "Копия с сервера\nRemote 🖥");
        } else {
            assert!(copied.is_empty());
        }
        assert!(input.send(Input::Key {
            code: 0x1e,
            extended: false,
            down: true
        }));
        assert!(input.send(Input::MouseButton {
            button: 1,
            x: 51,
            y: 37,
            down: true
        }));
        assert!(input.send(Input::ReleaseAll));
        for expected in ["down", "click", "up"] {
            assert_eq!(inputs.recv().await.unwrap(), expected);
        }
        // A server-side display reset, e.g. after login, must not require
        // another prompt or leave a stale framebuffer and coordinate map.
        trigger_resize.send(()).await.unwrap();
        loop {
            let event = events.recv().await.unwrap();
            assert!(matches!(event, Event::FrameReady), "{event:?}");
            let updated = connection.take_frame().unwrap();
            assert_eq!(
                (updated.width, updated.height),
                (RESIZED.width, RESIZED.height)
            );
            if updated.bgra[2] > 170 {
                break;
            }
        }
        drop(connection);
        assert!(!input.send(Input::CtrlAltDel));
    };
    timeout(Duration::from_secs(12), async {
        tokio::join!(serving, async {
            timeout(Duration::from_secs(10), client)
                .await
                .expect("client failed to finish");
        });
    })
    .await
    .expect("loopback session hung");
    if let Some((server, login)) = gateway {
        // The channel alone must have propagated EOF even with the login alive.
        login.disconnect().await;
        server.shutdown().await;
    }
}

#[tokio::test]
async fn rdp_nla_display_input_and_clipboard_over_ssh_direct_tcpip() {
    exercise(Scenario::SshClipboard).await;
}

#[tokio::test]
async fn supplied_stream_keeps_target_identity_and_exchanges_unicode_clipboard() {
    exercise(Scenario::TunnelClipboard).await;
}
#[tokio::test]
async fn nla_frame_input_and_close() {
    exercise(Scenario::Connect).await;
}
#[tokio::test]
async fn tls_frame_input_and_close() {
    exercise(Scenario::TlsOnly).await;
}
#[tokio::test]
async fn nla_required_by_default() {
    exercise(Scenario::RejectTlsOnly).await;
}
#[tokio::test]
async fn cancel_during_certificate_prompt() {
    exercise(Scenario::CancelPrompt).await;
}
#[tokio::test]
async fn mismatched_certificate_is_not_approvable() {
    exercise(Scenario::WrongName).await;
}
#[tokio::test]
async fn client_only_certificate_is_not_approvable() {
    exercise(Scenario::WrongUsage).await;
}
#[tokio::test]
async fn expired_certificate_is_not_approvable() {
    exercise(Scenario::Expired).await;
}
#[tokio::test]
async fn nla_denies_incorrect_password() {
    exercise(Scenario::WrongPassword).await;
}
