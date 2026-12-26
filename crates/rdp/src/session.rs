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

use crate::{Config, Event, Failure, Frame, Worker, input, tls, valid_size};

type Stream = TokioFramed<TlsStream<TcpStream>>;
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
    worker: &Worker,
) -> Result<(Stream, connector::ConnectionResult), Failure> {
    let (mut client, upgrade, transport) = timeout(DEADLINE, async {
        let socket = TcpStream::connect((config.host.as_str(), config.port)).await.map_err(|_| Failure::Network)?;
        socket.set_nodelay(true).map_err(|_| Failure::Network)?;
        let local = socket.local_addr().map_err(|_| Failure::Network)?;
        let mut client = ClientConnector::new(options(config.width, config.height, config.allow_tls_only), local);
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
        let transport = tls::upgrade(tcp, &config.host).await?;
        Ok((client, upgrade, transport))
    }).await.map_err(|_| Failure::Timeout)??;

    if let Some(fingerprint) = transport.prompt {
        worker.approve(fingerprint).await?;
    }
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

fn snapshot(image: &DecodedImage) -> Frame {
    let mut bgra = image.data().to_owned();
    for alpha in bgra.iter_mut().skip(3).step_by(4) {
        *alpha = 255;
    }
    Frame {
        width: image.width(),
        height: image.height(),
        bgra,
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

pub(super) async fn run(config: Config, worker: &Worker) -> Result<(), Failure> {
    let (mut stream, session) = connect(config, worker).await?;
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
    let mut refresh = interval(Duration::from_millis(33));
    refresh.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut dirty = false;
    worker.notify(Event::Connected)?;

    loop {
        let outputs = tokio::select! {
            pdu = stream.read_pdu() => {
                let (action, bytes) = pdu.map_err(|_| Failure::Network)?;
                stage.process(&mut image, action, &bytes, stream.last_read_at())
            }
            event = worker.input.recv() => {
                let inputs = input::translate(&mut keyboard, event.map_err(|_| Failure::Closed)?);
                stage.process_fastpath_input(&mut image, &inputs)
            }
            _ = refresh.tick(), if dirty => {
                worker.publish(snapshot(&image))?;
                dirty = false;
                continue;
            }
        }
        .map_err(|_| Failure::Protocol)?;
        for output in outputs {
            match output {
                ActiveStageOutput::ResponseFrame(bytes) => {
                    timeout(DEADLINE, stream.write_all(&bytes))
                        .await
                        .map_err(|_| Failure::Timeout)?
                        .map_err(|_| Failure::Network)?;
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
    }
}
