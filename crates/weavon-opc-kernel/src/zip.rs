//! ZIP and ZIP64 archives in one file, with stored and Deflate entries.
//!
//! The entries must fill the space before the directory exactly. Names are in
//! UTF-8, and two names are equal by the rules of Office packages, which ignore
//! the case of ASCII letters.

use crate::{
    BudgetError,
    Error::*,
    Fuel, Result, Session, Sink, Source, charge_sort,
    io::room,
    session::{Content, Emit},
    utf8,
};
use alloc::{borrow::Cow, string::String, vec::Vec};
use core::{cmp::Ordering, ops::Range};
use weavon_base::{BoundedBuf, BoundedVec};

mod central;
mod writer;
pub use central::{CentralHeader, MovedHeader};
pub(crate) use writer::{Item, assemble};
pub use writer::{write, write_to};

const LOCAL: usize = 30;
const CENTRAL: usize = 46;
const END: usize = 22;
const LOCATOR: usize = 20;
const END64: usize = 56;
const DEFLATED: u16 = 8;
const DESCRIPTOR: u16 = 8;
const UTF8_NAME: u16 = 0x800;
/// The version needed to extract an entry with a ZIP64 field.
const ZIP64_VERSION: u16 = 45;
/// The time and the date that a central header has for an unset time.
const UNSET_TIME: [u8; 4] = [0, 0, 33, 0];

pub(crate) fn cmp(a: &str, b: &str) -> Ordering {
    normalized(a)
        .map(|b| b.to_ascii_lowercase())
        .cmp(normalized(b).map(|b| b.to_ascii_lowercase()))
}
pub(crate) fn normalized(name: &str) -> impl Iterator<Item = u8> + '_ {
    let mut bytes = name.as_bytes();
    core::iter::from_fn(move || {
        let (&b, rest) = bytes.split_first()?;
        bytes = rest;
        if b == b'%'
            && let Some(pair) = rest.get(..2)
            && let Ok(hex) = core::str::from_utf8(pair)
            && let Ok(value) = u8::from_str_radix(hex, 16)
            && !value.is_ascii()
        {
            bytes = &rest[2..];
            return Some(value);
        }
        Some(b)
    })
}
fn valid_segment(segment: &str) -> bool {
    if !segment.contains('%') {
        return !segment.trim().is_empty() && !segment.chars().any(char::is_control);
    }
    let mut bytes = normalized(segment);
    let mut content = false;
    let mut buf = [0; 4];
    while let Some(first) = bytes.next() {
        let width = match first {
            0..=127 => 1,
            194..=223 => 2,
            224..=239 => 3,
            240..=244 => 4,
            _ => return false,
        };
        buf[0] = first;
        for dst in &mut buf[1..width] {
            let Some(next) = bytes.next() else {
                return false;
            };
            *dst = next;
        }
        let Ok(ch) = core::str::from_utf8(&buf[..width]) else {
            return false;
        };
        if ch.chars().any(char::is_control) {
            return false;
        }
        content |= !ch.trim().is_empty();
    }
    content
}
pub(crate) fn validate_name(name: &str) -> Result<()> {
    if name.len() > u16::MAX as usize {
        return Err(PartName);
    }
    let path = name.strip_suffix('/').unwrap_or(name);
    if path
        .split('/')
        .any(|s| !valid_segment(s) || s.ends_with('.') || s.contains(['\\', ':', '?', '#']))
    {
        return Err(PartName);
    }
    for (i, _) in path.match_indices('%') {
        let pair = path.get(i + 1..i + 3).ok_or(PartName)?;
        if !pair.bytes().all(|x| x.is_ascii_hexdigit()) {
            return Err(PartName);
        }
        let byte = u8::from_str_radix(pair, 16).map_err(|_| PartName)?;
        if byte.is_ascii_control()
            || byte.is_ascii_alphanumeric()
            || matches!(byte, b'.' | b'/' | b'\\' | b'-' | b'_' | b'~')
        {
            return Err(PartName);
        }
    }
    Ok(())
}

