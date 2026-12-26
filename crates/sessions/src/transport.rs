//! The transports behind a session as the session layer sees them: an SSH
//! connector (real: `shellpp-ssh`) and a running terminal (an SSH shell
//! channel or a local PTY) with ordered output events and an input handle.

use std::sync::Arc;
use std::time::Duration;

use secrecy::SecretString;
use shellpp_ssh::{
    ConnectSpec, Connection, ExecOutput, FailureKind, Interaction, SessionEnd, Shell, ShellEvent,
    ShellRequest, ShellWriter, SshError,
};

pub use shellpp_ssh::BoxFuture;

/// How a terminal ended, for both transports.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TermEnd {
    /// Exit status (0 closes the tab, UI 4.6).
    ExitStatus(u32),
    /// SSH exit signal (its sanitized name): shown like a non-zero status.
    ExitSignal(String),
    /// Transport error (`Network`), keepalive timeout (`Timeout`) or close
    /// without exit status (`Disconnected`): a drop.
    Dropped(FailureKind),
    /// A local process ended without a known exit code.
    ExitUnknown,
}

/// Output events of a running terminal, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TermEvent {
    Data(Vec<u8>),
    /// No event follows.
    End(TermEnd),
}

/// The output side of a terminal. `next` is called from one task only and
/// must be cancel-safe (nothing is lost when its future is dropped).
pub trait TermEvents: Send + 'static {
    fn next(&mut self) -> BoxFuture<'_, TermEvent>;
}

/// The input side of a terminal. Calls are made in order from one task.
pub trait TermInput: Send + Sync + 'static {
    /// `false` when the terminal is gone.
    fn write(&self, data: Vec<u8>) -> BoxFuture<'_, bool>;
    /// A secret (the phone's password key, D223), wiped once written. A
    /// transport without its own path writes a copy, which is not wiped;
    /// SSH hands russh the wiped buffer itself (russh's packet buffers are
    /// a library's copies it does not wipe, security.md 9.5).
    fn write_secret(&self, data: zeroize::Zeroizing<Vec<u8>>) -> BoxFuture<'_, bool> {
        let copy = data.to_vec();
        drop(data);
        self.write(copy)
    }
    fn resize(&self, cols: u16, rows: u16) -> BoxFuture<'_, bool>;
    /// Closes the input side (SSH: EOF and close; local: ends the process).
    fn close(&self) -> BoxFuture<'_, ()>;
}

/// A running terminal.
pub struct TermParts {
    pub events: Box<dyn TermEvents>,
    pub input: Arc<dyn TermInput>,
    /// SSH: the environment variables the server refused (`AcceptEnv`).
    pub refused_env: Vec<String>,
}

/// Terminal events that start with a line of our own (a notice), then the
/// terminal's. Cancel-safe: the notice is taken only when it is returned.
struct WithNotice {
    notice: Option<Vec<u8>>,
    inner: Box<dyn TermEvents>,
}

impl TermEvents for WithNotice {
    fn next(&mut self) -> BoxFuture<'_, TermEvent> {
        Box::pin(async move {
            if let Some(notice) = self.notice.take() {
                return TermEvent::Data(notice);
            }
            self.inner.next().await
        })
    }
}

impl TermParts {
    /// The same terminal, showing `notice` before its output.
    pub fn with_notice(self, notice: Vec<u8>) -> Self {
        Self {
            events: Box::new(WithNotice {
                notice: Some(notice),
                inner: self.events,
            }),
            ..self
        }
    }
}

impl std::fmt::Debug for TermParts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TermParts { .. }")
    }
}

/// A value typed at a prompt during authentication, with its "Save" flag.
pub struct PromptedSecret {
    pub value: SecretString,
    pub save: bool,
}

impl std::fmt::Debug for PromptedSecret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PromptedSecret")
            .field("save", &self.save)
            .finish_non_exhaustive()
    }
}

/// What authentication used, with the secrets typed at prompts (moved out of
/// the connection: afterwards the session holds the only copy).
#[derive(Default)]
pub struct AuthResult {
    pub username: String,
    pub prompted_password: Option<PromptedSecret>,
    pub prompted_passphrase: Option<PromptedSecret>,
    /// The passphrase typed for the key file at this index of the plan.
    pub prompted_file_passphrase: Option<(usize, PromptedSecret)>,
}

