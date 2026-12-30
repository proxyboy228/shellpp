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
    BasicConstraints, CertificateParams, CertifiedIssuer, DnType, ExtendedKeyUsagePurpose, IsCa,
    KeyPair,
};
use rustls::{ServerConfig, pki_types::PrivatePkcs8KeyDer};
use sha2::{Digest, Sha256};
use shellpp_rdp::{CertificateReason, Config, Connection, Event, Failure, Input, PasteKey};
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
const PRIVATE_HOST: &str = "desktop.private.invalid";

struct Display {
    resize: async_channel::Receiver<()>,
    layouts: Option<Sender<(u32, u32)>>,
    first: bool,
    motion: Option<u16>,
}

#[async_trait::async_trait]
impl RdpServerDisplay for Display {
    async fn offers_display_control(&mut self) -> bool {
        self.layouts.is_some()
    }

    fn request_layout(
        &mut self,
        layout: ironrdp::displaycontrol::pdu::DisplayControlMonitorLayout,
    ) {
        assert_eq!(layout.monitors().len(), 1);
        assert!(layout.monitors()[0].is_primary());
        self.layouts
            .as_ref()
            .unwrap()
            .try_send(layout.desktop_size())
            .unwrap();
    }

    async fn size(&mut self) -> DesktopSize {
        if self.motion.is_some() {
            DesktopSize {
                width: 1280,
                height: 720,
            }
        } else {
            SIZE
        }
    }

    async fn updates(
        &mut self,
        _: DisplayContext,
    ) -> ServerResult<Box<dyn RdpServerDisplayUpdates>> {
        Ok(Box::new(Self {
            resize: self.resize.clone(),
            layouts: self.layouts.clone(),
            first: true,
            motion: self.motion,
        }))
    }
}

