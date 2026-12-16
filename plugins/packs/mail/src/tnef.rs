//! TNEF files such as `winmail.dat` (MS-OXTNEF).
//!
//! After the signature and a 2-byte key, the file is a list of attribute
//! records. Each record has a level (1 for the message, 2 for an
//! attachment), a 32-bit attribute ID, a 32-bit length, the value, and a
//! 16-bit checksum of the value. Each attachment starts with the attribute
//! `attAttachRendData`. The attributes `attMsgProps`, `attRecipTable` and
//! `attAttachment` hold MAPI properties, and those properties replace the
//! fields of the plain attributes.
//!
//! The reader checks the checksum of each value that it reads. It skips
//! the bytes of the values that it does not use, such as the attachment
//! data, without a read.

use std::collections::BTreeMap;

use weavon_core::byte_source::{ByteSource, SliceSource};

use crate::mapi::{self, Properties, id, kind};
use crate::model::{Attachment, Body, Mail, Recipients, clean, mailbox};
use crate::source::Cursor;
use crate::{MAX_ATTACHMENTS, MAX_VALUE_BYTES, MailError, date, strings};

/// The first bytes of a TNEF file: the signature `0x223E9F78`, little
/// endian.
pub(crate) const SIGNATURE: [u8; 4] = [0x78, 0x9F, 0x3E, 0x22];

/// The largest number of attribute records.
const MAX_RECORDS: usize = 1 << 16;
/// The largest number of properties in one property list.
const MAX_PROPERTIES: u32 = 1 << 16;

const LEVEL_MESSAGE: u8 = 1;
const LEVEL_ATTACHMENT: u8 = 2;

/// The attribute IDs of MS-OXTNEF section 2.1.3.2 that the reader uses.
mod att {
    pub(super) const FROM: u32 = 0x0000_8000;
    pub(super) const SUBJECT: u32 = 0x0001_8004;
    pub(super) const DATE_SENT: u32 = 0x0003_8005;
    pub(super) const BODY: u32 = 0x0002_800C;
    pub(super) const MSG_PROPS: u32 = 0x0006_9003;
    pub(super) const RECIP_TABLE: u32 = 0x0006_9004;
    pub(super) const OEM_CODEPAGE: u32 = 0x0006_9007;
    pub(super) const ATTACH_DATA: u32 = 0x0006_800F;
    pub(super) const ATTACH_TITLE: u32 = 0x0001_8010;
    pub(super) const ATTACH_TRANSPORT_FILENAME: u32 = 0x0006_9001;
    pub(super) const ATTACH_REND_DATA: u32 = 0x0006_9002;
    pub(super) const ATTACHMENT: u32 = 0x0006_9005;
}

/// The attributes whose values the reader reads.
const READ: [u32; 11] = [
    att::FROM,
    att::SUBJECT,
    att::DATE_SENT,
    att::BODY,
    att::MSG_PROPS,
    att::RECIP_TABLE,
    att::OEM_CODEPAGE,
    att::ATTACH_TITLE,
    att::ATTACH_TRANSPORT_FILENAME,
    att::ATTACH_REND_DATA,
    att::ATTACHMENT,
];

/// Reads the TNEF file in `source`.
pub(crate) fn read(source: &dyn ByteSource) -> Result<Mail, MailError> {
    let mut cursor = Cursor::new(source, 0, source.len());
    cursor.skip(SIGNATURE.len() as u64 + 2)?;
    let mut tnef = Tnef::default();
    let mut records = 0;
    while cursor.remaining() > 0 {
        records += 1;
        if records > MAX_RECORDS {
            return Err(MailError::Limit);
        }
        let level = cursor.u8()?;
        let attribute = cursor.u32()?;
        let len = u64::from(cursor.u32()?);
        if !matches!(level, LEVEL_MESSAGE | LEVEL_ATTACHMENT) || len + 2 > cursor.remaining() {
            return Err(MailError::Malformed);
        }
        if READ.contains(&attribute) {
            let value = cursor.bytes(len, MAX_VALUE_BYTES)?;
            if checksum(&value) != cursor.u16()? {
                return Err(MailError::Malformed);
            }
            tnef.attribute(attribute, &value)?;
        } else {
            cursor.skip(len + 2)?;
            if attribute == att::ATTACH_DATA {
                tnef.attachment().size = Some(len);
            }
        }
    }
    tnef.finish()
}

