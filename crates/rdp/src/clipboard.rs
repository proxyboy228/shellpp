//! Text-only CLIPRDR. This worker never holds a system clipboard handle.
//! Callbacks record work to perform after IronRDP's own protocol replies.
use std::time::Duration;
use tokio::time::Instant;
use zeroize::Zeroizing;

use ironrdp::cliprdr::CliprdrClient;
use ironrdp::cliprdr::backend::CliprdrBackend;
use ironrdp::cliprdr::pdu::{
    ClipboardFormat, ClipboardFormatId, ClipboardGeneralCapabilityFlags, FileContentsRequest,
    FileContentsResponse, FormatDataRequest, FormatDataResponse, LockDataId,
};
use ironrdp::session::ActiveStage;
use secrecy::{ExposeSecret, SecretString};

use crate::{Event, Failure, PasteKey, Worker};

/// Limit text in UTF-8 before conversion to UTF-16LE and CRLF.
pub const MAX_TEXT_BYTES: usize = 256 * 1024;
const MAX_WIRE_BYTES: usize = MAX_TEXT_BYTES * 4 + 2;
const TEXT: ClipboardFormatId = ClipboardFormatId::CF_UNICODETEXT;
const OFFER_LIFETIME: Duration = Duration::from_secs(30);

pub(super) fn valid_text(text: &str) -> bool {
    !text.is_empty() && text.len() <= MAX_TEXT_BYTES && !text.contains('\0')
}

fn decode(response: FormatDataResponse<'_>) -> Option<SecretString> {
    let bytes = response.data();
    if response.is_error() || bytes.len() > MAX_WIRE_BYTES || !bytes.len().is_multiple_of(2) {
        return None;
    }
    let bytes = bytes.strip_suffix(&[0, 0])?;
    let units = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .copied()
        .map(u16::from_le_bytes);
    let decoded = Zeroizing::new(
        char::decode_utf16(units)
            .collect::<Result<String, _>>()
            .ok()?,
    );
    let text = decoded.replace("\r\n", "\n");
    valid_text(&text).then(|| text.into())
}

#[derive(Default, Debug)]
struct TextBackend {
    initialize: bool,
    ready: bool,
    request: Option<ClipboardFormatId>,
    local: Option<(SecretString, Instant)>,
    // At most one outstanding request. A newer offer invalidates its reply.
    waiting: Option<Instant>,
    obsolete: bool,
    fetch: bool,
    incoming: Option<(u64, SecretString)>,
    copy_started: Option<(u64, Instant)>,
    focus: u64,
    pending: Option<(Instant, Option<PasteKey>)>,
    confirmed: Option<PasteKey>,
    failure: Option<bool>,
    stopped: bool,
}

ironrdp::core::impl_as_any!(TextBackend);

impl TextBackend {
    fn sync_focus(&mut self, current: u64) {
        if self.focus != current {
            self.focus = current;
            self.invalidate_remote();
            self.copy_started = None;
            self.local = None;
            self.confirmed = None;
        }
    }

    fn share(&mut self, text: SecretString, key: Option<PasteKey>) {
        self.invalidate_remote();
        self.copy_started = None;
        let now = Instant::now();
        self.local = Some((text, now + OFFER_LIFETIME));
        self.pending = Some((now + Duration::from_secs(2), key));
    }

    fn poll(&mut self, focus: u64) -> Turn {
        self.sync_focus(focus);
        let now = Instant::now();
        if self.pending.is_some_and(|(deadline, _)| now >= deadline)
            || self.waiting.is_some_and(|deadline| now >= deadline)
        {
            // FormatListResponse carries no ID. A late reply must never
            // acknowledge the next paste on this connection.
            self.pending = None;
            self.waiting = None;
            self.confirmed = None;
            self.local = None;
            self.stopped = true;
            self.failure = Some(true);
            self.copy_started = None;
            self.invalidate_remote();
        }
        if self
            .local
            .as_ref()
            .is_some_and(|(_, expires)| now >= *expires)
        {
            self.local = None;
            self.confirmed = None;
        }
        Turn {
            deadline: [
                self.pending.map(|p| p.0),
                self.waiting,
                self.local.as_ref().map(|p| p.1),
            ]
            .into_iter()
            .flatten()
            .min(),
            blocked: self.pending.is_some() && self.local.is_some(),
            paste: self.confirmed.take(),
        }
    }

    fn invalidate_remote(&mut self) {
        self.obsolete = self.waiting.is_some();
        self.fetch = false;
        self.incoming = None;
    }

    fn response(&self, format: ClipboardFormatId) -> FormatDataResponse<'static> {
        if format == TEXT
            && let Some((text, expires)) = &self.local
            && Instant::now() < *expires
        {
            let lf = Zeroizing::new(text.expose_secret().replace("\r\n", "\n"));
            let text = Zeroizing::new(lf.replace('\n', "\r\n"));
            return FormatDataResponse::new_unicode_string(&text);
        }
        FormatDataResponse::new_error()
    }
}

