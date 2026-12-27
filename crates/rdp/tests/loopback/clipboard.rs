//! Server-side test clipboard. No OS clipboard is read or written.
use ironrdp::cliprdr::backend::{ClipboardMessage, CliprdrBackend, CliprdrBackendFactory};
use ironrdp::cliprdr::pdu::{
    ClipboardFormat, ClipboardFormatId, ClipboardFormatName, ClipboardGeneralCapabilityFlags,
    FileContentsFlags, FileContentsRequest, FileContentsResponse, FileDescriptor,
    FormatDataRequest, FormatDataResponse, LockDataId,
};
use ironrdp_server::{CliprdrServerFactory, ServerEvent, ServerEventSender};
use shellpp_rdp::{ClipboardFile, Event, Input, InputSender, PasteKey};
use tokio::sync::mpsc::UnboundedSender;

const TEXT: ClipboardFormatId = ClipboardFormatId::CF_UNICODETEXT;
const DIB: ClipboardFormatId = ClipboardFormatId::CF_DIB;

fn bitmap() -> Vec<u8> {
    let mut bytes = vec![0; 40];
    bytes[0] = 40;
    bytes[4] = 1;
    bytes[8] = 1;
    bytes[12] = 1;
    bytes[14] = 32;
    bytes[20] = 4;
    bytes.extend_from_slice(&[50, 25, 10, 0]);
    bytes
}
const REMOTE: &str = "Копия с сервера\r\nRemote 🖥";

#[derive(Clone, Debug)]
pub(super) struct Peer {
    sender: Option<UnboundedSender<ServerEvent>>,
    observed: async_channel::Sender<String>,
    files: bool,
}

