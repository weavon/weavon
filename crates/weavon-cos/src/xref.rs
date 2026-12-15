use std::collections::HashSet;
use std::ops::Range;

use weavon_core::byte_source::ByteSource;

use crate::error::CosError;
use crate::filter;
use crate::lexer::{Lexer, Token, is_white};
use crate::limits::CosLimits;
use crate::object::{CosValue, Dict};
use crate::parser::{self, Parser, RawBody};

const TABLE_ROW_BYTES: u64 = 20;
const EOF_WINDOW: u64 = 1024;

/// The form of a cross-reference section.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum XrefKind {
    /// A table after the `xref` keyword, with a `trailer` dictionary.
    Table,
    /// A cross-reference stream, `/Type /XRef`, of PDF 1.5.
    Stream,
}

/// One revision of a file, with one cross-reference section and its trailer.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct XrefRevision {
    /// The offset of the section, as `startxref` or `/Prev` gives it.
    pub startxref: u64,
    /// The offset after the `%%EOF` line that closes the revision, when the
    /// reader finds that line in the kibibyte after the section.
    pub end: Option<u64>,
    /// The form of the section.
    pub kind: XrefKind,
    /// The trailer dictionary, or the dictionary of the cross-reference
    /// stream.
    pub trailer: Dict,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Entry {
    Free { next: u32, generation: u16 },
    InFile { offset: u64, generation: u16 },
    InStream { stream: u32, index: u32 },
}

pub(crate) struct Section {
    table: Subsections<TableRows>,
    stream: Option<StreamRows>,
}

struct Subsection<T> {
    first: u32,
    count: u32,
    rows: T,
}

/// Subsections in the order of their first object number, with no overlap,
/// because an object has at most one entry in a section, ISO 32000-1,
/// 7.5.8.2.
struct Subsections<T>(Vec<Subsection<T>>);

enum TableRows {
    Fixed { start: u64 },
    Parsed(Vec<Option<Entry>>),
}

struct StreamRows {
    widths: [usize; 3],
    /// Each subsection holds the index of its first row in `data`.
    subsections: Subsections<usize>,
    data: Vec<u8>,
}

struct ParsedSection<T> {
    rows: T,
    trailer: Dict,
    end: u64,
}

impl Section {
    pub(crate) fn entry(
        &self,
        source: &dyn ByteSource,
        number: u32,
    ) -> Result<Option<Entry>, CosError> {
        let table = match self.table.find(number) {
            Some((rows, index)) => rows.entry(source, index)?,
            None => None,
        };
        if matches!(table, Some(Entry::InFile { .. } | Entry::InStream { .. })) {
            return Ok(table);
        }
        // A hybrid file lists the objects of its object streams only in the
        // stream of `/XRefStm`.
        let stream = self
            .stream
            .as_ref()
            .map(|rows| rows.entry(number))
            .transpose()?
            .flatten();
        Ok(stream.or(table))
    }
}

impl<T> Subsections<T> {
    fn new(mut subsections: Vec<Subsection<T>>) -> Result<Self, CosError> {
        subsections.retain(|sub| sub.count > 0);
        subsections.sort_by_key(|sub| sub.first);
        let overlap = subsections.windows(2).any(|pair| {
            u64::from(pair[0].first) + u64::from(pair[0].count) > u64::from(pair[1].first)
        });
        if overlap {
            return Err(CosError::malformed(
                "two cross-reference subsections overlap",
            ));
        }
        Ok(Subsections(subsections))
    }

    /// Returns the rows of the subsection of `number` and the index of
    /// `number` in that subsection.
    fn find(&self, number: u32) -> Option<(&T, u32)> {
        let after = self.0.partition_point(|sub| sub.first <= number);
        let sub = self.0.get(after.checked_sub(1)?)?;
        let index = number - sub.first;
        (index < sub.count).then_some((&sub.rows, index))
    }
}

