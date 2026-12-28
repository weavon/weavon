//! Outlook `.msg` files (MS-OXMSG), which hold MAPI properties in a
//! compound file (MS-CFB), through `weavon_archive::cfb`.
//!
//! The root storage holds the properties of the message. A string or a
//! binary property is the stream `__substg1.0_TTTTYYYY`, with the property
//! ID `TTTT` and the property type `YYYY`. The stream
//! `__properties_version1.0` holds the fixed-size properties. Each
//! recipient and each attachment is a storage of the root with the same
//! layout.

use std::borrow::Cow;
use std::collections::BTreeMap;

use weavon_archive::cfb::{CfbArchive, CfbEntry, CfbEntryKind, CfbLimits};
use weavon_core::Limits;
use weavon_plugin_kit::source::PluginSource;
use weavon_plugin_kit::work::Kept;
use weavon_plugin_sdk::{Failure, fueled, proceed};

use crate::mapi::{self, Properties, id, kind};
use crate::model::{Attachment, Mail, Recipients, clean};
use crate::{MAX_MSG_BYTES, MAX_VALUE_BYTES, strings};

pub(crate) const SIGNATURE: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];

const PROPERTIES: &str = "__properties_version1.0";
const VALUE_PREFIX: &str = "__substg1.0_";
const RECIPIENT_PREFIX: &str = "__recip_version1.0_#";
const ATTACHMENT_PREFIX: &str = "__attach_version1.0_#";
/// The header sizes of the property stream, for the message and for a
/// recipient or an attachment (MS-OXMSG section 2.4.1).
const MESSAGE_HEADER: usize = 32;
const CHILD_HEADER: usize = 8;
const PROPERTY_ENTRY: usize = 16;
/// The directory walk of `weavon_archive::cfb` costs fuel for each entry,
/// so this cap ends a hostile directory inside the fuel of a sandboxed run.
const MAX_ENTRIES: usize = 1_024;

fn limits() -> CfbLimits {
    CfbLimits {
        max_entries: MAX_ENTRIES,
        max_depth: 8,
        max_stream_bytes: MAX_VALUE_BYTES,
        max_total_bytes: MAX_MSG_BYTES,
        ..CfbLimits::from_limits(&Limits {
            max_input_size: MAX_MSG_BYTES,
            ..Limits::default()
        })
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

#[derive(Debug, Default)]
struct Object<'e> {
    streams: Vec<&'e CfbEntry>,
    embedded: bool,
}

impl<'e> Object<'e> {
    fn stream(&self, name: &str) -> Option<&'e CfbEntry> {
        const UNITS_PER_NAME: u64 = 350;
        let has_fuel = proceed(self.streams.len() as u64 * UNITS_PER_NAME);
        let mut streams = self.streams.iter().copied().filter(|_| has_fuel);
        streams.find(|entry| entry.name.eq_ignore_ascii_case(name))
    }
}

#[derive(Debug, Default)]
struct Objects<'e> {
    message: Object<'e>,
    recipients: BTreeMap<u32, Object<'e>>,
    attachments: BTreeMap<u32, Object<'e>>,
}

impl<'e> Objects<'e> {
    fn new(entries: &'e [CfbEntry]) -> Self {
        let mut objects = Objects::default();
        for entry in fueled(entries) {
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
        let Ok(number) = u32::from_str_radix(number, 16) else {
            return;
        };
        let object = map.entry(number).or_default();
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

struct View<'v> {
    source: &'v PluginSource<'v>,
    archive: &'v CfbArchive<'v>,
    object: &'v Object<'v>,
    /// The entries of the property stream.
    fixed: Vec<u8>,
    codepage: Option<u32>,
}

impl<'v> View<'v> {
    fn new(
        source: &'v PluginSource<'v>,
        archive: &'v CfbArchive<'v>,
        object: &'v Object<'v>,
        codepage: Option<u32>,
    ) -> Self {
        View {
            source,
            archive,
            object,
            fixed: Vec::new(),
            codepage,
        }
    }

    fn with_fixed(mut self, header: usize) -> Result<Self, Failure> {
        if let Some(entry) = self.object.stream(PROPERTIES) {
            self.fixed = self.read(entry)?;
            let is_whole = |len: usize| len.is_multiple_of(PROPERTY_ENTRY);
            if !self.fixed.len().checked_sub(header).is_some_and(is_whole) {
                return Err(Failure::Malformed);
            }
            self.fixed.drain(..header);
        }
        Ok(self)
    }

    fn read(&self, entry: &CfbEntry) -> Result<Vec<u8>, Failure> {
        self.source.read_stream(self.archive, &entry.path)
    }

    fn value(&self, id: u16, kind: u16) -> Option<&'v CfbEntry> {
        self.object.stream(&value_name(id, kind))
    }

    fn fixed(&self, id: u16, kind: u16) -> Option<[u8; 8]> {
        const UNITS_PER_ENTRY: u64 = 60;
        let tag = (u32::from(id) << 16 | u32::from(kind)).to_le_bytes();
        let entries = self.fixed.as_chunks::<PROPERTY_ENTRY>().0;
        if !proceed(entries.len() as u64 * UNITS_PER_ENTRY) {
            return None;
        }
        let entry = entries.iter().find(|entry| entry.starts_with(&tag))?;
        entry.last_chunk().copied()
    }
}

impl Properties for View<'_> {
    fn string(&self, id: u16) -> Result<Option<String>, Failure> {
        if let Some(entry) = self.value(id, kind::UNICODE) {
            return Ok(clean(strings::utf16(&self.read(entry)?)));
        }
        if let Some(entry) = self.value(id, kind::STRING8) {
            return Ok(clean(strings::ansi(&self.read(entry)?, self.codepage)));
        }
        Ok(None)
    }

    fn binary(&self, id: u16) -> Result<Option<Cow<'_, [u8]>>, Failure> {
        let entry = self.value(id, kind::BINARY);
        entry
            .map(|entry| self.read(entry).map(Cow::Owned))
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

pub(crate) fn read(source: &PluginSource<'_>) -> Result<Mail, Failure> {
    let archive = Kept::new(source.open_cfb(limits())?);
    let objects = Kept::new(Objects::new(archive.entries()));
    let is_message = fueled(&objects.message.streams).any(|entry| {
        entry.name.eq_ignore_ascii_case(PROPERTIES)
            || strip_prefix(&entry.name, VALUE_PREFIX).is_some()
    });
    if !is_message {
        return Err(Failure::UnknownFormat);
    }
    let mut message =
        View::new(source, &archive, &objects.message, None).with_fixed(MESSAGE_HEADER)?;
    let codepage = mapi::codepage(&message);
    message.codepage = codepage;
    let mut recipients = Recipients::default();
    for object in fueled(objects.recipients.values()) {
        let view = View::new(source, &archive, object, codepage).with_fixed(CHILD_HEADER)?;
        if let Some((kind, mailbox)) = mapi::recipient(&view)? {
            recipients.push(kind, mailbox)?;
        }
    }
    let mut mail = mapi::message(&message, &recipients)?;
    for object in fueled(objects.attachments.values()) {
        let view = View::new(source, &archive, object, codepage);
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
