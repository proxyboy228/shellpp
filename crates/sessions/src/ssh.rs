//! The task of one SSH session (UI 4.6, 4.8, 10.2; docs/architecture.md,
//! section 4.2): connection attempts with steps, the host key decision
//! against known hosts, prompts, saving prompted secrets, the running shell,
//! OS detection, the connection log, the end of the shell and the reconnect
//! loop.
//!
//! ```text
//! attempt -> connected -> exit 0 -> closed
//!                      -> exit n / signal -> ended  --Reconnect--> attempt (Retry)
//!                      -> drop -> dropped -> (autoreconnect) wait 1, 2, 4 ... 60 s -> attempt (Auto)
//! attempt (First/Retry) fails -> failed --Retry--> attempt (Retry)
//! attempt (Auto) fails -> dropped -> next delay (transport failures only;
//!                         any other failure stops the automatic attempts)
//! ```

use super::SshStage;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use secrecy::SecretString;
use shellpp_core::os_detect::{EXEC_TIMEOUT_SECS, MAX_OUTPUT_BYTES};
use shellpp_core::service::dto::{HostOs, OsSource, RecordRef, SessionTarget};
use shellpp_core::service::host_api::{
    ConnectionEndReason, ConnectionLogStart, HostKeyCheck, HostKeyStatus, SessionConfig,
    StartupSnippet,
};
use shellpp_ssh::sk::Authenticator;
use shellpp_ssh::{
    AuthPlan, Backoff, BoxFuture, ConnectSpec, ConnectStep as SshStep, FailureKind, FailurePlace,
    HostKeyDecision, HostKeyInfo as SshKey, Interaction, JumpHost, KeyCredential, Prompt,
    PromptAnswer, ProxyKind, ProxySpec, ShellRequest, SshError,
};
use tokio::sync::{mpsc, oneshot, watch};

use super::backend::{self, SessionSettings};
use super::charset::{self, InputEncoder, OutputDecoder};
use super::keys;
use super::transport::{AuthResult, RemoteConnection, TermEnd, TermParts, closed_while_deciding};
use super::types::{
    ConnectStep, ErrorPlace, HostKeyChoice, HostKeyInfo, PromptKind, PromptReply, ReconnectView,
    SaveOption, SessionError, SessionState,
};
use super::{
    CLOSE_TIMEOUT, CONNECT_TIMEOUT, Control, KeptCredentials, PumpEnd, Session, SessionMut, Shared,
    ask, core_error, pump,
};

/// How long an attempt the core refused as locked waits for the app's lock
/// state to follow (the core locks first, the sessions hear of it after),
/// so the attempt then waits for unlock instead of running again at once.
const LOCK_FOLLOW_TIMEOUT: Duration = Duration::from_secs(1);

/// Why an attempt runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AttemptKind {
    /// Right after opening.
    First,
    /// Retry (failed) or Reconnect (ended): a failure shows `Failed`.
    Retry,
    /// An automatic reconnect attempt of a dropped session.
    Auto,
    /// "Reconnect" on a dropped session: a failure restarts the backoff.
    Manual,
}

impl AttemptKind {
    fn is_reconnect(self) -> bool {
        matches!(self, Self::Auto | Self::Manual)
    }

    /// Only user-initiated logins can run commands or ask for snippet values.
    fn startup(self, snippet: Option<&StartupSnippet>) -> Option<&StartupSnippet> {
        snippet.filter(|_| self != Self::Auto)
    }
}

/// What the task does next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Next {
    Attempt(AttemptKind),
    /// Ended, failed or dropped without automatic attempts: wait for a command.
    Idle,
    /// Dropped: schedule the next automatic attempt.
    Schedule,
    /// An automatic attempt was aborted by a lock: run it again at unlock.
    Resume,
    Exit,
}

enum Outcome {
    Connected(Established),
    Failed {
        error: SessionError,
        host_key: Option<HostKeyInfo>,
        retry_once: bool,
        /// Where on the route it failed, when not on the host itself.
        place: Option<ErrorPlace>,
    },
    Cancelled,
    Closed,
    Locked,
}

/// What a session opens once logged in.
#[derive(Clone)]
pub(crate) enum Purpose {
    /// A shell in a PTY (a terminal tab).
    /// A desktop workspace keeps its approval through transparent retries.
    ReviewedShell(Arc<dyn Fn(&SessionConfig) -> bool + Send + Sync>),
    /// A named tmux PTY has its own program. Never inject the host's
    /// startup snippet into the attached session.
    Tmux(
        Arc<dyn Fn(&SessionConfig) -> bool + Send + Sync>,
        shellpp_ssh::TmuxSession,
    ),
    /// An interactive shell opened from a workspace on mobile. Never issue
    /// an OS probe or inject a startup snippet, even after a manual retry.
    ShellWithoutScripts(Arc<dyn Fn(&SessionConfig) -> bool + Send + Sync>),
    /// The `sftp` subsystem (the SFTP tab, stage 4): no shell, no OS
    /// detection, no startup snippet.
    Sftp,
    /// One application stream, with a single consumer and no retries.
    Direct {
        gateway: super::DirectGateway,
        host: String,
        port: u16,
        ready: mpsc::Sender<shellpp_ssh::DirectChannel>,
    },
}

impl Purpose {
    fn login_script<T: Clone>(&self, script: Option<&T>) -> Option<T> {
        script
            .filter(|_| matches!(self, Self::ReviewedShell(_)))
            .cloned()
    }

    /// Validate the same resolved settings that the SSH task will use.
    pub(crate) fn check_target(&self, config: &SessionConfig) -> Result<(), SessionError> {
        let accepted = match self {
            Self::ShellWithoutScripts(accept)
            | Self::ReviewedShell(accept)
            | Self::Tmux(accept, _) => accept(config),
            Self::Direct { gateway, .. } => {
                config.host == Some(gateway.id)
                    && config.address == gateway.address
                    && config.port == gateway.port
            }
            Self::Sftp => true,
        };
        if !accepted {
            return Err(SessionError::InvalidTarget);
        }
        super::check_route(config)
    }
}

/// The channel a session opened.
enum Channel {
    Shell(TermParts),
    Sftp(Arc<shellpp_ssh::Sftp>),
    Direct(Box<shellpp_ssh::DirectChannel>),
}

/// How often a connected SFTP session checks that its connection lives.
const SFTP_LIVENESS: Duration = Duration::from_millis(500);

struct Established {
    connection: Arc<dyn RemoteConnection>,
    channel: Channel,
    username: String,
    /// The size the shell was opened with.
    size: (u16, u16),
}

/// What the task remembers about the connection being established.
#[derive(Clone)]
struct ConnInfo {
    host: Option<RecordRef>,
    title: String,
    address: String,
    port: u16,
    encoding: &'static encoding_rs::Encoding,
    os_detection_script: Option<String>,
    /// Runs as typed input right after login (UI 3.1).
    startup_snippet: Option<StartupSnippet>,
}

/// Where prompted secrets may be saved, and the server they are kept for.
#[derive(Clone)]
struct SaveTargets {
    host: Option<RecordRef>,
    can_save_password: bool,
    key: Option<(RecordRef, bool)>,
    username_missing: bool,
    address: String,
    port: u16,
}

struct ShellSetup {
    /// A shell, or SFTP (then the rest is not used).
    purpose: Purpose,
    term: String,
    env: Vec<(String, SecretString)>,
    agent_forwarding: bool,
}

pub(crate) struct SshTask {
    shared: Arc<Shared>,
    session: Arc<Session>,
    ctrl: mpsc::UnboundedReceiver<Control>,
    target: SessionTarget,
    config: Option<SessionConfig>,
    settings: SessionSettings,
    backoff: Backoff,
    os_checked: bool,
    unlocked: watch::Receiver<bool>,
    /// The error of the last drop, shown while automatic attempts are stopped.
    last_drop: SessionError,
    /// The connection being established (between `connect_once` and `connected`).
    info: Option<ConnInfo>,
    /// A shell ran in this session before: the next one starts with a
    /// terminal mode reset.
    reconnected: bool,
    /// The message about refused environment variables was shown.
    env_noticed: bool,
    purpose: Purpose,
}

impl SshTask {
    pub(crate) fn new(
        shared: Arc<Shared>,
        session: Arc<Session>,
        ctrl: mpsc::UnboundedReceiver<Control>,
        target: SessionTarget,
        config: SessionConfig,
        settings: SessionSettings,
        purpose: Purpose,
    ) -> Self {
        let unlocked = shared.unlocked();
        Self {
            shared,
            session,
            ctrl,
            target,
            config: Some(config),
            settings,
            backoff: Backoff::new(),
            os_checked: false,
            unlocked,
            last_drop: SessionError::ClosedByServer,
            info: None,
            reconnected: false,
            env_noticed: false,
            purpose,
        }
    }

