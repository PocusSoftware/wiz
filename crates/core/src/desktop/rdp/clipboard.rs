//! Clipboard text both ways over the RDP clipboard channel (MS-RDPECLIP). IronRDP calls the
//! backend from inside the session; it only notes what the server wants, and the session
//! answers after each message.

use std::sync::{Arc, Mutex};

use ironrdp_cliprdr::backend::CliprdrBackend;
use ironrdp_cliprdr::pdu::{
    ClipboardFormat, ClipboardFormatId, ClipboardGeneralCapabilityFlags, FileContentsRequest,
    FileContentsResponse, FormatDataRequest, FormatDataResponse, LockDataId,
};
use ironrdp_cliprdr::{Client, CliprdrClient, CliprdrSvcMessages};
use ironrdp_pdu::ironrdp_core::impl_as_any;

use super::rdp_err;
use crate::{Result, locked};

const TEXT: ClipboardFormatId = ClipboardFormatId::CF_UNICODETEXT;

/// What the server asked for, in order.
#[derive(Debug, PartialEq)]
enum Ask {
    /// The channel is up and wants the formats on the local clipboard.
    Formats,
    /// Text was copied on the server.
    Copied,
    /// The server pastes and wants the local clipboard in this format.
    Data(ClipboardFormatId),
    /// The text copied on the server, as asked for after `Copied`.
    Text(String),
}

/// The backend IronRDP calls.
#[derive(Debug)]
struct Backend(Arc<Mutex<Vec<Ask>>>);

impl_as_any!(Backend);

impl CliprdrBackend for Backend {
    fn temporary_directory(&self) -> &str {
        ""
    }

    fn client_capabilities(&self) -> ClipboardGeneralCapabilityFlags {
        ClipboardGeneralCapabilityFlags::USE_LONG_FORMAT_NAMES
    }

    fn on_ready(&mut self) {}

    fn on_request_format_list(&mut self) {
        locked(&self.0).push(Ask::Formats);
    }

    fn on_process_negotiated_capabilities(&mut self, _: ClipboardGeneralCapabilityFlags) {}

    fn on_remote_copy(&mut self, formats: &[ClipboardFormat]) {
        if formats.iter().any(|f| f.id == TEXT) {
            locked(&self.0).push(Ask::Copied);
        }
    }

    fn on_format_data_request(&mut self, request: FormatDataRequest) {
        locked(&self.0).push(Ask::Data(request.format));
    }

    fn on_format_data_response(&mut self, response: FormatDataResponse<'_>) {
        if !response.is_error()
            && let Ok(text) = response.to_unicode_string()
        {
            locked(&self.0).push(Ask::Text(text.replace("\r\n", "\n")));
        }
    }

    fn on_file_contents_request(&mut self, _: FileContentsRequest) {}

    fn on_file_contents_response(&mut self, _: FileContentsResponse<'_>) {}

    fn on_lock(&mut self, _: LockDataId) {}

    fn on_unlock(&mut self, _: LockDataId) {}
}

/// The session's side of the clipboard: the local text and what the server asked for.
pub(super) struct Clipboard {
    asked: Arc<Mutex<Vec<Ask>>>,
    /// The local clipboard text, with Windows line ends.
    local: Option<String>,
}

/// Messages for the clipboard channel, and text copied on the server.
pub(super) type Answers = (Vec<CliprdrSvcMessages<Client>>, Vec<String>);

impl Clipboard {
    /// The clipboard, and the channel to register with the connector.
    pub(super) fn new() -> (Self, CliprdrClient) {
        let asked = Arc::default();
        let channel = CliprdrClient::new(Box::new(Backend(Arc::clone(&asked))));
        (Self { asked, local: None }, channel)
    }

    fn formats(&self) -> Vec<ClipboardFormat> {
        self.local
            .iter()
            .map(|_| ClipboardFormat::new(TEXT))
            .collect()
    }

    /// `text` was copied locally: offer it to the server once the channel is up.
    pub(super) fn copy(
        &mut self,
        text: &str,
        channel: &mut CliprdrClient,
    ) -> Result<Option<CliprdrSvcMessages<Client>>> {
        self.local = Some(text.replace("\r\n", "\n").replace('\n', "\r\n"));
        if !channel.is_ready() {
            return Ok(None);
        }
        channel
            .initiate_copy(&self.formats())
            .map(Some)
            .map_err(rdp_err)
    }

    /// Answer what the server asked since the last call.
    pub(super) fn answer(&mut self, channel: &mut CliprdrClient) -> Result<Answers> {
        let mut answers: Answers = Default::default();
        for ask in std::mem::take(&mut *locked(&self.asked)) {
            let msgs = match ask {
                Ask::Formats => channel.initiate_copy(&self.formats()),
                Ask::Copied => channel.initiate_paste(TEXT),
                Ask::Data(format) => channel.submit_format_data(match &self.local {
                    Some(text) if format == TEXT => FormatDataResponse::new_unicode_string(text),
                    _ => FormatDataResponse::new_error(),
                }),
                Ask::Text(text) => {
                    answers.1.push(text);
                    continue;
                }
            };
            answers.0.push(msgs.map_err(rdp_err)?);
        }
        Ok(answers)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn backend() -> (Backend, Arc<Mutex<Vec<Ask>>>) {
        let asked = Arc::default();
        (Backend(Arc::clone(&asked)), asked)
    }

    #[test]
    fn only_text_copied_on_the_server_is_asked_for() {
        let (mut b, asked) = backend();
        b.on_remote_copy(&[ClipboardFormat::new(ClipboardFormatId::CF_DIB)]);
        assert!(locked(&asked).is_empty());
        b.on_remote_copy(&[
            ClipboardFormat::new(ClipboardFormatId::CF_DIB),
            ClipboardFormat::new(TEXT),
        ]);
        assert_eq!(*locked(&asked), [Ask::Copied]);
    }

    #[test]
    fn text_from_the_server_gets_unix_line_ends_and_errors_are_dropped() {
        let (mut b, asked) = backend();
        b.on_format_data_response(FormatDataResponse::new_error());
        b.on_format_data_response(FormatDataResponse::new_unicode_string("a\r\nb ä"));
        assert_eq!(*locked(&asked), [Ask::Text("a\nb ä".into())]);
    }

    #[test]
    fn local_text_waits_for_the_channel_and_goes_with_windows_line_ends() {
        let (mut clip, mut channel) = Clipboard::new();
        assert!(clip.copy("a\nb\r\nc", &mut channel).unwrap().is_none());
        assert_eq!(clip.local.as_deref(), Some("a\r\nb\r\nc"));
        assert_eq!(clip.formats(), [ClipboardFormat::new(TEXT)]);
    }
}
