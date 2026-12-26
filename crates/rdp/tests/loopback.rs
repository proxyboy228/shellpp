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
use shellpp_rdp::{Config, Connection, Event, Failure, Input};
use tokio::{net::TcpListener, time::timeout};
use tokio_rustls::TlsAcceptor;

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
        width: SIZE.width,
        height: SIZE.height,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scenario {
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
    let (trigger_resize, resize) = async_channel::bounded(1);
    let mut server = secure
        .with_input_handler(Handler(tx))
        .with_display_handler(Display {
            resize,
            first: false,
        })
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
    let connection = Connection::start(settings).unwrap();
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
        if matches!(
            scenario,
            Scenario::WrongName | Scenario::WrongUsage | Scenario::Expired
        ) {
            assert!(
                matches!(first, Event::Failed(Failure::Certificate)),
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
        let ready = events.recv().await.unwrap();
        assert!(matches!(ready, Event::FrameReady), "{ready:?}");
        let frame = connection.take_frame().unwrap();
        assert_eq!((frame.width, frame.height), (SIZE.width, SIZE.height));
        let pixel = &frame.bgra[..4];
        assert!(
            pixel[0] < 50 && pixel[1].abs_diff(80) < 20 && pixel[2] > 170 && pixel[3] == 255,
            "{pixel:?}"
        );
        let input = connection.input();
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
        tokio::join!(serving, client);
    })
    .await
    .expect("loopback session hung");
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