    pub(crate) async fn run(mut self) {
        let mut next = Next::Attempt(AttemptKind::First);
        loop {
            next = match next {
                Next::Attempt(kind) => self.attempt(kind).await,
                // A failed one-shot transport must wake its waiting consumer.
                Next::Idle if matches!(self.purpose, Purpose::Direct { .. }) => break,
                Next::Idle => self.idle().await,
                Next::Schedule => {
                    let delay = self.backoff.next_delay();
                    let attempt = self.backoff.attempt();
                    self.wait_for_attempt(attempt, Some(delay)).await
                }
                Next::Resume => {
                    let attempt = self.backoff.attempt().max(1);
                    self.wait_for_attempt(attempt, None).await
                }
                Next::Exit => break,
            };
        }
        tracing::debug!(session = self.session.id, "session task ended");
    }

    fn update(&self, change: impl FnOnce(&mut SessionMut)) {
        self.session.update(change);
    }

    async fn attempt(&mut self, kind: AttemptKind) -> Next {
        let started = Instant::now();
        let reconnect = kind.is_reconnect().then(|| ReconnectView {
            attempt: self.backoff.attempt().max(1),
            next_at: None,
            waiting_for_unlock: false,
            in_progress: true,
        });
        self.update(|st| {
            st.timings.begin(started);
            let view = &mut st.view;
            view.state = SessionState::Connecting;
            view.step = Some(ConnectStep::Resolving);
            view.error = None;
            view.host_key = None;
            view.exit_status = None;
            view.exit_signal = None;
            view.prompt = None;
            // A startup snippet waits for the values of its own login only.
            view.startup_ask = None;
            view.reconnect = reconnect;
        });
        tracing::info!(session = self.session.id, ?kind, "connection attempt");
        let mut retried = false;
        loop {
            match self.connect_once().await {
                Outcome::Connected(established) => {
                    tracing::info!(
                        session = self.session.id,
                        ms = started.elapsed().as_millis() as u64,
                        "connected"
                    );
                    return self.connected(established, kind).await;
                }
                Outcome::Failed {
                    error,
                    host_key,
                    retry_once,
                    place,
                } => {
                    if retry_once && !retried {
                        retried = true;
                        tracing::info!(
                            session = self.session.id,
                            "closed during the host key decision; retrying once"
                        );
                        continue;
                    }
                    tracing::info!(session = self.session.id, ?error, "attempt failed");
                    return self.failed(kind, error, host_key, place).await;
                }
                Outcome::Cancelled => return self.stopped(kind, SessionError::Cancelled),
                Outcome::Closed => return Next::Exit,
                Outcome::Locked => {
                    tracing::info!(session = self.session.id, "attempt aborted by lock");
                    return if kind.is_reconnect() {
                        Next::Resume
                    } else {
                        self.stopped(kind, SessionError::Locked)
                    };
                }
            }
        }
    }

    /// One connection: settings, keys, agent, TCP, host key, authentication, shell.
    async fn connect_once(&mut self) -> Outcome {
        let config = match self.config.take() {
            Some(config) => config,
            None => match self.resolve_config().await {
                Ok(config) => config,
                // The app locked after the countdown fired but before the
                // settings were read: like an attempt the lock aborted.
                Err(SessionError::Locked) => return self.locked().await,
                Err(error) => {
                    let place = (error == SessionError::RouteInvalid)
                        .then_some(ErrorPlace::Chain { index: None });
                    return Outcome::Failed {
                        error,
                        host_key: None,
                        retry_once: false,
                        place,
                    };
                }
            },
        };
        let kept = self.session.lock().kept.clone();
        // `resolve_config` dropped values kept for another server; still
        // check, so a typed secret never goes anywhere else.
        let kept = if kept.usable_for(&config.address, config.port, config.username.as_deref()) {
            kept
        } else {
            KeptCredentials::default()
        };
        let username = config.username.clone().or(kept.username.clone());
        let info = ConnInfo {
            host: config.host,
            title: config.title.clone(),
            address: config.address.clone(),
            port: config.port,
            encoding: charset::encoding_for(&config.charset),
            os_detection_script: self
                .purpose
                .login_script(config.os_detection_script.as_ref()),
            startup_snippet: self.purpose.login_script(config.startup_snippet.as_ref()),
        };
        let saves = SaveTargets {
            host: config.host,
            can_save_password: config.can_save_password && config.host.is_some(),
            key: config
                .key
                .as_ref()
                .map(|key| (key.key, key.can_save_passphrase)),
            username_missing: config.username.is_none(),
            address: config.address.clone(),
            port: config.port,
        };
        let kept_passphrase = kept
            .passphrase
            .clone()
            .filter(|_| kept.passphrase_key == config.key.as_ref().map(|key| key.key));
        let spec = ConnectSpec {
            address: config.address.clone(),
            port: config.port,
            username,
            auth: AuthPlan {
                key: config.key.as_ref().map(|key| KeyCredential {
                    label: key.label.clone(),
                    private_key: key.private_key.clone(),
                    passphrase: key.passphrase.clone().or(kept_passphrase.clone()),
                }),
                use_agent: false,
                password: config.password.clone().or(kept.password.clone()),
                keyboard_interactive: true,
                can_save_password: saves.can_save_password,
                can_save_passphrase: saves.key.is_some_and(|(_, can_save)| can_save),
                file_keys: Vec::new(),
                // Security keys sign through the system (D143).
                authenticator: (self.shared.authenticator)(),
            },
            agent: None,
            keepalive: (config.keepalive_s > 0)
                .then(|| Duration::from_secs(u64::from(config.keepalive_s))),
            connect_timeout: CONNECT_TIMEOUT,
            preferred_host_key_types: config.known_key_types.clone(),
            allow_legacy_algorithms: config.allow_legacy_algorithms,
            jump_hosts: Vec::new(),
            forward_agent: None,
            proxy: config.proxy.as_ref().map(|proxy| ProxySpec {
                kind: match proxy.kind {
                    shellpp_core::service::host_api::ProxyType::Http => ProxyKind::Http,
                    shellpp_core::service::host_api::ProxyType::Socks5 => ProxyKind::Socks5,
                },
                address: proxy.address.clone(),
                port: proxy.port,
                username: proxy.username.clone(),
                password: proxy.password.clone(),
            }),
        };
        // The jump hosts (stage 5): each with its own settings and its own
        // interaction (its host key is checked against its own address).
        let hops: Vec<(JumpHost, Arc<SessionInteraction>, String)> = config
            .jump_hosts
            .iter()
            .map(|hop| {
                let interaction = Arc::new(SessionInteraction::new(
                    self.shared.clone(),
                    self.session.clone(),
                    hop.address.clone(),
                    hop.port,
                ));
                let jump = JumpHost {
                    spec: hop_spec(hop, self.shared.authenticator),
                    interaction: interaction.clone(),
                };
                (jump, interaction, hop.title.clone())
            })
            .collect();
        let mut spec = spec;
        spec.jump_hosts = hops.iter().map(|(jump, _, _)| jump.clone()).collect();
        // Agent forwarding (stage 5, D60): the built-in agent with the
        // Keychain's keys, the system agent's too when the host says so.
        // SFTP and direct TCP open no shell to forward to.
        if config.agent_forwarding
            && !matches!(self.purpose, Purpose::Sftp | Purpose::Direct { .. })
        {
            spec.forward_agent = Some(
                built_in_agent(
                    &self.shared,
                    &self.session,
                    config.agent_forward_system,
                    config.agent_confirm,
                )
                .await,
            );
        }
        let shell = ShellSetup {
            purpose: match self.purpose.clone() {
                Purpose::Tmux(check, session) if self.reconnected => {
                    Purpose::Tmux(check, session.reattach())
                }
                other => other,
            },
            term: config.term.clone(),
            env: config.env.clone(),
            agent_forwarding: config.agent_forwarding,
        };
        drop(config);

        let interaction = Arc::new(SessionInteraction::new(
            self.shared.clone(),
            self.session.clone(),
            info.address.clone(),
            info.port,
        ));
        let establish = establish(
            self.shared.clone(),
            self.session.clone(),
            spec,
            interaction.clone(),
            saves,
            shell,
            kept.file_passphrase.clone(),
        );
        tokio::pin!(establish);
        // Biased: a lock cancels the pending prompt after it flips the lock
        // state, so an attempt that fails because of that cancel is seen as
        // aborted by the lock, not as cancelled by the user.
        let result = loop {
            tokio::select! {
                biased;
                control = self.ctrl.recv() => match control {
                    Some(Control::Reconnect) => {}
                    Some(Control::Cancel) => return Outcome::Cancelled,
                    Some(Control::Close) | None => return Outcome::Closed,
                },
                () = wait_locked(&mut self.unlocked) => break None,
                result = &mut establish => break Some(result),
            }
        };
        let Some(result) = result else {
            return Outcome::Locked;
        };
        // The lock can arrive while select is polling establish, after it
        // has already polled the lock watcher in this iteration.
        if !*self.unlocked.borrow() {
            return Outcome::Locked;
        }
        match result {
            Ok(established) => {
                self.info = Some(info);
                Outcome::Connected(established)
            }
            Err(error) => {
                let count = hops.len();
                let place = match error.place {
                    FailurePlace::Target => None,
                    FailurePlace::Proxy => Some(ErrorPlace::Proxy),
                    FailurePlace::JumpHost(index) => Some(ErrorPlace::JumpHost {
                        index,
                        count,
                        title: hops
                            .get(index)
                            .map(|(_, _, title)| title.clone())
                            .unwrap_or_default(),
                    }),
                };
                // The interaction of the place that failed (a revoked key, a
                // core failure during its decision).
                let failed_interaction = match error.place {
                    FailurePlace::JumpHost(index) => hops
                        .get(index)
                        .map(|(_, interaction, _)| interaction.clone())
                        .unwrap_or_else(|| interaction.clone()),
                    _ => interaction.clone(),
                };
                if let Some(key) = failed_interaction.take_revoked() {
                    return Outcome::Failed {
                        error: SessionError::HostKeyRevoked,
                        host_key: Some(key),
                        retry_once: false,
                        place,
                    };
                }
                if let Some(failure) = failed_interaction.take_failure() {
                    if failure == SessionError::Locked {
                        // The core locked during the attempt (a known host
                        // check, a save) before the lock state reached it.
                        return self.locked().await;
                    }
                    return Outcome::Failed {
                        error: failure,
                        host_key: None,
                        retry_once: false,
                        place,
                    };
                }
                Outcome::Failed {
                    error: SessionError::from_failure(error.kind),
                    host_key: None,
                    retry_once: !matches!(self.purpose, Purpose::Direct { .. })
                        && failed_interaction.decided()
                        && closed_while_deciding(error.kind),
                    place,
                }
            }
        }
    }