fn take<'a>(s: &mut &'a [u8], n: usize) -> Result<&'a [u8]> {
    let (head, rest) = s.split_at_checked(n).ok_or(Zip)?;
    *s = rest;
    Ok(head)
}
fn u16le(s: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([s[i], s[i + 1]])
}
fn u32le(s: &[u8], i: usize) -> u32 {
    u32::from(u16le(s, i)) | u32::from(u16le(s, i + 2)) << 16
}
fn u64le(s: &[u8], i: usize) -> u64 {
    u64::from(u32le(s, i)) | u64::from(u32le(s, i + 4)) << 32
}
fn value(old: u32, wide: u64) -> Result<u64> {
    if old != u32::MAX && u64::from(old) != wide {
        return Err(Directory);
    }
    Ok(wide)
}

/// Where the directory is, and how many headers it has.
struct End {
    directory: Range<u64>,
    count: u64,
}

fn end_record(source: Source<'_>, s: &mut Session<'_>) -> Result<End> {
    let size = source.len();
    let scan = (LOCATOR + END + usize::from(u16::MAX)) as u64;
    let mut tail_start = size.saturating_sub(scan);
    if matches!(source, Source::Reader(_))
        && tail_start == 0
        && size >= (LOCAL + END) as u64
        && source.fetch(0, 4, &mut s.input, &mut s.fuel)? == b"PK\x03\x04"
    {
        // The local header signature cannot contain the end record.
        tail_start = 4;
    }
    let tail_len = (size - tail_start) as usize;
    s.checkpoint(tail_len.max(1))?;
    let tail = source.fetch(tail_start, tail_len, &mut s.input, &mut s.fuel)?;
    let mut found = None;
    for i in 0..tail.len().saturating_sub(END - 1) {
        let record = &tail[i..];
        if record.starts_with(b"PK\x05\x06")
            && END + usize::from(u16le(record, 20)) == record.len()
            && found.replace(i).is_some()
        {
            return Err(Directory);
        }
    }
    let at = found.ok_or(Directory)?;
    let e = &tail[at..];
    if u32le(e, 4) != 0 || u16le(e, 8) != u16le(e, 10) {
        return Err(Directory);
    }
    let count = u16le(e, 10);
    let len = u32le(e, 12);
    let start = u32le(e, 16);
    let end = tail_start + at as u64;
    let locator = at
        .checked_sub(LOCATOR)
        .map(|i| &tail[i..at])
        .filter(|l| l.starts_with(b"PK\x06\x07"));
    let Some(locator) = locator else {
        if count == u16::MAX || len == u32::MAX || start == u32::MAX {
            return Err(Directory);
        }
        return end_of(start.into(), len.into(), count.into(), end);
    };
    if u32le(locator, 4) != 0 || u32le(locator, 16) != 1 {
        return Err(Directory);
    }
    let offset = u64le(locator, 8);
    let room = (end - LOCATOR as u64)
        .checked_sub(offset)
        .filter(|&room| room >= END64 as u64)
        .ok_or(Directory)?;
    let z = source.fetch(offset, END64, &mut s.input, &mut s.fuel)?;
    if !z.starts_with(b"PK\x06\x06")
        || u64le(z, 4) != room - 12
        || u64le(z, 16) != 0
        || u64le(z, 24) != u64le(z, 32)
        || (count != u16::MAX && u64::from(count) != u64le(z, 32))
    {
        return Err(Directory);
    }
    end_of(
        value(start, u64le(z, 48))?,
        value(len, u64le(z, 40))?,
        u64le(z, 32),
        offset,
    )
}

/// The directory must end where the next record starts.
fn end_of(start: u64, len: u64, count: u64, next: u64) -> Result<End> {
    if start.checked_add(len) != Some(next) || count > len / CENTRAL as u64 {
        return Err(Directory);
    }
    Ok(End {
        directory: start..next,
        count,
    })
}