impl TableRows {
    fn entry(&self, source: &dyn ByteSource, index: u32) -> Result<Option<Entry>, CosError> {
        match self {
            TableRows::Fixed { start } => {
                let at = start + u64::from(index) * TABLE_ROW_BYTES;
                let mut row = [0u8; TABLE_ROW_BYTES as usize];
                source
                    .read_exact_at(at, &mut row)
                    .map_err(|error| CosError::from(error).at(at))?;
                parse_row(&row).map_err(|error| error.at(at))
            }
            TableRows::Parsed(rows) => Ok(rows.get(index as usize).copied().flatten()),
        }
    }
}

impl StreamRows {
    fn entry(&self, number: u32) -> Result<Option<Entry>, CosError> {
        let Some((&first_row, index)) = self.subsections.find(number) else {
            return Ok(None);
        };
        let width: usize = self.widths.iter().sum();
        let start = (first_row + index as usize) * width;
        let Some(mut bytes) = self.data.get(start..start + width) else {
            return Err(CosError::malformed(
                "a cross-reference stream row is missing",
            ));
        };
        let mut fields = [0u64; 3];
        for (field, &width) in fields.iter_mut().zip(&self.widths) {
            let (head, tail) = bytes.split_at(width);
            *field = head
                .iter()
                .fold(0, |value, &byte| value << 8 | u64::from(byte));
            bytes = tail;
        }
        let kind = if self.widths[0] == 0 { 1 } else { fields[0] };
        let field = |value: u64| {
            u32::try_from(value)
                .map_err(|_| CosError::malformed("a cross-reference stream field is out of range"))
        };
        Ok(match kind {
            0 => Some(Entry::Free {
                next: u32::try_from(fields[1]).unwrap_or(0),
                generation: u16::try_from(fields[2]).unwrap_or(u16::MAX),
            }),
            1 => entry_in_file(fields[1], fields[2])?,
            2 => Some(Entry::InStream {
                stream: field(fields[1])?,
                index: field(fields[2])?,
            }),
            // Each other type is a reference to the null object, 7.5.8.3.
            _ => None,
        })
    }
}

fn entry_in_file(offset: u64, generation: u64) -> Result<Option<Entry>, CosError> {
    let generation = u16::try_from(generation)
        .map_err(|_| CosError::malformed("a cross-reference generation is larger than 65535"))?;
    // Offset 0 is the header of the file, so no object can start there.
    Ok((offset != 0).then_some(Entry::InFile { offset, generation }))
}

fn parse_row(row: &[u8; TABLE_ROW_BYTES as usize]) -> Result<Option<Entry>, CosError> {
    let digits = |range: Range<usize>| {
        row[range].iter().try_fold(0u64, |value, &byte| {
            byte.is_ascii_digit()
                .then(|| value * 10 + u64::from(byte - b'0'))
        })
    };
    let layout = row[10] == b' ' && row[16] == b' ' && row[18..].iter().all(|&byte| is_white(byte));
    match (digits(0..10), digits(11..16), row[17], layout) {
        (Some(offset), Some(generation), b'n', true) => entry_in_file(offset, generation),
        (Some(next), Some(generation), b'f', true) => Ok(Some(Entry::Free {
            next: u32::try_from(next).unwrap_or(0),
            generation: u16::try_from(generation).unwrap_or(u16::MAX),
        })),
        _ => Err(CosError::malformed(
            "a cross-reference table row is not valid",
        )),
    }
}

struct Reader<'s> {
    source: &'s dyn ByteSource,
    header_offset: u64,
    limits: &'s CosLimits,
    entries: u64,
}