    /// The outcome of an attempt the core refused because it is locked:
    /// [`Outcome::Locked`] (a reconnect attempt waits for unlock, a first
    /// attempt fails with the lock), once the app's lock state followed.
    async fn locked(&mut self) -> Outcome {
        let _ = tokio::time::timeout(LOCK_FOLLOW_TIMEOUT, wait_locked(&mut self.unlocked)).await;
        Outcome::Locked
    }

    /// Settings of a later attempt (the host may have changed since).
    async fn resolve_config(&mut self) -> Result<SessionConfig, SessionError> {
        let target = self.target.clone();
        let config = match self
            .shared
            .blocking(move |core| core.session_config(&target))
            .await
        {
            Some(Ok(config)) => config,
            Some(Err(error)) => return Err(core_error(&error)),
            None => return Err(SessionError::Internal),
        };
        self.purpose.check_target(&config)?;
        let encoding = charset::encoding_for(&config.charset);
        let session_id = self.session.id;
        let default_theme = self.settings.default_theme.clone();
        self.update(|st| {
            st.encoder = InputEncoder::new(encoding);
            if !st
                .kept
                .usable_for(&config.address, config.port, config.username.as_deref())
            {
                // The host now points to another server or user: what was
                // typed for the previous one is not sent there.
                st.kept = KeptCredentials::default();
                tracing::info!(
                    session = session_id,
                    "kept credentials dropped: the host changed"
                );
            }
            let username = config.username.clone().or(st.kept.username.clone());
            let view = &mut st.view;
            view.title = config.title.clone();
            view.host = config.host;
            view.address = Some(config.address.clone());
            view.port = Some(config.port);
            view.username = username;
            view.theme = backend::theme_slug(&config.terminal_theme).unwrap_or(default_theme);
            view.backspace = config.backspace;
            if config.os.is_some() {
                view.os = config.os.clone();
            }
        });
        Ok(config)
    }

    async fn connected(&mut self, established: Established, kind: AttemptKind) -> Next {
        let Established {
            connection,
            channel,
            username,
            size,
        } = established;
        let Some(info) = self.info.take() else {
            return Next::Exit;
        };
        self.backoff.reset();
        let parts = match channel {
            Channel::Shell(parts) => parts,
            Channel::Sftp(sftp) => {
                return self.connected_sftp(connection, sftp, username, info).await;
            }
            Channel::Direct(stream) => {
                return self
                    .connected_direct(connection, *stream, username, info)
                    .await;
            }
        };
        if self.reconnected {
            // The terminal still shows the previous shell's screen and modes.
            super::reset_terminal_modes(&self.session).await;
        }
        self.reconnected = true;
        let mut input = None;
        self.update(|st| {
            input = Some(super::open_input(st, size));
            st.remote = Some(Arc::downgrade(&connection));
            st.connected_count = st.connected_count.saturating_add(1);
            let view = &mut st.view;
            view.state = SessionState::Connected;
            view.step = None;
            view.prompt = None;
            view.error = None;
            view.host_key = None;
            view.exit_status = None;
            view.exit_signal = None;
            view.reconnect = None;
            view.username = Some(username.clone());
            // Counted as recorded until the session decides, below (D223).
            view.records_output = true;
        });

        // Connection log (lead decision 10): host, user, start, end, device.
        let entry = ConnectionLogStart {
            host: info.host,
            host_label: info.host.map(|_| info.title.clone()),
            address: info.address.clone(),
            port: info.port,
            username: Some(username),
            os: self.session.view().os,
        };
        let log_id = self
            .shared
            .blocking(move |core| core.connection_log_start(entry))
            .await
            .and_then(|result| match result {
                Ok(log_id) => Some(log_id),
                Err(error) => {
                    tracing::warn!(code = error.code(), "connection log not written");
                    None
                }
            });
        {
            let mut st = self.session.lock();
            if st.closed {
                drop(st);
                self.shared
                    .end_log(log_id, ConnectionEndReason::Closed, None);
            } else {
                st.log_id = log_id;
            }
        }
        // Its recording, when output is recorded (UI 12.6, 3.1; D75).
        let recording = match log_id {
            Some(log_id) => {
                let (host, dims) = (info.host, size);
                self.shared
                    .blocking(move |core| core.recording_for(host, log_id, dims))
                    .await
                    .flatten()
            }
            None => None,
        };
        let recorded = recording.is_some();
        self.update(|st| st.view.records_output = recorded);

        // Forwarding rules of this host that start when it connects
        // (data-model 11; personal vault only).
        if let Some(host) = info.host {
            let shared = self.shared.clone();
            drop(self.shared.rt.spawn(async move {
                shared
                    .forwarding
                    .autostart(&shared, |rule| {
                        rule.host_id == host.record_id
                            && rule.record.vault_id == host.vault_id
                            && rule.autostart_on_connect
                    })
                    .await;
            }));
        }

        // OS detection after the first successful connection (UI 12.4).
        if !self.os_checked {
            self.os_checked = true;
            if self.settings.os_detection_enabled {
                drop(self.shared.rt.spawn(detect_os(
                    self.shared.clone(),
                    self.session.clone(),
                    connection.clone(),
                    info.host,
                    info.os_detection_script.clone(),
                )));
            }
        }

        // Injected input stays out of history. A snippet with variables
        // asks for their values through the pane first (stage 5).
        if let Some(snippet) = kind.startup(info.startup_snippet.as_ref()) {
            if snippet.variables.is_empty() {
                if let Some(terminal) = self.session.terminal() {
                    terminal.inject(super::strings::startup_input(&snippet.script));
                }
            } else {
                let ask = super::StartupAsk {
                    login: self.session.lock().view.login,
                    script: snippet.script.clone(),
                    variables: snippet.variables.clone(),
                };
                tracing::info!(
                    session = self.session.id,
                    "startup snippet waits for its values"
                );
                self.update(|st| st.view.startup_ask = Some(ask));
            }
        }
        // Refused environment variables: one message per session (stage 5),
        // in the terminal before the server's output.
        let parts = if !self.env_noticed && !parts.refused_env.is_empty() {
            self.env_noticed = true;
            let notice = super::strings::env_refused_notice(&parts.refused_env);
            parts.with_notice(notice.into_bytes())
        } else {
            parts
        };
        let decoder = OutputDecoder::new(info.encoding);
        // `None` only when the session was closed meanwhile (no update ran).
        let input = input.unwrap_or_else(super::InputReceiver::closed);
        let end = pump(
            &self.shared,
            &self.session,
            &mut self.ctrl,
            parts,
            decoder,
            input,
            recording,
        )
        .await;
        let log_id = {
            let mut st = self.session.lock();
            st.view.records_output = false;
            st.log_id.take()
        };
        drop(self.shared.rt.spawn(async move {
            let _ = tokio::time::timeout(CLOSE_TIMEOUT, connection.disconnect()).await;
        }));
        tracing::info!(
            session = self.session.id,
            end = end_name(&end),
            "shell ended"
        );
        match end {
            PumpEnd::Closed => {
                self.shared
                    .end_log(log_id, ConnectionEndReason::Closed, None);
                Next::Exit
            }
            PumpEnd::Ended(TermEnd::ExitStatus(0)) => {
                self.shared
                    .end_log(log_id, ConnectionEndReason::Closed, Some(0));
                let late = self.shared.close_session(&self.session);
                self.shared
                    .end_log(late, ConnectionEndReason::Closed, Some(0));
                Next::Exit
            }
            PumpEnd::Ended(TermEnd::ExitStatus(status)) => {
                self.ended(log_id, status, None);
                Next::Idle
            }
            PumpEnd::Ended(TermEnd::ExitSignal(signal)) => {
                self.ended(log_id, 255, Some(signal));
                Next::Idle
            }
            PumpEnd::Ended(TermEnd::ExitUnknown) => {
                self.ended(log_id, 255, None);
                Next::Idle
            }
            PumpEnd::Ended(TermEnd::Dropped(kind)) => {
                self.shared
                    .end_log(log_id, ConnectionEndReason::Dropped, None);
                self.dropped(kind).await
            }
        }
    }

