//! The files of a tar archive (POSIX ustar, with the GNU long name and the
//! pax `path` and `size` records).

use weavon_plugin_kit::text::parse_number;
use weavon_plugin_kit::work::{Kept, Work};
use weavon_plugin_kit::zip::OtherName;
use weavon_plugin_sdk::Failure;

use super::source::{Bytes, HeaderPath, Item, Kind, MAX_ITEMS, NOT_UTF8, UNITS_PER_PATH_BYTE};

const BLOCK: u64 = 512;
const MAX_META_BYTES: u64 = 64 << 10;

/// The measured fuel of a header.
pub(super) const UNITS_PER_HEADER: u64 = 8_000;
/// The measured fuel of a byte of the shortest pax record.
const UNITS_PER_META_BYTE: usize = 45;
/// The measured fuel to check that one byte of a path is UTF-8, and to compare the path with
/// the path of the header.
const UNITS_PER_CHECKED_BYTE: u64 = 40;
/// The measured fuel to decode one byte of a path that is not UTF-8.
const UNITS_PER_WRONG_BYTE: u64 = 300;

const WRONG_NUMBER: &str = "A number in the pax records of the entry is wrong.";
const TWO_SIZES: &str = "The entry has two different sizes.";

pub(crate) fn is_tar(head: &[u8]) -> bool {
    let header = head.first_chunk::<512>();
    header.is_some_and(|header| header[257..262] == *b"ustar" && has_checksum(header))
}

fn has_checksum(header: &[u8; 512]) -> bool {
    let sum = |bytes: &[u8]| bytes.iter().map(|&byte| u64::from(byte)).sum::<u64>();
    let field = &header[148..156];
    number(field) == Some(sum(header) - sum(field) + sum(&[b' '; 8]))
}

/// Reads an octal number, or a base-256 number when the high bit of the first
/// byte is set.
fn number(field: &[u8]) -> Option<u64> {
    let (&first, rest) = field.split_first()?;
    if first & 0x80 != 0 {
        return rest
            .iter()
            .try_fold(u64::from(first & 0x7F), |value, &byte| {
                value.checked_mul(256)?.checked_add(byte.into())
            });
    }
    let text = std::str::from_utf8(field).ok()?;
    let digits = text.trim_matches([' ', '\0']);
    let digits = Some(digits).filter(|digits| !digits.starts_with('+'))?;
    u64::from_str_radix(digits, 8).ok()
}

/// Tells whether `size`, from a pax record, agrees with the size in the header. The
/// header has eleven octal digits. For a larger `size`, it can have a zero or the
/// largest number.
fn is_same_size(size: u64, header: u64) -> bool {
    const MAX: u64 = 0o77_777_777_777;
    size == header || (size > MAX && matches!(header, 0 | MAX))
}

fn field(bytes: &[u8]) -> &[u8] {
    let end = bytes.iter().position(|&byte| byte == 0);
    bytes.get(..end.unwrap_or(bytes.len())).unwrap_or_default()
}

/// The text of `path`, and whether it is UTF-8.
fn text(path: Vec<u8>, work: &Work) -> Result<(String, bool), Failure> {
    match String::from_utf8(path) {
        Ok(text) => Ok((text, true)),
        Err(error) => {
            let path = error.as_bytes();
            work.spend(path.len(), UNITS_PER_WRONG_BYTE)?;
            Ok((String::from_utf8_lossy(path).into_owned(), false))
        }
    }
}

/// Each pax record is `LENGTH KEY=VALUE` and a line end, and `LENGTH` counts
/// the whole record.
fn pax(mut data: &[u8], next: &mut Next) -> Option<()> {
    while !data.is_empty() {
        let space = data.iter().position(|&byte| byte == b' ')?;
        let len = usize::try_from(next.number(data.get(..space)?)?).ok()?;
        let record = data.get(space + 1..len)?.strip_suffix(b"\n")?;
        if let Some(path) = record.strip_prefix(b"path=") {
            next.set_path(path)?;
        } else if let Some(size) = record.strip_prefix(b"size=") {
            let size = next.number(size)?;
            next.size.replace(size).is_none().then_some(())?;
        } else if record.starts_with(b"GNU.sparse.") {
            next.is_sparse = true;
        }
        data = data.get(len..)?;
    }
    Some(())
}

#[derive(Default)]
struct Next {
    path: Option<Vec<u8>>,
    size: Option<u64>,
    /// GNU tar takes the path of a sparse file from its own records.
    is_sparse: bool,
    problem: Option<&'static str>,
}

impl Next {
    fn set_path(&mut self, path: &[u8]) -> Option<()> {
        self.path.replace(path.to_vec()).is_none().then_some(())
    }

    /// Some programs accept a plus sign before a number, and other programs then
    /// read a different entry.
    fn number(&mut self, text: &[u8]) -> Option<u64> {
        if text.starts_with(b"+") {
            self.problem = Some(WRONG_NUMBER);
        }
        parse_number(std::str::from_utf8(text).ok()?)
    }
}

