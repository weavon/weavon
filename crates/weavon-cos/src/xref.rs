//! The file header, the cross-reference sections and the `/Prev` chain
//! (ISO 32000-1, 7.5).

pub(crate) use crate::header::{HEADER_SEARCH_LEN, Version};

use crate::gather::{Gather as _, Put as _};
use weavon_core::byte_source::ByteSource;

use crate::cursor::{Cursor, read_range};
#[cfg(doc)]
use crate::error::CosError;
use crate::error::{CosResult, Fault, Result};
use crate::limits::{CosLimits, Limit};
use crate::map::{CosMap, CosSet};
use crate::object::{Dict, Object};
use crate::parser::{Parsed, Parser, parse_indirect};
use crate::sort::sorted_by;
use crate::stream;
use crate::syntax::{Lexer, ParsePolicy, Token, is_regular};

pub(crate) const STARTXREF: &[u8] = b"startxref";
const STARTXREF_SEARCH_LEN: usize = 1024;
const FALLBACK_VERSION: Version = Version { major: 1, minor: 7 };
const OBJECT_NUMBERS: u64 = 1 << 32;

/// One entry of the cross-reference index.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum XrefEntry {
    /// The object number is free.
    Free {
        /// The next free object number.
        next: u32,
        /// The generation that the object number gets when it is used again.
        generation: u16,
    },
    /// The object is at a byte offset of the file.
    InUse {
        /// The offset of `N G obj`.
        offset: u64,
        /// The generation of the object.
        generation: u16,
    },
    /// The object is in an object stream, with generation 0.
    Compressed {
        /// The object number of the object stream.
        stream: u32,
        /// The place of the object in the object stream.
        index: u32,
    },
    /// A row of a cross-reference stream has a type that ISO 32000-1 does
    /// not define, so the object is null (7.5.8.3). The entry hides the
    /// entries of older revisions for the same object number.
    Null,
}

/// The form and the place of the cross-reference data of a revision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum XrefKind {
    /// A cross-reference table at `offset`.
    Table {
        /// The offset of the `xref` keyword.
        offset: u64,
    },
    /// A cross-reference table at `offset` with an `/XRefStm` stream.
    Hybrid {
        /// The offset of the `xref` keyword.
        offset: u64,
        /// The offset of the cross-reference stream.
        stream_offset: u64,
    },
    /// A cross-reference stream at `offset`.
    Stream {
        /// The offset of the stream object.
        offset: u64,
    },
    /// A repair scan made the index, because the cross-reference data is
    /// damaged.
    Repaired,
}

impl XrefKind {
    pub(crate) fn offset(self) -> Option<u64> {
        match self {
            XrefKind::Table { offset }
            | XrefKind::Hybrid { offset, .. }
            | XrefKind::Stream { offset } => Some(offset),
            XrefKind::Repaired => None,
        }
    }

    pub(crate) fn stream_offset(self) -> Option<u64> {
        match self {
            XrefKind::Stream { offset }
            | XrefKind::Hybrid {
                stream_offset: offset,
                ..
            } => Some(offset),
            XrefKind::Table { .. } | XrefKind::Repaired => None,
        }
    }
}

/// One revision of the file, which is an original body or an incremental
/// update.
#[derive(Debug, Clone, PartialEq)]
pub struct Revision {
    /// The cross-reference data of the revision.
    pub xref: XrefKind,
    /// The trailer dictionary, or the dictionary of the cross-reference
    /// stream.
    pub trailer: Dict,
}

pub(crate) struct Chain {
    pub(crate) revisions: Vec<Revision>,
    pub(crate) index: CosMap<u32, XrefEntry>,
}

pub(crate) fn find_header(src: &dyn ByteSource, policy: ParsePolicy) -> Result<Version> {
    let head = read_range(src, 0, HEADER_SEARCH_LEN)?;
    let marked = || head.windows(5).any(|window| window == b"%PDF-");
    Version::from_header(&head)
        .or_else(|| (policy == ParsePolicy::Repair && marked()).then_some(FALLBACK_VERSION))
        .ok_or_else(|| Fault::malformed(0, cold!("the first 1024 bytes have no %PDF-x.y header")))
}

pub(crate) struct Footer {
    keyword: u64,
    pub(crate) offset: u64,
    value_end: u64,
    pub(crate) marker_end: Option<u64>,
}