    /// The caller owns the byte stream. Keep this dedicated SSH transport
    /// alive until its owner closes, cancels, locks or drops the stream.
    async fn connected_direct(
        &mut self,
        connection: Arc<dyn RemoteConnection>,
        stream: shellpp_ssh::DirectChannel,
        username: String,
        info: ConnInfo,
    ) -> Next {
        let Purpose::Direct { ready, .. } = &self.purpose else {
            return Next::Exit;
        };
        let entry = ConnectionLogStart {
            host: info.host,
            host_label: info.host.map(|_| info.title),
            address: info.address,
            port: info.port,
            username: Some(username.clone()),
            os: self.session.view().os,
        };
        let mut log_id = self
            .shared
            .blocking(move |core| core.connection_log_start(entry))
            .await
            .and_then(Result::ok);
        self.update(|st| {
            st.log_id = log_id.take();
            st.view.login += 1;
            st.view.state = SessionState::Connected;
            st.view.step = None;
            st.view.prompt = None;
            st.view.username = Some(username);
        });
        // A close racing the log write can prevent the update above.
        self.shared
            .end_log(log_id, ConnectionEndReason::Closed, None);
        if self.shared.is_unlocked()
            && !self.session.lock().closed
            && ready.try_send(stream).is_ok()
        {
            let _ = self.ctrl.recv().await;
        }
        let log_id = self.shared.close_session(&self.session);
        self.shared
            .end_log(log_id, ConnectionEndReason::Closed, None);
        let _ = tokio::time::timeout(CLOSE_TIMEOUT, connection.disconnect()).await;
        Next::Exit
    }

    /// An SFTP session is connected: its channel is handed out until the
    /// session is closed or the connection drops (no automatic reconnect:
    /// the panel shows the reason with Reconnect).
    async fn connected_sftp(
        &mut self,
        connection: Arc<dyn RemoteConnection>,
        sftp: Arc<shellpp_ssh::Sftp>,
        username: String,
        info: ConnInfo,
    ) -> Next {
        self.update(|st| {
            // SFTP has no terminal input pump to advance the login.
            st.view.login += 1;
            st.sftp = Some(sftp.clone());
            st.remote = Some(Arc::downgrade(&connection));
            st.connected_count = st.connected_count.saturating_add(1);
            let view = &mut st.view;
            view.state = SessionState::Connected;
            view.step = None;
            view.prompt = None;
            view.error = None;
            view.host_key = None;
            view.reconnect = None;
            view.username = Some(username.clone());
        });
        let entry = ConnectionLogStart {
            host: info.host,
            host_label: info.host.map(|_| info.title.clone()),
            address: info.address.clone(),
            port: info.port,
            username: Some(username),
            os: self.session.view().os,
        };
        let log_id = self
            .shared
            .blocking(move |core| core.connection_log_start(entry))
            .await
            .and_then(Result::ok);
        self.session.lock().log_id = log_id;
        let closed = loop {
            tokio::select! {
                control = self.ctrl.recv() => match control {
                    Some(Control::Close) | None => break true,
                    // Nothing to cancel or reconnect while connected.
                    Some(Control::Cancel | Control::Reconnect) => {}
                },
                () = tokio::time::sleep(SFTP_LIVENESS) => {
                    if sftp.is_closed() {
                        break false;
                    }
                }
            }
        };
        let log_id = {
            let mut st = self.session.lock();
            st.sftp = None;
            st.log_id.take()
        };
        drop(self.shared.rt.spawn(async move {
            sftp.close().await;
            let _ = tokio::time::timeout(CLOSE_TIMEOUT, connection.disconnect()).await;
        }));
        tracing::info!(session = self.session.id, closed, "sftp ended");
        if closed {
            self.shared
                .end_log(log_id, ConnectionEndReason::Closed, None);
            Next::Exit
        } else {
            self.shared
                .end_log(log_id, ConnectionEndReason::Dropped, None);
            self.last_drop = SessionError::from_drop(FailureKind::Disconnected);
            let error = self.last_drop;
            self.update(|st| {
                let view = &mut st.view;
                view.state = SessionState::Dropped;
                view.error = Some(error);
                view.reconnect = None;
            });
            Next::Idle
        }
    }

    fn ended(&self, log_id: Option<uuid::Uuid>, status: u32, signal: Option<String>) {
        self.shared
            .end_log(log_id, ConnectionEndReason::ExitStatus, Some(status));
        self.update(|st| {
            // A question of the shell's time (a forwarded signature) ends
            // with it: dropping its sender refuses it.
            st.prompt = None;
            let view = &mut st.view;
            view.state = SessionState::Ended;
            view.exit_status = Some(status);
            view.exit_signal = signal;
            view.error = None;
            view.reconnect = None;
            view.prompt = None;
            view.startup_ask = None;
        });
    }

    /// The shell dropped (UI 4.6): transport error, keepalive timeout or a
    /// close without exit status.
    async fn dropped(&mut self, kind: FailureKind) -> Next {
        self.last_drop = SessionError::from_drop(kind);
        let error = self.last_drop;
        self.update(|st| {
            st.prompt = None;
            let view = &mut st.view;
            view.state = SessionState::Dropped;
            view.error = Some(error);
            view.reconnect = None;
            view.prompt = None;
            view.startup_ask = None;
        });
        if Self::autoreconnect(&self.shared).await {
            Next::Schedule
        } else {
            Next::Idle
        }
    }

    /// Whether automatic attempts run: the session layer schedules them
    /// and the `terminal.autoreconnect` setting is on.
    async fn autoreconnect(shared: &Shared) -> bool {
        shared.auto_reconnect
            && shared
                .blocking(|core| {
                    core.settings()
                        .is_ok_and(|values| SessionSettings::from_values(&values).autoreconnect)
                })
                .await
                .unwrap_or(false)
    }

    async fn failed(
        &mut self,
        kind: AttemptKind,
        error: SessionError,
        host_key: Option<HostKeyInfo>,
        place: Option<ErrorPlace>,
    ) -> Next {
        let revoked = error == SessionError::HostKeyRevoked;
        if !kind.is_reconnect() || revoked {
            self.update(|st| {
                let view = &mut st.view;
                view.state = SessionState::Failed;
                view.step = None;
                view.prompt = None;
                view.error = Some(error);
                view.host_key = host_key;
                view.error_place = place;
                view.reconnect = None;
            });
            return Next::Idle;
        }
        if stopped_by_user(error) {
            return self.stopped(kind, error);
        }
        self.last_drop = error;
        self.update(|st| {
            let view = &mut st.view;
            view.state = SessionState::Dropped;
            view.step = None;
            view.prompt = None;
            view.error = Some(error);
            view.reconnect = None;
        });
        if !error.is_transport() {
            // Wrong or unusable credentials, a refused channel, a host that
            // is gone: trying again every minute changes nothing (and trips
            // intrusion detection on the server). Automatic attempts stop
            // with this error; Reconnect stays available.
            tracing::info!(
                session = self.session.id,
                ?error,
                "automatic attempts stopped"
            );
            return Next::Idle;
        }
        if kind == AttemptKind::Manual {
            self.backoff.reset();
        }
        if Self::autoreconnect(&self.shared).await {
            Next::Schedule
        } else {
            Next::Idle
        }
    }

    /// The attempt was cancelled (Cancel, a cancelled prompt or dialog, a lock).
    fn stopped(&mut self, kind: AttemptKind, error: SessionError) -> Next {
        if kind.is_reconnect() {
            // Automatic attempts stop; the drop reason stays visible.
            let last = self.last_drop;
            self.update(|st| {
                let view = &mut st.view;
                view.state = SessionState::Dropped;
                view.step = None;
                view.prompt = None;
                view.error = Some(last);
                view.reconnect = None;
            });
        } else {
            self.update(|st| {
                let view = &mut st.view;
                view.state = SessionState::Failed;
                view.step = None;
                view.prompt = None;
                view.error = Some(error);
                view.reconnect = None;
            });
        }
        Next::Idle
    }

