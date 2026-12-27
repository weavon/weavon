//! RFC 5322 messages with MIME parts.
//!
//! `weavon_archive::message` reads a message in one step, with each message in it. So this
//! module finds the parts (RFC 2046 section 5.1), and gives the library the header of one
//! part, or the body of one part, at a time. The run asks for the fuel of each of these
//! steps. An attached message is an attachment, so nothing reads its parts.

use weavon_archive::message::{AttachmentBodies, Message, MessageLimits, Part, TransferEncoding};
use weavon_core::byte_source::ByteSource;
use weavon_plugin_kit::doc::concat;
use weavon_plugin_kit::text::{base64_chars, find_byte, position};
use weavon_plugin_kit::work::{Kept, can_hold, check_fuel, push, release};
use weavon_plugin_sdk::{Failure, fueled, has_room, proceed};

use crate::bytes::{find_line, lines, trim_break};
use crate::model::{Attachment, Body, Mail, clean};
use crate::source::read_vec;
use crate::{MAX_ATTACHMENTS, MAX_MESSAGE_BYTES, date};

const MAX_FIELDS: usize = 4_096;
const MAX_HEADER_BYTES: usize = 256 << 10;
/// The start of the names of the fields that have parameters.
const CONTENT: &[u8] = b"Content-";
const MAX_PARTS: usize = MAX_ATTACHMENTS + 64;
const MAX_DEPTH: usize = 8;

/// A header field name is printable ASCII other than the colon, as RFC 5322
/// section 2.2 defines. Spaces and tabs can come before the colon, by the
/// obsolete syntax of section 4.5.
pub(crate) fn starts_with_header_field(head: &[u8]) -> bool {
    let is_after_name = |&byte: &u8| byte == b':' || !byte.is_ascii_graphic();
    let name_len = position(head, is_after_name).unwrap_or_default();
    let after_name = head.get(name_len..).unwrap_or_default();
    let colon = position(after_name, |&byte| !is_white(byte));
    name_len > 0 && colon.and_then(|at| after_name.get(at)) == Some(&b':')
}

fn is_white(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t')
}

pub(crate) fn read(source: &dyn ByteSource) -> Result<Mail, Failure> {
    parse(&read_vec(
        source,
        0,
        source.len(),
        MAX_MESSAGE_BYTES as u64,
    )?)
}

/// A part that the reader did not read yet, with its header.
struct Section<'m> {
    bytes: &'m [u8],
    depth: usize,
    is_in_digest: bool,
}

/// The body of a part of the message text, as the message holds it.
struct Text<'m> {
    body: &'m [u8],
    encoding: TransferEncoding,
    charset: Option<String>,
}

pub(crate) fn parse(bytes: &[u8]) -> Result<Mail, Failure> {
    let mut mail = None;
    let (mut plain, mut html) = (None, None);
    let (mut fields, mut parts) = (0, 1);
    let mut sections = vec![Section {
        bytes,
        depth: 0,
        is_in_digest: false,
    }];
    while let Some(section) = sections.pop() {
        let (header, body) = section.bytes.split_at(header_len(section.bytes)?);
        let message = read_header(header, MAX_FIELDS - fields)?;
        fields += message.headers().len();
        let part = message.root();
        let kind = &part.content_type;
        let mail = mail.get_or_insert_with(|| fields_of(&message));

        let boundary = kind.param("boundary").unwrap_or_default();
        let children = if kind.media_type == "multipart" && !boundary.is_empty() {
            split(body, boundary.as_bytes())?
        } else {
            None
        };
        let has_type = !section.is_in_digest || part.header("Content-Type").is_some();
        if part.is_attachment() {
            let is_leaf = children.is_none();
            let size = is_leaf.then(|| decoded_len(body, &part.transfer_encoding));
            let size = size.transpose()?.unwrap_or_default();
            mail.add_attachment(attachment(part, has_type, size))?;
        } else if has_type && kind.media_type == "text" {
            let place = match kind.subtype.as_str() {
                "plain" => Some(&mut plain),
                "html" => Some(&mut html),
                _ => None,
            };
            if let Some(place) = place {
                place.get_or_insert_with(|| Text {
                    body,
                    encoding: part.transfer_encoding.clone(),
                    charset: part.charset.clone(),
                });
            }
        }
        if let Some(children) = children {
            parts += children.len();
            if parts > MAX_PARTS || section.depth == MAX_DEPTH {
                return Err(Failure::Limit);
            }
            sections.extend(children.into_iter().rev().map(|bytes| Section {
                bytes,
                depth: section.depth + 1,
                is_in_digest: kind.subtype == "digest",
            }));
        }
        release_message(message);
    }
    let mut mail = mail.unwrap_or_default();
    mail.body = match (plain, html) {
        (Some(text), _) => Body::Text(text.decode()?),
        (None, Some(text)) => Body::Html(text.decode()?),
        (None, None) => Body::Empty,
    };
    Ok(mail)
}

