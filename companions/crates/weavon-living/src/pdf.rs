use crate::*;
use Error::{Invalid, MissingEvidence};
use std::ops::Range;
use weavon_base::deflate::{DeflateError, Trailing, decode_zlib};

struct PageTree {
    pages: Vec<u32>,
    branches: BTreeMap<u32, (Range<usize>, Vec<u32>)>,
}

fn number(raw: &str) -> Result<u32> {
    raw.parse().map_err(|_| Invalid)
}
fn reference(raw: &str) -> Result<u32> {
    let mut tokens = raw.split_ascii_whitespace();
    let id = number(tokens.next().ok_or(Invalid)?)?;
    if tokens.next() != Some("0") || tokens.next() != Some("R") {
        return Err(Invalid);
    }
    Ok(id)
}
fn values<'a>(raw: &'a str, key: &'a str) -> impl Iterator<Item = &'a str> {
    raw.match_indices(key).filter_map(move |(at, _)| {
        let rest = &raw[at + key.len()..];
        rest.starts_with(|c: char| c.is_ascii_whitespace() || matches!(c, '[' | '/'))
            .then(|| rest.trim_start())
    })
}

fn value<'a>(raw: &'a str, key: &'static str) -> Option<&'a str> {
    values(raw, key).next()
}

fn delimiter(b: u8) -> bool {
    b.is_ascii_whitespace() || b"()<>[]/%\0".contains(&b)
}

// Keep byte positions stable for the xref table and the page-selection edits.
fn object_header(body: &mut [u8]) -> Result<Vec<u8>> {
    let mut header = Vec::new();
    let mut i = 0;
    while i < body.len() {
        let start = i;
        i += 1;
        match body[start] {
            b'%' => {
                while i < body.len() && !matches!(body[i], b'\r' | b'\n') {
                    i += 1;
                }
                header.resize(i, b' ');
            }
            b'(' => {
                let mut depth = 1;
                while depth > 0 {
                    match body.get(i).ok_or(Invalid)? {
                        b'\\' => i += 1,
                        b'(' => depth += 1,
                        b')' => depth -= 1,
                        _ => {}
                    }
                    i += 1;
                }
                header.resize(i, b' ');
            }
            b'/' => {
                let mut write = i;
                while i < body.len() && !delimiter(body[i]) {
                    let mut byte = body[i];
                    if byte == b'#' {
                        let hex = body.get(i + 1..i + 3).ok_or(Invalid)?;
                        let escaped =
                            u8::from_str_radix(std::str::from_utf8(hex).map_err(|_| Invalid)?, 16)
                                .map_err(|_| Invalid)?;
                        if escaped.is_ascii_graphic() && !delimiter(escaped) && escaped != b'#' {
                            byte = escaped;
                            i += 2;
                        }
                    }
                    body[write] = byte;
                    write += 1;
                    i += 1;
                }
                body[write..i].fill(b' ');
                header.extend_from_slice(&body[start..i]);
            }
            b's' if body[start..].starts_with(b"stream")
                && body.get(start + 6).is_some_and(u8::is_ascii_whitespace)
                && start > 0
                && delimiter(body[start - 1]) =>
            {
                break;
            }
            b'\0' => return Err(Invalid),
            c => header.push(c),
        }
    }
    Ok(header)
}

