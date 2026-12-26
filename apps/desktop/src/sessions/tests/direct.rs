//! Direct streams: real SSH authentication and forwarding, loopback only.
use super::*;
use shellpp_test_sshd::ServerEvent;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;
use tokio::time::timeout;

async fn gateway(harness: &Harness, password: &str, save: bool) -> (TestServer, DirectGateway) {
    let mut config =
        ServerConfig::new(vec![UserConfig::new("ops").with_password(secret(password))]);
    config.forwarding = true;
    let server = start_with(config).await;
    let SessionTarget::Host {
        vault_id,
        record_id,
    } = harness.host(
        server.port(),
        json!({"ssh":{"username":"ops"}}),
        save.then_some(password),
    )
    else {
        unreachable!()
    };
    let gateway = DirectGateway {
        id: RecordRef {
            vault_id,
            record_id,
        },
        address: "127.0.0.1".to_owned(),
        port: server.port(),
    };
    (server, gateway)
}

fn open(
    harness: &Harness,
    gateway: &DirectGateway,
    host: &str,
    port: u16,
) -> (TestSession, DirectConnect) {
    let (opened, connect) = harness
        .manager
        .open_direct_tcpip(gateway.clone(), host.to_owned(), port)
        .unwrap();
    let session = TestSession {
        view: opened.handle.view(),
        handle: opened.handle,
        events: opened.events,
        terminal: Arc::new(TestTerminal::default()),
        states: Vec::new(),
        prompts: Vec::new(),
        answered: 0,
    };
    (session, connect)
}