/// The checksum of a value: the sum of its bytes, modulo 65536.
fn checksum(value: &[u8]) -> u16 {
    value
        .iter()
        .fold(0u16, |sum, &byte| sum.wrapping_add(u16::from(byte)))
}

/// The state of the reader between records.
#[derive(Default)]
struct Tnef {
    /// The OEM code page of the 8-bit text of the attributes.
    codepage: Option<u32>,
    subject: Option<String>,
    from: Option<String>,
    date: Option<String>,
    body: Option<String>,
    properties: PropertyMap,
    recipients: Recipients,
    attachments: Vec<Attachment>,
    current: Option<PendingAttachment>,
}

/// The fields of the attachment that the last `attAttachRendData` started.
#[derive(Default)]
struct PendingAttachment {
    title: Option<String>,
    transport_name: Option<String>,
    properties: PropertyMap,
    size: Option<u64>,
}

impl Tnef {
    fn attribute(&mut self, attribute: u32, value: &[u8]) -> Result<(), MailError> {
        match attribute {
            att::OEM_CODEPAGE => {
                self.codepage = value.first_chunk().map(|&code| u32::from_le_bytes(code));
            }
            att::FROM => self.from = trp_mailbox(value, self.codepage),
            att::SUBJECT => self.subject = self.text(value),
            att::BODY => self.body = self.text(value),
            att::DATE_SENT => self.date = date_record(value),
            att::MSG_PROPS => {
                self.properties = PropertyMap::read(value, self.codepage)?;
            }
            att::RECIP_TABLE => self.recipient_table(value)?,
            att::ATTACH_REND_DATA => {
                self.finish_attachment()?;
                self.current = Some(PendingAttachment::default());
            }
            att::ATTACH_TITLE => self.attachment().title = self.text(value),
            att::ATTACH_TRANSPORT_FILENAME => {
                self.attachment().transport_name = self.text(value);
            }
            att::ATTACHMENT => {
                let properties = PropertyMap::read(value, self.codepage)?;
                self.attachment().properties = properties;
            }
            _ => {}
        }
        Ok(())
    }

    fn text(&self, value: &[u8]) -> Option<String> {
        clean(strings::ansi(value, self.codepage))
    }

    /// Returns the current attachment. An attachment attribute before the
    /// first `attAttachRendData` starts an attachment.
    fn attachment(&mut self) -> &mut PendingAttachment {
        self.current.get_or_insert_default()
    }

    fn finish_attachment(&mut self) -> Result<(), MailError> {
        let Some(pending) = self.current.take() else {
            return Ok(());
        };
        if self.attachments.len() == MAX_ATTACHMENTS {
            return Err(MailError::Limit);
        }
        let properties = &pending.properties;
        let name = match (
            properties.string(id::ATTACH_LONG_FILENAME)?,
            pending.transport_name,
        ) {
            (Some(name), _) | (None, Some(name)) => Some(name),
            (None, None) => mapi::attachment_name(properties)?.or(pending.title),
        };
        self.attachments.push(Attachment {
            name: name.unwrap_or_else(|| "(no name)".to_owned()),
            media_type: properties.string(id::ATTACH_MIME_TAG)?,
            size: pending.size,
        });
        Ok(())
    }