#[derive(Debug)]
struct Record {
    name: Range<usize>,
    central: Range<usize>,
    local: Range<u64>,
    content: Content,
    flags: u16,
    wide_sizes: bool,
    wide_offset: bool,
}

/// Returns the values of the ZIP64 extra field. A Unicode path field must have
/// the name of the entry.
fn extra64<'a>(mut fields: &'a [u8], name: &[u8], s: &mut Session<'_>) -> Result<Option<&'a [u8]>> {
    let mut wide = None;
    let mut unicode_path = false;
    while !fields.is_empty() {
        let header = take(&mut fields, 4)?;
        let body = take(&mut fields, u16le(header, 2).into())?;
        match u16le(header, 0) {
            1 if wide.replace(body).is_some() => return Err(Header),
            0x7075 if core::mem::replace(&mut unicode_path, true) => return Err(Header),
            0x7075
                if body.len() < 5
                    || body[0] != 1
                    || &body[5..] != name
                    || u32le(body, 1) != s.crc32(name) =>
            {
                return Err(Header);
            }
            _ => {}
        }
    }
    Ok(wide)
}
fn field(n: u32, extra: &mut &[u8]) -> Result<u64> {
    if n == u32::MAX {
        Ok(u64le(take(extra, 8)?, 0))
    } else {
        Ok(n.into())
    }
}

impl Record {
    /// Reads the header at the start of `rest`. `all` is the directory.
    fn parse(all: &[u8], rest: &mut &[u8], names: usize, s: &mut Session<'_>) -> Result<Self> {
        let start = all.len() - rest.len();
        let h = take(rest, CENTRAL)?;
        if !h.starts_with(b"PK\x01\x02") {
            return Err(Directory);
        }
        let flags = u16le(h, 8);
        let method = u16le(h, 10);
        if !matches!(method, 0 | DEFLATED)
            || flags & !0x080e != 0
            || (method == 0 && flags & 6 != 0)
        {
            return Err(UnsupportedZip);
        }
        let raw_name = take(rest, u16le(h, 28).into())?;
        if flags & UTF8_NAME == 0 && !raw_name.is_ascii() {
            return Err(UnsupportedZip);
        }
        let name = utf8(raw_name)?;
        validate_name(name)?;
        let extra = take(rest, u16le(h, 30).into())?;
        let mut wide = extra64(extra, raw_name, s)?.unwrap_or_default();
        take(rest, u16le(h, 32).into())?;
        let wide_sizes = u32le(h, 24) == u32::MAX || u32le(h, 20) == u32::MAX;
        let length = field(u32le(h, 24), &mut wide)?;
        let packed = field(u32le(h, 20), &mut wide)?;
        let wide_offset = u32le(h, 42) == u32::MAX;
        let offset = field(u32le(h, 42), &mut wide)?;
        let disk = match u16le(h, 34) {
            u16::MAX => u32le(take(&mut wide, 4)?, 0),
            disk => disk.into(),
        };
        if disk != 0 || !wide.is_empty() {
            return Err(Directory);
        }
        if (method == 0 && packed != length) || (name.ends_with('/') && length != 0) {
            return Err(Size);
        }
        Ok(Self {
            name: names..names + name.len(),
            central: start..all.len() - rest.len(),
            local: offset..offset,
            content: Content {
                range: 0..packed,
                deflated: method == DEFLATED,
                length,
                crc: u32le(h, 16),
            },
            flags,
            wide_sizes,
            wide_offset,
        })
    }