pub(crate) fn read_chain(
    source: &dyn ByteSource,
    header_offset: u64,
    startxref: u64,
    limits: &CosLimits,
) -> Result<(Vec<XrefRevision>, Vec<Section>), CosError> {
    let mut reader = Reader {
        source,
        header_offset,
        limits,
        entries: 0,
    };
    let mut revisions = Vec::new();
    let mut sections = Vec::new();
    let mut seen = HashSet::new();
    let mut next = Some(startxref);
    while let Some(offset) = next {
        if !seen.insert(offset) {
            return Err(CosError::cycle(format!(
                "the /Prev chain comes back to the section at offset {offset}"
            )));
        }
        if revisions.len() >= limits.max_xref_revisions {
            return Err(CosError::limit(format!(
                "the /Prev chain has more revisions than max_xref_revisions, {}",
                limits.max_xref_revisions
            )));
        }
        let (revision, section) = reader.section(offset)?;
        next = match revision.trailer.get(&b"Prev"[..]) {
            None => None,
            Some(value) => Some(
                value
                    .as_i64()
                    .and_then(|prev| u64::try_from(prev).ok())
                    .ok_or_else(|| CosError::malformed("/Prev is not a non-negative integer"))?,
            ),
        };
        revisions.push(revision);
        sections.push(section);
    }
    Ok((revisions, sections))
}