    /// Reads `attRecipTable`: a row count, then one property list for each
    /// row.
    fn recipient_table(&mut self, value: &[u8]) -> Result<(), MailError> {
        let source = SliceSource(value);
        let mut cursor = Cursor::new(&source, 0, value.len() as u64);
        let rows = cursor.u32()?;
        if u64::from(rows) * 4 > cursor.remaining() {
            return Err(MailError::Malformed);
        }
        for _ in 0..rows {
            let row = PropertyMap::from_cursor(&mut cursor, self.codepage)?;
            if let Some((kind, mailbox)) = mapi::recipient(&row)? {
                self.recipients.push(kind, mailbox)?;
            }
        }
        Ok(())
    }

    /// Makes the message. Each field of the MAPI properties replaces the
    /// field of the plain attribute.
    fn finish(mut self) -> Result<Mail, MailError> {
        self.finish_attachment()?;
        let mail = mapi::message(&self.properties, &self.recipients)?;
        Ok(Mail {
            subject: mail.subject.or(self.subject),
            from: mail.from.or(self.from),
            date: mail.date.or(self.date),
            body: match (mail.body, self.body) {
                (Body::Empty, Some(text)) => Body::Text(text),
                (body, _) => body,
            },
            attachments: self.attachments,
            ..mail
        })
    }
}

/// Returns the mailbox of `attFrom`, a TRP structure: the ID `0x0004`, the
/// length of the structure, the length of the name, and the length of the
/// address, as 16-bit values, then the name and the address with NUL
/// terminators. The address has a type prefix such as `SMTP:`.
fn trp_mailbox(value: &[u8], codepage: Option<u32>) -> Option<String> {
    let field = |at: usize| {
        let bytes = value.get(at..)?.first_chunk()?;
        Some(usize::from(u16::from_le_bytes(*bytes)))
    };
    let name_len = field(4)?;
    let address_len = field(6)?;
    let name = value.get(8..8 + name_len)?;
    let address = value.get(8 + name_len..8 + name_len + address_len)?;
    let address = strings::ansi(address, codepage);
    let address = address
        .split_once(':')
        .map_or(address.as_str(), |(_, address)| address);
    mailbox(clean(strings::ansi(name, codepage)), clean(address))
}

/// Returns the date of a DTR structure: year, month, day, hour, minute,
/// second and day of the week, as 16-bit values.
fn date_record(value: &[u8]) -> Option<String> {
    let mut fields = [0u16; 6];
    for (field, &bytes) in fields.iter_mut().zip(value.get(..12)?.as_chunks().0) {
        *field = u16::from_le_bytes(bytes);
    }
    date::from_record(fields)
}

/// One property value of a TNEF property list.
#[derive(Debug)]
enum Value {
    Long(u32),
    Time(u64),
    Text(String),
    Binary(Vec<u8>),
}

/// The single-valued properties of one property list, by property ID.
/// Multi-valued and named properties are skipped.
#[derive(Debug, Default)]
struct PropertyMap(BTreeMap<u16, Value>);

impl PropertyMap {
    fn read(value: &[u8], codepage: Option<u32>) -> Result<Self, MailError> {
        let source = SliceSource(value);
        let mut cursor = Cursor::new(&source, 0, value.len() as u64);
        PropertyMap::from_cursor(&mut cursor, codepage)
    }

    /// Reads a property count and the properties, as MS-OXTNEF section
    /// 2.1.3.4 defines.
    fn from_cursor(cursor: &mut Cursor<'_>, codepage: Option<u32>) -> Result<Self, MailError> {
        let count = cursor.u32()?;
        if count > MAX_PROPERTIES || u64::from(count) * 4 > cursor.remaining() {
            return Err(MailError::Malformed);
        }
        let mut map = PropertyMap::default();
        for _ in 0..count {
            let property_kind = cursor.u16()?;
            let property_id = cursor.u16()?;
            if property_id >= 0x8000 {
                skip_name(cursor)?;
            }
            if let Some(value) = read_value(cursor, property_kind, codepage)? {
                map.0.insert(property_id, value);
            }
        }
        Ok(map)
    }
}

