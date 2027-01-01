//! The bytes of a revision and of a value, for a caller that checks what a
//! signature covers (ISO 32000-1, 7.5.6 and 12.8.1).

use std::collections::BTreeMap;

use weavon_core::{SortCold as _, SortColdFn as _};

use crate::map::{CosMap, CosSet};
use std::ops::Range;

use crate::cursor::Cursor;
use crate::doc::{CosDoc, resolve_readable};
use crate::error::{CosResult, Fault, Result, skip_damage};
use crate::limits::CosLimits;
use crate::object::{ObjRef, Object};
use crate::parser::{Parsed, check_object, entry_span, parse_header, parse_indirect};
use crate::stream;
use crate::syntax::{ParsePolicy, Token};
use crate::xref::{
    Footer, HEADER_SEARCH_LEN, Revision, STARTXREF, Section, XrefEntry, XrefKind, read_table,
};

/// `/T` of a linearized file is the offset of the white space before the
/// first row of the main table, or about the offset of the main stream. So
/// the `xref` keyword and the numbers after it can be between the two.
const MAX_MAIN_ROWS_DISTANCE: u64 = 32;

/// A part of the file that a strict writer does not make, or that adds to
/// an earlier revision.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Anomaly {
    /// The bytes of the part.
    pub span: Range<u64>,
    /// What the part is.
    pub kind: AnomalyKind,
}

/// The kinds of [`Anomaly`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum AnomalyKind {
    /// An incremental update after an earlier revision.
    Update,
    /// A comment in an object or in a trailer.
    Comment,
    /// An entry whose key an earlier entry of the same dictionary has.
    DuplicateKey,
    /// An object or a trailer whose syntax breaks before its end, for
    /// example an array without its closing bracket or an object without
    /// `endobj`. Also an object whose number or generation is not the one of
    /// its cross-reference entry.
    Broken,
    /// An object that the `/XRefStm` stream of a hybrid section gives to a
    /// number, when the table of the section gives another object in use to
    /// this number. [`ParsePolicy::Strict`] reads the object of the table,
    /// and [`ParsePolicy::Repair`] reads the object of the stream. When the
    /// stream names no object at a file offset, the part is the stream itself.
    Shadowed,
    /// Bytes other than white space after the end of the newest revision.
    TrailingBytes,
}

