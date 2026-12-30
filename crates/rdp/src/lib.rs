//! Per-tab RDP connections over TCP or an application-supplied stream.
//! The network worker owns the decoder and never calls into the UI thread.

mod clipboard;
mod input;
mod session;
#[cfg(test)]
mod tests;
mod tls;

use std::fmt;
use std::net::{IpAddr, Ipv6Addr};
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use async_channel::{Receiver, Sender, TrySendError};
use secrecy::{ExposeSecret, SecretString};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, oneshot, watch};

pub use clipboard::{ClipboardFile, ClipboardImage, MAX_TEXT_BYTES};

trait Wire: AsyncRead + AsyncWrite + Send + Sync + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Sync + Unpin> Wire for T {}
type Socket = Box<dyn Wire>;
type Tunnel = Pin<Box<dyn Future<Output = Result<Socket, Failure>> + Send>>;

pub struct Config {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub domain: Option<String>,
    pub password: SecretString,
    /// Full SHA-256 of the DER leaf previously verified for this route.
    /// A configured pin is mandatory even if the operating system trusts the leaf.
    pub certificate_sha256: Option<[u8; 32]>,
    /// Explicit per-endpoint compatibility opt-in. TLS itself is mandatory.
    pub allow_tls_only: bool,
    /// Negotiate text clipboard redirection only for this connection.
    pub clipboard: bool,
    /// Also allow bounded bitmaps on the already enabled clipboard channel.
    pub clipboard_images: bool,
    /// Also allow user-approved file transfers on this clipboard channel.
    pub clipboard_files: bool,
    pub width: u16,
    pub height: u16,
}

impl Config {
    /// Validate and normalize before opening either transport.
    pub fn validate(&mut self) -> Result<(), Failure> {
        let password = self.password.expose_secret();
        if !valid_size(self.width, self.height)
            || password.is_empty()
            || password.contains('\0')
            || password.len() > 4096
        {
            return Err(Failure::InvalidAddress);
        }
        let (host, user, domain) = Self::profile(
            &self.host,
            self.port,
            &self.username,
            self.domain.as_deref(),
        )?;
        (self.host, self.username, self.domain) =
            (host.to_owned(), user.to_owned(), domain.map(str::to_owned));
        Ok(())
    }

    /// Validate saved destinations with the same rules as live connections,
    /// without collecting or constructing a password.
    pub fn profile<'a>(
        host: &'a str,
        port: u16,
        username: &'a str,
        domain: Option<&'a str>,
    ) -> Result<(&'a str, &'a str, Option<&'a str>), Failure> {
        let host = host.trim();
        let host = if let Some(inner) = host.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            inner
                .parse::<Ipv6Addr>()
                .map_err(|_| Failure::InvalidAddress)?;
            inner
        } else {
            host
        };
        if port == 0
            || (host.parse::<IpAddr>().is_err()
                && (host.len() > 253
                    || host.split('.').any(|label| {
                        label.is_empty()
                            || label.len() > 63
                            || label.starts_with('-')
                            || label.ends_with('-')
                            || !label
                                .bytes()
                                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                    })))
        {
            return Err(Failure::InvalidAddress);
        }
        let mut domain = domain.map(str::trim).filter(|s| !s.is_empty());
        let mut user = username.trim();
        if let Some((prefix, account)) = user.split_once('\\') {
            if domain.is_some() {
                return Err(Failure::InvalidAddress);
            }
            domain = Some(prefix.trim());
            user = account.trim();
        }
        let invalid = |v: &str| {
            v.is_empty() || v.len() > 512 || v.contains('\\') || v.contains(char::is_control)
        };
        if invalid(user) || domain.is_some_and(invalid) {
            return Err(Failure::InvalidAddress);
        }
        Ok((host, user, domain))
    }
}

fn valid_size(width: u16, height: u16) -> bool {
    (1..=4096).contains(&width)
        && (1..=4096).contains(&height)
        && u32::from(width) * u32::from(height) <= 4096 * 2160
}