fn stream_size(header: &str, body: &[u8], f: &mut Fuel) -> Result<usize> {
    let len = value(header, "/Length").ok_or(Invalid)?;
    let digits = len
        .split(|c: char| !c.is_ascii_digit())
        .next()
        .ok_or(Invalid)?;
    if !len[digits.len()..].trim_start().starts_with(['/', '>'])
        || values(header, "/Length").count() != 1
        || values(header, "/Filter").count() > 1
    {
        return Err(MissingEvidence);
    }
    let size = number(digits)? as usize;
    let (bytes, tail) = body.split_at_checked(size).ok_or(Invalid)?;
    if tail.trim_ascii() != b"endstream" || value(header, "/DecodeParms").is_some() {
        return Err(MissingEvidence);
    }
    let Some(filter) = value(header, "/Filter") else {
        return Ok(size);
    };
    let name = filter
        .trim_start_matches('[')
        .trim_start()
        .strip_prefix('/')
        .ok_or(Invalid)?
        .split(|c: char| c.is_ascii_whitespace() || matches!(c, ']' | '>' | '/'))
        .next();
    if !matches!(name, Some("FlateDecode" | "Fl")) {
        return Err(MissingEvidence);
    }
    decode_zlib(bytes, Trailing::Strict, f)
        .map(|v| v.len())
        .map_err(|e| match e {
            DeflateError::Budget(e) => Error::Budget(e),
            _ => Invalid,
        })
}

