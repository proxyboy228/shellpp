use std::error::Error as _;
use std::time::Duration;

use ironrdp::connector::connection_activation::{
    ConnectionActivationFactory, ConnectionActivationState,
};
use ironrdp::connector::{
    self, ClientConnector, ClientConnectorState, ConnectorError, ConnectorErrorExt,
    ConnectorErrorKind, Credentials, DesktopSize, Sequence,
};
use ironrdp::core::WriteBuf;
use ironrdp::graphics::image_processing::PixelFormat;
use ironrdp::input::Database;
use ironrdp::pdu::gcc::{ConnectionType, KeyboardType, RdpVersion};
use ironrdp::pdu::nego::SecurityProtocol;
use ironrdp::pdu::rdp::capability_sets::{MajorPlatformType, RailSupportLevel};
use ironrdp::pdu::rdp::client_info::{PerformanceFlags, TimezoneInfo};
use ironrdp::pdu::rdp::server_license::ServerLicenseError;
use ironrdp::session::image::DecodedImage;
use ironrdp::session::{ActiveStage, ActiveStageBuilder, ActiveStageOutput};
use ironrdp_tokio::{
    FramedWrite, TokioFramed, connect_begin, connect_finalize, mark_as_upgraded,
    single_sequence_step,
};
use secrecy::ExposeSecret;
use tokio::net::TcpStream;
use tokio::time::{MissedTickBehavior, interval, timeout};
use tokio_rustls::client::TlsStream;

use crate::{
    Command, Config, Event, Failure, Frame, Socket, Tunnel, Worker, clipboard, input, tls,
    valid_size,
};

type Stream = TokioFramed<TlsStream<Socket>>;
const DEADLINE: Duration = Duration::from_secs(30);

// This connection is strictly to the address selected in the tab. No KDC,
// external identity provider or redirected server is contacted on its behalf.
struct Direct;

impl ironrdp_tokio::NetworkClient for Direct {
    async fn send(
        &mut self,
        _: &connector::sspi::generator::NetworkRequest,
    ) -> connector::ConnectorResult<Vec<u8>> {
        Err(ConnectorError::general(
            "external authentication service unavailable",
        ))
    }
}

#[allow(deprecated)] // Required field in connector::Config.
fn options(width: u16, height: u16, allow_tls_only: bool) -> connector::Config {
    connector::Config {
        // Suppress the cleartext X.224 username cookie. Set both fields only
        // after verifying and, if necessary, accepting this exact TLS peer.
        credentials: Credentials::UsernamePassword {
            username: String::new(),
            password: String::new(),
        },
        domain: None,
        enable_tls: allow_tls_only,
        enable_credssp: true,
        enable_standard_rdp_security: false,
        keyboard_type: KeyboardType::IBM_ENHANCED,
        keyboard_subtype: 0,
        keyboard_layout: 0,
        keyboard_functional_keys_count: 12,
        connection_type: ConnectionType::Lan,
        ime_file_name: String::new(),
        dig_product_id: String::new(),
        desktop_size: DesktopSize { width, height },
        monitor_layout: None,
        bitmap: None,
        client_build: 0,
        client_name: "Shell++".to_owned(),
        client_dir: String::new(),
        platform: if cfg!(windows) {
            MajorPlatformType::WINDOWS
        } else if cfg!(target_os = "macos") {
            MajorPlatformType::MACINTOSH
        } else {
            MajorPlatformType::UNIX
        },
        enable_server_pointer: false,
        request_data: None,
        autologon: true,
        enable_audio_playback: false,
        enable_audio_capture: false,
        redirect_multiple_audio_devices: false,
        audio_playback_mode: None,
        compression_type: None,
        pointer_software_rendering: false,
        multitransport_flags: None,
        support_dyn_vc_gfx_protocol: false,
        rdp_version: RdpVersion::V5_PLUS,
        performance_flags: PerformanceFlags::default(),
        desktop_scale_factor: 0,
        desktop_physical_size: None,
        desktop_orientation: None,
        device_scale_factor: None,
        monitor_extended_layout: None,
        relative_mouse_input: false,
        hardware_id: None,
        license_cache: None,
        timezone_info: TimezoneInfo::default(),
        dynamic_time_zone: None,
        alternate_shell: String::new(),
        work_dir: String::new(),
        remote_application_mode: false,
        rail_support_level: RailSupportLevel::empty(),
    }
}

fn classify(error: ConnectorError) -> Failure {
    if error
        .source()
        .is_some_and(|source| source.is::<ServerLicenseError>())
    {
        return Failure::Licensing;
    }
    match error.kind() {
        ConnectorErrorKind::Credssp(_) | ConnectorErrorKind::AccessDenied => {
            Failure::Authentication
        }
        _ => Failure::Protocol,
    }
}