impl std::fmt::Debug for AuthResult {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AuthResult")
            .field("prompted_password", &self.prompted_password.is_some())
            .field("prompted_passphrase", &self.prompted_passphrase.is_some())
            .field(
                "prompted_file_passphrase",
                &self.prompted_file_passphrase.is_some(),
            )
            .finish_non_exhaustive()
    }
}

/// An authenticated SSH connection.
pub trait RemoteConnection: Send + Sync + 'static {
    fn network_resumed(&self) {}
    fn keepalive_rtt(&self) -> Option<Duration> {
        None
    }
    /// The server identification line (OS detection from the banner).
    fn server_ident(&self) -> String;
    /// The username and the prompted secrets; the secrets are handed out
    /// once (later calls return none).
    fn take_auth(&self) -> AuthResult;
    fn open_shell(
        &self,
        request: ShellRequest,
        tmux: Option<shellpp_ssh::TmuxSession>,
    ) -> BoxFuture<'_, Result<TermParts, SshError>>;
    /// A separate exec channel (OS detection), never the shell.
    fn exec(
        &self,
        command: String,
        timeout: Duration,
        max_output: usize,
    ) -> BoxFuture<'_, Result<ExecOutput, SshError>>;
    fn disconnect(&self) -> BoxFuture<'_, ()>;
    /// Open a direct channel. Connectors without forwarding support fail closed.
    fn open_direct_tcpip<'a>(
        &'a self,
        _host: &'a str,
        _port: u16,
    ) -> BoxFuture<'a, Result<shellpp_ssh::DirectChannel, SshError>> {
        Box::pin(async { Err(SshError::new(FailureKind::ForwardingRefused)) })
    }
    /// An SFTP session on a new channel (the SFTP tab, stage 4).
    fn open_sftp(&self) -> BoxFuture<'_, Result<shellpp_ssh::Sftp, SshError>>;
}

/// Opens SSH connections.
pub trait Connector: Send + Sync + 'static {
    fn connect(
        &self,
        spec: ConnectSpec,
        interaction: Arc<dyn Interaction>,
    ) -> BoxFuture<'static, Result<Arc<dyn RemoteConnection>, SshError>>;
}

/// The real connector (`shellpp-ssh`).
#[derive(Clone, Copy, Debug, Default)]
pub struct SshConnector;

impl Connector for SshConnector {
    fn connect(
        &self,
        spec: ConnectSpec,
        interaction: Arc<dyn Interaction>,
    ) -> BoxFuture<'static, Result<Arc<dyn RemoteConnection>, SshError>> {
        Box::pin(async move {
            let connection = shellpp_ssh::connect(spec, interaction).await?;
            Ok(Arc::new(SshConnection(connection)) as Arc<dyn RemoteConnection>)
        })
    }
}

struct SshConnection(Connection);

fn move_answer(answer: Option<shellpp_ssh::PromptAnswer>) -> Option<PromptedSecret> {
    answer.map(|answer| PromptedSecret {
        value: answer.value,
        save: answer.save,
    })
}

impl RemoteConnection for SshConnection {
    fn network_resumed(&self) {
        self.0.network_resumed();
    }
    fn keepalive_rtt(&self) -> Option<Duration> {
        self.0.keepalive_rtt()
    }
    fn server_ident(&self) -> String {
        self.0.server_ident().to_owned()
    }

    fn take_auth(&self) -> AuthResult {
        let prompted = self.0.take_prompted_secrets();
        AuthResult {
            username: self.0.auth().username.clone(),
            prompted_password: move_answer(prompted.password),
            prompted_passphrase: move_answer(prompted.passphrase),
            prompted_file_passphrase: prompted.file_passphrase.map(|(index, answer)| {
                (
                    index,
                    PromptedSecret {
                        value: answer.value,
                        save: answer.save,
                    },
                )
            }),
        }
    }