    /// Checks the local record from `self.local.start` to `limit` and finds the
    /// content in it.
    fn locate(
        &mut self,
        source: Source<'_>,
        central: &[u8],
        limit: u64,
        s: &mut Session<'_>,
    ) -> Result<()> {
        let start = self.local.start;
        let room = limit.checked_sub(start).ok_or(EntryRange)?;
        if room < LOCAL as u64 {
            return Err(EntryRange);
        }
        let c = &central[self.central.clone()];
        let h = source.fetch(start, LOCAL, &mut s.input, &mut s.fuel)?;
        let h: [u8; LOCAL] = *h.first_chunk().ok_or(EntryRange)?;
        let version = u16le(&h, 4);
        let promoted = self.wide_offset && version.max(ZIP64_VERSION) == u16le(c, 6);
        if !h.starts_with(b"PK\x03\x04")
            || (version != u16le(c, 6) && !promoted)
            || h[6..10] != c[8..12]
            || (h[10..14] != c[12..16] && c[12..16] != UNSET_TIME)
            || h[26..28] != c[28..30]
        {
            return Err(Header);
        }
        let name_len = self.name.len();
        let variable = name_len + usize::from(u16le(&h, 28));
        let content_start = start + (LOCAL + variable) as u64;
        if room < (LOCAL + variable) as u64 {
            return Err(Zip);
        }
        let mut buf = core::mem::take(&mut s.input);
        let fields = source.fetch(start + LOCAL as u64, variable, &mut buf, &mut s.fuel)?;
        let (name, extra) = fields.split_at(name_len);
        if name != &c[CENTRAL..CENTRAL + name_len] {
            return Err(Header);
        }
        let described = self.flags & DESCRIPTOR != 0;
        let narrow = u32le(&h, 18) != u32::MAX && u32le(&h, 22) != u32::MAX;
        let wide = extra64(extra, name, s)?.filter(|values| !(narrow && *values == [0; 16]));
        let mut values = wide.unwrap_or_default();
        let length = field(u32le(&h, 22), &mut values)?;
        let packed = field(u32le(&h, 18), &mut values)?;
        let content = &mut self.content;
        let crc = u32le(&h, 14);
        if !values.is_empty()
            || (length != content.length && !(described && length == 0))
            || (packed != content.range.end && !(described && packed == 0))
            || (crc != content.crc && !(described && crc == 0))
        {
            return Err(Header);
        }
        let wide = self.wide_sizes || wide.is_some();
        s.input = buf;
        let content_end = content_start
            .checked_add(content.range.end)
            .filter(|&end| end <= limit)
            .ok_or(EntryRange)?;
        let packed = content.range.end;
        content.range = content_start..content_end;
        self.local.end = limit;
        let rest = limit - content_end;
        if !described {
            return if rest == 0 { Ok(()) } else { Err(EntryRange) };
        }
        let size = if wide { 20 } else { 12 };
        if rest != size && rest != size + 4 {
            return Err(Descriptor);
        }
        let mut d = source.fetch(content_end, rest as usize, &mut s.input, &mut s.fuel)?;
        if rest == size + 4 {
            d = d.strip_prefix(b"PK\x07\x08").ok_or(Descriptor)?;
        }
        let (p, l) = if wide {
            (u64le(d, 4), u64le(d, 12))
        } else {
            (u32le(d, 4).into(), u32le(d, 8).into())
        };
        if u32le(d, 0) != content.crc || p != packed || l != content.length {
            return Err(Descriptor);
        }
        Ok(())
    }
}

/// The checked directory of an archive.
///
/// The index knows where each entry is, and that the entries fill the archive with
/// no gap. It does not decode an entry.
#[derive(Debug)]
pub struct Index<'a> {
    source: Source<'a>,
    directory: Cow<'a, [u8]>,
    names: String,
    /// The entries in the order of the directory.
    records: Vec<Record>,
    by_name: Vec<usize>,
}

impl<'a> Index<'a> {
    /// Reads and checks the directory and the local headers.
    pub fn open(source: impl Into<Source<'a>>, s: &mut Session<'_>) -> Result<Self> {
        Self::open_limited(source, s, usize::MAX)
    }