pub(crate) struct Pdf {
    data: Vec<u8>,
    tree: PageTree,
    decoded: usize,
}
impl Pdf {
    pub(crate) fn open(data: &[u8], f: &mut Fuel) -> Result<Self> {
        if data.len() > 8_388_608 || !data.starts_with(b"%PDF-") {
            return Err(Invalid);
        }
        f.reserve(data.len() * 8)?;
        f.step(data.len() * 24)?;
        let end = data
            .trim_ascii_end()
            .strip_suffix(b"%%EOF")
            .ok_or(Invalid)?
            .trim_ascii_end();
        let at = end
            .iter()
            .rposition(|x| !x.is_ascii_digit())
            .ok_or(Invalid)?
            + 1;
        if !end[..at].trim_ascii_end().ends_with(b"startxref") {
            return Err(Invalid);
        }
        let offset = number(std::str::from_utf8(&end[at..]).map_err(|_| Invalid)?)? as usize;
        let xref =
            std::str::from_utf8(data.get(offset..).ok_or(Invalid)?).map_err(|_| MissingEvidence)?;
        let (table, trailer) = xref
            .strip_prefix("xref")
            .and_then(|v| v.split_once("trailer"))
            .ok_or(MissingEvidence)?;
        if ["/Prev", "/XRefStm", "/Encrypt"]
            .iter()
            .any(|key| trailer.contains(key))
        {
            return Err(MissingEvidence);
        }
        let catalog = reference(value(trailer, "/Root").ok_or(Invalid)?)?;
        let mut tokens = table.split_ascii_whitespace();
        let mut entries = BTreeMap::new();
        let mut objects = BTreeSet::new();
        while let Some(start) = tokens.next() {
            let start = number(start)?;
            let count = number(tokens.next().ok_or(Invalid)?)?;
            if start.saturating_add(count) > 16384 {
                return Err(Invalid);
            }
            for id in start..start + count {
                let at = number(tokens.next().ok_or(Invalid)?)? as usize;
                let generation = number(tokens.next().ok_or(Invalid)?)?;
                match tokens.next() {
                    Some("f") => continue,
                    Some("n") if generation == 0 && at < offset => {}
                    _ => return Err(Invalid),
                }
                f.reserve(256)?;
                if !objects.insert(id) || entries.insert(at, id).is_some() {
                    return Err(Invalid);
                }
            }
        }
        let mut data = data.to_vec();
        let mut branches = BTreeMap::new();
        let mut leaves = BTreeSet::new();
        let mut root = None;
        let mut decoded = 0usize;
        let mut stop = offset;
        let mut repeated = false;
        for (start, id) in entries.into_iter().rev() {
            let len = data[start..stop]
                .trim_ascii_end()
                .strip_suffix(b"endobj")
                .ok_or(Invalid)?
                .trim_ascii_end()
                .len();
            let body = &mut data[start..start + len];
            stop = start;
            let bytes = object_header(body)?;
            let header = std::str::from_utf8(&bytes).map_err(|_| MissingEvidence)?;
            if !header.starts_with(&format!("{id} 0 obj")) {
                return Err(MissingEvidence);
            }
            repeated |= value(header, "/Contents").is_some_and(|v| v.starts_with('['))
                || header.contains("/XObject");
            if header.len() < body.len() {
                let pos = header.len();
                let content = body[pos + 6..]
                    .strip_prefix(b"\r\n")
                    .or_else(|| body[pos + 6..].strip_prefix(b"\n"))
                    .ok_or(Invalid)?;
                let len = stream_size(header, content, f)?;
                decoded = decoded.checked_add(len).ok_or(Invalid)?;
            }
            if id == catalog {
                root = Some(reference(value(header, "/Pages").ok_or(Invalid)?)?)
            }
            let kind = value(header, "/Type")
                .and_then(|s| s.strip_prefix('/'))
                .and_then(|s| {
                    s.split(|c: char| c.is_ascii_whitespace() || matches!(c, '>' | '/'))
                        .next()
                });
            if kind == Some("Pages") {
                let content = value(header, "/Kids")
                    .and_then(|k| k.strip_prefix('['))
                    .ok_or(MissingEvidence)?;
                let begin = start + header.len() - content.len();
                let (raw, _) = content.split_once(']').ok_or(Invalid)?;
                let mut ids = Vec::new();
                let mut words = raw.split_ascii_whitespace();
                while let Some(k) = words.next() {
                    if words.next() != Some("0") || words.next() != Some("R") {
                        return Err(Invalid);
                    }
                    ids.push(number(k)?);
                }
                if ids.is_empty()
                    || branches
                        .insert(id, (begin..begin + raw.len(), ids))
                        .is_some()
                {
                    return Err(Invalid);
                }
            } else if kind == Some("Page") {
                leaves.insert(id);
            }
        }
        let mut todo = vec![root.ok_or(Invalid)?];
        let mut visited = BTreeSet::new();
        let mut pages = Vec::new();
        while let Some(id) = todo.pop() {
            if !visited.insert(id) {
                return Err(Error::Alias);
            }
            if let Some((_, kids)) = branches.get(&id) {
                todo.extend(kids.iter().rev())
            } else if leaves.remove(&id) {
                pages.push(id)
            } else {
                return Err(Invalid);
            }
        }
        if !leaves.is_empty() {
            return Err(Invalid);
        }
        if repeated {
            // The vector reader counts each use of a cached stream against its 16 MiB limit.
            f.reserve(4 * 16 * 1024 * 1024)?;
            f.step(16 * 1024 * 1024)?;
        }
        Ok(Self {
            data,
            tree: PageTree { pages, branches },
            decoded,
        })
    }

    fn reserve_decode(&self, f: &mut Fuel) -> Result<()> {
        let cost = self
            .decoded
            .saturating_mul(64)
            .saturating_add(self.data.len() * 64);
        f.reserve(cost)?;
        f.step(cost)?;
        Ok(())
    }

    pub(crate) fn page(&self, index: usize, f: &mut Fuel) -> Result<weavon_unplot::Figure> {
        let mut id = *self.tree.pages.get(index).ok_or(MissingEvidence)?;
        self.reserve_decode(f)?;
        let mut view = self.data.to_vec();
        // Keep the original xref offsets and inherited resources on the selected path.
        for _ in 0..64 {
            f.step(self.tree.branches.len() + self.tree.pages.len())?;
            let Some((&parent, (range, _))) = self
                .tree
                .branches
                .iter()
                .find(|(_, (_, kids))| kids.contains(&id))
            else {
                break;
            };
            let single = format!("{id} 0 R");
            let slot = &mut view[range.clone()];
            slot.fill(b' ');
            slot.get_mut(..single.len())
                .ok_or(Invalid)?
                .copy_from_slice(single.as_bytes());
            id = parent;
        }
        weavon_unplot::parse_pdf(&view).map_err(|_| MissingEvidence)
    }
}