    async fn idle(&mut self) -> Next {
        loop {
            match self.ctrl.recv().await {
                Some(Control::Reconnect) => {
                    let state = self.session.view().state;
                    return Next::Attempt(if state == SessionState::Dropped {
                        AttemptKind::Manual
                    } else {
                        AttemptKind::Retry
                    });
                }
                Some(Control::Cancel) => {}
                Some(Control::Close) | None => return Next::Exit,
            }
        }
    }

    /// Waits for automatic attempt `attempt`: `delay` (countdown) while
    /// unlocked; while locked until unlock, then at once.
    async fn wait_for_attempt(&mut self, attempt: u32, delay: Option<Duration>) -> Next {
        let locked = !*self.unlocked.borrow();
        let countdown = delay.filter(|_| !locked);
        let (wake, expedited) = oneshot::channel();
        if locked || countdown.is_some() {
            self.update(|st| {
                st.expedite = countdown.map(|_| wake);
                st.view.state = SessionState::Dropped;
                st.view.step = None;
                st.view.prompt = None;
                st.view.error = Some(self.last_drop);
                st.view.reconnect = Some(ReconnectView {
                    attempt,
                    next_at: countdown.map(|delay| Instant::now() + delay),
                    waiting_for_unlock: locked,
                    in_progress: false,
                });
            });
        }
        let next = wait_for_retry(
            &mut self.ctrl,
            &mut self.unlocked,
            countdown,
            expedited,
            Self::autoreconnect(&self.shared),
        )
        .await;
        self.session.lock().expedite = None;
        if next == Next::Idle {
            self.stop_attempts()
        } else {
            next
        }
    }

    fn stop_attempts(&mut self) -> Next {
        tracing::info!(session = self.session.id, "automatic attempts stopped");
        let reason = self.last_drop;
        self.update(|st| {
            st.view.state = SessionState::Dropped;
            st.view.step = None;
            st.view.error = Some(reason);
            st.view.reconnect = None;
        });
        Next::Idle
    }
}

/// A hint only shortens this countdown. User commands and locks take priority,
/// and waking early preserves the attempt number and automatic login policy.
async fn wait_for_retry(
    ctrl: &mut mpsc::UnboundedReceiver<Control>,
    unlocked: &mut watch::Receiver<bool>,
    countdown: Option<Duration>,
    expedited: oneshot::Receiver<()>,
    enabled: impl Future<Output = bool>,
) -> Next {
    let ready = async {
        if let Some(delay) = countdown {
            tokio::select! {
                biased;
                () = wait_locked(unlocked) => return Next::Resume,
                Ok(()) = expedited => {}
                () = tokio::time::sleep(delay) => {}
            }
        } else {
            wait_unlocked(unlocked).await;
        }
        // Settings can change during the countdown or before unlock.
        // Only poll this future when the retry would actually run.
        if !enabled.await {
            Next::Idle
        } else if !*unlocked.borrow() {
            Next::Resume
        } else {
            Next::Attempt(AttemptKind::Auto)
        }
    };
    tokio::select! {
        biased;
        control = ctrl.recv() => match control {
            Some(Control::Cancel) => Next::Idle,
            Some(Control::Reconnect) => Next::Attempt(AttemptKind::Manual),
            Some(Control::Close) | None => Next::Exit,
        },
        next = ready => next,
    }
}

fn end_name(end: &PumpEnd) -> &'static str {
    match end {
        PumpEnd::Closed => "closed",
        PumpEnd::Ended(TermEnd::ExitStatus(0)) => "exit_0",
        PumpEnd::Ended(TermEnd::ExitStatus(_)) => "exit_status",
        PumpEnd::Ended(TermEnd::ExitSignal(_)) => "exit_signal",
        PumpEnd::Ended(TermEnd::ExitUnknown) => "exit_unknown",
        PumpEnd::Ended(TermEnd::Dropped(_)) => "dropped",
    }
}

/// A cancel by the user (prompt or host key dialog) stops automatic attempts.
fn stopped_by_user(error: SessionError) -> bool {
    matches!(
        error,
        SessionError::Cancelled | SessionError::Ssh(FailureKind::HostKeyRejected)
    )
}

/// Resolves when the app is locked.
async fn wait_locked(unlocked: &mut watch::Receiver<bool>) {
    if unlocked.wait_for(|unlocked| !*unlocked).await.is_err() {
        std::future::pending::<()>().await;
    }
}

/// Resolves when the app is unlocked.
async fn wait_unlocked(unlocked: &mut watch::Receiver<bool>) {
    if unlocked.wait_for(|unlocked| *unlocked).await.is_err() {
        std::future::pending::<()>().await;
    }
}

/// The keys of the built-in agent for one connection (D60): the Keychain's
/// keys that open without asking (unencrypted, or with a saved
/// passphrase). A lock wipes them at once and an unlock loads them again;
/// none are offered while the app is locked (docs/security.md, section 8),
/// nor the system agent's unless the user chose so (D194).
struct AgentKeyStore {
    keys: Mutex<Vec<Arc<shellpp_ssh::agent::PrivateKeyArc>>>,
    unlocked: watch::Receiver<bool>,
    /// The system agent's keys stay offered while locked (D194).
    system_while_locked: Arc<std::sync::atomic::AtomicBool>,
    /// Dropped with the store: ends its lock watcher.
    _alive: tokio::sync::oneshot::Sender<()>,
}

impl AgentKeyStore {
    fn wipe(&self) {
        self.keys
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
    }

    fn set(&self, keys: Vec<Arc<shellpp_ssh::agent::PrivateKeyArc>>) {
        *self
            .keys
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = keys;
    }
}

