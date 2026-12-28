use weavon_core::byte_source::SliceSource;
use weavon_cos::{
    CosDoc, CosLimits, Dict, IncrementalWriter, Indirect, Lexer, ObjRef, ParsePolicy, XrefEntry,
    XrefKind, is_whitespace,
};

use crate::check::CheckLimits;
use crate::error::{Result, TrustError};
use crate::span::{is_word, only_entry};

const END_OF_FILE: &[u8] = b"%%EOF";
const END_OF_STREAM: &[u8] = b"endstream";

pub(crate) fn prefix(file: &[u8], end: usize) -> SliceSource<&[u8]> {
    SliceSource(&file[..end])
}

/// Returns limits that let no reader guess the objects of a damaged file.
/// Each reader can guess different objects.
pub(crate) fn strict(limits: &CosLimits) -> CosLimits {
    CosLimits {
        max_repair_len: 0,
        ..limits.clone()
    }
}

/// Returns the end of each state of the file. The data of a stream can also
/// have the marks of an end. These marks only count when the file has less
/// of them than the limit, because no reader needs them.
pub(crate) fn ends(file: &[u8], limits: &CheckLimits) -> Result<Vec<usize>> {
    let mut found: Vec<(usize, bool)> = Vec::new();
    let mut object = None;
    let mut stream: Option<OpenStream> = None;
    let mut at = 0;
    while let Some(next) = file[at..].iter().position(|byte| b"eos".contains(byte)) {
        let start = at + next;
        let rest = &file[start..];
        at = start + 1;
        if rest.starts_with(b"obj") {
            object = Some(at + 2);
        } else if rest.starts_with(END_OF_STREAM) {
            at = start + END_OF_STREAM.len();
            if let Some(open) = stream.take_if(|open| open.least_end <= start) {
                for (_, is_data) in &mut found[open.first_mark..] {
                    *is_data = true;
                }
            }
        } else if rest.starts_with(b"stream") && stream.is_none() {
            let least_end = object
                .take()
                .and_then(|object| least_data_end(file, object, start));
            stream = least_end.map(|least_end| OpenStream {
                least_end,
                first_mark: found.len(),
            });
        } else if rest.starts_with(b"startxref") {
            found.extend(end_after(file, at + 8).map(|end| (end, false)));
        }
    }
    if found.len() > limits.max_revisions {
        found.retain(|(_, is_data)| !is_data);
    }
    if found.len() > limits.max_revisions {
        return Err(TrustError::Limit("max_revisions"));
    }
    Ok(found.into_iter().map(|(end, _)| end).collect())
}

struct OpenStream {
    least_end: usize,
    first_mark: usize,
}

fn end_after(file: &[u8], at: usize) -> Option<usize> {
    let mut lexer = Lexer::new(file, at, ParsePolicy::Repair);
    lexer
        .next_raw()
        .filter(|(_, word)| word.iter().all(u8::is_ascii_digit))?;
    let rest = &file[lexer.pos..];
    let blank = rest.iter().take_while(|&&byte| is_whitespace(byte)).count();
    let end = lexer.pos + blank + END_OF_FILE.len();
    let has_marker = rest[blank..].starts_with(END_OF_FILE);
    has_marker.then(|| end + line_end(&file[end..]))
}

fn least_data_end(file: &[u8], at: usize, keyword: usize) -> Option<usize> {
    let start = keyword + b"stream".len();
    let mut lexer = Lexer::new(&file[..start], at, ParsePolicy::Repair);
    let len = only_entry(&mut lexer, b"Length")?;
    if lexer.next_raw()?.0.start != keyword {
        return None;
    }
    let start = start + line_end(&file[start..]);
    let len = std::str::from_utf8(&file[len]).ok()?.parse().ok();
    let end = len.and_then(|len: usize| start.checked_add(len));
    let is_end = |end: &usize| {
        file.get(*end..)
            .is_some_and(|rest| rest[line_end(rest)..].starts_with(END_OF_STREAM))
    };
    Some(end.filter(is_end).unwrap_or(start))
}

fn line_end(rest: &[u8]) -> usize {
    match rest {
        [b'\r', b'\n', ..] => 2,
        [b'\r' | b'\n', ..] => 1,
        _ => 0,
    }
}

pub(crate) fn ends_with_eof(doc: &CosDoc<'_>) -> bool {
    IncrementalWriter::new(doc).is_ok()
}