impl Reader<'_> {
    fn absolute(&self, offset: u64) -> Result<u64, CosError> {
        offset
            .checked_add(self.header_offset)
            .filter(|&at| at < self.source.len())
            .ok_or_else(|| CosError::malformed(format!("the offset {offset} is outside the file")))
    }

    /// Counts the entries of one subsection against `max_xref_entries`. An
    /// empty subsection counts as one entry, so the count of subsections
    /// has a limit too.
    fn charge_subsection(&mut self, count: u32) -> Result<(), CosError> {
        self.entries += u64::from(count.max(1));
        if self.entries > self.limits.max_xref_entries {
            return Err(CosError::limit(format!(
                "the cross-reference sections have more entries than max_xref_entries, {}",
                self.limits.max_xref_entries
            )));
        }
        Ok(())
    }

    fn section(&mut self, startxref: u64) -> Result<(XrefRevision, Section), CosError> {
        let at = self.absolute(startxref)?;
        let mut lexer = Lexer::new(self.source, at, self.limits.max_token_bytes);
        let (kind, trailer, end, section) = match lexer.next_token()? {
            Some((_, token)) if token.is_keyword(b"xref") => {
                let ParsedSection {
                    rows: table,
                    trailer,
                    end,
                } = self.table(lexer)?;
                let stream = match trailer.get(&b"XRefStm"[..]) {
                    Some(offset) => {
                        let offset = offset
                            .as_i64()
                            .and_then(|offset| u64::try_from(offset).ok())
                            .ok_or_else(|| {
                                CosError::malformed("/XRefStm is not a non-negative integer")
                            })?;
                        Some(self.stream(offset)?.rows)
                    }
                    None => None,
                };
                (XrefKind::Table, trailer, end, Section { table, stream })
            }
            Some((_, Token::Int(_))) => {
                let ParsedSection { rows, trailer, end } = self.stream(startxref)?;
                let section = Section {
                    table: Subsections(Vec::new()),
                    stream: Some(rows),
                };
                (XrefKind::Stream, trailer, end, section)
            }
            _ => {
                return Err(CosError::malformed(
                    "startxref or /Prev does not point to a cross-reference section",
                )
                .at(at));
            }
        };
        let revision = XrefRevision {
            startxref,
            end: self.revision_end(end)?,
            kind,
            trailer,
        };
        Ok((revision, section))
    }

    fn table(
        &mut self,
        mut lexer: Lexer<'_>,
    ) -> Result<ParsedSection<Subsections<TableRows>>, CosError> {
        let mut table = Vec::new();
        loop {
            let offset = lexer.offset();
            let Some((at, token)) = lexer.next_token()? else {
                return Err(
                    CosError::malformed("the file ends in a cross-reference table").at(offset),
                );
            };
            match token {
                Token::Keyword(word) if word == b"trailer" => break,
                Token::Int(first) => {
                    let count = match lexer.next_token()? {
                        Some((_, Token::Int(count))) => u32::try_from(count).ok(),
                        _ => None,
                    };
                    let range = u32::try_from(first).ok().zip(count);
                    let Some((first, count)) =
                        range.filter(|&(first, count)| first.checked_add(count).is_some())
                    else {
                        return Err(CosError::malformed(
                            "a cross-reference subsection header is not valid",
                        )
                        .at(at));
                    };
                    self.charge_subsection(count)?;
                    let rows = self.rows(&mut lexer, count)?;
                    table.push(Subsection { first, count, rows });
                }
                _ => {
                    return Err(CosError::malformed(
                        "a cross-reference table holds a token that is not a subsection",
                    )
                    .at(at));
                }
            }
        }
        let mut parser = Parser::from_lexer(lexer, self.limits);
        let CosValue::Dict(trailer) = parser.value()? else {
            return Err(CosError::malformed("the trailer is not a dictionary"));
        };
        Ok(ParsedSection {
            rows: Subsections::new(table)?,
            trailer,
            end: parser.lexer()?.offset(),
        })
    }

    fn rows(&mut self, lexer: &mut Lexer<'_>, count: u32) -> Result<TableRows, CosError> {
        lexer.skip_space()?;
        let start = lexer.offset();
        let end = start + u64::from(count) * TABLE_ROW_BYTES;
        if count > 0 && self.fixed_rows(lexer, start, end)? {
            lexer.seek(end);
            return Ok(TableRows::Fixed { start });
        }
        lexer.seek(start);
        let mut rows = Vec::new();
        for _ in 0..count {
            let at = lexer.offset();
            let offset = row_number(lexer)?;
            let generation = row_number(lexer)?;
            let entry = match lexer.next_token()? {
                Some((_, token)) if token.is_keyword(b"n") => entry_in_file(offset, generation)?,
                Some((_, token)) if token.is_keyword(b"f") => Some(Entry::Free {
                    next: u32::try_from(offset).unwrap_or(0),
                    generation: u16::try_from(generation).unwrap_or(u16::MAX),
                }),
                _ => return Err(CosError::malformed("a cross-reference row has no n or f").at(at)),
            };
            rows.push(entry);
        }
        Ok(TableRows::Parsed(rows))
    }

    fn fixed_rows(&self, lexer: &mut Lexer<'_>, start: u64, end: u64) -> Result<bool, CosError> {
        if end > self.source.len() {
            return Ok(false);
        }
        let mut row = [0u8; TABLE_ROW_BYTES as usize];
        self.source.read_exact_at(start, &mut row)?;
        if parse_row(&row).is_err() {
            return Ok(false);
        }
        lexer.seek(end);
        lexer.skip_space()?;
        let next = lexer.cursor().peek()?;
        Ok(next.is_some_and(|byte| byte.is_ascii_digit() || b"trailer".starts_with(&[byte])))
    }

    fn stream(&mut self, offset: u64) -> Result<ParsedSection<StreamRows>, CosError> {
        let at = self.absolute(offset)?;
        let raw = parser::read_indirect(self.source, at, self.limits)?;
        let RawBody::Stream {
            dict,
            data_start: start,
        } = raw.body
        else {
            return Err(CosError::malformed("the cross-reference stream is not a stream").at(at));
        };
        if dict.get(&b"Type"[..]).and_then(CosValue::as_name) != Some(b"XRef") {
            return Err(
                CosError::malformed("the cross-reference stream has no /Type /XRef").at(at),
            );
        }
        let length = dict
            .get(&b"Length"[..])
            .and_then(CosValue::as_i64)
            .and_then(|length| u64::try_from(length).ok())
            .ok_or_else(|| {
                CosError::malformed(
                    "the /Length of a cross-reference stream is not a direct integer",
                )
                .at(at)
            })?;
        let end = parser::stream_end(self.source, start, length, self.limits)?;
        let size = trailer_size(&dict, self.limits)?;
        let widths = widths(&dict)?;
        let (subsections, rows) = self.index(&dict, size)?;
        let filters = filter::direct_filters(&dict)?;
        let max = self.limits.max_stream_bytes;
        let data = filter::decode(
            parser::read_range(self.source, start, length, max)?,
            &filters,
            max,
        )?;
        if (data.len() as u64) < rows as u64 * widths.iter().sum::<usize>() as u64 {
            return Err(CosError::malformed(
                "the cross-reference stream has fewer rows than its /Index",
            )
            .at(at));
        }
        Ok(ParsedSection {
            rows: StreamRows {
                widths,
                subsections,
                data,
            },
            trailer: dict,
            end,
        })
    }

    /// Returns the subsections of `/Index` and the count of their rows.
    fn index(&mut self, dict: &Dict, size: u32) -> Result<(Subsections<usize>, usize), CosError> {
        let pairs: Vec<u32> = match dict.get(&b"Index"[..]) {
            None => vec![0, size],
            Some(CosValue::Array(items)) if items.len() % 2 == 0 => items
                .iter()
                .map(|item| item.as_i64().and_then(|value| u32::try_from(value).ok()))
                .collect::<Option<_>>()
                .ok_or_else(|| CosError::malformed("an /Index item is not an object number"))?,
            Some(_) => return Err(CosError::malformed("/Index is not an array of pairs")),
        };
        let mut subsections = Vec::new();
        let mut rows = 0usize;
        for &[first, count] in pairs.as_chunks::<2>().0 {
            if first.checked_add(count).is_none() {
                return Err(CosError::malformed("an /Index subsection is out of range"));
            }
            self.charge_subsection(count)?;
            subsections.push(Subsection { first, count, rows });
            rows += count as usize;
        }
        Ok((Subsections::new(subsections)?, rows))
    }

    fn revision_end(&self, from: u64) -> Result<Option<u64>, CosError> {
        let size = self.source.len().saturating_sub(from).min(EOF_WINDOW) as usize;
        let mut window = vec![0u8; size];
        self.source.read_exact_at(from, &mut window)?;
        let Some(at) = window.windows(5).position(|bytes| bytes == b"%%EOF") else {
            return Ok(None);
        };
        let rest = &window[at + 5..];
        let eol = match rest {
            [b'\r', b'\n', ..] => 2,
            [b'\r' | b'\n', ..] => 1,
            _ => 0,
        };
        Ok(Some(from + (at + 5 + eol) as u64))
    }
}