#[async_trait::async_trait]
impl RdpServerDisplayUpdates for Display {
    async fn next_update(&mut self) -> ServerResult<Option<DisplayUpdate>> {
        if let Some(x) = &mut self.motion {
            tokio::time::sleep(Duration::from_millis(6)).await;
            *x = (*x + 8) % 1024;
            return Ok(Some(DisplayUpdate::Bitmap(BitmapUpdate {
                x: *x,
                y: 120,
                width: 256.try_into().unwrap(),
                height: 144.try_into().unwrap(),
                stride: NonZeroUsize::new(256 * 4).unwrap(),
                format: PixelFormat::BgrA32,
                data: [24, (*x / 8) as u8, 196, 255].repeat(256 * 144).into(),
            })));
        }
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
        certificate_sha256: None,
        allow_tls_only: false,
        clipboard: false,
        clipboard_images: false,
        clipboard_files: false,
        width: SIZE.width,
        height: SIZE.height,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scenario {
    Motion,
    MissingSan,
    LongListener,
    PinLongListener,
    LongWrongName,
    LongExpired,
    PrivateChain,
    PinPrivateChain,
    PinPrivateRoot,
    PinPrivateChainWrongName,
    Pin,
    PinSsh,
    PinMatchingName,
    PinMismatch,
    PinWrongName,
    PinExpired,
    PinWrongUsage,
    SshClipboard,
    TunnelClipboard,
    TextOnlyClipboard,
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
    let long_listener = matches!(
        scenario,
        Scenario::LongListener
            | Scenario::PinLongListener
            | Scenario::LongWrongName
            | Scenario::LongExpired
    );
    let private_chain = matches!(
        scenario,
        Scenario::PrivateChain
            | Scenario::PinPrivateChain
            | Scenario::PinPrivateRoot
            | Scenario::PinPrivateChainWrongName
    );
    let standalone = matches!(
        scenario,
        Scenario::MissingSan
            | Scenario::Pin
            | Scenario::PinSsh
            | Scenario::PinMismatch
            | Scenario::PinExpired
            | Scenario::PinWrongUsage
    );
    let ssh = matches!(scenario, Scenario::SshClipboard | Scenario::PinSsh);
    let name = if matches!(
        scenario,
        Scenario::WrongName
            | Scenario::PinWrongName
            | Scenario::PinPrivateChainWrongName
            | Scenario::LongWrongName
    ) {
        "other.invalid"
    } else if private_chain || long_listener || scenario == Scenario::TunnelClipboard {
        PRIVATE_HOST
    } else if ssh {
        "localhost"
    } else {
        "127.0.0.1"
    };
    // macOS distinguishes an incomplete chain from a complete chain
    // ending in a private root that is absent from the system store.
    let mut ca = CertificateParams::default();
    ca.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    ca.distinguished_name
        .push(DnType::CommonName, "Shell++ loopback CA");
    let issuer = CertifiedIssuer::self_signed(ca, KeyPair::generate().unwrap()).unwrap();
    let key = KeyPair::generate().unwrap();
    let mut leaf = CertificateParams::new(if standalone {
        vec![]
    } else {
        vec![name.to_owned()]
    })
    .unwrap();
    leaf.distinguished_name.push(
        DnType::CommonName,
        if standalone { "WIN-LAB" } else { name },
    );
    leaf.insert_extended_key_usage(
        if matches!(scenario, Scenario::WrongUsage | Scenario::PinWrongUsage) {
            ExtendedKeyUsagePurpose::ClientAuth
        } else {
            ExtendedKeyUsagePurpose::ServerAuth
        },
    );
    let now = time::OffsetDateTime::now_utc();
    leaf.not_before = now
        - time::Duration::days(if scenario == Scenario::LongExpired {
            1200
        } else {
            2
        });
    leaf.not_after = now
        + time::Duration::days(
            if matches!(
                scenario,
                Scenario::Expired | Scenario::PinExpired | Scenario::LongExpired
            ) {
                -1
            } else if long_listener {
                3650
            } else {
                1
            },
        );
    let self_issued = standalone
        || long_listener
        || matches!(scenario, Scenario::PinWrongName | Scenario::PinMatchingName);
    let der = if self_issued {
        leaf.self_signed(&key)
    } else {
        leaf.signed_by(&key, &issuer)
    }
    .unwrap()
    .der()
    .clone();
    let digest: [u8; 32] = Sha256::digest(der.as_ref()).into();
    let mut pin = digest;
    if scenario == Scenario::PinMismatch {
        pin[31] ^= 1;
    } else if scenario == Scenario::PinPrivateRoot {
        pin = Sha256::digest(issuer.der().as_ref()).into();
    }
    let public = key.public_key_raw().to_vec();
    let private = PrivatePkcs8KeyDer::from(key.serialize_der());
    let mut chain = vec![der];
    if private_chain {
        chain.push(issuer.der().clone());
    }
    #[allow(deprecated, reason = "use the same ring provider as the client")]
    let provider = rustls::crypto::ring::default_provider();
    let tls = ServerConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(chain, private.into())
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
    let (layout_tx, layouts) = async_channel::bounded(2);
    let dynamic = matches!(scenario, Scenario::Connect | Scenario::TunnelClipboard);
    let mut server = secure
        .with_input_handler(Handler(tx))
        .with_display_handler(Display {
            resize,
            layouts: dynamic.then_some(layout_tx),
            first: false,
            motion: (scenario == Scenario::Motion).then_some(0),
        })
        .with_cliprdr_factory(Some(Box::new(clipboard::Peer::new(
            observed,
            scenario != Scenario::TextOnlyClipboard,
        ))))
        .build();
    server.set_credentials(Some(Credentials {
        username: "test-rdp".into(),
        password: "local-fixture".into(),
        domain: None,
    }));
    let mut settings = config(addr.port());
    if scenario == Scenario::Motion {
        settings.width = 1280;
        settings.height = 720;
    }
    if (self_issued && !matches!(scenario, Scenario::MissingSan | Scenario::LongListener))
        || (private_chain && scenario != Scenario::PrivateChain)
    {
        settings.certificate_sha256 = Some(pin);
    }
    settings.allow_tls_only = scenario == Scenario::TlsOnly;
    if scenario == Scenario::WrongPassword {
        settings.password = "incorrect".into();
    }
    let clipboard_sender = server.event_sender().clone();
    let request_files = matches!(
        scenario,
        Scenario::TunnelClipboard | Scenario::TextOnlyClipboard
    );
    let sharing = ssh || request_files;
    settings.clipboard = sharing;
    settings.clipboard_images = scenario == Scenario::TunnelClipboard;
    settings.clipboard_files = request_files;
    let mut gateway = None;
    let connection = if ssh {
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
    } else if private_chain || long_listener || scenario == Scenario::TunnelClipboard {
        // Connect locally while checking the private DNS name, even when
        // the test certificate was deliberately issued for another host.
        settings.host = PRIVATE_HOST.into();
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
            Scenario::WrongName
            | Scenario::PinWrongName
            | Scenario::PinPrivateChainWrongName
            | Scenario::LongWrongName => Some(Failure::CertificateName),
            Scenario::WrongUsage | Scenario::PinWrongUsage => Some(Failure::CertificatePurpose),
            Scenario::Expired | Scenario::PinExpired | Scenario::LongExpired => {
                Some(Failure::CertificateTime)
            }
            Scenario::PinMismatch | Scenario::PinPrivateRoot => {
                Some(Failure::CertificatePinMismatch)
            }
            _ => None,
        };
        if let Some(expected) = rejection {
            // Some system verifiers only report a generic policy rejection
            // for time or EKU failures. Neither case may prompt or log in.
            assert!(
                matches!(first, Event::Failed(reason) if reason == expected
                || (matches!(expected, Failure::CertificatePurpose | Failure::CertificateTime) && reason == Failure::Certificate && !cfg!(windows))),
                "{first:?}"
            );
            return;
        }
        if matches!(
            scenario,
            Scenario::Pin
                | Scenario::PinLongListener
                | Scenario::PinSsh
                | Scenario::PinMatchingName
                | Scenario::PinPrivateChain
        ) {
            assert!(
                matches!(first, Event::RecheckTrust { expected: Some(pin) } if pin == digest),
                "{first:?}"
            );
            assert!(
                timeout(Duration::from_millis(100), events.recv())
                    .await
                    .is_err()
            );
            assert!(connection.accept_certificate());
            assert!(!connection.accept_certificate());
            assert!(matches!(events.recv().await, Ok(Event::Authenticating)));
        } else {
            let Event::CheckingCertificate { sha256, reason } = first else {
                panic!("expected prompt, got {first:?}")
            };
            assert_eq!(sha256, digest);
            assert_eq!(
                reason,
                match scenario {
                    Scenario::MissingSan => CertificateReason::MissingSan,
                    Scenario::LongListener if cfg!(target_os = "macos") =>
                        CertificateReason::LongValidity,
                    _ => CertificateReason::UnknownIssuer,
                }
            );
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
        }
        let event = events.recv().await.unwrap();
        if scenario == Scenario::WrongPassword {
            assert!(
                matches!(event, Event::Failed(Failure::Authentication)),
                "{event:?}"
            );
            return;
        }
        assert!(matches!(event, Event::Connected), "{event:?}");
        if scenario == Scenario::Motion {
            let mut deltas = Vec::new();
            let start = std::time::Instant::now();
            let mut last = start;
            while start.elapsed() < Duration::from_secs(3) {
                assert!(matches!(events.recv().await, Ok(Event::FrameReady)));
                let frame = connection.take_frame().unwrap();
                assert_eq!((frame.width, frame.height), (1280, 720));
                let now = std::time::Instant::now();
                deltas.push(now.duration_since(last).as_secs_f64() * 1000.);
                last = now;
            }
            report_motion(&mut deltas, start.elapsed());
            drop(connection);
            return;
        }
        let mut frame_ready = false;
        let mut clip_ready = !sharing;
        while !frame_ready || !clip_ready {
            match events.recv().await.unwrap() {
                Event::FrameReady => frame_ready = true,
                Event::ClipboardReady { files } if !clip_ready => {
                    assert_eq!(files, scenario == Scenario::TunnelClipboard);
                    clip_ready = true;
                }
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
            if scenario == Scenario::TunnelClipboard {
                let image =
                    shellpp_rdp::ClipboardImage::from_rgba(1, 1, vec![10, 25, 50, 255]).unwrap();
                assert!(input.share_image(image, None));
                assert_eq!(copied.recv().await.unwrap(), "bitmap");
                clipboard::announce_bitmap(&clipboard_sender);
                assert!(
                    timeout(Duration::from_millis(100), events.recv())
                        .await
                        .is_err()
                );
                assert!(input.expect_copy(43));
                for down in [true, false] {
                    input.send(Input::Key {
                        code: 0x1e,
                        extended: false,
                        down,
                    });
                }
                assert_eq!(inputs.recv().await.unwrap(), "down");
                assert_eq!(inputs.recv().await.unwrap(), "up");
                clipboard::announce_bitmap(&clipboard_sender);
                let Event::ClipboardImage { gesture: 43, image } = events.recv().await.unwrap()
                else {
                    panic!("missing clipboard image")
                };
                assert_eq!(image.dimensions(), (1, 1));
                assert_eq!(image.rgba(), &[10, 25, 50, 255]);
                clipboard::exchange_files(&input, &inputs, &clipboard_sender, &copied, &events)
                    .await;
            } else {
                assert!(input.share_files(clipboard::local_files(), Some(PasteKey::V)));
                assert!(matches!(
                    events.recv().await,
                    Ok(Event::ClipboardFailed { unavailable: false })
                ));
                assert!(copied.is_empty());
            }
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
        if dynamic {
            assert!(!connection.resize(1023, 768));
            assert!(!connection.resize(4096, 4096));
            assert!(!connection.resize(800, 100));
            for width in (1024..=1600).rev().step_by(2) {
                assert!(connection.resize(width, RESIZED.height));
            }
            assert_eq!(layouts.recv().await.unwrap(), (1024, 768));
            assert!(layouts.is_empty());
        } else {
            // A peer without Display Control still handles input and its
            // own resolution changes after an attempted client resize.
            assert!(connection.resize(1280, 800));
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

#[allow(
    clippy::print_stderr,
    reason = "report only synthetic frame timings in the manual benchmark"
)]
fn report_motion(deltas: &mut [f64], elapsed: Duration) {
    deltas.sort_by(f64::total_cmp);
    let n = deltas.len();
    eprintln!(
        "RDP loopback 720p: {:.1} frames/s, delivery p50 {:.1} ms, p95 {:.1} ms",
        n as f64 / elapsed.as_secs_f64(),
        deltas[n / 2],
        deltas[n * 95 / 100]
    );
}

#[tokio::test]
#[ignore = "manual timing on a local NLA server, excludes GPU presentation"]
async fn frame_delivery_benchmark() {
    exercise(Scenario::Motion).await;
}

#[tokio::test]
async fn standalone_listener_requires_confirmation_or_an_exact_pin() {
    exercise(Scenario::MissingSan).await;
    exercise(Scenario::PinMismatch).await;
    exercise(Scenario::Pin).await;
    exercise(Scenario::PinMatchingName).await;
}

#[tokio::test]
async fn long_lived_listener_needs_confirmation_or_a_matching_pin_and_name() {
    exercise(Scenario::LongListener).await;
    exercise(Scenario::PinLongListener).await;
    exercise(Scenario::LongWrongName).await;
    exercise(Scenario::LongExpired).await;
}

#[tokio::test]
async fn private_root_chain_needs_confirmation_or_a_matching_leaf_pin_and_name() {
    exercise(Scenario::PrivateChain).await;
    exercise(Scenario::PinPrivateChain).await;
    exercise(Scenario::PinPrivateRoot).await;
    exercise(Scenario::PinPrivateChainWrongName).await;
}

#[tokio::test]
async fn pinned_listener_over_ssh_supports_nla_display_input_and_clipboard() {
    exercise(Scenario::PinSsh).await;
}

#[tokio::test]
async fn pin_cannot_override_conflicting_san_expiry_or_client_only_usage() {
    exercise(Scenario::PinWrongName).await;
    exercise(Scenario::PinExpired).await;
    exercise(Scenario::PinWrongUsage).await;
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
async fn text_only_peer_reports_no_files_and_rejects_file_paste_without_sending_keys() {
    exercise(Scenario::TextOnlyClipboard).await;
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
