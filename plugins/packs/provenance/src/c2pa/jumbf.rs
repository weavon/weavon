//! JUMBF boxes (ISO/IEC 19566-5). A superbox `jumb` starts with a description
//! box `jumd` that has a type and a label, and then has content boxes and
//! other superboxes.

use std::mem::ManuallyDrop;

use weavon_plugin_kit::work::Work;
use weavon_plugin_sdk::Failure;

/// The deepest nesting of superboxes.
pub const MAX_DEPTH: usize = 16;
/// The measured fuel to read a box and to refuse it.
const UNITS_PER_BOX: u64 = 1_100;
/// [`UNITS_PER_BOX`] has the fuel of a usual description.
const UNITS_PER_DESCRIPTION_BYTE: u64 = 50;
const USUAL_DESCRIPTION_BYTES: usize = 160;

/// A type of a superbox, a UUID.
pub type Kind = [u8; 16];

/// The type of the boxes of C2PA and of JUMBF that starts with the four
/// letters `name`.
pub const fn kind(name: &[u8; 4]) -> Kind {
    let [a, b, c, d] = *name;
    [
        a, b, c, d, 0x00, 0x11, 0x00, 0x10, 0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71,
    ]
}

/// A JUMBF box that holds other boxes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Superbox<'b> {
    /// The type from the description box.
    pub kind: Kind,
    /// The label, or an empty text.
    pub label: &'b str,
    /// The bytes after the header of the superbox. A C2PA digest of a box is
    /// the digest of these bytes.
    pub bytes: &'b [u8],
    /// The superboxes in this superbox.
    pub children: Vec<Superbox<'b>>,
    /// The types and the bytes of the content boxes. A description box is also
    /// here when it has data that its flags do not name.
    pub content: Vec<([u8; 4], &'b [u8])>,
    /// Tells whether the description has an ID or a digest.
    pub has_id_or_digest: bool,
    /// Tells whether the description has a salt.
    pub has_salt: bool,
}

/// The boxes of a file that are not in a different box.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Boxes<'b> {
    /// The superboxes.
    pub superboxes: Vec<Superbox<'b>>,
    /// The types and the bytes of the other boxes.
    pub content: Vec<([u8; 4], &'b [u8])>,
}

struct RawBox<'b> {
    name: [u8; 4],
    bytes: &'b [u8],
}

/// Reads the box at the start of `bytes` and gives the bytes after the box.
fn next(bytes: &[u8]) -> Result<(RawBox<'_>, &[u8]), Failure> {
    let (len, rest) = bytes.split_first_chunk().ok_or(Failure::Malformed)?;
    let (name, _) = rest.split_first_chunk().ok_or(Failure::Malformed)?;
    let (header, len) = match u32::from_be_bytes(*len) {
        // The box continues to the end of the data.
        0 => (8, bytes.len()),
        1 => {
            let len = bytes.get(8..).and_then(<[u8]>::first_chunk);
            let len = u64::from_be_bytes(*len.ok_or(Failure::Malformed)?);
            (16, usize::try_from(len).map_err(|_| Failure::Malformed)?)
        }
        len => (8, len as usize),
    };
    let content = bytes.get(header..len).ok_or(Failure::Malformed)?;
    let rest = bytes.get(len..).ok_or(Failure::Malformed)?;
    Ok((
        RawBox {
            name: *name,
            bytes: content,
        },
        rest,
    ))
}

// The flags of a description box. Each flag except `REQUESTABLE` tells that the
// box has the field.
const REQUESTABLE: u8 = 1;
const LABEL: u8 = 1 << 1;
const ID: u8 = 1 << 2;
const DIGEST: u8 = 1 << 3;
const PRIVATE: u8 = 1 << 4;
const FLAGS: u8 = REQUESTABLE | LABEL | ID | DIGEST | PRIVATE;

struct Description<'b> {
    kind: Kind,
    label: &'b str,
    has_id_or_digest: bool,
    has_salt: bool,
    has_other_data: bool,
}

fn description<'b>(bytes: &'b [u8], work: &Work) -> Result<Description<'b>, Failure> {
    let more = bytes.len().saturating_sub(USUAL_DESCRIPTION_BYTES);
    work.spend(more, UNITS_PER_DESCRIPTION_BYTE)?;
    let (kind, rest) = bytes.split_first_chunk().ok_or(Failure::Malformed)?;
    let (&flags, mut rest) = rest.split_first().ok_or(Failure::Malformed)?;
    let mut label: &[u8] = b"";
    if flags & LABEL != 0 {
        let end = rest.iter().position(|&byte| byte == 0);
        let (text, after) = rest.split_at(end.ok_or(Failure::Malformed)?);
        (label, rest) = (text, after.get(1..).unwrap_or_default());
    }
    for (flag, len) in [(ID, 4), (DIGEST, 32)] {
        if flags & flag != 0 {
            rest = rest.get(len..).ok_or(Failure::Malformed)?;
        }
    }
    let after_salt = if flags & PRIVATE == 0 {
        None
    } else {
        after_salt(rest)
    };
    rest = after_salt.unwrap_or(rest);
    Ok(Description {
        kind: *kind,
        label: std::str::from_utf8(label).map_err(|_| Failure::Malformed)?,
        has_id_or_digest: flags & (ID | DIGEST) != 0,
        has_salt: after_salt.is_some(),
        has_other_data: flags & !FLAGS != 0 || !rest.is_empty(),
    })
}

