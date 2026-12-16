//! Outlook `.msg` files (MS-OXMSG): MAPI properties in a compound file
//! (MS-CFB), through `weavon_archive::cfb`.
//!
//! The root storage holds the properties of the message. A string or a
//! binary property is the stream `__substg1.0_TTTTYYYY`, with the property
//! ID `TTTT` and the property type `YYYY`. The stream
//! `__properties_version1.0` holds the fixed-size properties. Each
//! recipient and each attachment is a storage of the root with the same
//! layout.

use std::collections::BTreeMap;

use weavon_archive::cfb::{CfbArchive, CfbEntry, CfbEntryKind, CfbError, CfbLimits};
use weavon_core::byte_source::ByteSource;

use crate::mapi::{self, Properties, id, kind};
use crate::model::{Attachment, Mail, Recipients, clean};
use crate::{MAX_MSG_BYTES, MAX_VALUE_BYTES, MailError, strings};

/// The first bytes of a compound file.
pub(crate) const SIGNATURE: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];

const PROPERTIES: &str = "__properties_version1.0";
const VALUE_PREFIX: &str = "__substg1.0_";
const RECIPIENT_PREFIX: &str = "__recip_version1.0_#";
const ATTACHMENT_PREFIX: &str = "__attach_version1.0_#";
/// The header of the property stream before its entries: 32 bytes for the
/// message, and 8 bytes for a recipient or an attachment.
const MESSAGE_HEADER: usize = 32;
const CHILD_HEADER: usize = 8;
const PROPERTY_ENTRY: usize = 16;
/// The largest number of directory entries. Each recipient and each
/// attachment is at least one entry, so this cap also bounds them. The
/// directory walk of `weavon_archive::cfb` costs about 22,000 fuel units for
/// each entry, so the cap keeps a hostile directory inside the fuel of a
/// sandboxed run.
const MAX_ENTRIES: usize = 1_024;

fn limits() -> CfbLimits {
    CfbLimits {
        max_input_bytes: MAX_MSG_BYTES,
        max_entries: MAX_ENTRIES,
        max_depth: 8,
        max_stream_bytes: MAX_VALUE_BYTES,
        max_total_bytes: MAX_MSG_BYTES,
        // A FAT sector of 512 bytes maps 64 KiB, and a mini FAT sector of
        // 512 bytes maps 8 KiB.
        max_fat_sectors: (MAX_MSG_BYTES >> 16) as usize + 1,
        max_mini_fat_sectors: (MAX_MSG_BYTES >> 13) as usize + 1,
    }
}

fn cfb_error(error: CfbError) -> MailError {
    match error {
        CfbError::Io { .. } => MailError::Input,
        CfbError::InputTooLarge { .. }
        | CfbError::TooManyEntries { .. }
        | CfbError::TooDeep { .. }
        | CfbError::TooManyFatSectors { .. }
        | CfbError::StreamTooLarge { .. }
        | CfbError::TotalTooLarge { .. } => MailError::Limit,
        _ => MailError::Malformed,
    }
}

fn value_name(id: u16, kind: u16) -> String {
    format!("{VALUE_PREFIX}{id:04X}{kind:04X}")
}

fn strip_prefix<'n>(name: &'n str, prefix: &str) -> Option<&'n str> {
    let head = name.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| name.get(prefix.len()..))
        .flatten()
}

/// The streams of one MAPI object: the message, a recipient or an
/// attachment.
#[derive(Debug, Default)]
struct Object<'e> {
    streams: Vec<&'e CfbEntry>,
    /// The object holds an embedded message.
    embedded: bool,
}

impl<'e> Object<'e> {
    fn stream(&self, name: &str) -> Option<&'e CfbEntry> {
        self.streams
            .iter()
            .copied()
            .find(|entry| entry.name.eq_ignore_ascii_case(name))
    }
}

/// The objects of a `.msg` file. The keys hold the 8 hexadecimal digits of
/// each storage name in uppercase, so the maps keep the order of the
/// numbers.
#[derive(Debug, Default)]
struct Objects<'e> {
    message: Object<'e>,
    recipients: BTreeMap<String, Object<'e>>,
    attachments: BTreeMap<String, Object<'e>>,
}

impl<'e> Objects<'e> {
    /// Sorts each entry under its object. The entries of an embedded
    /// message, of the named property map and of unknown storages are
    /// skipped.
    fn new(entries: &'e [CfbEntry]) -> Self {
        let mut objects = Objects::default();
        for entry in entries {
            let mut names = entry.path.split('/').filter(|name| !name.is_empty());
            match (names.next(), names.next(), names.next()) {
                (Some(_), None, None) if entry.kind == CfbEntryKind::Stream => {
                    objects.message.streams.push(entry);
                }
                (Some(storage), child, None) => objects.add_child(storage, child, entry),
                _ => {}
            }
        }
        objects
    }