/// The length of the header fields at the start of `bytes`, with the empty line after them.
/// The body also starts at a line that is no part of a field.
fn header_len(bytes: &[u8]) -> Result<usize, Failure> {
    let mut len = 0;
    for line in lines(bytes) {
        let text = trim_break(line);
        if text.is_empty() {
            return Ok(len + line.len());
        }
        let is_fold = len > 0 && text.first().copied().is_some_and(is_white);
        if !is_fold && !starts_with_header_field(text) {
            break;
        }
        len += line.len();
        if len > MAX_HEADER_BYTES {
            return Err(Failure::Limit);
        }
    }
    Ok(len)
}

/// Asks the host for the fuel to read the fields in `header`. Most hosts have the fuel for a
/// header that has only the marks of the syntax, so this counts them only when that is too
/// much.
fn check_header(header: &[u8]) -> Result<(), Failure> {
    const UNITS_PER_PART: u64 = 10_000;
    const UNITS_PER_BYTE: u64 = 95;
    const UNITS_PER_WIDE_BYTE: u64 = 335;
    /// The fuel of a field, of an encoded word, and of a parameter.
    const UNITS_PER_MARK: u64 = 2_300;
    /// The fuel of a byte in a parameter or in an encoded word.
    const UNITS_PER_CODED_BYTE: u64 = 210;
    /// The library puts the names of the parameters in order.
    const UNITS_PER_COMPARED_BYTE: u64 = 30;
    let len = header.len() as u64;
    let units = UNITS_PER_PART + len * UNITS_PER_BYTE;
    let has_fuel = check_fuel(units + len * UNITS_PER_MARK);
    has_fuel.or_else(|_| {
        check_fuel(units)?;
        let (mut marks, mut wide, mut coded) = (1, 0, 0);
        let mut is_coded = false;
        for line in lines(header) {
            if !line.first().copied().is_some_and(is_white) {
                let name = line.get(..CONTENT.len()).unwrap_or_default();
                is_coded = name.eq_ignore_ascii_case(CONTENT);
            }
            for byte in line {
                is_coded |= *byte == b'?';
                marks += u64::from(matches!(byte, b'\n' | b'?' | b';'));
                wide += u64::from(!byte.is_ascii());
            }
            coded += if is_coded { line.len() as u64 } else { 0 };
        }
        let units_per_coded_byte =
            UNITS_PER_CODED_BYTE + u64::from(marks.ilog2()) * UNITS_PER_COMPARED_BYTE;
        let marks = marks * UNITS_PER_MARK + wide * UNITS_PER_WIDE_BYTE;
        check_fuel(units + marks + coded * units_per_coded_byte)
    })
}

/// Reads the fields of `header`, which has no body.
fn read_header(header: &[u8], max_fields: usize) -> Result<Kept<Message>, Failure> {
    /// The library keeps three texts of a field, and a byte that is not UTF-8 becomes
    /// U+FFFD, which is longer.
    const MEMORY_PER_BYTE: usize = 12;
    check_header(header)?;
    if !can_hold(header.len() * MEMORY_PER_BYTE) {
        return Err(Failure::Limit);
    }
    let limits = MessageLimits {
        max_headers: max_fields,
        max_header_bytes: MAX_HEADER_BYTES,
        ..MessageLimits::default()
    };
    let message = Message::parse_with(header, limits, AttachmentBodies::Skip);
    message.map(Kept::new).map_err(|_| Failure::Limit)
}

fn release_message(message: Kept<Message>) {
    const UNITS_PER_FIELD: u64 = 1_000;
    let units = message.headers().len() as u64 * UNITS_PER_FIELD;
    release(message, units);
}