impl Peer {
    pub(super) fn new(observed: async_channel::Sender<String>, files: bool) -> Self {
        Self {
            sender: None,
            observed,
            files,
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
        if !self.files {
            return ClipboardGeneralCapabilityFlags::USE_LONG_FORMAT_NAMES;
        }
        ClipboardGeneralCapabilityFlags::USE_LONG_FORMAT_NAMES
            | ClipboardGeneralCapabilityFlags::STREAM_FILECLIP_ENABLED
            | ClipboardGeneralCapabilityFlags::FILECLIP_NO_FILE_PATHS
    }
    fn on_ready(&mut self) {}
    fn on_request_format_list(&mut self) {}
    fn on_process_negotiated_capabilities(&mut self, _: ClipboardGeneralCapabilityFlags) {}
    fn on_remote_copy(&mut self, formats: &[ClipboardFormat]) {
        if formats.is_empty() {
            self.observed.try_send("empty at startup".into()).unwrap();
        } else if let Some(format) = formats
            .iter()
            .find(|f| f.name() == Some(&ClipboardFormatName::FILE_LIST))
        {
            assert!(
                formats
                    .iter()
                    .any(|f| f.name() == Some(&ClipboardFormatName::PREFERRED_DROP_EFFECT))
            );
            self.send(ClipboardMessage::SendInitiatePaste(format.id()));
        } else {
            assert_eq!(formats.len(), 1);
            let id = formats[0].id();
            assert!(id == TEXT || id == DIB);
            self.send(ClipboardMessage::SendInitiatePaste(id));
        }
    }
    fn on_format_data_request(&mut self, request: FormatDataRequest) {
        if request.format == DIB {
            self.send(ClipboardMessage::SendFormatData(
                FormatDataResponse::new_data(bitmap()),
            ));
            return;
        }
        assert_eq!(request.format, TEXT);
        self.send(ClipboardMessage::SendFormatData(
            FormatDataResponse::new_unicode_string(REMOTE),
        ));
    }
    fn on_format_data_response(&mut self, response: FormatDataResponse<'_>) {
        assert!(!response.is_error());
        if response.data() == bitmap() {
            self.observed.try_send("bitmap".into()).unwrap();
            return;
        }
        self.observed
            .try_send(response.to_unicode_string().unwrap())
            .unwrap();
    }
    fn on_remote_file_list(&mut self, files: &[FileDescriptor], lock: Option<u32>) {
        assert_eq!(lock, None);
        assert_eq!(files.len(), 2);
        assert!(files.iter().all(|f| f.relative_path.is_none()));
        assert_eq!(files[0].name, "локальный.txt");
        assert_eq!(files[0].file_size, Some(5));
        assert_eq!(files[1].name, "binary.bin");
        assert_eq!(files[1].file_size, Some(4));
        self.send(read(1, 0, 0, 8));
    }
    fn on_file_contents_response(&mut self, reply: FileContentsResponse<'_>) {
        match reply.stream_id() {
            1 => {
                assert_eq!(reply.data_as_size().unwrap(), 5);
                self.send(read(2, 0, 1, 4));
            }
            2 => {
                assert_eq!(reply.data(), b"ello");
                self.send(read(3, 1, 0, 4));
            }
            3 => {
                assert_eq!(reply.data(), [0, 1, 2, 255]);
                self.observed.try_send("files".into()).unwrap();
            }
            4 => {
                assert!(reply.is_error() && reply.data().is_empty());
                self.observed.try_send("revoked".into()).unwrap();
            }
            _ => panic!("unexpected response"),
        }
    }
    fn on_file_contents_request(&mut self, request: FileContentsRequest) {
        assert!(request.data_id.is_none());
        let response = match request.index {
            0 => {
                assert_eq!(request.flags, FileContentsFlags::RANGE);
                assert!(request.requested_size <= 256 * 1024);
                let offset = request.position as usize;
                let end = offset + request.requested_size as usize;
                let bytes = remote_bytes();
                FileContentsResponse::new_data_response(
                    request.stream_id,
                    bytes[offset..end].to_vec(),
                )
            }
            1 => {
                assert_eq!(request.flags, FileContentsFlags::SIZE);
                FileContentsResponse::new_size_response(request.stream_id, 0)
            }
            _ => panic!("unexpected file request"),
        };
        self.send(ClipboardMessage::SendFileContentsResponse(response));
    }
    fn on_lock(&mut self, _: LockDataId) {}
    fn on_unlock(&mut self, _: LockDataId) {}
}

fn read(stream_id: u32, index: i32, position: u64, requested_size: u32) -> ClipboardMessage {
    ClipboardMessage::SendFileContentsRequest(FileContentsRequest {
        stream_id,
        index,
        position,
        requested_size,
        flags: if stream_id == 1 {
            FileContentsFlags::SIZE
        } else {
            FileContentsFlags::RANGE
        },
        data_id: None,
    })
}

pub(super) fn local_files() -> Vec<ClipboardFile> {
    vec![
        ClipboardFile::new("локальный.txt".into(), b"hello".to_vec()).unwrap(),
        ClipboardFile::new("binary.bin".into(), vec![0, 1, 2, 255]).unwrap(),
    ]
}

fn remote_bytes() -> Vec<u8> {
    (0..300_000).map(|n| n as u8).collect()
}

pub(super) async fn exchange_files(
    input: &InputSender,
    inputs: &async_channel::Receiver<&str>,
    sender: &UnboundedSender<ServerEvent>,
    copied: &async_channel::Receiver<String>,
    events: &async_channel::Receiver<Event>,
) {
    assert!(input.share_files(local_files(), Some(PasteKey::V)));
    for expected in ["ctrl-down", "paste-down", "paste-up", "ctrl-up"] {
        assert_eq!(inputs.recv().await.unwrap(), expected);
    }
    assert_eq!(copied.recv().await.unwrap(), "files");
    assert!(input.send(Input::ReleaseAll));
    sender
        .send(ServerEvent::Clipboard(read(4, 0, 0, 5)))
        .unwrap();
    assert_eq!(copied.recv().await.unwrap(), "revoked");

    assert!(input.expect_copy(44));
    for down in [true, false] {
        assert!(input.send(Input::Key {
            code: 0x1e,
            extended: false,
            down
        }));
    }
    assert_eq!(inputs.recv().await.unwrap(), "down");
    assert_eq!(inputs.recv().await.unwrap(), "up");
    sender
        .send(ServerEvent::Clipboard(
            ClipboardMessage::SendInitiateFileCopy(vec![
                FileDescriptor::new("копия.bin").with_file_size(remote_bytes().len() as u64),
                FileDescriptor::new("empty.txt"),
            ]),
        ))
        .unwrap();
    let event = events.recv().await.unwrap();
    let Event::ClipboardFiles { gesture: 44, files } = event else {
        panic!("missing clipboard files, received {event:?}")
    };
    assert_eq!(files.len(), 2);
    assert_eq!(files[0].name(), "копия.bin");
    assert_eq!(files[0].bytes(), remote_bytes());
    assert_eq!(files[1].name(), "empty.txt");
    assert!(files[1].bytes().is_empty());
}

pub(super) fn announce(sender: &UnboundedSender<ServerEvent>) {
    announce_format(sender, TEXT);
}

pub(super) fn announce_bitmap(sender: &UnboundedSender<ServerEvent>) {
    announce_format(sender, DIB);
}

fn announce_format(sender: &UnboundedSender<ServerEvent>, format: ClipboardFormatId) {
    sender
        .send(ServerEvent::Clipboard(ClipboardMessage::SendInitiateCopy(
            vec![ClipboardFormat::new(format)],
        )))
        .unwrap();
}