async fn connect(
    config: Config,
    tunnel: Option<Tunnel>,
    worker: &Worker,
) -> Result<(Stream, connector::ConnectionResult), Failure> {
    let (socket, local) = match tunnel {
        Some(open) => {
            // SSH may need host key confirmation or interactive authentication.
            let socket = timeout(Duration::from_secs(180), open)
                .await
                .map_err(|_| Failure::Timeout)??;
            (socket, std::net::SocketAddr::from(([0, 0, 0, 0], 0)))
        }
        None => {
            let socket = timeout(
                DEADLINE,
                TcpStream::connect((config.host.as_str(), config.port)),
            )
            .await
            .map_err(|_| Failure::Timeout)?
            .map_err(|_| Failure::Network)?;
            socket.set_nodelay(true).map_err(|_| Failure::Network)?;
            let local = socket.local_addr().map_err(|_| Failure::Network)?;
            (Box::new(socket) as Socket, local)
        }
    };
    let (mut client, upgrade, transport) = timeout(DEADLINE, async {
        let mut client = ClientConnector::new(options(config.width, config.height, config.allow_tls_only), local);
        if config.clipboard {
            client.attach_static_channel(clipboard::channel());
        }
        let mut framed = TokioFramed::new(socket);
        let upgrade = connect_begin(&mut framed, &mut client).await.map_err(classify)?;
        if !matches!(client.state, ClientConnectorState::EnhancedSecurityUpgrade { selected_protocol }
            if selected_protocol == SecurityProtocol::HYBRID || selected_protocol == SecurityProtocol::HYBRID_EX
                || (config.allow_tls_only && selected_protocol == SecurityProtocol::SSL)) {
            return Err(Failure::Protocol);
        }
        let (tcp, extra) = framed.into_inner();
        if !extra.is_empty() {
            return Err(Failure::Protocol);
        }
        let transport = tls::upgrade(tcp, &config.host, config.certificate_sha256).await?;
        Ok((client, upgrade, transport))
    }).await.map_err(|_| Failure::Timeout)??;

    let check = match transport.prompt {
        Some((sha256, no_san)) => Event::CheckingCertificate { sha256, no_san },
        None => Event::RecheckTrust {
            expected: config.certificate_sha256,
        },
    };
    worker.approve(check).await?;
    worker.notify(Event::Authenticating)?;
    client.config.credentials = Credentials::UsernamePassword {
        username: config.username,
        password: config.password.expose_secret().to_owned(),
    };
    drop(config.password);
    client.config.domain = config.domain;
    let upgraded = mark_as_upgraded(upgrade, &mut client);
    let mut stream = TokioFramed::new(transport.stream);
    let mut connected = timeout(
        DEADLINE,
        connect_finalize(
            upgraded,
            client,
            &mut stream,
            &mut Direct,
            config.host.into(),
            transport.public_key,
            None,
        ),
    )
    .await
    .map_err(|_| Failure::Timeout)?
    .map_err(classify)?
    .into_connected()
    .map_err(classify)?;
    // The library keeps a copy of the complete initial Config for subsequent
    // display reactivations. This TLS-only transport has no legacy encryption
    // or multitransport state to preserve, and never needs credentials again.
    connected.activation_factory = ConnectionActivationFactory::new(
        options(config.width, config.height, config.allow_tls_only),
        connected.io_channel_id,
        connected.user_channel_id,
    );
    Ok((stream, connected))
}

fn framebuffer(size: DesktopSize) -> Result<DecodedImage, Failure> {
    if !valid_size(size.width, size.height) {
        return Err(Failure::Protocol);
    }
    Ok(DecodedImage::new(
        PixelFormat::BgrA32,
        size.width,
        size.height,
    ))
}

// GPUI takes ownership of an opaque BGRA image. Copy and make four pixels
// opaque in the same pass, including when a decoder leaves alpha at zero.
fn opaque_bgra(source: &[u8]) -> Vec<u8> {
    let (blocks, tail) = source.as_chunks::<16>();
    let mut pixels = Vec::with_capacity(source.len().div_ceil(16));
    pixels.extend(blocks.iter().map(|block| {
        (u128::from_le_bytes(*block) | 0xff000000_ff000000_ff000000_ff000000).to_le_bytes()
    }));
    let mut bgra = pixels.into_flattened();
    for &[b, g, r, _] in tail.as_chunks::<4>().0 {
        bgra.extend_from_slice(&[b, g, r, 255]);
    }
    bgra
}

fn snapshot(image: &DecodedImage) -> Frame {
    Frame {
        width: image.width(),
        height: image.height(),
        bgra: opaque_bgra(image.data()),
    }
}

async fn reactivate(
    stream: &mut Stream,
    stage: &mut ActiveStage,
    factory: &ConnectionActivationFactory,
) -> Result<DecodedImage, Failure> {
    let mut sequence = factory.create();
    let mut output = WriteBuf::new();
    while !sequence.state().is_terminal() {
        single_sequence_step(stream, &mut sequence, &mut output)
            .await
            .map_err(classify)?;
    }
    let ConnectionActivationState::Finalized {
        desktop_size,
        share_id,
        enable_server_pointer,
        pointer_software_rendering,
        static_channel_chunk_size,
        ..
    } = sequence.connection_activation_state()
    else {
        return Err(Failure::Protocol);
    };
    if !stage.reactivate(
        factory.io_channel_id(),
        factory.user_channel_id(),
        share_id,
        enable_server_pointer,
        pointer_software_rendering,
        static_channel_chunk_size,
    ) {
        return Err(Failure::Protocol);
    }
    framebuffer(desktop_size)
}