impl shellpp_ssh::AgentKeys for AgentKeyStore {
    fn keys(&self) -> Vec<Arc<shellpp_ssh::agent::PrivateKeyArc>> {
        if !*self.unlocked.borrow() {
            self.wipe();
            return Vec::new();
        }
        self.keys
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// While locked, the system agent's keys only when the user chose so in
    /// Settings > Security (D194).
    fn system_agent_allowed(&self) -> bool {
        *self.unlocked.borrow()
            || self
                .system_while_locked
                .load(std::sync::atomic::Ordering::SeqCst)
    }
}

/// How long a forwarded signature waits for the user's answer.
const SIGNATURE_WAIT: std::time::Duration = std::time::Duration::from_secs(120);

/// "Ask before every signature" (D60): each signature of the forwarded
/// agent waits for the user's answer in the session's tab. No answer (the
/// tab closed, another question open, the app locked) refuses it.
struct AskSignature {
    shared: Arc<Shared>,
    session: std::sync::Weak<Session>,
}

impl shellpp_ssh::ConfirmSignature for AskSignature {
    fn confirm<'a>(&'a self, fingerprint: &'a str) -> BoxFuture<'a, bool> {
        Box::pin(async move {
            let Some(session) = self.session.upgrade() else {
                return false;
            };
            let kind = PromptKind::AgentSignature {
                fingerprint: fingerprint.to_owned(),
            };
            // Never in place of a question already shown (the user would
            // allow a request other than the one read); no answer within
            // two minutes refuses.
            let asked = super::ask_exclusive(&self.shared, &session, kind);
            let reply = tokio::time::timeout(SIGNATURE_WAIT, asked)
                .await
                .ok()
                .flatten();
            let allowed = matches!(reply, Some(PromptReply::Allow));
            tracing::info!(allowed, "forwarded signature answered");
            allowed
        })
    }
}

/// The Keychain's keys that open without asking, decrypted off the
/// runtime's workers (bcrypt-pbkdf).
async fn load_agent_keys(shared: &Arc<Shared>) -> Vec<Arc<shellpp_ssh::agent::PrivateKeyArc>> {
    let stored = shared
        .blocking(|core| core.agent_keys())
        .await
        .and_then(Result::ok)
        .unwrap_or_default();
    shared
        .rt
        .spawn_blocking(move || {
            stored
                .into_iter()
                .filter_map(|key| {
                    use secrecy::ExposeSecret as _;
                    let parsed = shellpp_ssh::agent::PrivateKeyArc::from_openssh(
                        key.private_key.expose_secret().as_bytes(),
                    )
                    .ok()?;
                    let opened = if parsed.is_encrypted() {
                        parsed
                            .decrypt(key.passphrase?.expose_secret().as_bytes())
                            .ok()?
                    } else {
                        parsed
                    };
                    Some(Arc::new(opened))
                })
                .collect()
        })
        .await
        .unwrap_or_default()
}

async fn built_in_agent(
    shared: &Arc<Shared>,
    session: &Arc<Session>,
    system: bool,
    confirm: bool,
) -> shellpp_ssh::ForwardedAgent {
    let (alive, mut dropped) = tokio::sync::oneshot::channel::<()>();
    let store = Arc::new(AgentKeyStore {
        keys: Mutex::new(load_agent_keys(shared).await),
        unlocked: shared.unlocked(),
        system_while_locked: Arc::clone(&shared.system_agent_while_locked),
        _alive: alive,
    });
    // One watcher per store, ending with it: wipe at the lock, load again
    // at the unlock.
    let weak = Arc::downgrade(&store);
    let mut unlocked = shared.unlocked();
    let watcher_shared = Arc::clone(shared);
    drop(shared.rt.spawn(async move {
        loop {
            tokio::select! {
                () = wait_locked(&mut unlocked) => {}
                _ = &mut dropped => return,
            }
            match weak.upgrade() {
                Some(store) => store.wipe(),
                None => return,
            }
            tokio::select! {
                () = wait_unlocked(&mut unlocked) => {}
                _ = &mut dropped => return,
            }
            let keys = load_agent_keys(&watcher_shared).await;
            match weak.upgrade() {
                Some(store) => store.set(keys),
                None => return,
            }
        }
    }));
    shellpp_ssh::ForwardedAgent {
        keys: store,
        system: if system {
            shared.keys.agent.resolve().await
        } else {
            None
        },
        confirm: confirm.then(|| {
            Arc::new(AskSignature {
                shared: Arc::clone(shared),
                session: Arc::downgrade(session),
            }) as Arc<dyn shellpp_ssh::ConfirmSignature>
        }),
    }
}

/// The key files and the agent of one attempt (lead decision 4), with the
/// passphrases remembered for this app session or kept for this session.
pub(crate) async fn add_key_sources(
    shared: &Arc<Shared>,
    spec: &mut ConnectSpec,
    kept_file_passphrase: Option<(String, SecretString)>,
) {
    let agent = shared.keys.agent.resolve().await;
    spec.auth.use_agent = agent.is_some();
    spec.agent = agent;
    let Some(dir) = shared.keys.key_dir.clone() else {
        return;
    };
    let mut files = shared
        .rt
        .spawn_blocking(move || keys::load_key_files(&dir))
        .await
        .unwrap_or_default();
    for file in &mut files {
        file.passphrase = shared.passphrases.get(&file.label).or_else(|| {
            kept_file_passphrase
                .as_ref()
                .filter(|(label, _)| *label == file.label)
                .map(|(_, passphrase)| passphrase.clone())
        });
    }
    spec.auth.file_keys = files;
}

/// Key sources, connect, saving prompted secrets, shell.
async fn establish(
    shared: Arc<Shared>,
    session: Arc<Session>,
    mut spec: ConnectSpec,
    interaction: Arc<SessionInteraction>,
    saves: SaveTargets,
    shell: ShellSetup,
    kept_file_passphrase: Option<(String, SecretString)>,
) -> Result<Established, SshError> {
    add_key_sources(&shared, &mut spec, kept_file_passphrase).await;
    // Jump hosts log in with the same sources (agent, key files and their
    // remembered passphrases) as a direct connection to them would; their
    // prompts still never save.
    for hop in &mut spec.jump_hosts {
        add_key_sources(&shared, &mut hop.spec, None).await;
    }
    let file_labels: Vec<String> = spec
        .auth
        .file_keys
        .iter()
        .map(|file| file.label.clone())
        .collect();
    let connection = shared
        .connector
        .connect(spec, interaction.clone() as Arc<dyn Interaction>)
        .await?;
    let username = keep_credentials(
        &shared,
        &session,
        saves,
        connection.take_auth(),
        &file_labels,
    )
    .await;
    session.update(|st| {
        if st.view.state == SessionState::Connecting {
            st.timings.enter(SshStage::OpenChannel, Instant::now());
            st.view.step = Some(ConnectStep::OpeningSession);
        }
    });
    let (cols, rows) = session.lock().size;
    let channel = match shell.purpose {
        purpose @ (Purpose::ReviewedShell(_)
        | Purpose::ShellWithoutScripts(_)
        | Purpose::Tmux(..)) => Channel::Shell(
            connection
                .open_shell(
                    ShellRequest {
                        term: shell.term,
                        cols: u32::from(cols),
                        rows: u32::from(rows),
                        env: shell.env,
                        agent_forwarding: shell.agent_forwarding,
                    },
                    match purpose {
                        Purpose::Tmux(_, session) => Some(session),
                        _ => None,
                    },
                )
                .await?,
        ),
        Purpose::Sftp => Channel::Sftp(Arc::new(connection.open_sftp().await?)),
        Purpose::Direct { host, port, .. } => {
            Channel::Direct(Box::new(connection.open_direct_tcpip(&host, port).await?))
        }
    };
    Ok(Established {
        connection,
        channel,
        username,
        size: (cols, rows),
    })
}

/// Saves prompted secrets with "Save" checked, remembers key file
/// passphrases with "Remember for this session" checked, and keeps what was
/// typed for reconnects of this session while unlocked, bound to the server
/// and user that accepted it. Returns the username used.
async fn keep_credentials(
    shared: &Arc<Shared>,
    session: &Arc<Session>,
    saves: SaveTargets,
    auth: AuthResult,
    file_labels: &[String],
) -> String {
    let AuthResult {
        username,
        prompted_password,
        prompted_passphrase,
        prompted_file_passphrase,
    } = auth;
    if let Some(password) = &prompted_password
        && password.save
        && saves.can_save_password
        && let Some(host) = saves.host
    {
        let value = password.value.clone();
        match shared
            .blocking(move |core| core.save_prompted_password(host, value))
            .await
        {
            Some(Ok(())) => tracing::info!(session = session.id, "prompted password saved"),
            Some(Err(error)) => {
                tracing::warn!(
                    session = session.id,
                    code = error.code(),
                    "password not saved"
                );
            }
            None => {}
        }
    }
    if let Some(passphrase) = &prompted_passphrase
        && passphrase.save
        && let Some((key, true)) = saves.key
    {
        let value = passphrase.value.clone();
        match shared
            .blocking(move |core| core.save_key_passphrase(key, value))
            .await
        {
            Some(Ok(())) => tracing::info!(session = session.id, "prompted passphrase saved"),
            Some(Err(error)) => {
                tracing::warn!(
                    session = session.id,
                    code = error.code(),
                    "passphrase not saved"
                );
            }
            None => {}
        }
    }
    let file_passphrase = prompted_file_passphrase.and_then(|(index, secret)| {
        file_labels
            .get(index)
            .map(|label| (label.clone(), secret.value, secret.save))
    });
    // The lock state is read under the session mutex: a lock flips it before
    // `on_lock` takes the same mutex, so either the values are stored before
    // `on_lock` wipes them, or the lock is seen here and nothing is stored.
    let mut st = session.lock();
    let unlocked = shared.is_unlocked();
    if session.direct_tcpip {
        // A one-shot transport has no reconnect. Honor an explicit request
        // for the shared file-key cache, but retain no credentials here.
        if !st.closed
            && unlocked
            && let Some((label, value, true)) = file_passphrase
        {
            shared.passphrases.remember(&label, value);
        }
        return username;
    }
    let bound = (
        saves.address.trim().to_lowercase(),
        saves.port,
        username.clone(),
    );
    if st.kept.bound.as_ref() != Some(&bound) {
        st.kept = KeptCredentials {
            bound: Some(bound),
            ..KeptCredentials::default()
        };
    }
    if unlocked {
        if let Some(password) = prompted_password {
            st.kept.password = Some(password.value);
        }
        if let Some(passphrase) = prompted_passphrase {
            st.kept.passphrase = Some(passphrase.value);
            st.kept.passphrase_key = saves.key.map(|(key, _)| key);
        }
        if let Some((label, value, remember)) = file_passphrase {
            if remember {
                shared.passphrases.remember(&label, value.clone());
                tracing::info!(session = session.id, "key file passphrase remembered");
            }
            st.kept.file_passphrase = Some((label, value));
        }
    }
    if saves.username_missing {
        st.kept.username = Some(username.clone());
    }
    username
}

/// OS detection (UI 12.4): the banner, else the script in a separate exec
/// channel for a saved host without `os`. Never touches the shell.
async fn detect_os(
    shared: Arc<Shared>,
    session: Arc<Session>,
    connection: Arc<dyn RemoteConnection>,
    host: Option<RecordRef>,
    script: Option<String>,
) {
    let ident = connection.server_ident();
    let (os, source) = match backend::os_from_banner(&ident) {
        Some(os) => (os, OsSource::Banner),
        None => {
            let (Some(script), Some(_)) = (script, host) else {
                return;
            };
            let timeout = Duration::from_secs(EXEC_TIMEOUT_SECS);
            let output = tokio::time::timeout(
                timeout + Duration::from_secs(1),
                connection.exec(script, timeout, MAX_OUTPUT_BYTES),
            )
            .await;
            let stdout = match output {
                Ok(Ok(output)) => output.stdout,
                Ok(Err(error)) => {
                    tracing::debug!(
                        session = session.id,
                        reason = error.kind.reason(),
                        "os detection failed"
                    );
                    return;
                }
                Err(_) => {
                    tracing::debug!(session = session.id, "os detection timed out");
                    return;
                }
            };
            let text = String::from_utf8_lossy(&stdout).into_owned();
            match backend::os_from_script(&text) {
                Some(os) => (os, OsSource::Script),
                None => return,
            }
        }
    };
    if let Some(host) = host {
        let detected = os.clone();
        match shared
            .blocking(move |core| core.host_os_detected(host, detected, source))
            .await
        {
            Some(Ok(written)) => tracing::debug!(session = session.id, written, "os detected"),
            Some(Err(error)) => {
                tracing::debug!(session = session.id, code = error.code(), "os not stored");
            }
            None => {}
        }
    }
    let os = HostOs {
        family: os.family,
        distro: os.distro.clone(),
        version: os.version.clone(),
        source,
        detected_at: shellpp_core::model::time::format_timestamp(std::time::SystemTime::now()),
    };
    session.update(|st| st.view.os = Some(os));
}

/// The connect spec of a jump host from its own configuration (stage 5):
/// its effective port and credentials; prompts may not save (the session
/// saves only for its own host), its own chain and proxy are not used.
fn hop_spec(
    hop: &SessionConfig,
    authenticator: fn() -> Option<Arc<dyn Authenticator>>,
) -> ConnectSpec {
    ConnectSpec {
        address: hop.address.clone(),
        port: hop.port,
        username: hop.username.clone(),
        auth: AuthPlan {
            key: hop.key.as_ref().map(|key| KeyCredential {
                label: key.label.clone(),
                private_key: key.private_key.clone(),
                passphrase: key.passphrase.clone(),
            }),
            use_agent: false,
            password: hop.password.clone(),
            keyboard_interactive: true,
            can_save_password: false,
            can_save_passphrase: false,
            file_keys: Vec::new(),
            // Security keys sign through the system (D143).
            authenticator: authenticator(),
        },
        agent: None,
        keepalive: (hop.keepalive_s > 0).then(|| Duration::from_secs(u64::from(hop.keepalive_s))),
        connect_timeout: CONNECT_TIMEOUT,
        preferred_host_key_types: hop.known_key_types.clone(),
        allow_legacy_algorithms: hop.allow_legacy_algorithms,
        jump_hosts: Vec::new(),
        proxy: None,
        forward_agent: None,
    }
}

/// The [`Interaction`] of one attempt: steps, host key decision, prompts.
pub(crate) struct SessionInteraction {
    shared: Arc<Shared>,
    session: Arc<Session>,
    address: String,
    port: u16,
    revoked: Mutex<Option<HostKeyInfo>>,
    failure: Mutex<Option<SessionError>>,
    decided: AtomicBool,
}

impl SessionInteraction {
    fn new(shared: Arc<Shared>, session: Arc<Session>, address: String, port: u16) -> Self {
        Self {
            shared,
            session,
            address,
            port,
            revoked: Mutex::new(None),
            failure: Mutex::new(None),
            decided: AtomicBool::new(false),
        }
    }