impl Footer {
    #[inline(never)]
    pub(crate) fn read(cur: &mut Cursor<'_>, keyword: u64) -> Result<Option<Self>> {
        let Some(Token::Int(offset)) = cur.next_token()? else {
            return Ok(None);
        };
        let Ok(offset) = u64::try_from(offset) else {
            return Ok(None);
        };
        let value_end = cur.pos();
        cur.skip_white()?;
        let marked = cur.eat(b"%%EOF")? && !cur.peek()?.is_some_and(is_regular);
        Ok(Some(Footer {
            keyword,
            offset,
            value_end,
            marker_end: marked.then(|| cur.pos()),
        }))
    }

    pub(crate) fn last(src: &dyn ByteSource, limits: &CosLimits) -> Result<Self> {
        let start = src.len().saturating_sub(STARTXREF_SEARCH_LEN as u64);
        let tail = read_range(src, start, STARTXREF_SEARCH_LEN)?;
        let Some(at) = last_startxref(&tail) else {
            return Err(Fault::malformed(
                start,
                cold!("the last 1024 bytes have no startxref keyword"),
            ));
        };
        let keyword = start + at as u64;
        let mut cur = Cursor::new(src, keyword + STARTXREF.len() as u64, limits);
        Footer::read(&mut cur, keyword)?.ok_or_else(|| not_an_offset(keyword))
    }

    pub(crate) fn end(&self) -> u64 {
        self.marker_end.unwrap_or(self.value_end)
    }
}

fn not_an_offset(keyword: u64) -> Fault {
    Fault::malformed(
        keyword,
        cold!("the startxref value is not an offset in the file"),
    )
}

pub(crate) fn ends_with_marker(src: &dyn ByteSource, limits: &CosLimits) -> Result<bool> {
    let Some(end) = Footer::last(src, limits)?.marker_end else {
        return Ok(false);
    };
    let mut cur = Cursor::new(src, end, limits);
    cur.skip_white()?;
    Ok(cur.peek()?.is_none())
}

fn last_startxref(tail: &[u8]) -> Option<usize> {
    tail.windows(STARTXREF.len())
        .rposition(|window| window == STARTXREF)
}

/// Work on a cross-reference chain, in file lookup order.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub enum ChainEvent {
    /// Check the deadline before a primary section, even on a cycle.
    Check,
    /// Read a primary section or its supplemental stream.
    Section {
        /// Absolute offset given by the file.
        offset: u64,
        /// Only a primary section contributes a trailer and links.
        supplemental: bool,
    },
    /// Apply the primary trailer after reading any supplemental rows.
    Commit,
}

/// The links in one primary trailer.
#[derive(Debug, Clone, Copy)]
pub struct Links {
    /// The preceding revision.
    pub prev: Option<u64>,
    /// The cross-reference stream for this revision.
    pub supplement: Option<u64>,
}

/// Why a cross-reference walk stopped.
#[derive(Debug)]
#[non_exhaustive]
pub enum ChainFault<E> {
    /// The visitor returned an error.
    Source(E),
    /// A primary section points back to this offset.
    Cycle(u64),
    /// The next primary section would exceed the limit.
    TooMany,
}

type Visit<'a, E> = dyn FnMut(ChainEvent) -> std::result::Result<Option<Links>, E> + 'a;

/// Visits sections in a repair window. Return links for a readable primary
/// section and `None` otherwise. A bad first section returns `false`. A bad
/// older section ends a usable chain. Each supplement is visited once.
///
/// # Errors
///
/// Returns [`ChainFault`] on a visitor error, a cycle or too many sections.
pub fn walk_sections<E>(
    tail: &[u8],
    max_sections: usize,
    visit: &mut Visit<'_, E>,
) -> std::result::Result<bool, ChainFault<E>> {
    let tail = &tail[tail.len().saturating_sub(STARTXREF_SEARCH_LEN)..];
    let Some(at) = last_startxref(tail) else {
        return Ok(false);
    };
    let mut lexer = Lexer::new(tail, at + STARTXREF.len(), ParsePolicy::Repair);
    let Ok(Some(Token::Int(value))) = lexer.read_token() else {
        return Ok(false);
    };
    let Ok(start) = usize::try_from(value) else {
        return Ok(false);
    };
    walk(start as u64, max_sections, Supplements::Separate, visit)
}

enum Supplements {
    Separate,
    Inline,
}