pub struct Frame {
    pub width: u16,
    pub height: u16,
    pub bgra: Vec<u8>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Input {
    MouseMove {
        x: u16,
        y: u16,
    },
    /// Buttons 1, 2 and 3 are left, right and middle.
    MouseButton {
        button: u8,
        down: bool,
        x: u16,
        y: u16,
    },
    Wheel {
        x: u16,
        y: u16,
        delta: i16,
        horizontal: bool,
    },
    Key {
        code: u8,
        extended: bool,
        down: bool,
    },
    Unicode {
        ch: char,
        down: bool,
    },
    ReleaseAll,
    CtrlAltDel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    InvalidAddress,
    Network,
    Tunnel,
    Timeout,
    TlsHandshake,
    Certificate,
    CertificateName,
    CertificatePinMismatch,
    CertificateStore,
    CertificateTime,
    CertificatePurpose,
    CertificateRevoked,
    Authentication,
    Licensing,
    Protocol,
    Closed,
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CertificateReason {
    UnknownIssuer,
    MissingSan,
    LongValidity,
}

#[derive(Debug)]
pub enum Event {
    /// TLS passed. Recheck that the route's saved pin has not changed
    /// while opening the transport. This never requires a user prompt.
    RecheckTrust {
        expected: Option<[u8; 32]>,
    },
    CheckingCertificate {
        sha256: [u8; 32],
        reason: CertificateReason,
    },
    Authenticating,
    Connected,
    /// Once the channel is ready, and again if negotiation changes support.
    ClipboardReady {
        files: bool,
    },
    ClipboardText {
        gesture: u64,
        text: SecretString,
    },
    ClipboardImage {
        gesture: u64,
        image: ClipboardImage,
    },
    ClipboardFiles {
        gesture: u64,
        files: Vec<ClipboardFile>,
    },
    ClipboardFailed {
        unavailable: bool,
    },
    FrameReady,
    Disconnected,
    Failed(Failure),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasteKey {
    V,
    Insert,
}

enum Command {
    Input(Input),
    ExpectCopy {
        gesture: u64,
        focus: u64,
        text_only: bool,
    },
    Share {
        data: clipboard::Content,
        key: Option<PasteKey>,
        focus: u64,
        _slot: OwnedSemaphorePermit,
    },
}

#[derive(Clone)]
pub struct InputSender {
    tx: Sender<Command>,
    cancel: Sender<()>,
    focus: watch::Sender<u64>,
    clipboard_slots: Arc<Semaphore>,
}

impl InputSender {
    fn new(tx: Sender<Command>, cancel: Sender<()>, focus: watch::Sender<u64>) -> Self {
        Self {
            tx,
            cancel,
            focus,
            clipboard_slots: Arc::new(Semaphore::new(4)),
        }
    }

    pub fn send(&self, input: Input) -> bool {
        // Keep space for key-up and focus changes while waiting for the
        // server to acknowledge a clipboard offer.
        if matches!(input, Input::MouseMove { .. }) && self.tx.len() >= 224 {
            return false;
        }
        if matches!(input, Input::ReleaseAll | Input::CtrlAltDel) {
            // Revoke pending clipboard grants even while input waits for a peer ACK.
            self.focus
                .send_modify(|epoch| *epoch = epoch.wrapping_add(1));
        }
        match self.tx.try_send(Command::Input(input)) {
            Ok(()) => true,
            Err(
                TrySendError::Full(Command::Input(Input::MouseMove { .. }))
                | TrySendError::Closed(_),
            ) => false,
            Err(TrySendError::Full(_)) => {
                // A lost key-up could leave a remote modifier or mouse button down.
                self.cancel.close();
                false
            }
        }
    }

    /// Queue the exact text authorized by a local paste action. No callback
    /// from a server can access or refresh the system clipboard.
    pub fn share_text(&self, text: SecretString, key: Option<PasteKey>) -> bool {
        clipboard::valid_text(text.expose_secret())
            && self.share(clipboard::Content::Text(text), key)
    }

    pub fn share_image(&self, image: ClipboardImage, key: Option<PasteKey>) -> bool {
        self.share(clipboard::Content::Bitmap(image), key)
    }

    /// Submit the exact snapshot approved by the user. The peer can only
    /// read from this snapshot, never access a path on the local machine.
    pub fn share_files(&self, files: Vec<ClipboardFile>, key: Option<PasteKey>) -> bool {
        ClipboardFile::valid_batch(&files) && self.share(clipboard::Content::Files(files), key)
    }

    fn share(&self, data: clipboard::Content, key: Option<PasteKey>) -> bool {
        let focus = *self.focus.borrow();
        // Bound queued clipboard data independently of mouse and key traffic.
        let permits = match data {
            clipboard::Content::Text(_) => 1,
            clipboard::Content::Bitmap(_) | clipboard::Content::Files(_) => 4,
        };
        let Ok(slot) = self.clipboard_slots.clone().try_acquire_many_owned(permits) else {
            return false;
        };
        self.tx
            .try_send(Command::Share {
                data,
                key,
                focus,
                _slot: slot,
            })
            .is_ok()
    }

    /// Arm one remote copy before forwarding the corresponding key press.
    pub fn expect_copy(&self, gesture: u64) -> bool {
        self.arm_copy(gesture, false)
    }

    /// Alternate shortcuts such as Cut do not authorize a file download.
    pub fn expect_text_copy(&self, gesture: u64) -> bool {
        self.arm_copy(gesture, true)
    }

    fn arm_copy(&self, gesture: u64, text_only: bool) -> bool {
        let focus = *self.focus.borrow();
        self.tx
            .try_send(Command::ExpectCopy {
                gesture,
                focus,
                text_only,
            })
            .is_ok()
    }
}

#[derive(Default)]
struct Shared {
    frame: Mutex<Option<Frame>>,
    prompt: Mutex<Option<oneshot::Sender<oneshot::Receiver<()>>>>,
}

struct Worker {
    shared: Arc<Shared>,
    events: Sender<Event>,
    input: Receiver<Command>,
    focus: watch::Receiver<u64>,
    display: watch::Receiver<Option<(u16, u16)>>,
}

impl Worker {
    fn notify(&self, event: Event) -> Result<(), Failure> {
        self.events.try_send(event).map_err(|_| Failure::Closed)
    }

    fn publish(&self, frame: Frame) -> Result<(), Failure> {
        let previous = self
            .shared
            .frame
            .lock()
            .map_err(|_| Failure::Closed)?
            .replace(frame);
        if previous.is_none() {
            self.notify(Event::FrameReady)?;
        }
        Ok(())
    }

    async fn approve(&self, event: Event) -> Result<(), Failure> {
        let (tx, rx) = oneshot::channel();
        *self.shared.prompt.lock().map_err(|_| Failure::Closed)? = Some(tx);
        self.notify(event)?;
        let approval = tokio::time::timeout(std::time::Duration::from_secs(120), rx)
            .await
            .map_err(|_| Failure::Timeout)?
            .map_err(|_| Failure::Closed)?;
        approval.await.map_err(|_| Failure::Closed)
    }
}

/// Drop closes the connection, including during negotiation or certificate review.
pub struct Connection {
    input: InputSender,
    display: watch::Sender<Option<(u16, u16)>>,
    events: Receiver<Event>,
    shared: Arc<Shared>,
}

impl Connection {
    pub fn start(config: Config) -> Result<Self, Failure> {
        Self::spawn(config, None)
    }

    /// The caller owns endpoint selection and SSH authentication. The original
    /// RDP host remains the TLS and CredSSP identity. Never retry over TCP.
    pub fn start_over<S>(
        config: Config,
        open: impl Future<Output = Result<S, Failure>> + Send + 'static,
    ) -> Result<Self, Failure>
    where
        S: AsyncRead + AsyncWrite + Send + Sync + Unpin + 'static,
    {
        Self::spawn(
            config,
            Some(Box::pin(async move { Ok(Box::new(open.await?) as Socket) })),
        )
    }

    fn spawn(mut config: Config, tunnel: Option<Tunnel>) -> Result<Self, Failure> {
        config.validate()?;
        let (tx, input) = async_channel::bounded(256);
        let (cancel, cancelled) = async_channel::bounded(1);
        let (focus, focus_rx) = watch::channel(0);
        let (display, display_rx) = watch::channel(None);
        // Bound clipboard data even if the UI is temporarily unresponsive.
        let (events, rx) = async_channel::bounded(12);
        let shared = Arc::new(Shared::default());
        let worker = Worker {
            shared: shared.clone(),
            input,
            events,
            focus: focus_rx,
            display: display_rx,
        };
        std::thread::Builder::new()
            .name("shellpp-rdp".into())
            .spawn(move || {
                // Third-party wire traces may contain credentials, input or screen contents.
                let _silent =
                    tracing::subscriber::set_default(tracing::subscriber::NoSubscriber::default());
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let runtime = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .map_err(|_| Failure::Unavailable)?;
                    let result = runtime.block_on(async {
                        tokio::select! {
                            biased;
                            _ = cancelled.recv() => Err(Failure::Closed),
                            result = session::run(config, tunnel, &worker) => result,
                        }
                    });
                    runtime.shutdown_background();
                    result
                }))
                .unwrap_or(Err(Failure::Protocol));
                let _ = worker.notify(match result {
                    Ok(()) => Event::Disconnected,
                    Err(failure) => Event::Failed(failure),
                });
            })
            .map_err(|_| Failure::Unavailable)?;
        Ok(Self {
            input: InputSender::new(tx, cancel, focus),
            display,
            events: rx,
            shared,
        })
    }