    fn open_shell(
        &self,
        request: ShellRequest,
        tmux: Option<shellpp_ssh::TmuxSession>,
    ) -> BoxFuture<'_, Result<TermParts, SshError>> {
        Box::pin(async move {
            let shell = self.0.open_terminal(request, tmux).await?;
            let writer = shell.writer();
            let refused_env = shell.refused_env().to_vec();
            Ok(TermParts {
                events: Box::new(SshEvents(shell)),
                input: Arc::new(SshInput(writer)),
                refused_env,
            })
        })
    }

    fn exec(
        &self,
        command: String,
        timeout: Duration,
        max_output: usize,
    ) -> BoxFuture<'_, Result<ExecOutput, SshError>> {
        Box::pin(async move { self.0.exec(&command, timeout, max_output).await })
    }

    fn disconnect(&self) -> BoxFuture<'_, ()> {
        Box::pin(self.0.disconnect())
    }

    fn open_direct_tcpip<'a>(
        &'a self,
        host: &'a str,
        port: u16,
    ) -> BoxFuture<'a, Result<shellpp_ssh::DirectChannel, SshError>> {
        Box::pin(self.0.open_direct_tcpip(host, port))
    }

    fn open_sftp(&self) -> BoxFuture<'_, Result<shellpp_ssh::Sftp, SshError>> {
        Box::pin(self.0.open_sftp())
    }
}

struct SshEvents(Shell);

impl TermEvents for SshEvents {
    fn next(&mut self) -> BoxFuture<'_, TermEvent> {
        Box::pin(async move {
            match self.0.next().await {
                ShellEvent::Data(data) => TermEvent::Data(data),
                ShellEvent::End(end) => TermEvent::End(map_end(&end)),
            }
        })
    }
}

/// Maps an SSH shell end (UI 4.6): an exit status is never a drop; a close
/// without exit status is.
pub fn map_end(end: &SessionEnd) -> TermEnd {
    match end {
        SessionEnd::ExitStatus(status) => TermEnd::ExitStatus(*status),
        SessionEnd::ExitSignal(signal) => TermEnd::ExitSignal(signal.clone()),
        SessionEnd::ClosedWithoutStatus => TermEnd::Dropped(FailureKind::Disconnected),
        SessionEnd::Dropped(kind) => TermEnd::Dropped(*kind),
    }
}

struct SshInput(ShellWriter);

impl TermInput for SshInput {
    fn write(&self, data: Vec<u8>) -> BoxFuture<'_, bool> {
        Box::pin(async move { self.0.write(&data).await.is_ok() })
    }

    fn write_secret(&self, data: zeroize::Zeroizing<Vec<u8>>) -> BoxFuture<'_, bool> {
        Box::pin(async move { self.0.write_secret(data).await.is_ok() })
    }

    fn resize(&self, cols: u16, rows: u16) -> BoxFuture<'_, bool> {
        Box::pin(async move {
            self.0
                .resize(u32::from(cols), u32::from(rows))
                .await
                .is_ok()
        })
    }

    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(self.0.close())
    }
}

/// `true` for failures after which a decided host key justifies one
/// immediate retry: the server closed the connection while the user decided
/// (docs/architecture.md, section 4.2, step 4).
pub fn closed_while_deciding(kind: FailureKind) -> bool {
    matches!(
        kind,
        FailureKind::Disconnected | FailureKind::Network | FailureKind::Protocol
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ends_map_to_the_ui_rules() {
        assert_eq!(map_end(&SessionEnd::ExitStatus(0)), TermEnd::ExitStatus(0));
        assert_eq!(map_end(&SessionEnd::ExitStatus(3)), TermEnd::ExitStatus(3));
        assert_eq!(
            map_end(&SessionEnd::ExitSignal("KILL".into())),
            TermEnd::ExitSignal("KILL".into())
        );
        assert_eq!(
            map_end(&SessionEnd::ClosedWithoutStatus),
            TermEnd::Dropped(FailureKind::Disconnected)
        );
        assert_eq!(
            map_end(&SessionEnd::Dropped(FailureKind::Timeout)),
            TermEnd::Dropped(FailureKind::Timeout)
        );
        assert_eq!(
            map_end(&SessionEnd::Dropped(FailureKind::Network)),
            TermEnd::Dropped(FailureKind::Network)
        );
    }

    #[test]
    fn retry_after_decision_only_for_transport_failures() {
        assert!(closed_while_deciding(FailureKind::Disconnected));
        assert!(closed_while_deciding(FailureKind::Network));
        assert!(!closed_while_deciding(FailureKind::AuthFailed));
        assert!(!closed_while_deciding(FailureKind::Cancelled));
        assert!(!closed_while_deciding(FailureKind::HostKeyRejected));
    }
}