fn walk<E>(
    mut offset: u64,
    max: usize,
    supplements: Supplements,
    visit: &mut Visit<'_, E>,
) -> std::result::Result<bool, ChainFault<E>> {
    let mut seen = CosSet::new();
    let mut streams = CosSet::new();
    let mut count = 0;
    loop {
        visit(ChainEvent::Check).map_err(ChainFault::Source)?;
        if !seen.insert(offset) {
            return Err(ChainFault::Cycle(offset));
        }
        if count == max {
            return Err(ChainFault::TooMany);
        }
        let Some(links) = visit(ChainEvent::Section {
            offset,
            supplemental: false,
        })
        .map_err(ChainFault::Source)?
        else {
            return Ok(count != 0);
        };
        count += 1;
        match supplements {
            Supplements::Inline => seen.extend(links.supplement),
            Supplements::Separate => {
                if let Some(offset) = links.supplement
                    && streams.insert(offset)
                {
                    visit(ChainEvent::Section {
                        offset,
                        supplemental: true,
                    })
                    .map_err(ChainFault::Source)?;
                }
                visit(ChainEvent::Commit).map_err(ChainFault::Source)?;
            }
        }
        let Some(prev) = links.prev else {
            return Ok(true);
        };
        offset = prev;
    }
}

/// Reads each cross-reference section from the last `startxref` along the
/// `/Prev` chain. A newer section hides the entries of an older one.
pub(crate) fn read_chain(
    src: &dyn ByteSource,
    limits: &CosLimits,
    decoded: &mut u64,
) -> Result<Chain> {
    let footer = Footer::last(src, limits)?;
    if footer.offset >= src.len() {
        return Err(not_an_offset(footer.keyword));
    }
    let mut chain = Chain {
        revisions: Vec::new(),
        index: CosMap::new(),
    };
    let mut read = |event| {
        let ChainEvent::Section { offset, .. } = event else {
            limits.check()?;
            return Ok(None);
        };
        let (revision, section) = Section::read(src, offset, limits, decoded)?;
        for (num, entry) in section.entries(limits.policy) {
            if chain.index.len() >= limits.max_objects as usize && !chain.index.contains_key(&num) {
                return Err(Fault::limit(Limit::Objects));
            }
            chain.index.get_or_insert(num, entry);
        }
        let prev = match revision.trailer.get(b"Prev") {
            None => None,
            Some(&Object::Int(prev)) if prev >= 0 => Some(prev as u64),
            Some(_) => {
                return Err(Fault::malformed(
                    offset,
                    cold!("the /Prev value is not an offset"),
                ));
            }
        };
        let supplement = revision.xref.stream_offset();
        chain.revisions.put(revision);
        Ok(Some(Links { prev, supplement }))
    };
    match walk(
        footer.offset,
        limits.max_revisions,
        Supplements::Inline,
        &mut read,
    ) {
        Ok(_) => Ok(chain),
        Err(ChainFault::Source(error)) => Err(error),
        Err(ChainFault::Cycle(_)) if limits.policy == ParsePolicy::Repair => Ok(chain),
        Err(ChainFault::Cycle(offset)) => Err(Fault::malformed(
            offset,
            cold!("the /Prev chain comes back to a section that it read before"),
        )),
        Err(ChainFault::TooMany) => Err(Fault::limit(Limit::Revisions)),
    }
}

type Row = (u32, XrefEntry);

pub(crate) struct Section {
    table: Vec<Row>,
    stream: Vec<Row>,
}

impl Section {
    pub(crate) fn of(
        src: &dyn ByteSource,
        revision: &Revision,
        limits: &CosLimits,
    ) -> Result<Option<Self>> {
        let read = |offset| Ok(Section::read(src, offset, limits, &mut 0)?.1);
        revision.xref.offset().map(read).transpose()
    }

    fn read(
        src: &dyn ByteSource,
        offset: u64,
        limits: &CosLimits,
        decoded: &mut u64,
    ) -> Result<(Revision, Self)> {
        let mut cur = Cursor::new(src, offset, limits);
        if cur.next_token()? != Some(Token::Keyword(b"xref")) {
            let (trailer, stream) = read_stream_section(src, offset, limits, decoded)?;
            let xref = XrefKind::Stream { offset };
            let table = Vec::new();
            return Ok((Revision { xref, trailer }, Section { table, stream }));
        }
        let (trailer, table) = read_table(&mut cur, offset)?;
        let (xref, stream) = match trailer.get_int(b"XRefStm") {
            None => (XrefKind::Table { offset }, Vec::new()),
            Some(stream_offset) => {
                let stream_offset = u64::try_from(stream_offset).map_err(|_| {
                    Fault::malformed(offset, cold!("the /XRefStm value is not an offset"))
                })?;
                let (_, stream) = read_stream_section(src, stream_offset, limits, decoded)?;
                let xref = XrefKind::Hybrid {
                    offset,
                    stream_offset,
                };
                (xref, stream)
            }
        };
        Ok((Revision { xref, trailer }, Section { table, stream }))
    }