impl CliprdrBackend for TextBackend {
    fn max_message_size(&self) -> Option<usize> {
        Some(MAX_WIRE_BYTES + 8)
    }
    fn temporary_directory(&self) -> &str {
        ""
    }
    fn client_capabilities(&self) -> ClipboardGeneralCapabilityFlags {
        ClipboardGeneralCapabilityFlags::USE_LONG_FORMAT_NAMES
    }
    fn on_ready(&mut self) {
        self.ready = true;
    }
    fn on_request_format_list(&mut self) {
        self.initialize = true;
    }
    fn on_format_list_response(&mut self, ok: bool) {
        if let Some((until, key)) = self.pending
            && Instant::now() < until
        {
            self.pending = None;
            if self.local.is_some() {
                if ok {
                    self.confirmed = key;
                } else {
                    self.local = None;
                    self.failure = Some(false);
                }
            }
        }
    }
    fn on_process_negotiated_capabilities(&mut self, _: ClipboardGeneralCapabilityFlags) {}
    fn on_remote_empty_copy(&mut self) {
        self.on_remote_copy(&[]);
    }
    fn on_remote_copy(&mut self, formats: &[ClipboardFormat]) {
        self.invalidate_remote();
        if self.local.take().is_some() && self.pending.is_some() {
            self.failure = Some(false);
        }
        self.confirmed = None;
        self.fetch = self
            .copy_started
            .is_some_and(|(_, start)| start.elapsed() < Duration::from_secs(5))
            && formats.iter().any(|f| f.id() == TEXT);
    }
    fn on_format_data_request(&mut self, request: FormatDataRequest) {
        self.request = Some(request.format);
    }
    fn on_format_data_response(&mut self, response: FormatDataResponse<'_>) {
        if self.waiting.take().is_some()
            && !self.obsolete
            && let Some((gesture, start)) = self.copy_started.take()
            && start.elapsed() < Duration::from_secs(5)
        {
            self.incoming = decode(response).map(|text| (gesture, text));
        }
        self.obsolete = false;
    }
    fn on_file_contents_request(&mut self, _: FileContentsRequest) {}
    fn on_file_contents_response(&mut self, _: FileContentsResponse<'_>) {}
    fn on_lock(&mut self, _: LockDataId) {}
    fn on_unlock(&mut self, _: LockDataId) {}
}

pub(super) fn channel() -> CliprdrClient {
    CliprdrClient::new(Box::<TextBackend>::default())
}

#[cfg(test)]
mod tests;

pub(super) fn copy_window(stage: &mut ActiveStage, focus: u64, gesture: u64) {
    if let Some(backend) = stage
        .get_svc_processor_mut::<CliprdrClient>()
        .and_then(|channel| channel.downcast_backend_mut::<TextBackend>())
    {
        backend.sync_focus(focus);
        backend.invalidate_remote();
        backend.copy_started = (!backend.stopped).then(|| (gesture, Instant::now()));
    }
}

pub(super) fn offer(
    stage: &mut ActiveStage,
    focus: u64,
    text: SecretString,
    key: Option<PasteKey>,
) -> Result<Option<Vec<u8>>, Failure> {
    let Some(channel) = stage
        .get_svc_processor_mut::<CliprdrClient>()
        .filter(|c| c.is_ready())
    else {
        return Ok(None);
    };
    let backend = channel
        .downcast_backend_mut::<TextBackend>()
        .ok_or(Failure::Protocol)?;
    if backend.stopped || backend.pending.is_some() {
        return Ok(None);
    }
    backend.sync_focus(focus);
    backend.share(text, key);
    let messages = channel
        .initiate_copy(&[ClipboardFormat::new(TEXT)])
        .map_err(|_| Failure::Protocol)?;
    stage
        .process_svc_processor_messages(messages)
        .map(Some)
        .map_err(|_| Failure::Protocol)
}

#[derive(Default)]
pub(super) struct Turn {
    pub deadline: Option<Instant>,
    pub blocked: bool,
    pub paste: Option<PasteKey>,
}

pub(super) fn poll(stage: &mut ActiveStage, worker: &Worker, focus: u64) -> Result<Turn, Failure> {
    let Some(backend) = stage
        .get_svc_processor_mut::<CliprdrClient>()
        .and_then(|c| c.downcast_backend_mut::<TextBackend>())
    else {
        return Ok(Turn::default());
    };
    let turn = backend.poll(focus);
    if let Some(unavailable) = backend.failure.take() {
        worker.notify(Event::ClipboardFailed { unavailable })?;
    }
    Ok(turn)
}

pub(super) fn drain(stage: &mut ActiveStage, worker: &Worker) -> Result<Option<Vec<u8>>, Failure> {
    let Some(channel) = stage.get_svc_processor_mut::<CliprdrClient>() else {
        return Ok(None);
    };
    let active = channel.is_ready();
    let backend = channel
        .downcast_backend_mut::<TextBackend>()
        .ok_or(Failure::Protocol)?;
    backend.sync_focus(*worker.focus.borrow());
    if std::mem::take(&mut backend.ready) {
        worker.notify(Event::ClipboardReady)?;
    }
    if let Some((gesture, text)) = backend.incoming.take()
        && worker.events.len() < 4
    {
        worker.notify(Event::ClipboardText { gesture, text })?;
    }
    let messages = if std::mem::take(&mut backend.initialize) {
        // Never announce the user's existing clipboard when connecting.
        channel.initiate_copy(&[])
    } else if !active {
        return Ok(None);
    } else if let Some(format) = backend.request.take() {
        let response = backend.response(format);
        channel.submit_format_data(response)
    } else if backend.fetch && backend.waiting.is_none() {
        backend.fetch = false;
        backend.waiting = Some(Instant::now() + Duration::from_secs(5));
        channel.initiate_paste(TEXT)
    } else {
        return Ok(None);
    }
    .map_err(|_| Failure::Protocol)?;
    stage
        .process_svc_processor_messages(messages)
        .map(Some)
        .map_err(|_| Failure::Protocol)
}