pub(crate) fn continues(before: &CosDoc<'_>, after: &CosDoc<'_>) -> bool {
    after.revisions().ends_with(before.revisions())
}

/// Returns whether an update of `after` has two lists of objects, one for
/// old readers and one for new readers.
pub(crate) fn has_hybrid_update(before: &CosDoc<'_>, after: &CosDoc<'_>) -> bool {
    let updates = after.revisions().len() - before.revisions().len();
    after.revisions()[..updates]
        .iter()
        .any(|revision| matches!(revision.xref, XrefKind::Hybrid { .. }))
}

pub(crate) fn last_irregular_update(
    file: &[u8],
    start: usize,
    ends: &[usize],
    limits: &CosLimits,
) -> Result<Option<usize>> {
    let mut last = None;
    let mut at = start;
    for &end in ends.iter().filter(|&&end| end > start) {
        let source = prefix(file, end);
        // The data of a stream can also have the marks of an end.
        let Ok(doc) = CosDoc::open(&source, strict(limits)) else {
            continue;
        };
        if !is_regular_update(&doc, &file[..end], at)? {
            last = Some(end);
        }
        at = end;
    }
    let has_tail = Lexer::new(file, at, ParsePolicy::Repair)
        .next_raw()
        .is_some();
    Ok(if has_tail { Some(file.len()) } else { last })
}

fn is_regular_update(doc: &CosDoc<'_>, file: &[u8], start: usize) -> Result<bool> {
    let list = &doc.revisions()[0];
    let mut lexer = Lexer::new(file, start, ParsePolicy::Repair);
    while let Some((place, word)) = lexer.next_raw() {
        if !is_word(word) {
            return Ok(false);
        }
        let offset = place.start as u64;
        let ends_with: &[u8] = match word {
            b"xref" => b"trailer",
            b"startxref" => {
                lexer.next_raw();
                continue;
            }
            _ => {
                let data_end = if list.xref == (XrefKind::Stream { offset }) {
                    list_end(file, offset, &list.trailer)
                } else {
                    match listed_object(doc, word, offset)? {
                        Some(Indirect::Stream(stream)) => {
                            usize::try_from(stream.data_offset + stream.data_len).ok()
                        }
                        Some(Indirect::Object(_)) => Some(lexer.pos),
                        None => None,
                    }
                };
                let Some(data_end) = data_end else {
                    return Ok(false);
                };
                lexer.pos = data_end;
                b"endobj"
            }
        };
        if !std::iter::from_fn(|| lexer.next_raw()).any(|(_, word)| word == ends_with) {
            return Ok(false);
        }
        if ends_with == b"trailer" && !skip_dictionary(&mut lexer) {
            return Ok(false);
        }
    }
    Ok(true)
}

fn listed_object(doc: &CosDoc<'_>, word: &[u8], offset: u64) -> Result<Option<Indirect>> {
    let number = std::str::from_utf8(word)
        .ok()
        .and_then(|word| word.parse().ok());
    let entry = number.and_then(|num| Some((num, doc.xref_entry(num)?)));
    match entry {
        Some((
            num,
            XrefEntry::InUse {
                offset: at,
                generation,
            },
        )) if at == offset => {
            let object = doc.get_object(ObjRef::new(num, generation));
            match object.map_err(TrustError::from) {
                Err(error) if error.is_damage() => Ok(None),
                object => object.map(Some),
            }
        }
        _ => Ok(None),
    }
}

fn list_end(file: &[u8], offset: u64, dict: &Dict) -> Option<usize> {
    let len = usize::try_from(dict.get_int(b"Length")?).ok()?;
    let mut lexer = Lexer::new(file, usize::try_from(offset).ok()?, ParsePolicy::Repair);
    std::iter::from_fn(|| lexer.next_raw()).find(|(_, token)| *token == b"stream")?;
    let start = lexer.pos + line_end(&file[lexer.pos..]);
    start.checked_add(len)
}

fn skip_dictionary(lexer: &mut Lexer<'_>) -> bool {
    let mut depth = 0usize;
    while let Some((_, token)) = lexer.next_raw() {
        match token {
            b"<<" => depth += 1,
            b">>" if depth <= 1 => return depth == 1,
            b">>" => depth -= 1,
            _ if depth == 0 => return false,
            _ => {}
        }
    }
    false
}