impl CosDoc<'_> {
    /// Returns the offset after the `%%EOF` of `revision`, or `None` when no
    /// `startxref` with an `%%EOF` names its section. The older section of a linearized file
    /// has no such `startxref`. An end-of-line marker can follow the offset.
    ///
    /// A `startxref` in a comment, a string or the data of a stream does not
    /// count. When more than one `startxref` names the section, the first one
    /// ends the revision, so that later bytes never count as a part of it.
    ///
    /// # Errors
    ///
    /// The errors of [`CosDoc::open`] for the sections of the file, and
    /// [`CosError::Limit`](crate::CosError::Limit) when an object before the
    /// `startxref` passes a limit.
    pub fn revision_end(&self, revision: &Revision) -> CosResult<Option<u64>> {
        if self.revisions()[0].xref == revision.xref {
            return Ok(self.newest_end()?);
        }
        let mut end = None;
        self.earlier_revisions(|doc, _| {
            if doc.revisions()[0].xref == revision.xref {
                end = doc.newest_end()?;
            }
            Ok(())
        })?;
        Ok(end)
    }

    fn newest_end(&self) -> Result<Option<u64>> {
        let limits = repairing(self.limits());
        let xref = self.revisions()[0].xref;
        let Some(section) = xref.offset() else {
            return Ok(None);
        };
        let mut cur = Cursor::new(self.source(), section, &limits);
        if let XrefKind::Stream { .. } = xref {
            self.skip_object(&mut cur)?;
        } else {
            cur.next_token()?;
            read_table(&mut cur, section)?;
        }
        while let Some(Some(token)) = skip_damage(cur.next_token())? {
            limits.check()?;
            let (start, after) = (cur.token_start(), cur.pos());
            match token {
                Token::Keyword(STARTXREF) => {
                    if let Some(Some(footer)) = skip_damage(Footer::read(&mut cur, start))?
                        && footer.offset == section
                        && footer.marker_end.is_some()
                    {
                        return Ok(footer.marker_end);
                    }
                    cur.seek(after);
                }
                Token::Int(_) => {
                    cur.seek(start);
                    if skip_damage(self.skip_object(&mut cur))?.is_none() {
                        cur.seek(after);
                    }
                }
                _ => {}
            }
        }
        Ok(None)
    }

    /// Moves `cur` from the header of an object to the end of its value or of
    /// its stream data. Gives the header, and `true` for a stream.
    fn skip_object(&self, cur: &mut Cursor<'_>) -> Result<(ObjRef, bool)> {
        let (found, parsed) = parse_indirect(cur)?;
        let Parsed::Stream { dict, data_offset } = parsed else {
            return Ok((found, false));
        };
        let declared = resolve_readable(self, dict.get(b"Length"))?;
        let declared = declared.as_ref().and_then(Object::as_int);
        let len = stream::extent(self.source(), data_offset, declared, cur.limits())?;
        cur.seek(data_offset + len);
        Ok((found, true))
    }

    /// Returns the entries that the cross-reference section of `revision`
    /// sets. A revision that the repair scan made has no entries.
    ///
    /// # Errors
    ///
    /// The errors of [`CosDoc::open`] for the section.
    pub fn revision_entries(&self, revision: &Revision) -> CosResult<BTreeMap<u32, XrefEntry>> {
        let section = Section::of(self.source(), revision, self.limits())?;
        let entries = section.map(|section| section.entries(self.limits().policy));
        Ok(entries.into_iter().flatten().rev().collect())
    }

    /// Returns the raw bytes of the value of `key` in the dictionary or
    /// stream dictionary `r`. For the `/Contents` of a signature, the span
    /// starts at `<` and ends after `>`, so it is the gap that
    /// `/ByteRange` leaves. A repeated key gives its last value, as
    /// [`Dict::get`](crate::Dict::get) does.
    ///
    /// The result is `None` when the object is not a dictionary, has no such
    /// key, is not in use, or is in an object stream.
    ///
    /// # Errors
    ///
    /// The errors of [`CosDoc::get_object`].
    pub fn value_span(&self, r: ObjRef, key: &[u8]) -> CosResult<Option<Range<u64>>> {
        let Some(XrefEntry::InUse { offset, generation }) = self.xref_entry(r.num) else {
            return Ok(None);
        };
        if generation != r.generation && self.limits().policy == ParsePolicy::Strict {
            return Ok(None);
        }
        let mut cur = Cursor::new(self.source(), offset, self.limits());
        Ok(entry_span(&mut cur, r, key)?)
    }

    /// Lists the anomalies of the file in the order of their offsets. The
    /// list covers the objects at a file offset and the trailers of each
    /// revision. It does not cover the objects in an object stream, or the
    /// bytes between two objects. Objects of a damaged file can overlap, so
    /// set [`CosLimits::deadline`] for an untrusted file.
    ///
    /// # Errors
    ///
    /// [`CosError::Limit`](crate::CosError::Limit) for more than [`CosLimits::max_entries`]
    /// anomalies or when an object passes a limit, and the errors of the
    /// source.
    pub fn anomalies(&self) -> CosResult<Vec<Anomaly>> {
        let limits = repairing(self.limits());
        let mut checks = Checks {
            limits: &limits,
            end_by_section: CosMap::new(),
            seen: CosSet::new(),
            found: Vec::new(),
        };
        checks.objects(self, self.index().iter().map(|(&num, &entry)| (num, entry)))?;
        checks.newest_revision(self)?;
        self.earlier_revisions(|doc, _| checks.newest_revision(doc))?;
        checks.updates(self)?;
        checks.trailing_bytes(self)?;
        let mut found = checks.found;
        found.sort_cold_fn(|a, b| {
            (a.span.start, a.span.end, a.kind).cmp(&(b.span.start, b.span.end, b.kind))
        });
        found.dedup();
        Ok(found)
    }
}

