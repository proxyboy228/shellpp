//! IronRDP's generic file-copy helper caches names and answers some requests
//! inline. Our grants expire and can be revoked while a PDU is in flight.
//! Keep the standard CLIPRDR negotiation, formats, codec and framing, but
//! defer all reads of file snapshots to the focus check in drain().
use ironrdp::cliprdr::CliprdrClient;
use ironrdp::cliprdr::backend::CliprdrBackend;
use ironrdp::cliprdr::pdu::ClipboardPdu;
use ironrdp::pdu::PduResult;
use ironrdp::pdu::gcc::ChannelName;
use ironrdp::session::ActiveStage;
use ironrdp::svc::{
    ChannelFlags, CompressionCondition, SvcClientProcessor, SvcMessage, SvcProcessor,
    SvcProcessorMessages,
};

use super::ClipboardBackend;
use crate::Failure;

#[derive(Debug)]
pub(crate) struct Channel(pub CliprdrClient);

ironrdp::core::impl_as_any!(Channel);
impl SvcClientProcessor for Channel {}

impl SvcProcessor for Channel {
    fn channel_name(&self) -> ChannelName {
        self.0.channel_name()
    }

    fn compression_condition(&self) -> CompressionCondition {
        self.0.compression_condition()
    }

    fn max_message_size(&self) -> Option<usize> {
        self.0.max_message_size()
    }

    fn start(&mut self) -> PduResult<Vec<SvcMessage>> {
        self.0.start()
    }

    fn process(&mut self, payload: &[u8]) -> PduResult<Vec<SvcMessage>> {
        let Some(backend) = self.0.downcast_backend_mut::<ClipboardBackend>() else {
            return self.0.process(payload);
        };
        match ironrdp::core::decode::<ClipboardPdu<'_>>(payload) {
            Ok(ClipboardPdu::FileContentsRequest(request)) => {
                backend.on_file_contents_request(request)
            }
            Ok(ClipboardPdu::FileContentsResponse(response)) => {
                backend.on_file_contents_response(response)
            }
            _ => return self.0.process(payload),
        }
        Ok(Vec::new())
    }
}

pub(super) fn client(stage: &mut ActiveStage) -> Option<&mut CliprdrClient> {
    stage.get_svc_processor_mut::<Channel>().map(|c| &mut c.0)
}

pub(super) fn file_request(pdu: ClipboardPdu<'static>) -> SvcProcessorMessages<CliprdrClient> {
    vec![SvcMessage::from(pdu).with_flags(ChannelFlags::SHOW_PROTOCOL)].into()
}

pub(super) fn frame(
    stage: &ActiveStage,
    messages: SvcProcessorMessages<CliprdrClient>,
) -> Result<Option<Vec<u8>>, Failure> {
    stage
        .process_svc_processor_messages::<Channel>(Vec::from(messages).into())
        .map(Some)
        .map_err(|_| Failure::Protocol)
}