/// The bytes after a salt, the only private box of C2PA. The salt has 16 or 32
/// random bytes.
fn after_salt(bytes: &[u8]) -> Option<&[u8]> {
    let (salt, rest) = next(bytes).ok()?;
    (salt.name == *b"c2sh" && matches!(salt.bytes.len(), 16 | 32)).then_some(rest)
}

pub(super) fn is_padding(bytes: &[u8]) -> bool {
    // A check of each byte needs much more fuel.
    let (words, rest) = bytes.as_chunks();
    words.iter().all(|word| u64::from_ne_bytes(*word) == 0) && rest.iter().all(|&byte| byte == 0)
}

/// Reads the boxes in `bytes`.
///
/// # Errors
///
/// [`Failure::Malformed`] for a box that is longer than its parent or that has
/// no description, and [`Failure::Limit`] for data that passes [`MAX_DEPTH`]
/// or that has too many boxes for one run.
pub fn parse(bytes: &[u8]) -> Result<Boxes<'_>, Failure> {
    parse_with(bytes, &Work::default())
}

pub(super) fn parse_with<'b>(bytes: &'b [u8], work: &Work) -> Result<Boxes<'b>, Failure> {
    // After a failure the run ends, so it uses no fuel to release the boxes.
    let mut found = ManuallyDrop::new(Boxes::default());
    let mut rest = bytes;
    while !is_padding(rest) {
        work.spend(1, UNITS_PER_BOX)?;
        let (next, after) = next(rest)?;
        rest = after;
        if next.name == *b"jumb" {
            let superbox = superbox(next.bytes, 1, work)?;
            found.superboxes.push(superbox);
        } else {
            found.content.push((next.name, next.bytes));
        }
    }
    Ok(ManuallyDrop::into_inner(found))
}

fn superbox<'b>(bytes: &'b [u8], depth: usize, work: &Work) -> Result<Superbox<'b>, Failure> {
    if depth > MAX_DEPTH {
        return Err(Failure::Limit);
    }
    let (first, mut rest) = next(bytes)?;
    if first.name != *b"jumd" {
        return Err(Failure::Malformed);
    }
    let description = description(first.bytes, work)?;
    let mut found = ManuallyDrop::new(Superbox {
        kind: description.kind,
        label: description.label,
        bytes,
        children: Vec::new(),
        content: Vec::new(),
        has_id_or_digest: description.has_id_or_digest,
        has_salt: description.has_salt,
    });
    if description.has_other_data {
        found.content.push((first.name, first.bytes));
    }
    while !rest.is_empty() {
        work.spend(1, UNITS_PER_BOX)?;
        let (next, after) = next(rest)?;
        rest = after;
        if next.name == *b"jumb" {
            let child = superbox(next.bytes, depth + 1, work)?;
            found.children.push(child);
        } else {
            found.content.push((next.name, next.bytes));
        }
    }
    Ok(ManuallyDrop::into_inner(found))
}

impl<'b> Superbox<'b> {
    pub(super) fn name(&self) -> &'b str {
        if self.label.is_empty() {
            "(no label)"
        } else {
            self.label
        }
    }

    /// The child with the label `label`.
    pub fn child(&self, label: &str) -> Option<&Superbox<'b>> {
        self.children.iter().find(|child| child.label == label)
    }

    /// The bytes of the first content box with the type `name`.
    pub fn content(&self, name: &[u8; 4]) -> Option<&'b [u8]> {
        let content = self.content.iter().find(|(known, _)| known == name);
        content.map(|(_, bytes)| *bytes)
    }
}

/// Writes a box with the parts `parts`. The parts come one after the other.
///
/// # Errors
///
/// [`Failure::Limit`] for a box whose length does not fit in 32 bits.
pub(super) fn encode(name: &[u8; 4], parts: &[&[u8]]) -> Result<Vec<u8>, Failure> {
    let len = parts.iter().map(|part| part.len()).sum::<usize>() + 8;
    let len = u32::try_from(len).map_err(|_| Failure::Limit)?;
    let mut out = len.to_be_bytes().to_vec();
    out.extend(name);
    for part in parts {
        out.extend(*part);
    }
    Ok(out)
}

/// Writes the content of a superbox, which is its description and the parts
/// `parts`.
pub(super) fn encode_content(
    kind: &Kind,
    label: &str,
    parts: &[&[u8]],
) -> Result<Vec<u8>, Failure> {
    if label.contains('\0') {
        return Err(Failure::Malformed);
    }
    let flags = [REQUESTABLE | LABEL];
    let mut out = encode(b"jumd", &[kind, &flags, label.as_bytes(), &[0]])?;
    for part in parts {
        out.extend(*part);
    }
    Ok(out)
}