    fn take_revoked(&self) -> Option<HostKeyInfo> {
        self.revoked
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
    }

    fn take_failure(&self) -> Option<SessionError> {
        self.failure
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
    }

    fn fail(&self, error: SessionError) {
        *self
            .failure
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(error);
    }

    /// The user accepted or replaced the host key in a dialog.
    fn decided(&self) -> bool {
        self.decided.load(Ordering::SeqCst)
    }

    async fn save_key(&self, check: HostKeyCheck, replace: Option<uuid::Uuid>) -> HostKeyDecision {
        let result = self
            .shared
            .blocking(move |core| match replace {
                Some(record_id) => core.known_host_replace(record_id, &check),
                None => core.known_host_accept(&check),
            })
            .await;
        match result {
            Some(Ok(())) => {
                self.decided.store(true, Ordering::SeqCst);
                HostKeyDecision::Accept
            }
            Some(Err(error)) => {
                self.fail(core_error(&error));
                HostKeyDecision::Reject
            }
            None => {
                self.fail(SessionError::Internal);
                HostKeyDecision::Reject
            }
        }
    }

    async fn decide(&self, key: &SshKey) -> HostKeyDecision {
        let check = HostKeyCheck {
            address: self.address.clone(),
            port: self.port,
            key_type: key.key_type.clone(),
            public_key: key.public_key_base64.clone(),
        };
        let shown = HostKeyInfo {
            address: self.address.clone(),
            port: self.port,
            key_type: key.key_type.clone(),
            fingerprint: key.fingerprint.clone(),
        };
        let lookup = check.clone();
        let status = match self
            .shared
            .blocking(move |core| core.known_host_check(&lookup))
            .await
        {
            Some(Ok(status)) => status,
            Some(Err(error)) => {
                self.fail(core_error(&error));
                return HostKeyDecision::Reject;
            }
            None => {
                self.fail(SessionError::Internal);
                return HostKeyDecision::Reject;
            }
        };
        match status {
            HostKeyStatus::Match { .. } => HostKeyDecision::Accept,
            HostKeyStatus::Revoked { .. } => {
                tracing::warn!(session = self.session.id, "revoked host key presented");
                *self
                    .revoked
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(shown);
                HostKeyDecision::Reject
            }
            HostKeyStatus::Unknown => {
                let once_keys = self.session.lock().once_keys.clone();
                if once_keys.iter().any(|(key_type, blob)| {
                    *key_type == check.key_type && *blob == check.public_key
                }) {
                    return HostKeyDecision::Accept;
                }
                if !once_keys.is_empty() {
                    // This session trusted another key once: a different key
                    // now is a changed key, not a first connection (UI 10.2).
                    return self.once_key_changed(&check, shown, &once_keys).await;
                }
                let reply = ask(
                    &self.shared,
                    &self.session,
                    PromptKind::HostKeyUnknown { key: shown },
                )
                .await;
                match reply {
                    Some(PromptReply::HostKey(HostKeyChoice::AcceptAndSave)) => {
                        self.save_key(check, None).await
                    }
                    Some(PromptReply::HostKey(HostKeyChoice::ConnectOnce)) => {
                        self.session
                            .lock()
                            .once_keys
                            .push((check.key_type.clone(), check.public_key.clone()));
                        self.decided.store(true, Ordering::SeqCst);
                        HostKeyDecision::Accept
                    }
                    _ => HostKeyDecision::Reject,
                }
            }
            HostKeyStatus::Changed {
                record_id,
                old_key_type,
                old_fingerprint,
            } => {
                tracing::warn!(session = self.session.id, "changed host key presented");
                let reply = ask(
                    &self.shared,
                    &self.session,
                    PromptKind::HostKeyChanged {
                        key: shown,
                        old_key_type,
                        old_fingerprint,
                    },
                )
                .await;
                match reply {
                    Some(PromptReply::HostKey(HostKeyChoice::Replace)) => {
                        self.save_key(check, Some(record_id)).await
                    }
                    _ => HostKeyDecision::Reject,
                }
            }
        }
    }

    /// The presented key differs from the key this session accepted with
    /// "Connect once": the changed-key warning with the old fingerprint.
    /// "Replace" trusts the new key for this session only (nothing is
    /// saved, there is no record); anything else rejects it.
    async fn once_key_changed(
        &self,
        check: &HostKeyCheck,
        shown: HostKeyInfo,
        once_keys: &[(String, String)],
    ) -> HostKeyDecision {
        let (old_key_type, old_blob) = once_keys
            .iter()
            .find(|(key_type, _)| *key_type == check.key_type)
            .or_else(|| once_keys.first())
            .cloned()
            .unwrap_or_default();
        let old_fingerprint =
            shellpp_core::known_hosts::fingerprint_sha256(&old_blob).unwrap_or_default();
        tracing::warn!(
            session = self.session.id,
            "host key differs from the one accepted once"
        );
        let reply = ask(
            &self.shared,
            &self.session,
            PromptKind::HostKeyChanged {
                key: shown,
                old_key_type,
                old_fingerprint,
            },
        )
        .await;
        match reply {
            Some(PromptReply::HostKey(HostKeyChoice::Replace)) => {
                let mut st = self.session.lock();
                st.once_keys.clear();
                st.once_keys
                    .push((check.key_type.clone(), check.public_key.clone()));
                drop(st);
                self.decided.store(true, Ordering::SeqCst);
                HostKeyDecision::Accept
            }
            _ => HostKeyDecision::Reject,
        }
    }
}

/// Maps an SSH prompt to the UI prompt and whether its checkbox applies.
pub(crate) fn prompt_kind(prompt: Prompt) -> (PromptKind, bool) {
    match prompt {
        Prompt::Username => (PromptKind::Username, false),
        Prompt::Password {
            username,
            error,
            can_save,
        } => (
            PromptKind::Password {
                username,
                error,
                save: if can_save {
                    SaveOption::Vault
                } else {
                    SaveOption::None
                },
            },
            can_save,
        ),
        Prompt::Passphrase {
            key_label,
            error,
            can_save,
        } => (
            PromptKind::Passphrase {
                key_label,
                error,
                save: if can_save {
                    SaveOption::Vault
                } else {
                    SaveOption::None
                },
            },
            can_save,
        ),
        Prompt::FileKeyPassphrase { key_label, error } => (
            PromptKind::Passphrase {
                key_label,
                error,
                save: SaveOption::ThisSession,
            },
            true,
        ),
        Prompt::KeyboardInteractive {
            name,
            instruction,
            prompt,
            echo,
            index,
            count,
            error,
        } => (
            PromptKind::KeyboardInteractive {
                name,
                instruction,
                prompt,
                echo,
                index,
                count,
                error,
            },
            false,
        ),
    }
}

impl Interaction for SessionInteraction {
    fn transport_ready(&self) {
        self.session
            .update(|st| st.timings.enter(SshStage::Handshake, Instant::now()));
    }