    /// Opens an index only if the end record fits the caller's entry limit.
    pub fn open_limited(
        source: impl Into<Source<'a>>,
        s: &mut Session<'_>,
        limit: usize,
    ) -> Result<Self> {
        let source = source.into();
        let end = end_record(source, s)?;
        if end.count > limit as u64 {
            return Err(BudgetError::BytesExhausted.into());
        }
        let directory = directory_bytes(source, end.directory.clone(), s)?;
        s.fuel.step(directory.len())?;
        let count = usize::try_from(end.count).map_err(|_| BudgetError::BytesExhausted)?;
        let mut records = BoundedVec::new();
        records.try_reserve_exact(count, &mut s.fuel)?;
        let mut names = BoundedBuf::new();
        let mut rest = &directory[..];
        for _ in 0..count {
            s.checkpoint(1)?;
            let record = Record::parse(&directory, &mut rest, names.len(), s)?;
            let at = record.central.start + CENTRAL;
            let name = &directory[at..at + record.name.len()];
            names.extend_from_slice(name, &mut s.fuel)?;
            records.push(record, &mut s.fuel)?;
        }
        if !rest.is_empty() {
            return Err(Directory);
        }
        let mut order = BoundedVec::new();
        order.try_reserve_exact(count, &mut s.fuel)?;
        for i in 0..count {
            order.push(i, &mut s.fuel)?;
        }
        charge_sort(count, count, &mut s.fuel)?;
        weavon_base::sort::sort_usize_by(&mut order, &|a, b| {
            records[a].local.start.cmp(&records[b].local.start)
        });
        let start = |i: usize| records[i].local.start;
        if order.windows(2).any(|p| start(p[0]) == start(p[1])) {
            return Err(EntryRange);
        }
        let mut limit = end.directory.start;
        for &i in order.iter().rev() {
            s.checkpoint(1)?;
            records[i].locate(source, &directory, limit, s)?;
            limit = records[i].local.start;
        }
        if limit != 0 {
            return Err(EntryRange);
        }
        let names = crate::string(names.into_vec())?;
        for record in records.iter() {
            charge_sort(count, record.name.len(), &mut s.fuel)?;
        }
        let name = |i: usize| &names[records[i].name.clone()];
        weavon_base::sort::sort_usize_by(&mut order, &|a, b| cmp(name(a), name(b)));
        if order
            .windows(2)
            .any(|p| cmp(name(p[0]), name(p[1])).is_eq())
        {
            return Err(DuplicateName);
        }
        Ok(Self {
            source,
            directory,
            names,
            records: records.into_vec(),
            by_name: order.into_vec(),
        })
    }

    /// Returns the number of entries.
    pub fn len(&self) -> usize {
        self.records.len()
    }

    /// Returns `true` when the archive has no entry.
    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// Whether a stored entry uses a trailing data descriptor. Sequential
    /// readers have to locate the signature in the uncompressed bytes.
    pub fn has_stored_descriptor(&self) -> bool {
        self.records
            .iter()
            .any(|entry| !entry.content.deflated && entry.flags & DESCRIPTOR != 0)
    }

    /// Returns the entries in the order of the directory.
    pub fn members(&self) -> impl ExactSizeIterator<Item = Member<'_>> {
        self.records.iter().map(|record| Member {
            index: self,
            record,
        })
    }

    pub(crate) fn sorted(&self) -> impl Iterator<Item = Member<'_>> {
        self.by_name.iter().map(|&i| Member {
            index: self,
            record: &self.records[i],
        })
    }

    fn position(&self, name: &str) -> Option<usize> {
        let found = self
            .by_name
            .binary_search_by(|&i| cmp(&self.names[self.records[i].name.clone()], name));
        Some(self.by_name[found.ok()?])
    }

    /// Returns the entry that `name` names by the rules of Office packages.
    pub fn member(&self, name: &str) -> Option<Member<'_>> {
        Some(Member {
            index: self,
            record: &self.records[self.position(name)?],
        })
    }

    pub(crate) fn copy_all(&self, s: &mut Session<'_>, emit: &mut Emit<'_>) -> Result<()> {
        s.copy(self.source, 0..self.source.len(), emit)
    }
}