fn repairing(limits: &CosLimits) -> CosLimits {
    CosLimits {
        policy: ParsePolicy::Repair,
        ..limits.clone()
    }
}

struct Checks<'l> {
    limits: &'l CosLimits,
    end_by_section: CosMap<u64, u64>,
    seen: CosSet<Check>,
    found: Vec<Anomaly>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct Check {
    offset: u64,
    wanted: Option<ObjRef>,
    shadowed: bool,
}

impl Checks<'_> {
    fn newest_revision(&mut self, doc: &CosDoc<'_>) -> Result<()> {
        let revision = &doc.revisions()[0];
        let xref = revision.xref;
        self.end_by_section
            .extend(xref.offset().zip(doc.newest_end()?));
        if let XrefKind::Table { offset } | XrefKind::Hybrid { offset, .. } = xref {
            self.record(doc, offset, |cur| {
                cur.next_token()?;
                read_table(cur, offset).map(drop)
            })?;
        }
        let Some(section) = Section::of(doc.source(), revision, doc.limits())? else {
            return Ok(());
        };
        if let Some(offset) = xref.stream_offset() {
            for (num, entry) in section.conflicts() {
                self.object(
                    doc,
                    Check {
                        shadowed: true,
                        ..Check::of(num, entry).unwrap_or(Check::unnamed(offset))
                    },
                )?;
            }
            self.object(doc, Check::unnamed(offset))?;
        }
        self.objects(doc, section.entries(doc.limits().policy))
    }

    fn objects(
        &mut self,
        doc: &CosDoc<'_>,
        entries: impl IntoIterator<Item = (u32, XrefEntry)>,
    ) -> Result<()> {
        let entries = entries.into_iter();
        let mut checks: Vec<Check> = entries
            .filter_map(|(num, entry)| Check::of(num, entry))
            .collect();
        checks.sort_cold();
        checks
            .into_iter()
            .try_for_each(|check| self.object(doc, check))
    }

    fn object(&mut self, doc: &CosDoc<'_>, check: Check) -> Result<()> {
        if !self.seen.insert(check) || check.is_unused(doc, self.limits)? {
            return Ok(());
        }
        self.record(doc, check.offset, |cur| {
            let read = object_with_end(doc, cur, check.wanted);
            if check.shadowed {
                cur.note(AnomalyKind::Shadowed, check.offset)?;
            }
            read
        })
    }

    fn record(
        &mut self,
        doc: &CosDoc<'_>,
        start: u64,
        read: impl FnOnce(&mut Cursor<'_>) -> Result<()>,
    ) -> Result<()> {
        self.limits.check()?;
        let found = std::mem::take(&mut self.found);
        let mut cur = Cursor::recording(doc.source(), start, self.limits, found);
        if skip_damage(read(&mut cur))?.is_none() {
            cur.note(AnomalyKind::Broken, start)?;
        }
        self.found = cur.into_notes();
        Ok(())
    }

    fn updates(&mut self, doc: &CosDoc<'_>) -> Result<()> {
        let sections = doc.revisions().iter().filter_map(|rev| rev.xref.offset());
        let sections: Vec<u64> = sections.collect();
        for (place, pair) in sections.windows(2).enumerate() {
            let is_oldest = place + 2 == sections.len();
            if is_oldest && self.is_linearized(doc, &doc.revisions()[place], pair[1])? {
                continue;
            }
            let (low, high) = (pair[0].min(pair[1]), pair[0].max(pair[1]));
            let end_of = |section| self.end_by_section.get(section).copied();
            let start = end_of(&low).filter(|&end| end <= high).unwrap_or(low);
            let end = end_of(&high)
                .or(end_of(&low).filter(|&end| end > high))
                .unwrap_or(doc.source().len());
            self.found.push(Anomaly {
                span: start..end,
                kind: AnomalyKind::Update,
            });
        }
        Ok(())
    }

    /// The first-page section and the main section of a linearized file are
    /// one revision (ISO 32000-1, Annex F).
    fn is_linearized(&self, doc: &CosDoc<'_>, first: &Revision, main: u64) -> Result<bool> {
        let Some(section) = first.xref.offset().filter(|&section| section < main) else {
            return Ok(false);
        };
        let mut cur = Cursor::new(doc.source(), 0, self.limits);
        cur.skip_space()?;
        if cur.pos() >= (HEADER_SEARCH_LEN as u64).min(section) {
            return Ok(false);
        }
        let Some((_, Parsed::Object(Object::Dict(dict)))) = skip_damage(parse_indirect(&mut cur))?
        else {
            return Ok(false);
        };
        let int = |key: &[u8]| {
            dict.get_int(key)
                .and_then(|value| u64::try_from(value).ok())
        };
        let (Some(len), Some(page), Some(main_rows), Some(end)) = (
            int(b"L"),
            int(b"O"),
            int(b"T"),
            self.end_by_section.get(&section).copied(),
        ) else {
            return Ok(false);
        };
        let mut after_end = Cursor::new(doc.source(), end, self.limits);
        after_end.skip_white()?;
        let entries = doc.revision_entries(first)?;
        let page = u32::try_from(page).ok().and_then(|page| entries.get(&page));
        Ok(dict.get(b"Linearized").is_some()
            && (end..=after_end.pos()).contains(&len)
            && main.abs_diff(main_rows) <= MAX_MAIN_ROWS_DISTANCE
            && matches!(
                page,
                Some(XrefEntry::InUse { .. } | XrefEntry::Compressed { .. })
            ))
    }

    fn trailing_bytes(&mut self, doc: &CosDoc<'_>) -> Result<()> {
        let newest = doc.revisions()[0].xref.offset();
        let end = match newest.and_then(|section| self.end_by_section.get(&section)) {
            Some(&end) => end,
            None => match skip_damage(Footer::last(doc.source(), self.limits))? {
                Some(footer) => footer.end(),
                None => return Ok(()),
            },
        };
        let mut cur = Cursor::new(doc.source(), end, self.limits);
        cur.skip_white()?;
        if cur.peek()?.is_some() {
            self.found.push(Anomaly {
                span: cur.pos()..doc.source().len(),
                kind: AnomalyKind::TrailingBytes,
            });
        }
        Ok(())
    }
}