    fn step(&self, step: SshStep) {
        let (step, stage) = match step {
            SshStep::Resolving => (ConnectStep::Resolving, SshStage::Resolve),
            SshStep::Connecting => (ConnectStep::Connecting, SshStage::Transport),
            SshStep::HostKey => (ConnectStep::HostKey, SshStage::HostKey),
            SshStep::Authenticating => (ConnectStep::Authenticating, SshStage::Authenticate),
        };
        self.session.update(|st| {
            if st.view.state == SessionState::Connecting {
                st.timings.enter(stage, Instant::now());
                st.view.step = Some(step);
                // A gateway can itself have jump hosts. Label its credential
                // prompts with the current hop, never the RDP destination.
                if self.session.direct_tcpip && step == ConnectStep::Authenticating {
                    st.view.address = Some(self.address.clone());
                    st.view.port = Some(self.port);
                }
            }
        });
    }

    fn verify_host_key<'a>(&'a self, key: &'a SshKey) -> BoxFuture<'a, HostKeyDecision> {
        Box::pin(self.decide(key))
    }

    fn prompt<'a>(&'a self, prompt: Prompt) -> BoxFuture<'a, Option<PromptAnswer>> {
        Box::pin(async move {
            let (kind, can_save) = prompt_kind(prompt);
            match ask(&self.shared, &self.session, kind).await {
                Some(PromptReply::Text { value, save }) => Some(PromptAnswer {
                    value,
                    save: save && can_save,
                }),
                _ => None,
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_login_never_probes_or_injects_scripts() {
        let probe = "detect".to_owned();
        let snippet = StartupSnippet {
            script: "run".to_owned(),
            variables: Vec::new(),
        };
        for purpose in [
            Purpose::ShellWithoutScripts(Arc::new(|_| true)),
            Purpose::Tmux(
                Arc::new(|_| true),
                shellpp_ssh::TmuxSession::new("shellpp").unwrap(),
            ),
            Purpose::Sftp,
        ] {
            assert!(purpose.login_script(Some(&probe)).is_none());
            assert!(purpose.login_script(Some(&snippet)).is_none());
        }
        let desktop = Purpose::ReviewedShell(std::sync::Arc::new(|_| true));
        assert!(desktop.login_script(Some(&probe)).is_some());
        assert!(desktop.login_script(Some(&snippet)).is_some());
    }

    #[test]
    fn automatic_login_never_replays_startup_or_asks_for_values() {
        for variables in [vec![], vec!["name".to_owned()]] {
            let snippet = StartupSnippet {
                script: "echo hello".to_owned(),
                variables,
            };
            assert!(AttemptKind::Auto.startup(Some(&snippet)).is_none());
            for kind in [AttemptKind::First, AttemptKind::Retry, AttemptKind::Manual] {
                assert!(kind.startup(Some(&snippet)).is_some());
            }
        }
    }

    #[tokio::test]
    async fn a_network_hint_only_shortens_the_current_automatic_countdown() {
        let (control, mut ctrl) = mpsc::unbounded_channel();
        let (lock, mut unlocked) = watch::channel(true);
        let delay = Some(Duration::from_secs(60));
        for (command, expected) in [
            (None, Next::Attempt(AttemptKind::Auto)),
            (Some(Control::Cancel), Next::Idle),
            (Some(Control::Close), Next::Exit),
            (Some(Control::Reconnect), Next::Attempt(AttemptKind::Manual)),
        ] {
            let (wake, expedited) = oneshot::channel();
            wake.send(()).unwrap();
            if let Some(command) = command {
                control.send(command).unwrap();
            }
            let next = wait_for_retry(&mut ctrl, &mut unlocked, delay, expedited, async { true });
            assert_eq!(next.await, expected);
        }
        let (wake, expedited) = oneshot::channel();
        lock.send(false).unwrap();
        wake.send(()).unwrap();
        let next = wait_for_retry(&mut ctrl, &mut unlocked, delay, expedited, async { true });
        assert_eq!(next.await, Next::Resume);
    }

    #[tokio::test]
    async fn disabling_retries_takes_effect_during_countdown_and_before_unlock() {
        let (_control, mut ctrl) = mpsc::unbounded_channel();
        let (lock, mut unlocked) = watch::channel(true);
        let enabled = AtomicBool::new(true);
        for delay in [Some(Duration::from_secs(60)), None] {
            enabled.store(true, Ordering::SeqCst);
            lock.send(delay.is_some()).unwrap();
            let (wake, expedited) = oneshot::channel();
            let next = wait_for_retry(&mut ctrl, &mut unlocked, delay, expedited, async {
                enabled.load(Ordering::SeqCst)
            });
            tokio::pin!(next);
            assert!(futures::poll!(&mut next).is_pending());
            enabled.store(false, Ordering::SeqCst);
            if delay.is_some() {
                wake.send(()).unwrap();
            } else {
                lock.send(true).unwrap();
            }
            assert_eq!(next.await, Next::Idle);
        }
    }

    #[test]
    fn prompts_map_to_ui_prompts() {
        assert_eq!(prompt_kind(Prompt::Username), (PromptKind::Username, false));
        let (kind, can_save) = prompt_kind(Prompt::Password {
            username: "u".into(),
            error: true,
            can_save: true,
        });
        assert!(can_save);
        assert_eq!(
            kind,
            PromptKind::Password {
                username: "u".into(),
                error: true,
                save: SaveOption::Vault,
            }
        );
        let (kind, can_save) = prompt_kind(Prompt::Password {
            username: "u".into(),
            error: false,
            can_save: false,
        });
        assert!(!can_save);
        assert!(matches!(
            kind,
            PromptKind::Password {
                save: SaveOption::None,
                ..
            }
        ));
        let (kind, can_save) = prompt_kind(Prompt::FileKeyPassphrase {
            key_label: "id_ed25519".into(),
            error: false,
        });
        assert!(can_save);
        assert_eq!(
            kind,
            PromptKind::Passphrase {
                key_label: "id_ed25519".into(),
                error: false,
                save: SaveOption::ThisSession,
            }
        );
        let (kind, can_save) = prompt_kind(Prompt::KeyboardInteractive {
            name: "n".into(),
            instruction: "i".into(),
            prompt: "Code: ".into(),
            echo: false,
            index: 1,
            count: 2,
            error: false,
        });
        assert!(!can_save);
        assert!(kind.is_secret());
        assert!(matches!(
            kind,
            PromptKind::KeyboardInteractive {
                echo: false,
                index: 1,
                count: 2,
                ..
            }
        ));
    }

    #[test]
    fn only_transport_failures_are_retried_automatically() {
        for kind in [
            FailureKind::NotFound,
            FailureKind::Refused,
            FailureKind::Timeout,
            FailureKind::Network,
            FailureKind::Disconnected,
        ] {
            assert!(SessionError::Ssh(kind).is_transport(), "{kind:?}");
        }
        for kind in [
            FailureKind::AuthFailed,
            FailureKind::KeyUnusable,
            FailureKind::ChannelFailed,
            FailureKind::Protocol,
            FailureKind::HostKeyRejected,
        ] {
            assert!(!SessionError::Ssh(kind).is_transport(), "{kind:?}");
        }
        for error in [
            SessionError::HostMissing,
            SessionError::InvalidTarget,
            SessionError::Internal,
            SessionError::Locked,
            SessionError::HostKeyRevoked,
        ] {
            assert!(!error.is_transport(), "{error:?}");
        }
    }

    #[test]
    fn user_cancels_stop_automatic_attempts() {
        assert!(stopped_by_user(SessionError::Cancelled));
        assert!(stopped_by_user(SessionError::Ssh(
            FailureKind::HostKeyRejected
        )));
        assert!(!stopped_by_user(SessionError::ClosedByServer));
        assert!(!stopped_by_user(SessionError::Ssh(FailureKind::Refused)));
    }

    #[test]
    fn drop_reasons() {
        assert_eq!(
            SessionError::from_drop(FailureKind::Network),
            SessionError::ConnectionLost
        );
        assert_eq!(
            SessionError::from_drop(FailureKind::Timeout),
            SessionError::KeepaliveTimeout
        );
        assert_eq!(
            SessionError::from_drop(FailureKind::Disconnected),
            SessionError::ClosedByServer
        );
        assert_eq!(
            SessionError::from_failure(FailureKind::Cancelled),
            SessionError::Cancelled
        );
    }
}