fn directory_bytes<'a>(
    source: Source<'a>,
    range: Range<u64>,
    s: &mut Session<'_>,
) -> Result<Cow<'a, [u8]>> {
    let len = usize::try_from(range.end - range.start).map_err(|_| BudgetError::BytesExhausted)?;
    if let Source::Bytes(bytes) = source {
        let start = usize::try_from(range.start).map_err(|_| Directory)?;
        return Ok(Cow::Borrowed(&bytes[start..start + len]));
    }
    s.collect(len, |s, emit| s.copy(source, range, emit))
        .map(Cow::Owned)
}

/// One entry of an [`Index`].
#[derive(Debug, Clone, Copy)]
pub struct Member<'i> {
    index: &'i Index<'i>,
    record: &'i Record,
}

impl<'i> Member<'i> {
    /// Returns the name in its original spelling.
    pub fn name(self) -> &'i str {
        &self.index.names[self.record.name.clone()]
    }

    /// Returns the size of the content that the directory gives.
    pub fn len(self) -> u64 {
        self.record.content.length
    }

    /// Returns the byte count on disk, without the headers or descriptor.
    pub fn compressed_len(self) -> u64 {
        let range = &self.record.content.range;
        range.end - range.start
    }

    /// Returns `true` when the directory says that there is no content.
    pub fn is_empty(self) -> bool {
        self.len() == 0
    }

    /// Returns `true` when the name ends with a slash.
    pub fn is_directory(self) -> bool {
        self.name().ends_with('/')
    }

    /// Returns the CRC-32 that the directory gives.
    pub fn crc32(self) -> u32 {
        self.record.content.crc
    }

    /// Returns the header of the entry in the central directory.
    pub fn central_header(self) -> &'i [u8] {
        &self.index.directory[self.record.central.clone()]
    }

    /// Returns the range of the local header, the compressed content and the data
    /// descriptor in the archive.
    pub fn local_range(self) -> Range<u64> {
        self.record.local.clone()
    }

    pub(crate) fn copy_raw(self, s: &mut Session<'_>, emit: &mut Emit<'_>) -> Result<()> {
        s.copy(self.index.source, self.local_range(), emit)
    }

    /// Writes the bytes of [`Member::local_range`] without a call of the codec, so
    /// nothing checks the content.
    pub fn copy_raw_to(self, s: &mut Session<'_>, sink: &mut dyn Sink) -> Result<()> {
        self.copy_raw(s, &mut |chunk, _| sink.write_all(chunk))
    }

    pub(crate) fn decode(self, s: &mut Session<'_>, emit: &mut Emit<'_>) -> Result<()> {
        s.checkpoint(1)?;
        s.decode(self.index.source, &self.record.content, emit)
    }

    /// Writes the content one chunk at a time. It checks the size, the end of the
    /// compressed data and the CRC-32, and it can only report the last two after the
    /// sink has the content.
    pub fn decode_to(self, s: &mut Session<'_>, sink: &mut dyn Sink) -> Result<()> {
        self.decode(s, &mut |chunk, _| sink.write_all(chunk))
    }

    /// Returns the checked content. The budget pays for its full size before the
    /// codec starts.
    pub fn read(self, s: &mut Session<'_>) -> Result<Vec<u8>> {
        let capacity = self.record.content.capacity()?;
        s.collect(capacity, |s, emit| self.decode(s, emit))
    }

    /// Decodes and checks the content into the start of `buf`.
    pub(crate) fn read_into<'b>(
        self,
        buf: &'b mut BoundedBuf,
        s: &mut Session<'_>,
    ) -> Result<&'b [u8]> {
        let len = self.record.content.capacity()?;
        buf.try_reserve_exact(len.saturating_sub(buf.len()), &mut s.fuel)?;
        room(buf, len, &mut s.fuel)?;
        let mut at = 0;
        self.decode(s, &mut |chunk, _| {
            let end = at + chunk.len();
            buf.get_mut(at..end).ok_or(Size)?.copy_from_slice(chunk);
            at = end;
            Ok(())
        })?;
        Ok(&buf[..len])
    }

    /// Checks the content and drops it.
    pub fn verify(self, s: &mut Session<'_>) -> Result<()> {
        self.decode(s, &mut |_, _| Ok(()))
    }
}