    /// The first row for a number applies. The stream of a hybrid section
    /// fills the numbers that the table leaves free (ISO 32000-1, 7.5.8.4).
    pub(crate) fn entries(self, policy: ParsePolicy) -> Vec<Row> {
        match policy {
            ParsePolicy::Strict => {
                let (free, used): (Vec<_>, Vec<_>) = self
                    .table
                    .into_iter()
                    .partition(|(_, entry)| matches!(entry, XrefEntry::Free { .. }));
                used.into_iter().chain(self.stream).chain(free).gather()
            }
            ParsePolicy::Repair => self.stream.into_iter().chain(self.table).gather(),
        }
    }

    pub(crate) fn conflicts(&self) -> Vec<Row> {
        let used: CosMap<u32, XrefEntry> = self
            .table
            .iter()
            .filter(|(_, entry)| !matches!(entry, XrefEntry::Free { .. }))
            .copied()
            .collect();
        let differs = |(num, row): &&Row| used.get(num).is_some_and(|entry| entry != row);
        self.stream.iter().filter(differs).copied().collect()
    }
}

pub(crate) fn skip_table(cur: &mut Cursor<'_>) -> Result<()> {
    if cur.next_token()? != Some(Token::Keyword(b"xref")) {
        return Err(Fault::malformed(cur.token_start(), cold!("expected xref")));
    }
    let mut left = cur.limits().max_objects;
    table_rows(
        cur,
        &mut |subsection| {
            let Some(remaining) = left.checked_sub(subsection.count) else {
                return false;
            };
            left = remaining;
            true
        },
        &mut |_| Some(()),
    )
}

pub(crate) fn read_table(
    cur: &mut Cursor<'_>,
    offset: u64,
) -> Result<(Dict, Vec<(u32, XrefEntry)>)> {
    let limits = cur.limits();
    let mut entries = Vec::new();
    let mut subsections = Vec::new();
    let mut visit = |row: TableRow<'_>| {
        let entry = table_entry(row.field, row.generation, row.kind, limits.policy)?;
        entries.push((row.num, entry));
        Some(())
    };
    let mut rows = 0;
    let mut permit = |subsection: Subsection| {
        subsections.push(subsection);
        rows += u64::from(subsection.count);
        rows <= u64::from(limits.max_objects)
    };
    table_rows(cur, &mut permit, &mut visit)?;
    check_disjoint(subsections, limits.policy, offset)?;
    let at = cur.pos();
    match Parser::new(cur).object(0)? {
        Object::Dict(trailer) => Ok((trailer, entries)),
        _ => Err(Fault::malformed(
            at,
            cold!("the trailer is not a dictionary"),
        )),
    }
}

/// One row `field generation kind` of a cross-reference table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TableRow<'t> {
    /// The object number of the row.
    pub num: u32,
    /// The offset of the object, or the next free object number.
    pub field: i64,
    /// The generation of the object.
    pub generation: i64,
    /// `n` for an object in use and `f` for a free number.
    pub kind: &'t [u8],
}

trait Tokens<'t> {
    fn next(&mut self) -> Result<Option<Token<'t>>>;
    fn offset(&self) -> u64;
    fn last_token_byte(&self) -> Option<u8>;

    fn int_has_digits(&self) -> bool {
        self.last_token_byte()
            .is_some_and(|byte| byte.is_ascii_digit())
    }

    fn next_int(&mut self) -> Result<Option<i64>> {
        match self.next()? {
            Some(Token::Int(value)) if self.int_has_digits() => Ok(Some(value)),
            _ => Ok(None),
        }
    }
}

impl Tokens<'static> for Cursor<'_> {
    fn next(&mut self) -> Result<Option<Token<'static>>> {
        self.next_token()
    }

    fn offset(&self) -> u64 {
        self.pos()
    }

    fn last_token_byte(&self) -> Option<u8> {
        self.last_token_byte()
    }
}

