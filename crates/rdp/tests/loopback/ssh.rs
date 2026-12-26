//! A separate SSH server and login on loopback. Only its ephemeral key is accepted.
use std::sync::Arc;
use std::time::Duration;

use shellpp_ssh::{
    AuthPlan, BoxFuture, ConnectSpec, ConnectStep, Connection, HostKeyDecision, HostKeyInfo,
    Interaction, Prompt, PromptAnswer,
};
use shellpp_test_sshd::{ServerConfig, TestServer, UserConfig};

struct Verify(String);

impl Interaction for Verify {
    fn step(&self, _: ConnectStep) {}
    fn verify_host_key<'a>(&'a self, key: &'a HostKeyInfo) -> BoxFuture<'a, HostKeyDecision> {
        Box::pin(async move {
            if key.fingerprint == self.0 {
                HostKeyDecision::Accept
            } else {
                HostKeyDecision::Reject
            }
        })
    }

    fn prompt(&self, _: Prompt) -> BoxFuture<'_, Option<PromptAnswer>> {
        Box::pin(async { None })
    }
}

pub(super) async fn gateway() -> (TestServer, Connection) {
    let password = format!("ssh-{:032x}", rand::random::<u128>());
    let mut config = ServerConfig::new(vec![
        UserConfig::new("ops").with_password(password.clone().into()),
    ]);
    config.forwarding = true;
    let server = TestServer::start(config).await.unwrap();
    let spec = ConnectSpec {
        address: server.addr().ip().to_string(),
        port: server.port(),
        username: Some("ops".into()),
        auth: AuthPlan {
            password: Some(password.into()),
            ..AuthPlan::default()
        },
        agent: None,
        keepalive: None,
        connect_timeout: Duration::from_secs(5),
        preferred_host_key_types: Vec::new(),
        allow_legacy_algorithms: false,
        jump_hosts: Vec::new(),
        proxy: None,
        forward_agent: None,
    };
    let login = shellpp_ssh::connect(spec, Arc::new(Verify(server.host_key_fingerprint())))
        .await
        .unwrap();
    (server, login)
}