/// Skips the name of a named property: a GUID, a kind, and a 32-bit ID or a
/// UTF-16 name with its length.
fn skip_name(cursor: &mut Cursor<'_>) -> Result<(), MailError> {
    cursor.skip(16)?;
    match cursor.u32()? {
        0 => cursor.skip(4),
        1 => {
            let len = u64::from(cursor.u32()?);
            cursor.skip(len)?;
            cursor.skip_padding(len)
        }
        _ => Err(MailError::Malformed),
    }
}

/// The size of each value of a fixed-size property type, before the
/// padding to 4 bytes.
fn fixed_size(property_kind: u16) -> Option<u64> {
    match property_kind {
        kind::INT16 | kind::BOOLEAN => Some(2),
        kind::LONG | 0x0004 | 0x000A => Some(4),
        0x0005 | 0x0006 | 0x0007 | 0x0014 | kind::SYSTIME => Some(8),
        0x0048 => Some(16),
        _ => None,
    }
}

/// Reads one property value. Returns `None` for a value that the reader
/// skips.
fn read_value(
    cursor: &mut Cursor<'_>,
    property_kind: u16,
    codepage: Option<u32>,
) -> Result<Option<Value>, MailError> {
    const MULTIPLE: u16 = 0x1000;
    let base = property_kind & !MULTIPLE;
    if let Some(size) = fixed_size(base) {
        if property_kind & MULTIPLE != 0 {
            let count = u64::from(cursor.u32()?);
            let padded = size.next_multiple_of(4);
            cursor.skip(count.checked_mul(padded).ok_or(MailError::Malformed)?)?;
            return Ok(None);
        }
        let value = match base {
            kind::INT16 | kind::BOOLEAN => Some(Value::Long(u32::from(cursor.u16()?))),
            kind::LONG => Some(Value::Long(cursor.u32()?)),
            kind::SYSTIME => Some(Value::Time(cursor.u64()?)),
            _ => {
                cursor.skip(size)?;
                None
            }
        };
        cursor.skip_padding(size)?;
        return Ok(value);
    }
    if !matches!(
        base,
        kind::STRING8 | kind::UNICODE | kind::BINARY | kind::OBJECT
    ) {
        return Err(MailError::Malformed);
    }
    let count = cursor.u32()?;
    if u64::from(count) * 4 > cursor.remaining() {
        return Err(MailError::Malformed);
    }
    let mut first = None;
    for index in 0..count {
        let len = u64::from(cursor.u32()?);
        if index > 0 || property_kind & MULTIPLE != 0 || base == kind::OBJECT {
            cursor.skip(len)?;
        } else {
            let bytes = cursor.bytes(len, MAX_VALUE_BYTES)?;
            first = Some(match base {
                kind::UNICODE => Value::Text(strings::utf16(&bytes)),
                kind::STRING8 => Value::Text(strings::ansi(&bytes, codepage)),
                _ => Value::Binary(bytes),
            });
        }
        cursor.skip_padding(len)?;
    }
    Ok(first)
}

impl Properties for PropertyMap {
    fn string(&self, id: u16) -> Result<Option<String>, MailError> {
        Ok(match self.0.get(&id) {
            Some(Value::Text(text)) => clean(text),
            _ => None,
        })
    }

    fn binary(&self, id: u16) -> Result<Option<Vec<u8>>, MailError> {
        Ok(match self.0.get(&id) {
            Some(Value::Binary(bytes)) => Some(bytes.clone()),
            _ => None,
        })
    }

    fn long(&self, id: u16) -> Option<u32> {
        match self.0.get(&id) {
            Some(Value::Long(value)) => Some(*value),
            _ => None,
        }
    }

    fn time(&self, id: u16) -> Option<u64> {
        match self.0.get(&id) {
            Some(Value::Time(value)) => Some(*value),
            _ => None,
        }
    }
}
