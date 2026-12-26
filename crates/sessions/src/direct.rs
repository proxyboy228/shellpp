//! One direct-tcpip channel on a dedicated, non-reconnecting SSH session.
//! The manager drives SSH on its own runtime. The channel's byte stream
//! and the future delivering it can be used on another Tokio runtime.
use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::task::{Context, Poll};

use shellpp_core::service::dto::RecordRef;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::mpsc;

use super::{
    BoxFuture, NoTerminal, Opened, SessionError, SessionHandle, SessionManager, SessionState,
    SessionTarget, ssh::Purpose,
};

/// Exact saved endpoint the user selected. A changed record must be
/// reviewed again before its credentials can be used for a tunnel.
#[derive(Clone, PartialEq, Eq)]
pub struct DirectGateway {
    pub id: RecordRef,
    pub address: String,
    pub port: u16,
}

impl std::fmt::Debug for DirectGateway {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DirectGateway")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

/// Dropping the future, including before its first poll, cancels the SSH login.
pub type DirectConnect = BoxFuture<'static, Result<DirectStream, SessionError>>;

struct Lease(SessionHandle);

impl Drop for Lease {
    fn drop(&mut self) {
        self.0.close();
    }
}

/// A single consumer owns the channel and the SSH login that carries it.
pub struct DirectStream {
    channel: shellpp_ssh::DirectChannel,
    lease: Lease,
}

impl std::fmt::Debug for DirectStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DirectStream")
            .field("session", &self.lease.0.id())
            .finish_non_exhaustive()
    }
}

impl DirectStream {
    /// Do not consume buffered data or enqueue more writes after lock or
    /// close, even before the SSH runtime processes the disconnect request.
    fn open(&mut self) -> io::Result<Pin<&mut shellpp_ssh::DirectChannel>> {
        let session = &self.lease.0;
        if !session.shared.is_unlocked() || session.session.lock().closed {
            return Err(io::ErrorKind::ConnectionAborted.into());
        }
        Ok(Pin::new(&mut self.channel))
    }
}

impl AsyncRead for DirectStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        self.open()?.poll_read(cx, buf)
    }
}

impl AsyncWrite for DirectStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.open()?.poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.open()?.poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.open()?.poll_shutdown(cx)
    }
}

impl SessionManager {
    /// Connect to a saved SSH gateway, using the normal trust and credential
    /// prompts in `Opened`. Only the gateway resolves `host`. No local listener,
    /// shell, startup actions, automatic reconnect or direct TCP fallback.
    pub fn open_direct_tcpip(
        &self,
        gateway: DirectGateway,
        host: String,
        port: u16,
    ) -> Result<(Opened, DirectConnect), SessionError> {
        if self.shared.shut_down.load(Ordering::SeqCst) || !self.shared.is_unlocked() {
            return Err(SessionError::Locked);
        }
        if host.is_empty()
            || host.len() > 255
            || host.contains(char::is_control)
            || host.contains(char::is_whitespace)
            || port == 0
        {
            return Err(SessionError::InvalidTarget);
        }
        let (ready, mut receiver) = mpsc::channel(1);
        let opened = self.open_ssh(
            SessionTarget::Host {
                vault_id: gateway.id.vault_id,
                record_id: gateway.id.record_id,
            },
            (80, 24),
            Arc::new(NoTerminal),
            Purpose::Direct {
                gateway,
                host,
                port,
                ready,
            },
        )?;
        let lease = Lease(opened.handle.clone());
        let connect = Box::pin(async move {
            let channel = receiver.recv().await;
            let view = lease.0.view();
            if !lease.0.shared.is_unlocked() {
                return Err(SessionError::Locked);
            }
            match channel {
                Some(channel) if view.state == SessionState::Connected => {
                    Ok(DirectStream { channel, lease })
                }
                _ => Err(view.error.unwrap_or(SessionError::ClosedByServer)),
            }
        });
        Ok((opened, connect))
    }
}