fn fields_of(message: &Message) -> Mail {
    const UNITS_PER_DATE_BYTE: u64 = 170;
    let date = message.date().and_then(clean);
    let date = date.filter(|text| proceed(text.len() as u64 * UNITS_PER_DATE_BYTE));
    Mail {
        subject: message.subject().and_then(clean),
        from: message.from().and_then(clean),
        to: message.to().and_then(clean),
        cc: message.cc().and_then(clean),
        date: date.map(|text| date::from_rfc5322(&text).unwrap_or(text)),
        message_id: message.message_id().and_then(clean),
        ..Mail::default()
    }
}

/// A part of a digest that does not name its type is a message (RFC 2046 section 5.1.5).
fn attachment(part: &Part, has_type: bool, size: usize) -> Attachment {
    let kind = &part.content_type;
    let media_type = if has_type {
        concat(&[&kind.media_type, "/", &kind.subtype])
    } else {
        "message/rfc822".to_owned()
    };
    let name = part.filename.as_deref().and_then(clean);
    Attachment {
        name: name.unwrap_or_else(|| "(no name)".to_owned()),
        media_type: Some(media_type),
        size: Some(size as u64),
    }
}

/// Tells whether `line`, which starts with `-`, ends a part of a multipart with `boundary`.
/// The value is `true` for the end of the last part.
fn delimiter(line: &[u8], boundary: &[u8]) -> Option<bool> {
    const UNITS_PER_BYTE: u64 = 8;
    let rest = trim_break(line).strip_prefix(b"--")?;
    let has_fuel = rest.len() >= boundary.len() && proceed(boundary.len() as u64 * UNITS_PER_BYTE);
    let rest = has_fuel.then(|| rest.strip_prefix(boundary)).flatten()?;
    let is_padding = |bytes: &[u8]| position(bytes, |&byte| !is_white(byte)).is_none();
    match rest.strip_prefix(b"--") {
        Some(after) if is_padding(after) => Some(true),
        _ => is_padding(rest).then_some(false),
    }
}

/// The parts of the multipart `body`. The line break before a delimiter belongs to the
/// delimiter (RFC 2046 section 5.1.1). A body with no delimiter is not a multipart.
fn split<'m>(body: &'m [u8], boundary: &[u8]) -> Result<Option<Vec<&'m [u8]>>, Failure> {
    let mut parts = Vec::new();
    let mut open = None;
    let mut position = 0;
    while let Some(start) = find_line(body, b'-', position) {
        let line = lines(body.get(start..).unwrap_or_default()).next();
        let line = line.unwrap_or_default();
        position = start + line.len();
        let Some(is_last) = delimiter(line, boundary) else {
            continue;
        };
        if let Some(open) = open.replace(position) {
            push(
                &mut parts,
                trim_break(body.get(open..start).unwrap_or_default()),
            )?;
        }
        if is_last || parts.len() > MAX_PARTS {
            return Ok(Some(parts));
        }
    }
    let Some(last) = open.and_then(|open| body.get(open..)) else {
        return Ok(None);
    };
    parts.push(last);
    Ok(Some(parts))
}

/// Reads a part that has `fields` and `body`, and `units` of fuel for each byte of the body.
fn read_part(
    fields: &[&str],
    body: &[u8],
    units: u64,
    bodies: AttachmentBodies,
) -> Result<Message, Failure> {
    const UNITS_PER_PART: u64 = 30_000;
    check_fuel(UNITS_PER_PART + body.len() as u64 * units)?;
    let header = fields.concat();
    let mut part = Vec::new();
    // The library makes a copy of the body.
    let len = header.len() + body.len();
    if !has_room(part.try_reserve_exact(len)) || !can_hold(len) {
        return Err(Failure::Limit);
    }
    part.extend_from_slice(header.as_bytes());
    part.extend_from_slice(body);
    let message = Message::parse_with(&part, MessageLimits::default(), bodies);
    message.map_err(|_| Failure::Limit)
}

const QUOTED: &str = "Content-Transfer-Encoding: quoted-printable\n";
const BASE64: &str = "Content-Transfer-Encoding: base64\n";
/// The measured fuel to decode one byte. Each empty line of a quoted-printable text uses
/// this much.
const UNITS_PER_QUOTED_BYTE: u64 = 130;
const UNITS_PER_BASE64_BYTE: u64 = 110;
const UNITS_PER_COPIED_BYTE: u64 = 4;