fn row_number(lexer: &mut Lexer<'_>) -> Result<u64, CosError> {
    let at = lexer.offset();
    match lexer.next_token()? {
        Some((_, Token::Int(value))) => u64::try_from(value).ok(),
        _ => None,
    }
    .ok_or_else(|| CosError::malformed("a cross-reference row is not valid").at(at))
}

fn widths(dict: &Dict) -> Result<[usize; 3], CosError> {
    let invalid = || CosError::malformed("/W is not three widths of 0 to 8 bytes");
    let items = dict
        .get(&b"W"[..])
        .and_then(CosValue::as_array)
        .ok_or_else(invalid)?;
    let mut widths = [0usize; 3];
    if items.len() != 3 {
        return Err(invalid());
    }
    for (width, item) in widths.iter_mut().zip(items) {
        *width = item
            .as_i64()
            .and_then(|value| usize::try_from(value).ok())
            .filter(|&value| value <= 8)
            .ok_or_else(invalid)?;
    }
    if widths[1] == 0 && widths[2] == 0 && widths[0] == 0 {
        return Err(invalid());
    }
    Ok(widths)
}

pub(crate) fn trailer_size(trailer: &Dict, limits: &CosLimits) -> Result<u32, CosError> {
    let size = trailer
        .get(&b"Size"[..])
        .and_then(CosValue::as_i64)
        .and_then(|size| u32::try_from(size).ok())
        .ok_or_else(|| CosError::malformed("the trailer /Size is not an object count"))?;
    if size > limits.max_objects {
        return Err(CosError::limit(format!(
            "the trailer /Size is larger than max_objects, {}",
            limits.max_objects
        )));
    }
    Ok(size)
}