impl<'t> Tokens<'t> for Lexer<'t> {
    fn next(&mut self) -> Result<Option<Token<'t>>> {
        self.read_token()
    }

    fn offset(&self) -> u64 {
        self.pos as u64
    }

    fn last_token_byte(&self) -> Option<u8> {
        self.data.get(self.pos.checked_sub(1)?).copied()
    }
}

impl<'t> Lexer<'t> {
    /// Reads a cross-reference table from the byte after `xref` to the end
    /// of `trailer`, and gives each row to `visit`. `permit` gets the number
    /// of rows that each subsection declares, before its first row. After an
    /// error, `visit` has the rows before the damage.
    ///
    /// # Errors
    ///
    /// [`CosError::Limit`] when `permit` returns `false`, and
    /// [`CosError::Malformed`] for a line that is not a subsection or a row,
    /// or when `visit` returns `None`.
    pub fn table_rows(
        &mut self,
        permit: &mut dyn FnMut(u32) -> bool,
        visit: &mut dyn FnMut(TableRow<'t>) -> Option<()>,
    ) -> CosResult<()> {
        Ok(table_rows(
            self,
            &mut |subsection| permit(subsection.count),
            visit,
        )?)
    }
}

fn table_rows<'t>(
    tokens: &mut dyn Tokens<'t>,
    permit: &mut dyn FnMut(Subsection) -> bool,
    visit: &mut dyn FnMut(TableRow<'t>) -> Option<()>,
) -> Result<()> {
    loop {
        let start = tokens.offset();
        let not_subsection = || {
            Fault::malformed(
                start,
                cold!("a cross-reference table has a line that is not a subsection"),
            )
        };
        let first = match tokens.next()? {
            Some(Token::Keyword(b"trailer")) => return Ok(()),
            Some(Token::Int(first)) if tokens.int_has_digits() => first,
            _ => return Err(not_subsection()),
        };
        let Some(count) = tokens.next_int()? else {
            return Err(not_subsection());
        };
        let subsection = Subsection::new(first, count).ok_or_else(|| {
            Fault::malformed(
                start,
                cold!("a cross-reference subsection has a negative count or an object number past 4294967295"),
            )
        })?;
        if !permit(subsection) {
            return Err(Fault::limit(Limit::Objects));
        }
        for num in subsection.nums() {
            let at = tokens.offset();
            let row = match (tokens.next_int()?, tokens.next_int()?, tokens.next()?) {
                (Some(field), Some(generation), Some(Token::Keyword(kind @ (b"n" | b"f")))) => {
                    Some(TableRow {
                        num,
                        field,
                        generation,
                        kind,
                    })
                }
                _ => None,
            };
            row.and_then(&mut *visit).ok_or_else(|| {
                Fault::malformed(
                    at,
                    cold!("a cross-reference table entry is not N G n or N G f"),
                )
            })?;
        }
    }
}

#[derive(Clone, Copy)]
struct Subsection {
    first: u32,
    count: u32,
}

impl Subsection {
    fn new(first: i64, count: i64) -> Option<Self> {
        let subsection = Subsection {
            first: u32::try_from(first).ok()?,
            count: u32::try_from(count).ok()?,
        };
        (subsection.end() <= OBJECT_NUMBERS).then_some(subsection)
    }

    fn end(self) -> u64 {
        u64::from(self.first) + u64::from(self.count)
    }