impl Check {
    fn of(num: u32, entry: XrefEntry) -> Option<Self> {
        let XrefEntry::InUse { offset, generation } = entry else {
            return None;
        };
        Some(Check {
            wanted: Some(ObjRef::new(num, generation)),
            ..Check::unnamed(offset)
        })
    }

    fn unnamed(offset: u64) -> Self {
        Check {
            offset,
            wanted: None,
            shadowed: false,
        }
    }

    /// The macOS writer gives offset 0, where the file header is, to each number
    /// that it does not use.
    fn is_unused(self, doc: &CosDoc<'_>, limits: &CosLimits) -> Result<bool> {
        if self.offset != 0 || self.shadowed || self.wanted.is_none() {
            return Ok(false);
        }
        let mut cur = Cursor::new(doc.source(), 0, limits);
        Ok(cur.peek()? == Some(b'%') && skip_damage(parse_header(&mut cur))? != self.wanted)
    }
}

fn object_with_end(doc: &CosDoc<'_>, cur: &mut Cursor<'_>, wanted: Option<ObjRef>) -> Result<()> {
    let start = cur.pos();
    let (found, is_stream) = doc.skip_object(cur)?;
    if is_stream && cur.next_token()? != Some(Token::Keyword(b"endstream"))
        || cur.next_token()? != Some(Token::Keyword(b"endobj"))
    {
        return Err(Fault::malformed(start, cold!("an object has no endobj")));
    }
    match wanted {
        Some(wanted) => check_object(found, wanted, ParsePolicy::Strict, start),
        None => Ok(()),
    }
}