async fn write(stream: &mut Stream, bytes: &[u8]) -> Result<(), Failure> {
    timeout(DEADLINE, stream.write_all(bytes))
        .await
        .map_err(|_| Failure::Timeout)?
        .map_err(|_| Failure::Network)
}

pub(super) async fn run(
    config: Config,
    tunnel: Option<Tunnel>,
    worker: &Worker,
) -> Result<(), Failure> {
    let sharing = config.clipboard;
    let (mut stream, session) = connect(config, tunnel, worker).await?;
    let mut image = framebuffer(session.desktop_size)?;
    let mut stage = ActiveStageBuilder {
        static_channels: session.static_channels,
        user_channel_id: session.user_channel_id,
        io_channel_id: session.io_channel_id,
        message_channel_id: session.message_channel_id,
        share_id: session.share_id,
        compression_type: session.compression_type,
        enable_server_pointer: session.enable_server_pointer,
        pointer_software_rendering: session.pointer_software_rendering,
    }
    .build();
    let mut keyboard = Database::new();
    // At most one pending frame. Coalesce graphics PDUs until the next
    // refresh, skip missed ticks and do no snapshot work on an idle screen.
    let mut refresh = interval(Duration::from_nanos(1_000_000_000 / 60));
    refresh.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut dirty = false;
    worker.notify(Event::Connected)?;

    let mut focus_rx = worker.focus.clone();
    loop {
        let current = *focus_rx.borrow_and_update();
        let turn = if sharing {
            clipboard::poll(&mut stage, worker, current)?
        } else {
            clipboard::Turn::default()
        };
        let outputs = if let Some(key) = turn.paste {
            let inputs = input::paste(&mut keyboard, key);
            stage.process_fastpath_input(&mut image, &inputs)
        } else {
            tokio::select! {
                pdu = stream.read_pdu() => {
                    let (action, bytes) = pdu.map_err(|_| Failure::Network)?;
                    stage.process(&mut image, action, &bytes, stream.last_read_at())
                }
                _ = tokio::time::sleep_until(turn.deadline.unwrap_or_else(tokio::time::Instant::now)), if turn.deadline.is_some() => continue,
                _ = focus_rx.changed(), if turn.blocked => continue,
                event = worker.input.recv(), if !turn.blocked => {
                    match event.map_err(|_| Failure::Closed)? {
                        Command::ExpectCopy { gesture, focus } => {
                            if sharing && focus == *worker.focus.borrow() {
                                clipboard::copy_window(&mut stage, focus, gesture);
                            }
                            continue;
                        }
                        Command::Share { text, key, focus, .. } => {
                            if !sharing || focus != *worker.focus.borrow() {
                                continue;
                            }
                            if let Some(bytes) = clipboard::offer(&mut stage, focus, text, key)? {
                                write(&mut stream, &bytes).await?;
                            } else {
                                worker.notify(Event::ClipboardFailed { unavailable: false })?;
                            }
                            continue;
                        }
                        Command::Input(event) => {
                            let inputs = input::translate(&mut keyboard, event);
                            stage.process_fastpath_input(&mut image, &inputs)
                        }
                    }
                }
                _ = refresh.tick(), if dirty => {
                    worker.publish(snapshot(&image))?;
                    dirty = false;
                    continue;
                }
            }
        }
        .map_err(|_| Failure::Protocol)?;
        for output in outputs {
            match output {
                ActiveStageOutput::ResponseFrame(bytes) => {
                    write(&mut stream, &bytes).await?;
                }
                ActiveStageOutput::GraphicsUpdate(_) => dirty = true,
                ActiveStageOutput::Terminate(_) => return Ok(()),
                ActiveStageOutput::ServerRedirection(_) => return Err(Failure::Protocol),
                ActiveStageOutput::DeactivateAll => {
                    image = timeout(
                        DEADLINE,
                        reactivate(&mut stream, &mut stage, &session.activation_factory),
                    )
                    .await
                    .map_err(|_| Failure::Timeout)??;
                    dirty = true;
                }
                _ => {}
            }
        }
        if sharing && let Some(bytes) = clipboard::drain(&mut stage, worker)? {
            write(&mut stream, &bytes).await?;
        }
    }
}

#[test]
fn opaque_snapshot_preserves_every_color_including_odd_width_tails() {
    for count in 1..=35 {
        let mut bytes: Vec<u8> = (0..count * 4).collect();
        let result = opaque_bgra(&bytes);
        for alpha in bytes.iter_mut().skip(3).step_by(4) {
            *alpha = 255;
        }
        assert_eq!(result, bytes);
    }
}