impl Text<'_> {
    fn decode(self) -> Result<String, Failure> {
        /// The fuel to check and copy a byte, and a byte that is not ASCII.
        const UNITS_PER_BYTE: u64 = 52;
        const UNITS_PER_WIDE_BYTE: u64 = 100;
        /// A byte can become a longer character, for example U+FFFD, and a text doubles its
        /// memory when it is full.
        const MEMORY_PER_WIDE_BYTE: usize = 9;
        let (encoding, units) = match self.encoding {
            TransferEncoding::QuotedPrintable => (QUOTED, UNITS_PER_QUOTED_BYTE),
            TransferEncoding::Base64 => (BASE64, UNITS_PER_BASE64_BYTE),
            _ => ("", UNITS_PER_COPIED_BYTE),
        };
        // The library reads a text with a different name as UTF-8.
        let is_in_name = |byte: u8| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte);
        let charset = self.charset.as_deref().map(str::trim);
        let charset = charset.filter(|name| name.len() < 32 && name.bytes().all(is_in_name));
        let charset = charset.unwrap_or("utf-8");
        let fields = [
            "Content-Type: text/plain; charset=",
            charset,
            "\n",
            encoding,
            "\n",
        ];
        let message = read_part(&fields, self.body, units, AttachmentBodies::Keep)?;
        let part = message.root();
        let body = part.body.as_slice();
        let len = body.len() as u64;
        let wide = || {
            fueled(body.chunks(1 << 10))
                .flatten()
                .filter(|byte| !byte.is_ascii())
        };
        let has_fuel = check_fuel(len * (UNITS_PER_BYTE + UNITS_PER_WIDE_BYTE));
        has_fuel.or_else(|_| {
            check_fuel(len * UNITS_PER_BYTE)?;
            check_fuel(len * UNITS_PER_BYTE + wide().count() as u64 * UNITS_PER_WIDE_BYTE)
        })?;
        let has_memory = can_hold(body.len() * MEMORY_PER_WIDE_BYTE);
        if !has_memory {
            return Err(Failure::Limit);
        }
        Ok(part.text())
    }
}

/// The length of the data that `body` holds.
fn decoded_len(body: &[u8], encoding: &TransferEncoding) -> Result<usize, Failure> {
    match encoding {
        TransferEncoding::Base64 => Ok(base64_len(body)),
        TransferEncoding::QuotedPrintable => quoted_len(body),
        _ => Ok(body.len()),
    }
}

/// The length of the data of a quoted-printable `body`. A line has no effect on the other
/// lines, so the library reads some of them at a time.
fn quoted_len(body: &[u8]) -> Result<usize, Failure> {
    const PART: usize = 8 << 10;
    let mut len = 0;
    let mut rest = body;
    while !rest.is_empty() {
        let line_end = rest.get(PART..).and_then(|rest| find_byte(rest, b'\n'));
        let (part, after) = rest.split_at(line_end.map_or(rest.len(), |at| PART + at + 1));
        let fields = ["Content-Disposition: attachment\n", QUOTED, "\n"];
        let message = read_part(&fields, part, UNITS_PER_QUOTED_BYTE, AttachmentBodies::Skip)?;
        len += message.root().body_len;
        rest = after;
    }
    Ok(len)
}

/// The length of the data of a base64 `body`. A pad ends a group of characters, and the bytes
/// that are no base64 characters have no effect (RFC 2045 section 6.8).
fn base64_len(body: &[u8]) -> usize {
    let data_len = |chars: usize| chars / 4 * 3 + (chars % 4).saturating_sub(1);
    let (mut len, mut chars, mut has_pad) = (0, 0, false);
    for part in fueled(body.chunks(1 << 10)) {
        let mut rest = part;
        while let Some((&byte, after)) = rest.split_first() {
            let count = base64_chars(rest);
            if count == 0 {
                has_pad |= byte == b'=';
                rest = after;
                continue;
            }
            if std::mem::take(&mut has_pad) {
                len += data_len(std::mem::take(&mut chars));
            }
            chars += count;
            rest = rest.get(count..).unwrap_or_default();
        }
    }
    len + data_len(chars)
}