    pub fn input(&self) -> InputSender {
        self.input.clone()
    }

    pub fn events(&self) -> Receiver<Event> {
        self.events.clone()
    }

    /// Ask for one primary monitor. A resize is best effort. Use the actual
    /// frame size for painting and input until the server changes it.
    /// A window drag only replaces the latest size, never keyboard input.
    pub fn resize(&self, width: u16, height: u16) -> bool {
        if width < 200 || height < 200 || !width.is_multiple_of(2) || !valid_size(width, height) {
            return false;
        }
        self.display.send_if_modified(|current| {
            let previous = current.replace((width, height));
            previous != *current
        });
        !self.display.is_closed()
    }

    pub fn accept_certificate(&self) -> bool {
        self.accept_certificate_if(|| Ok(())).is_ok()
    }

    /// Reserve a live request before changing local trust. Login remains
    /// blocked until the caller has successfully checked or saved the pin.
    pub fn accept_certificate_if(
        &self,
        confirm: impl FnOnce() -> Result<(), Failure>,
    ) -> Result<(), Failure> {
        let request = self
            .shared
            .prompt
            .lock()
            .ok()
            .and_then(|mut request| request.take())
            .ok_or(Failure::Closed)?;
        let (approve, approval) = oneshot::channel();
        request.send(approval).map_err(|_| Failure::Closed)?;
        confirm()?;
        approve.send(()).map_err(|_| Failure::Closed)
    }

    pub fn take_frame(&self) -> Option<Frame> {
        self.shared.frame.lock().ok()?.take()
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.input.cancel.close();
        self.input.tx.close();
    }
}

macro_rules! redacted {
    ($($name:ident),*) => {$(
        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.debug_struct(stringify!($name)).finish_non_exhaustive()
            }
        }
    )*};
}
redacted!(Config, Frame, Input, InputSender, Connection);
