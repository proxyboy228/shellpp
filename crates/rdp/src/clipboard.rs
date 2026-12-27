//! Opt-in CLIPRDR. This worker never holds a system clipboard handle.
//! Callbacks record work to perform after IronRDP's own protocol replies.
use std::time::Duration;
use tokio::time::Instant;
use zeroize::Zeroizing;

use ironrdp::cliprdr::CliprdrClient;
use ironrdp::cliprdr::backend::CliprdrBackend;
use ironrdp::cliprdr::pdu::{
    ClipboardFormat, ClipboardFormatId, ClipboardGeneralCapabilityFlags, ClipboardPdu,
    FileContentsRequest, FileContentsResponse, FormatDataRequest, FormatDataResponse, LockDataId,
};
use ironrdp::session::ActiveStage;
use secrecy::{ExposeSecret, SecretString};

use crate::{Event, Failure, PasteKey, Worker};
mod bitmap;
mod channel;
mod files;
pub use bitmap::ClipboardImage;
pub use files::ClipboardFile;

#[derive(Debug)]
pub(super) enum Content {
    Text(SecretString),
    Bitmap(ClipboardImage),
    Files(Vec<ClipboardFile>),
}

/// Limit text in UTF-8 before conversion to UTF-16LE and CRLF.
pub const MAX_TEXT_BYTES: usize = 256 * 1024;
const MAX_WIRE_BYTES: usize = MAX_TEXT_BYTES * 4 + 2;
const TEXT: ClipboardFormatId = ClipboardFormatId::CF_UNICODETEXT;
const DIB: ClipboardFormatId = ClipboardFormatId::CF_DIB;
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
struct ClipboardBackend {
    initialize: bool,
    ready: bool,
    reported_files: Option<bool>,
    request: Option<ClipboardFormatId>,
    images: bool,
    files: bool,
    file_streaming: bool,
    upload: files::Upload,
    file_request: Option<FileContentsRequest>,
    download: Option<files::Download>,
    stream_id: u32,
    local: Option<(Content, Instant)>,
    // At most one outstanding request. A newer offer invalidates its reply.
    waiting: Option<Instant>,
    obsolete: bool,
    fetch: Option<ClipboardFormatId>,
    requested: Option<ClipboardFormatId>,
    incoming: Option<Event>,
    copy_started: Option<(u64, Instant)>,
    text_only: bool,
    focus: u64,
    pending: Option<(Instant, Option<PasteKey>)>,
    confirmed: Option<PasteKey>,
    failure: Option<bool>,
    stopped: bool,
}

ironrdp::core::impl_as_any!(ClipboardBackend);

impl ClipboardBackend {
    fn ready_event(&mut self) -> Option<Event> {
        if !self.ready || self.stopped || self.reported_files == Some(self.file_streaming) {
            return None;
        }
        self.reported_files = Some(self.file_streaming);
        Some(Event::ClipboardReady {
            files: self.file_streaming,
        })
    }

    fn sync_focus(&mut self, current: u64) {
        if self.focus != current {
            self.focus = current;
            self.invalidate_remote();
            self.copy_started = None;
            self.local = None;
            self.confirmed = None;
        }
    }

    fn share(&mut self, data: Content, key: Option<PasteKey>) {
        self.invalidate_remote();
        self.copy_started = None;
        let now = Instant::now();
        self.upload = files::Upload::default();
        let lifetime = if matches!(data, Content::Files(_)) {
            ClipboardFile::COPY_TIMEOUT
        } else {
            OFFER_LIFETIME
        };
        self.local = Some((data, now + lifetime));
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
        self.expire_download(now);
        Turn {
            deadline: [
                self.pending.map(|p| p.0),
                self.waiting,
                self.local.as_ref().map(|p| p.1),
                self.download.as_ref().map(|d| d.deadline),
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
        self.fetch = None;
        self.incoming = None;
        self.download = None;
    }

    fn response(&mut self, format: ClipboardFormatId) -> FormatDataResponse<'static> {
        let Some((content, expires)) = &self.local else {
            return FormatDataResponse::new_error();
        };
        if Instant::now() >= *expires {
            return FormatDataResponse::new_error();
        }
        if format == TEXT
            && let Content::Text(text) = content
        {
            let lf = Zeroizing::new(text.expose_secret().replace("\r\n", "\n"));
            let text = Zeroizing::new(lf.replace('\n', "\r\n"));
            return FormatDataResponse::new_unicode_string(&text);
        }
        if self.images
            && format == DIB
            && let Content::Bitmap(image) = content
        {
            return FormatDataResponse::new_data(image.dib());
        }
        if self.file_streaming
            && self.pending.is_none()
            && let Content::Files(files) = content
        {
            return self.upload.describe(files, format);
        }
        FormatDataResponse::new_error()
    }

    fn file_response(&mut self, request: FileContentsRequest) -> FileContentsResponse<'static> {
        if self.file_streaming
            && self.pending.is_none()
            && let Some((Content::Files(files), expires)) = &self.local
            && Instant::now() < *expires
            && let Some(response) = self.upload.read(files, &request)
        {
            return response;
        }
        FileContentsResponse::new_error(request.stream_id)
    }