fn direct_requests(server: &TestServer) -> Vec<(String, u32)> {
    server
        .events()
        .into_iter()
        .filter_map(|event| match event {
            ServerEvent::DirectTcpip { host, port } => Some((host, port)),
            ServerEvent::Shell
            | ServerEvent::Pty { .. }
            | ServerEvent::Exec { .. }
            | ServerEvent::AgentForward => {
                panic!("a direct connection opened a terminal or forwarded an agent")
            }
            _ => None,
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn direct_tcpip_round_trip_from_another_runtime_and_close_on_drop() {
    let harness = Harness::new();
    let password = random_secret("gateway");
    let (server, gateway) = gateway(&harness, &password, false).await;
    // The listener represents the destination behind the SSH server.
    let target = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = target.local_addr().unwrap().port();
    let (mut session, connect) = open(&harness, &gateway, "localhost", port);
    assert_eq!(session.accept_key().await, server.host_key_fingerprint());
    session.answer("password", &password, false).await;
    let worker = tokio::task::spawn_blocking(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let stream = runtime.block_on(async move {
            timeout(WAIT, async move {
                let mut stream = connect.await.unwrap();
                stream.write_all(b"request").await.unwrap();
                let mut buf = [0; 5];
                stream.read_exact(&mut buf).await.unwrap();
                assert_eq!(&buf, b"reply");
                stream
            })
            .await
            .unwrap()
        });
        drop(runtime);
        // A GUI thread without a Tokio context may also release the stream.
        std::thread::spawn(move || drop(stream)).join().unwrap();
    });
    timeout(WAIT, async {
        let (mut socket, _) = target.accept().await.unwrap();
        let mut buf = [0; 7];
        socket.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, b"request");
        socket.write_all(b"reply").await.unwrap();
        assert_eq!(socket.read(&mut buf).await.unwrap(), 0);
    })
    .await
    .unwrap();
    worker.await.unwrap();
    session.state(SessionState::Closed).await;
    assert_eq!(
        direct_requests(&server),
        [("localhost".to_owned(), u32::from(port))]
    );
    assert!(harness.manager.views().is_empty());
    let logs = harness.calls.starts();
    assert_eq!(logs.len(), 1);
    assert!(eventually_async(|| async { harness.calls.end_of(logs[0]).is_some() }).await);
    server.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn direct_tcpip_cancel_prompt_and_lock_are_terminal() {
    let harness = Harness::new();
    let (server, gateway) = gateway(&harness, &random_secret("gateway"), true).await;
    let target = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = target.local_addr().unwrap().port();
    let (mut first, pending) = open(&harness, &gateway, "localhost", port);
    let (id, _) = first.prompt("host_key_unknown").await;
    drop(pending);
    first.state(SessionState::Closed).await;
    assert_eq!(
        first
            .handle
            .reply(id, PromptReply::HostKey(HostKeyChoice::ConnectOnce)),
        Err(ReplyError::Stale)
    );
    assert!(direct_requests(&server).is_empty());

    let (mut second, pending) = open(&harness, &gateway, "localhost", port);
    second.accept_key().await;
    let mut stream = timeout(WAIT, pending).await.unwrap().unwrap();
    let (mut peer, _) = timeout(WAIT, target.accept()).await.unwrap().unwrap();
    harness.manager.set_unlocked(false);
    harness.manager.set_unlocked(true);
    second.state(SessionState::Closed).await;
    assert!(stream.write_all(b"after lock").await.is_err());
    assert_eq!(
        timeout(WAIT, peer.read(&mut [0])).await.unwrap().unwrap(),
        0
    );
    assert_eq!(direct_requests(&server).len(), 1);
    assert!(harness.manager.views().is_empty());
    drop(stream);
    server.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn direct_tcpip_forwards_names_verbatim_and_never_falls_back() {
    let harness = Harness::new();
    let (server, gateway) = gateway(&harness, &random_secret("gateway"), true).await;
    let host = "rdp.private.invalid";
    let (mut session, pending) = open(&harness, &gateway, host, 3389);
    session.accept_key().await;
    let error = timeout(WAIT, pending).await.unwrap().unwrap_err();
    assert_eq!(error, SessionError::Ssh(FailureKind::ForwardingRefused));
    assert_eq!(direct_requests(&server), [(host.to_owned(), 3389)]);
    assert!(harness.manager.views().is_empty());
    server.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn direct_tcpip_stale_gateway_is_rejected_before_connection() {
    let harness = Harness::new();
    let (server, gateway) = gateway(&harness, &random_secret("gateway"), true).await;
    for stale in [
        DirectGateway {
            address: "localhost".to_owned(),
            ..gateway.clone()
        },
        DirectGateway {
            port: if gateway.port == 22 { 2222 } else { 22 },
            ..gateway
        },
    ] {
        // A synchronous error means no session task was started.
        assert!(matches!(
            harness
                .manager
                .open_direct_tcpip(stale, "rdp.private.invalid".to_owned(), 3389),
            Err(SessionError::InvalidTarget)
        ));
        assert!(harness.manager.views().is_empty());
        assert!(server.events().is_empty());
    }
    server.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn direct_tcpip_abandoned_handoff_and_rejected_key_never_reconnect() {
    let harness = Harness::new();
    let (server, gateway) = gateway(&harness, &random_secret("gateway"), true).await;
    let target = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = target.local_addr().unwrap().port();
    let (mut first, pending) = open(&harness, &gateway, "localhost", port);
    let saved = first.accept_key().await;
    first.state(SessionState::Connected).await;
    let (mut peer, _) = timeout(WAIT, target.accept()).await.unwrap().unwrap();
    // The channel is ready but the worker never started. Drop on a thread
    // with no Tokio context, just as on failure to spawn the worker.
    std::thread::spawn(move || drop(pending)).join().unwrap();
    first.state(SessionState::Closed).await;
    assert_eq!(
        timeout(WAIT, peer.read(&mut [0])).await.unwrap().unwrap(),
        0
    );

    server.rotate_host_key().await.unwrap();
    let (mut second, pending) = open(&harness, &gateway, "localhost", port);
    let (id, _) = second.prompt("host_key_changed").await;
    second.reply(id, PromptReply::HostKey(HostKeyChoice::Cancel));
    let error = timeout(WAIT, pending).await.unwrap().unwrap_err();
    assert_eq!(error, SessionError::Ssh(FailureKind::HostKeyRejected));
    assert_eq!(
        harness.core.known_hosts_list().unwrap()[0].fingerprint,
        saved
    );
    assert_eq!(direct_requests(&server).len(), 1);
    assert!(harness.manager.views().is_empty());
    server.shutdown().await;
}
