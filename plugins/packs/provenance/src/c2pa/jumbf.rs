//! JUMBF boxes (ISO/IEC 19566-5). A superbox `jumb` starts with a description
//! box `jumd` that has a type and a label, and then has content boxes and
//! other superboxes.

use weavon_plugin_sdk::Failure;

/// The deepest nesting of superboxes.
pub const MAX_DEPTH: usize = 16;
/// The largest number of boxes.
pub const MAX_BOXES: usize = 1 << 14;

/// The length of the values that a description box can have after its label. The
/// values are an ID, a digest, and a box with a salt.
const MAX_AFTER_LABEL: usize = 4 + 32 + 8 + 32;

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
    /// here when it has data after its values.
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

const LABEL: u8 = 1 << 1;

/// The type and the label in a description box, and the bytes after the label.
fn description(bytes: &[u8]) -> Result<(Kind, &str, &[u8]), Failure> {
    let (kind, rest) = bytes.split_first_chunk().ok_or(Failure::Malformed)?;
    let (flags, rest) = rest.split_first().ok_or(Failure::Malformed)?;
    if flags & LABEL == 0 {
        return Ok((*kind, "", rest));
    }
    let mut parts = rest.splitn(2, |&byte| byte == 0);
    let (Some(label), Some(rest)) = (parts.next(), parts.next()) else {
        return Err(Failure::Malformed);
    };
    let label = std::str::from_utf8(label).map_err(|_| Failure::Malformed)?;
    Ok((*kind, label, rest))
}

/// Tells whether `bytes` has only zeros.
pub(super) fn is_padding(bytes: &[u8]) -> bool {
    // A check of each byte needs much more fuel.
    let (words, rest) = bytes.as_chunks();
    words.iter().all(|word| u64::from_ne_bytes(*word) == 0) && rest.iter().all(|&byte| byte == 0)
}

/// Reads the superboxes in `bytes`. It skips each other box.
///
/// # Errors
///
/// [`Failure::Malformed`] for a box that is longer than its parent or that has
/// no description, and [`Failure::Limit`] for data that passes [`MAX_DEPTH`]
/// or [`MAX_BOXES`].
pub fn parse(bytes: &[u8]) -> Result<Vec<Superbox<'_>>, Failure> {
    let mut boxes_left = MAX_BOXES;
    let mut found = Vec::new();
    let mut rest = bytes;
    while !is_padding(rest) {
        boxes_left = boxes_left.checked_sub(1).ok_or(Failure::Limit)?;
        let (next, after) = next(rest)?;
        rest = after;
        if next.name == *b"jumb" {
            found.push(superbox(next.bytes, 1, &mut boxes_left)?);
        }
    }
    Ok(found)
}

fn superbox<'b>(
    bytes: &'b [u8],
    depth: usize,
    boxes_left: &mut usize,
) -> Result<Superbox<'b>, Failure> {
    if depth > MAX_DEPTH {
        return Err(Failure::Limit);
    }
    let (first, mut rest) = next(bytes)?;
    if first.name != *b"jumd" {
        return Err(Failure::Malformed);
    }
    let (kind, label, after_label) = description(first.bytes)?;
    let mut found = Superbox {
        kind,
        label,
        bytes,
        children: Vec::new(),
        content: Vec::new(),
    };
    if after_label.len() > MAX_AFTER_LABEL {
        found.content.push((first.name, after_label));
    }
    while !rest.is_empty() {
        *boxes_left = boxes_left.checked_sub(1).ok_or(Failure::Limit)?;
        let (next, after) = next(rest)?;
        rest = after;
        if next.name == *b"jumb" {
            let child = superbox(next.bytes, depth + 1, boxes_left)?;
            found.children.push(child);
        } else {
            found.content.push((next.name, next.bytes));
        }
    }
    Ok(found)
}

impl<'b> Superbox<'b> {
    /// The label, or a text that shows that the superbox has no label.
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
    const REQUESTABLE: u8 = 1;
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