    fn expire_download(&mut self, now: Instant) {
        if self.download.as_ref().is_some_and(|d| now >= d.deadline) {
            self.download = None;
            self.failure = Some(false);
        }
    }

    fn next_file_request(&mut self) -> Option<FileContentsRequest> {
        self.expire_download(Instant::now());
        let transfer = self.download.as_mut()?;
        if transfer.waiting() {
            return None;
        }
        let Some(id) = self.stream_id.checked_add(1) else {
            self.download = None;
            self.failure = Some(false);
            return None;
        };
        if let Some(request) = transfer.next(id) {
            self.stream_id = id;
            return Some(request);
        }
        let done = self.download.take()?;
        self.incoming = Some(Event::ClipboardFiles {
            gesture: done.gesture,
            files: done.finish(),
        });
        None
    }
}

impl CliprdrBackend for ClipboardBackend {
    fn max_message_size(&self) -> Option<usize> {
        Some(
            if self.images {
                bitmap::MAX_BITMAP_BYTES
            } else {
                MAX_WIRE_BYTES
            } + 8,
        )
    }
    fn temporary_directory(&self) -> &str {
        ""
    }
    fn client_capabilities(&self) -> ClipboardGeneralCapabilityFlags {
        let mut flags = ClipboardGeneralCapabilityFlags::USE_LONG_FORMAT_NAMES;
        if self.files {
            flags |= ClipboardGeneralCapabilityFlags::STREAM_FILECLIP_ENABLED
                | ClipboardGeneralCapabilityFlags::FILECLIP_NO_FILE_PATHS;
        }
        flags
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
    fn on_process_negotiated_capabilities(&mut self, flags: ClipboardGeneralCapabilityFlags) {
        self.file_streaming = self.files
            && flags.contains(
                ClipboardGeneralCapabilityFlags::STREAM_FILECLIP_ENABLED
                    | ClipboardGeneralCapabilityFlags::USE_LONG_FORMAT_NAMES,
            );
        if !self.file_streaming {
            self.download = None;
            if self.fetch.is_some_and(|id| id.value() > 0xff) {
                self.fetch = None;
            }
            if self.requested.is_some_and(|id| id.value() > 0xff) {
                // Still consume the outstanding, untagged reply in order.
                self.obsolete = true;
            }
            if matches!(self.incoming, Some(Event::ClipboardFiles { .. })) {
                self.incoming = None;
            }
            if matches!(self.local, Some((Content::Files(_), _))) {
                self.local = None;
                self.confirmed = None;
                self.failure = Some(false);
            }
        }
    }
    fn on_remote_empty_copy(&mut self) {
        self.on_remote_copy(&[]);
    }
    fn on_remote_copy(&mut self, formats: &[ClipboardFormat]) {
        self.invalidate_remote();
        if self.local.take().is_some() && self.pending.is_some() {
            self.failure = Some(false);
        }
        self.confirmed = None;
        if self
            .copy_started
            .is_some_and(|(_, start)| start.elapsed() < Duration::from_secs(5))
        {
            self.fetch = if !self.text_only
                && self.files
                && let Some(id) = files::remote_format(formats)
            {
                if self.file_streaming && id.value() > 0xff {
                    Some(id)
                } else {
                    self.failure = Some(false);
                    self.copy_started = None;
                    None
                }
            } else if formats.iter().any(|f| f.id() == TEXT) {
                Some(TEXT)
            } else if !self.text_only && self.images && formats.iter().any(|f| f.id() == DIB) {
                Some(DIB)
            } else {
                None
            };
        }
    }
    fn on_format_data_request(&mut self, request: FormatDataRequest) {
        self.request = Some(request.format);
    }
    fn on_format_data_response(&mut self, response: FormatDataResponse<'_>) {
        let format = self.requested.take();
        if self.waiting.take().is_some()
            && !self.obsolete
            && let Some((gesture, start)) = self.copy_started.take()
            && start.elapsed() < Duration::from_secs(5)
        {
            self.incoming = match format {
                Some(TEXT) => decode(response).map(|text| Event::ClipboardText { gesture, text }),
                Some(DIB) if self.images && !response.is_error() => {
                    ClipboardImage::from_dib(response.data())
                        .map(|image| Event::ClipboardImage { gesture, image })
                }
                Some(id) if id.value() > 0xff && self.file_streaming => {
                    self.download = files::Download::start(gesture, start, &response);
                    if self.download.is_none() {
                        self.failure = Some(false);
                    }
                    None
                }
                _ => None,
            };
        }
        self.obsolete = false;
    }
    fn on_file_contents_request(&mut self, request: FileContentsRequest) {
        self.file_request = Some(request);
    }
    fn on_file_contents_response(&mut self, response: FileContentsResponse<'_>) {
        if let Some(transfer) = self.download.as_mut()
            && !transfer.accept(response)
        {
            self.download = None;
            self.failure = Some(false);
        }
    }
    fn on_lock(&mut self, _: LockDataId) {}
    fn on_unlock(&mut self, _: LockDataId) {}
}

pub(super) fn channel(images: bool, files: bool) -> channel::Channel {
    channel::Channel(CliprdrClient::new(Box::new(ClipboardBackend {
        images,
        files,
        ..Default::default()
    })))
}

#[cfg(test)]
mod tests;

pub(super) fn copy_window(stage: &mut ActiveStage, focus: u64, gesture: u64, text_only: bool) {
    if let Some(backend) = channel::client(stage)
        .and_then(|channel| channel.downcast_backend_mut::<ClipboardBackend>())
    {
        backend.sync_focus(focus);
        backend.invalidate_remote();
        if matches!(backend.local, Some((Content::Files(_), _))) {
            backend.local = None;
        }
        backend.copy_started = (!backend.stopped).then(|| (gesture, Instant::now()));
        backend.text_only = text_only;
    }
}

pub(super) fn offer(
    stage: &mut ActiveStage,
    focus: u64,
    data: Content,
    key: Option<PasteKey>,
) -> Result<Option<Vec<u8>>, Failure> {
    let Some(channel) = channel::client(stage).filter(|c| c.is_ready()) else {
        return Ok(None);
    };
    let backend = channel
        .downcast_backend_mut::<ClipboardBackend>()
        .ok_or(Failure::Protocol)?;
    if backend.stopped || backend.pending.is_some() {
        return Ok(None);
    }
    backend.sync_focus(focus);
    let formats = match &data {
        Content::Text(_) => vec![ClipboardFormat::new(TEXT)],
        Content::Bitmap(_) if backend.images => vec![ClipboardFormat::new(DIB)],
        Content::Files(_) if backend.file_streaming => files::formats().into(),
        _ => return Ok(None),
    };
    backend.share(data, key);
    let messages = channel
        .initiate_copy(&formats)
        .map_err(|_| Failure::Protocol)?;
    channel::frame(stage, messages)
}

#[derive(Default)]
pub(super) struct Turn {
    pub deadline: Option<Instant>,
    pub blocked: bool,
    pub paste: Option<PasteKey>,
}

pub(super) fn poll(stage: &mut ActiveStage, worker: &Worker, focus: u64) -> Result<Turn, Failure> {
    let Some(backend) =
        channel::client(stage).and_then(|c| c.downcast_backend_mut::<ClipboardBackend>())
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
    let Some(channel) = channel::client(stage) else {
        return Ok(None);
    };
    let active = channel.is_ready();
    let backend = channel
        .downcast_backend_mut::<ClipboardBackend>()
        .ok_or(Failure::Protocol)?;
    backend.sync_focus(*worker.focus.borrow());
    if let Some(event) = backend.ready_event() {
        worker.notify(event)?;
    }
    let file_request = backend.next_file_request();
    if let Some(event) = backend.incoming.take()
        && worker.events.len() < 4
    {
        worker.notify(event)?;
    }
    let messages = if std::mem::take(&mut backend.initialize) {
        // Never announce the user's existing clipboard when connecting.
        channel.initiate_copy(&[])
    } else if !active {
        return Ok(None);
    } else if let Some(format) = backend.request.take() {
        let response = backend.response(format);
        channel.submit_format_data(response)
    } else if let Some(request) = backend.file_request.take() {
        let response = backend.file_response(request);
        channel.submit_file_contents(response)
    } else if let Some(request) = file_request {
        Ok(channel::file_request(ClipboardPdu::FileContentsRequest(
            request,
        )))
    } else if backend.waiting.is_none()
        && let Some(format) = backend.fetch.take()
    {
        backend.requested = Some(format);
        backend.waiting = Some(Instant::now() + Duration::from_secs(5));
        if format == TEXT || format == DIB {
            channel.initiate_paste(format)
        } else {
            // Ask for the raw descriptors. IronRDP's initiate_paste for
            // FileGroupDescriptorW rewrites and caches paths before delivery.
            Ok(channel::file_request(ClipboardPdu::FormatDataRequest(
                FormatDataRequest { format },
            )))
        }
    } else {
        return Ok(None);
    }
    .map_err(|_| Failure::Protocol)?;
    channel::frame(stage, messages)
}
