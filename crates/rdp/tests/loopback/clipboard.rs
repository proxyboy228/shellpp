//! Server-side test clipboard. No OS clipboard is read or written.
use ironrdp::cliprdr::backend::{ClipboardMessage, CliprdrBackend, CliprdrBackendFactory};
use ironrdp::cliprdr::pdu::{
    ClipboardFormat, ClipboardFormatId, ClipboardGeneralCapabilityFlags, FileContentsRequest,
    FileContentsResponse, FormatDataRequest, FormatDataResponse, LockDataId,
};
use ironrdp_server::{CliprdrServerFactory, ServerEvent, ServerEventSender};
use tokio::sync::mpsc::UnboundedSender;

const TEXT: ClipboardFormatId = ClipboardFormatId::CF_UNICODETEXT;
const REMOTE: &str = "Копия с сервера\r\nRemote 🖥";

#[derive(Clone, Debug)]
pub(super) struct Peer {
    sender: Option<UnboundedSender<ServerEvent>>,
    observed: async_channel::Sender<String>,
}

impl Peer {
    pub(super) fn new(observed: async_channel::Sender<String>) -> Self {
        Self {
            sender: None,
            observed,
        }
    }

    fn send(&self, message: ClipboardMessage) {
        self.sender
            .as_ref()
            .unwrap()
            .send(ServerEvent::Clipboard(message))
            .unwrap();
    }
}

impl ServerEventSender for Peer {
    fn set_sender(&mut self, sender: UnboundedSender<ServerEvent>) {
        self.sender = Some(sender);
    }
}

impl CliprdrBackendFactory for Peer {
    fn build_cliprdr_backend(&self) -> Box<dyn CliprdrBackend> {
        Box::new(self.clone())
    }
}

impl CliprdrServerFactory for Peer {}

ironrdp::core::impl_as_any!(Peer);

impl CliprdrBackend for Peer {
    fn temporary_directory(&self) -> &str {
        ""
    }
    fn client_capabilities(&self) -> ClipboardGeneralCapabilityFlags {
        ClipboardGeneralCapabilityFlags::USE_LONG_FORMAT_NAMES
    }
    fn on_ready(&mut self) {}
    fn on_request_format_list(&mut self) {}
    fn on_process_negotiated_capabilities(&mut self, _: ClipboardGeneralCapabilityFlags) {}
    fn on_remote_copy(&mut self, formats: &[ClipboardFormat]) {
        if formats.is_empty() {
            self.observed.try_send("empty at startup".into()).unwrap();
        } else {
            assert_eq!(formats.len(), 1);
            assert_eq!(formats[0].id(), TEXT);
            self.send(ClipboardMessage::SendInitiatePaste(TEXT));
        }
    }
    fn on_format_data_request(&mut self, request: FormatDataRequest) {
        assert_eq!(request.format, TEXT);
        self.send(ClipboardMessage::SendFormatData(
            FormatDataResponse::new_unicode_string(REMOTE),
        ));
    }
    fn on_format_data_response(&mut self, response: FormatDataResponse<'_>) {
        assert!(!response.is_error());
        self.observed
            .try_send(response.to_unicode_string().unwrap())
            .unwrap();
    }
    fn on_file_contents_request(&mut self, _: FileContentsRequest) {
        panic!("no file sharing");
    }
    fn on_file_contents_response(&mut self, _: FileContentsResponse<'_>) {
        panic!("no file sharing");
    }
    fn on_lock(&mut self, _: LockDataId) {}
    fn on_unlock(&mut self, _: LockDataId) {}
}

pub(super) fn announce(sender: &UnboundedSender<ServerEvent>) {
    sender
        .send(ServerEvent::Clipboard(ClipboardMessage::SendInitiateCopy(
            vec![ClipboardFormat::new(TEXT)],
        )))
        .unwrap();
}