    fn nums(self) -> impl Iterator<Item = u32> {
        (0..self.count).map(move |place| self.first + place)
    }
}

fn check_disjoint(subsections: Vec<Subsection>, policy: ParsePolicy, offset: u64) -> Result<()> {
    if policy == ParsePolicy::Strict
        && sorted_by(subsections, |a, b| a.first.cmp(&b.first))
            .windows(2)
            .any(|pair| u64::from(pair[1].first) < pair[0].end())
    {
        return Err(Fault::malformed(
            offset,
            cold!("two subsections of a cross-reference section share an object number"),
        ));
    }
    Ok(())
}

fn table_entry(field: i64, generation: i64, kind: &[u8], policy: ParsePolicy) -> Option<XrefEntry> {
    let generation = policy.generation(generation)?;
    match kind {
        b"n" => Some(XrefEntry::InUse {
            offset: u64::try_from(field).ok()?,
            generation,
        }),
        b"f" => Some(XrefEntry::Free {
            next: u32::try_from(field).ok()?,
            generation,
        }),
        _ => None,
    }
}

fn read_stream_section(
    src: &dyn ByteSource,
    offset: u64,
    limits: &CosLimits,
    decoded: &mut u64,
) -> Result<(Dict, Vec<(u32, XrefEntry)>)> {
    let mut cur = Cursor::new(src, offset, limits);
    let (_, parsed) = parse_indirect(&mut cur)?;
    let Parsed::Stream { dict, data_offset } = parsed else {
        return Err(Fault::malformed(
            offset,
            cold!("the cross-reference offset names no xref table and no stream"),
        ));
    };
    if !dict.has_name(b"Type", b"XRef") {
        return Err(Fault::malformed(
            offset,
            cold!("the cross-reference stream has no /Type /XRef"),
        ));
    }
    let layout = RowLayout::read(&dict, limits.policy, offset)?;
    if layout.rows() > u64::from(limits.max_objects) {
        return Err(Fault::limit(Limit::Objects));
    }
    let data_len = stream::extent(src, data_offset, dict.get_int(b"Length"), limits)?;
    let mut direct = |object: &Object| match object {
        Object::Ref(_) => Err(Fault::malformed(
            offset,
            cold!("a cross-reference stream has an indirect filter value"),
        )),
        other => Ok(other.clone()),
    };
    let chain = stream::filter_chain(&dict, data_offset, &mut direct)?;
    let data = limits.decode_after(*decoded, &|limits| {
        stream::decode_data(src, data_offset, data_len, &chain, limits)
    })?;
    *decoded += data.len() as u64;
    let entries = layout.entries(&data, limits.policy, offset)?;
    Ok((dict, entries))
}

/// One row of a cross-reference stream (ISO 32000-1, 7.5.8.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamRow {
    /// The object number of the row.
    pub num: u32,
    /// The type of the entry, which is 1 when the first width is 0.
    pub kind: u64,
    /// The offset (type 1), the number of the object stream (type 2), or the
    /// next free object number (type 0).
    pub second: u64,
    /// The generation (types 0 and 1), or the index in the object stream
    /// (type 2).
    pub third: u64,
}

fn row_widths<T>(values: &[T], integer: fn(&T) -> Option<i64>) -> Option<[usize; 3]> {
    let values = <&[T; 3]>::try_from(values).ok()?;
    let widths = values.each_ref().map(|item| {
        integer(item)
            .and_then(|n| usize::try_from(n).ok())
            .unwrap_or(usize::MAX)
    });
    valid_widths(widths).then_some(widths)
}

fn valid_widths(widths: [usize; 3]) -> bool {
    widths != [0; 3] && widths.iter().all(|&width| width <= 8)
}

/// Reads a repair stream with the supplied integer projection. Ignores
/// non-integers in `index` and keeps rows up to the first damaged pair or
/// truncated row. Returns `None` only for an invalid width array.
pub fn read_rows<T>(
    widths: &[T],
    index: Option<&[T]>,
    size: i64,
    integer: fn(&T) -> Option<i64>,
    data: &[u8],
    visit: &mut dyn FnMut(StreamRow) -> Option<()>,
) -> Option<()> {
    let widths = row_widths(widths, integer)?;
    let mut rows = data.chunks_exact(widths.iter().sum());
    let mut subsection = |first: i64, count: i64| {
        let first = u32::try_from(first).ok()?;
        let count = u32::try_from(count.min(u32::MAX.into())).ok()?;
        visit_rows(widths, &mut rows, first, count, visit)
    };
    if let Some(index) = index {
        let mut values = index.iter().filter_map(integer);
        while let (Some(first), Some(count)) = (values.next(), values.next()) {
            if subsection(first, count).is_none() {
                break;
            }
        }
    } else {
        subsection(0, size);
    }
    Some(())
}

/// Reads the rows of a cross-reference stream from its decoded `data`, and
/// gives each row to `visit`. `subsections` has the first object number and
/// the number of rows of each subsection. Returns `None` for a width above 8,
/// for a row without bytes, for data that ends before the last row, or when
/// `visit` returns `None`. `visit` then has the rows before that place. A
/// subsection ends at the object number `u32::MAX`, also when it declares more
/// rows. The next subsection then starts at the next row of `data`.
pub fn stream_rows(
    widths: [usize; 3],
    subsections: &[(u32, u32)],
    data: &[u8],
    visit: &mut dyn FnMut(StreamRow) -> Option<()>,
) -> Option<()> {
    if !valid_widths(widths) {
        return None;
    }
    let mut rows = data.chunks_exact(widths.iter().sum());
    for &(first, count) in subsections {
        visit_rows(widths, &mut rows, first, count, visit)?;
    }
    Some(())
}