    fn add_child(&mut self, storage: &str, child: Option<&str>, entry: &'e CfbEntry) {
        let (map, number) = if let Some(number) = strip_prefix(storage, RECIPIENT_PREFIX) {
            (&mut self.recipients, number)
        } else if let Some(number) = strip_prefix(storage, ATTACHMENT_PREFIX) {
            (&mut self.attachments, number)
        } else {
            return;
        };
        let object = map.entry(number.to_ascii_uppercase()).or_default();
        match (child, entry.kind) {
            (Some(_), CfbEntryKind::Stream) => object.streams.push(entry),
            (Some(name), CfbEntryKind::Storage) => {
                object.embedded |=
                    name.eq_ignore_ascii_case(&value_name(id::ATTACH_DATA, kind::OBJECT));
            }
            _ => {}
        }
    }
}

/// The properties of one object, read from its streams.
struct View<'v> {
    archive: &'v CfbArchive<'v>,
    object: &'v Object<'v>,
    /// The fixed-size properties: each tag and its 8-byte value.
    fixed: Vec<(u32, [u8; 8])>,
    /// The code page of the 8-bit strings.
    codepage: Option<u32>,
}

impl<'v> View<'v> {
    fn new(archive: &'v CfbArchive<'v>, object: &'v Object<'v>, codepage: Option<u32>) -> Self {
        View {
            archive,
            object,
            fixed: Vec::new(),
            codepage,
        }
    }

    /// Reads the fixed-size properties from the property stream, after its
    /// header of `header` bytes.
    fn with_fixed(mut self, header: usize) -> Result<Self, MailError> {
        if let Some(entry) = self.object.stream(PROPERTIES) {
            let bytes = self.read(entry)?;
            let entries = bytes.get(header..).ok_or(MailError::Malformed)?;
            self.fixed = entries
                .as_chunks::<PROPERTY_ENTRY>()
                .0
                .iter()
                .map(|&[a, b, c, d, _, _, _, _, value @ ..]| {
                    (u32::from_le_bytes([a, b, c, d]), value)
                })
                .collect();
        }
        Ok(self)
    }

    fn read(&self, entry: &CfbEntry) -> Result<Vec<u8>, MailError> {
        self.archive.read_stream(&entry.path).map_err(cfb_error)
    }

    fn value(&self, id: u16, kind: u16) -> Option<&'v CfbEntry> {
        self.object.stream(&value_name(id, kind))
    }

    fn fixed(&self, id: u16, kind: u16) -> Option<[u8; 8]> {
        let tag = u32::from(id) << 16 | u32::from(kind);
        self.fixed
            .iter()
            .find(|(found, _)| *found == tag)
            .map(|(_, value)| *value)
    }
}

impl Properties for View<'_> {
    fn string(&self, id: u16) -> Result<Option<String>, MailError> {
        if let Some(entry) = self.value(id, kind::UNICODE) {
            return Ok(clean(strings::utf16(&self.read(entry)?)));
        }
        if let Some(entry) = self.value(id, kind::STRING8) {
            return Ok(clean(strings::ansi(&self.read(entry)?, self.codepage)));
        }
        Ok(None)
    }

    fn binary(&self, id: u16) -> Result<Option<Vec<u8>>, MailError> {
        self.value(id, kind::BINARY)
            .map(|entry| self.read(entry))
            .transpose()
    }

    fn long(&self, id: u16) -> Option<u32> {
        let [a, b, c, d, ..] = self.fixed(id, kind::LONG)?;
        Some(u32::from_le_bytes([a, b, c, d]))
    }

    fn time(&self, id: u16) -> Option<u64> {
        self.fixed(id, kind::SYSTIME).map(u64::from_le_bytes)
    }
}

/// Reads the `.msg` file in `source`. A compound file with no message
/// properties, such as a Word document, is [`MailError::Unknown`].
pub(crate) fn read(source: &dyn ByteSource) -> Result<Mail, MailError> {
    let archive = CfbArchive::open(source, limits()).map_err(cfb_error)?;
    let objects = Objects::new(archive.entries());
    let is_message = objects.message.streams.iter().any(|entry| {
        entry.name.eq_ignore_ascii_case(PROPERTIES)
            || strip_prefix(&entry.name, VALUE_PREFIX).is_some()
    });
    if !is_message {
        return Err(MailError::Unknown);
    }
    let mut message = View::new(&archive, &objects.message, None).with_fixed(MESSAGE_HEADER)?;
    let codepage = mapi::codepage(&message);
    message.codepage = codepage;
    let mut recipients = Recipients::default();
    for object in objects.recipients.values() {
        let view = View::new(&archive, object, codepage).with_fixed(CHILD_HEADER)?;
        if let Some((kind, mailbox)) = mapi::recipient(&view)? {
            recipients.push(kind, mailbox)?;
        }
    }
    let mut mail = mapi::message(&message, &recipients)?;
    for object in objects.attachments.values() {
        let view = View::new(&archive, object, codepage);
        let media_type = match view.string(id::ATTACH_MIME_TAG)? {
            Some(media_type) => Some(media_type),
            None => object.embedded.then(|| "message/rfc822".to_owned()),
        };
        mail.add_attachment(Attachment {
            name: mapi::attachment_name(&view)?.unwrap_or_else(|| "(no name)".to_owned()),
            media_type,
            size: view
                .value(id::ATTACH_DATA, kind::BINARY)
                .map(|entry| entry.size),
        })?;
    }
    Ok(mail)
}