impl Kind {
    fn of(kind: u8) -> Kind {
        match kind {
            // A program that does not know contiguous files reads them as
            // files.
            b'0' | b'7' | 0 => Kind::File,
            b'1' | b'2' => Kind::Link,
            b'5' => Kind::Folder,
            _ => Kind::Other,
        }
    }
}

fn is_zero(bytes: &[u8]) -> bool {
    bytes.iter().all(|&byte| byte == 0)
}

pub(super) fn items(bytes: &Bytes<'_>, work: &Work) -> Result<Vec<Item>, Failure> {
    // After a failure the run ends, so it uses no fuel to release the entries.
    let mut items = Kept::new(Vec::new());
    let mut next = Next::default();
    let mut offset = 0u64;
    while offset < bytes.len() {
        work.spend(1, UNITS_PER_HEADER)?;
        let block = bytes.read(offset, BLOCK)?;
        let header: &[u8; 512] = block.first_chunk().ok_or(Failure::Malformed)?;
        if is_zero(header) {
            // Two zero blocks are the end.
            let next = offset + BLOCK;
            let len = BLOCK.min(bytes.len().saturating_sub(next));
            if is_zero(&bytes.read(next, len)?) {
                break;
            }
            return Err(Failure::Malformed);
        }
        if !has_checksum(header) {
            return Err(Failure::Malformed);
        }
        let mut size = number(&header[124..136]).ok_or(Failure::Malformed)?;
        offset += BLOCK;
        let meta = || {
            if size > MAX_META_BYTES {
                return Err(Failure::Limit);
            }
            work.spend(UNITS_PER_META_BYTE, size)?;
            bytes.read(offset, size)
        };
        match header[156] {
            b'L' => next.set_path(field(&meta()?)).ok_or(Failure::Malformed)?,
            b'x' => pax(&meta()?, &mut next).ok_or(Failure::Malformed)?,
            b'g' => {
                // A global record applies to each later entry. One path or one
                // size cannot be correct for all entries.
                let mut all = Next::default();
                pax(&meta()?, &mut all).ok_or(Failure::Malformed)?;
                let has_problem = all.is_sparse || all.problem.is_some();
                if all.path.is_some() || all.size.is_some() || has_problem {
                    return Err(Failure::Malformed);
                }
            }
            b'K' => {}
            kind => {
                let Next {
                    path,
                    size: pax_size,
                    is_sparse,
                    mut problem,
                } = std::mem::take(&mut next);
                if let Some(pax_size) = pax_size {
                    if !is_same_size(pax_size, size) {
                        problem = problem.or(Some(TWO_SIZES));
                    }
                    size = pax_size;
                }
                if items.len() == MAX_ITEMS {
                    return Err(Failure::Limit);
                }
                let paths = HeaderPaths::of(header);
                let (path, header_path) = match path {
                    Some(path) => {
                        work.spend(path.len(), UNITS_PER_CHECKED_BYTE)?;
                        let is_other = path != paths.path;
                        (path, is_other.then_some(paths.path))
                    }
                    None => (paths.path, None),
                };
                let (path, is_utf8) = text(path, work)?;
                let other = |path: Vec<u8>| {
                    work.spend(path.len(), UNITS_PER_PATH_BYTE)?;
                    text(path, work).map(|(text, _)| text)
                };
                let prefixed = paths.other.map(other).transpose()?;
                let header_path = header_path.map(|path| {
                    let (len, name_field_len) = (path.len(), field(&header[..100]).len());
                    other(path).map(|text| HeaderPath {
                        text,
                        len,
                        name_field_len,
                    })
                });
                let header_path = header_path.transpose()?;
                items.push(Item {
                    path,
                    kind: if is_sparse {
                        Kind::Other
                    } else {
                        Kind::of(kind)
                    },
                    len: size,
                    at: offset,
                    name_problem: (!is_utf8).then_some(NOT_UTF8).or(problem),
                    other_names: prefixed.map(OtherName::Different).into_iter().collect(),
                    header_path,
                });
            }
        }
        let end = offset.checked_add(size).filter(|&end| end <= bytes.len());
        offset = end
            .and_then(|end| end.checked_next_multiple_of(BLOCK))
            .ok_or(Failure::Malformed)?;
    }
    Ok(Kept::into_inner(items))
}

/// The paths of the name field and the prefix field of a header.
struct HeaderPaths {
    path: Vec<u8>,
    /// The path with the prefix, when the header does not have the POSIX magic.
    /// Only some programs read the prefix of such a header.
    other: Option<Vec<u8>>,
}

impl HeaderPaths {
    fn of(header: &[u8; 512]) -> HeaderPaths {
        let name = field(&header[..100]);
        let prefix = field(&header[345..500]);
        let full = [prefix, b"/", name].concat();
        if prefix.is_empty() {
            HeaderPaths {
                path: name.to_vec(),
                other: None,
            }
        } else if header[257..263] == *b"ustar\0" {
            HeaderPaths {
                path: full,
                other: None,
            }
        } else {
            HeaderPaths {
                path: name.to_vec(),
                other: Some(full),
            }
        }
    }
}