fn visit_rows(
    [first_len, second_len, _]: [usize; 3],
    rows: &mut std::slice::ChunksExact<'_, u8>,
    first: u32,
    count: u32,
    visit: &mut dyn FnMut(StreamRow) -> Option<()>,
) -> Option<()> {
    for num in (first..=u32::MAX).take(count as usize) {
        let (kind, rest) = rows.next()?.split_at_checked(first_len)?;
        let (second, third) = rest.split_at_checked(second_len)?;
        visit(StreamRow {
            num,
            kind: if first_len == 0 { 1 } else { be(kind) },
            second: be(second),
            third: be(third),
        })?;
    }
    Some(())
}

struct RowLayout {
    widths: [usize; 3],
    subsections: Vec<Subsection>,
}

impl RowLayout {
    fn read(dict: &Dict, policy: ParsePolicy, offset: u64) -> Result<Self> {
        let malformed = || {
            Fault::malformed(
                offset,
                cold!("the /W, /Index or /Size value of a cross-reference stream is not valid"),
            )
        };
        let widths = match dict.get(b"W") {
            Some(Object::Array(items)) => row_widths(items, Object::as_int),
            _ => None,
        }
        .ok_or_else(malformed)?;
        let size = dict
            .get_int(b"Size")
            .and_then(|size| u64::try_from(size).ok())
            .filter(|&size| size <= OBJECT_NUMBERS)
            .ok_or_else(malformed)?;
        let index: Vec<i64> = match dict.get(b"Index") {
            None => vec![0, size as i64],
            Some(Object::Array(items)) if items.len() % 2 == 0 => items
                .iter()
                .map(Object::as_int)
                .gather_all()
                .ok_or_else(malformed)?,
            Some(_) => return Err(malformed()),
        };
        let subsections: Vec<Subsection> = index
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&[first, count]| {
                Subsection::new(first, count)
                    .filter(|subsection| subsection.end() <= size || policy == ParsePolicy::Repair)
            })
            .gather_all()
            .ok_or_else(malformed)?;
        check_disjoint(subsections.clone(), policy, offset)?;
        Ok(RowLayout {
            widths,
            subsections,
        })
    }

    fn rows(&self) -> u64 {
        self.subsections
            .iter()
            .map(|subsection| u64::from(subsection.count))
            .sum()
    }

    fn entries(
        &self,
        data: &[u8],
        policy: ParsePolicy,
        offset: u64,
    ) -> Result<Vec<(u32, XrefEntry)>> {
        let row_len: usize = self.widths.iter().sum();
        let needed = usize::try_from(self.rows())
            .ok()
            .and_then(|rows| rows.checked_mul(row_len));
        if needed.is_none_or(|needed| data.len() < needed) {
            return Err(Fault::malformed(
                offset,
                cold!("the data of a cross-reference stream ends before its last row"),
            ));
        }
        let subsections: Vec<_> = self
            .subsections
            .iter()
            .map(|subsection| (subsection.first, subsection.count))
            .collect();
        let mut entries = Vec::new();
        stream_rows(self.widths, &subsections, data, &mut |row| {
            entries.push((row.num, row_entry(&row, policy)?));
            Some(())
        })
        .ok_or_else(|| {
            Fault::malformed(
                offset,
                cold!("a field of a cross-reference stream row is out of range"),
            )
        })?;
        Ok(entries)
    }
}

fn be(bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .fold(0, |value, &byte| value << 8 | u64::from(byte))
}

fn row_entry(row: &StreamRow, policy: ParsePolicy) -> Option<XrefEntry> {
    let &StreamRow { second, third, .. } = row;
    Some(match row.kind {
        0 => XrefEntry::Free {
            next: u32::try_from(second).ok()?,
            generation: policy.generation(third)?,
        },
        1 => XrefEntry::InUse {
            offset: second,
            generation: policy.generation(third)?,
        },
        2 => XrefEntry::Compressed {
            stream: u32::try_from(second).ok()?,
            index: u32::try_from(third).ok()?,
        },
        _ => XrefEntry::Null,
    })
}
