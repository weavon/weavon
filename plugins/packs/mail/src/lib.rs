//! The `mail` plugin of Weavon. It reads one input and writes it as Pandoc
//! JSON through the plugin interface `weavon-plugin-1`.
//!
//! | Input | Recognised by | Output |
//! | --- | --- | --- |
//! | Outlook `.msg` (MS-CFB, MS-OXMSG) | the compound file signature | one message |
//! | TNEF `winmail.dat` (MS-OXTNEF) | the TNEF signature | one message |
//! | RFC 5322 message, `.eml` or one Maildir file | a header field on the first line | one message |
//! | mbox (RFC 4155) | `From ` at the start | each message |
//! | Maildir in a tar archive | the `ustar` magic | each file in a `cur` or `new` folder |
//!
//! One message gives `title`, `author` and `date` metadata, a definition
//! list of the header fields, the body, and an attachment table. Each
//! message of an mbox file or a Maildir archive starts with a level 1
//! heading. The plugin writes each block when it is complete, so its memory
//! holds one message and one paragraph at a time.
//!
//! Each reader checks the caps below before it allocates memory, and gives a
//! [`Failure`] for an input that breaks its format or passes a cap.

#![forbid(unsafe_code)]

mod bytes;
mod date;
mod html;
mod maildir;
mod mapi;
mod mbox;
mod model;
mod msg;
mod render;
mod rfc5322;
mod source;
mod strings;
mod text;
mod tnef;

use std::io::Write;

use weavon_core::byte_source::ByteSource;
use weavon_plugin_kit::doc::DocumentWriter;
use weavon_plugin_kit::source::PluginSource;
use weavon_plugin_kit::work::Kept;
use weavon_plugin_sdk::{Failure, Input, Output};

const MAX_MSG_BYTES: u64 = 64 << 20;
const MAX_VALUE_BYTES: u64 = 4 << 20;
const MAX_MESSAGE_BYTES: usize = 8 << 20;
const MAX_MESSAGES: usize = 10_000;
const MAX_ATTACHMENTS: usize = 1_024;
const MAX_RECIPIENTS: usize = 2_048;

weavon_plugin_sdk::export_plugin!(run);

/// Reads the input of the plugin and writes it as Pandoc JSON.
///
/// # Errors
///
/// [`Failure::UnknownFormat`] for an input in no format of the plugin,
/// [`Failure::Malformed`] for an input that breaks its format,
/// [`Failure::Limit`] for an input that passes a cap of the plugin, and
/// [`Failure::Input`] or [`Failure::Output`] when the host refuses a read or
/// a write.
pub fn run(input: &Input, output: &mut Output) -> Result<(), Failure> {
    convert(&PluginSource::new(input), output)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Container {
    Msg,
    Tnef,
    Message,
    Mbox,
    MaildirTar,
}

impl Container {
    const SNIFF_BYTES: usize = 512;

    fn detect(source: &dyn ByteSource) -> Result<Container, Failure> {
        let mut head = [0; Self::SNIFF_BYTES];
        let len = usize::try_from(source.len()).map_or(head.len(), |len| len.min(head.len()));
        let head = head.get_mut(..len).unwrap_or_default();
        source::read_exact(source, 0, head)?;
        if head.starts_with(&msg::SIGNATURE) {
            Ok(Container::Msg)
        } else if head.starts_with(&tnef::SIGNATURE) {
            Ok(Container::Tnef)
        } else if maildir::is_tar(head) {
            Ok(Container::MaildirTar)
        } else if rfc5322::starts_with_header_field(head) {
            Ok(Container::Message)
        } else if head.starts_with(mbox::SEPARATOR) {
            Ok(Container::Mbox)
        } else {
            Err(Failure::UnknownFormat)
        }
    }
}

fn convert(source: &PluginSource<'_>, out: &mut dyn Write) -> Result<(), Failure> {
    match Container::detect(source)? {
        Container::Msg => render::single(out, msg::read(source)?),
        Container::Tnef => render::single(out, tnef::read(source)?),
        Container::Message => render::single(out, rfc5322::read(source)?),
        Container::Mbox => {
            let mut doc = DocumentWriter::start(out, Kept::default())?;
            mbox::for_each_message(source, &mut |mail| render::archive_entry(&mut doc, mail))?;
            doc.finish()
        }
        Container::MaildirTar => {
            let mut doc = DocumentWriter::start(out, Kept::default())?;
            maildir::for_each_message(source, &mut |mail| render::archive_entry(&mut doc, mail))?;
            doc.finish()
        }
    }
}

#[cfg(test)]
mod tests;
