//! The font subsetter, the PDF `/ToUnicode` CMap and the PDF `/W` array.
//!
//! [`subset`] writes a TrueType subset of a font with `glyf` outlines, and
//! a CID-keyed `CFF ` subset of a font with `CFF ` or `CFF2` outlines.

use weavon_ast::SortColdFn as _;
use weavon_ast::sort::SortCold;

use crate::error::FontError;
use crate::face::{
    Face, GlyphData, GlyphId, OutlineFormat, comp, parse_composite, parse_simple, tag,
};

/// The glyphs that a document uses, with the Unicode text of each glyph.
///
/// The text of a ligature glyph has more than one character. A glyph that
/// is only a component of a composite glyph does not need an entry.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GlyphSet(Vec<(GlyphId, Vec<char>)>);

impl GlyphSet {
    /// Creates an empty glyph set.
    #[must_use]
    pub const fn new() -> Self {
        Self(Vec::new())
    }

    /// Returns the number of glyphs in the set.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Returns whether the glyph set is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Returns the characters recorded for `glyph`, if any.
    #[must_use]
    pub fn get(&self, glyph: &GlyphId) -> Option<&Vec<char>> {
        let idx = self.0.binary_search_by_key(glyph, |&(g, _)| g).ok()?;
        Some(&self.0[idx].1)
    }

    /// Inserts or replaces the characters for `glyph`.
    pub fn insert(&mut self, glyph: GlyphId, chars: Vec<char>) -> Option<Vec<char>> {
        match self.0.binary_search_by_key(&glyph, |&(g, _)| g) {
            Ok(idx) => Some(std::mem::replace(&mut self.0[idx].1, chars)),
            Err(idx) => {
                self.0.insert(idx, (glyph, chars));
                None
            }
        }
    }

    /// Returns a mutable reference to the character list for `glyph`, inserting
    /// an empty list if absent.
    pub fn entry_or_default(&mut self, glyph: GlyphId) -> &mut Vec<char> {
        let idx = match self.0.binary_search_by_key(&glyph, |&(g, _)| g) {
            Ok(idx) => idx,
            Err(idx) => {
                self.0.insert(idx, (glyph, Vec::new()));
                idx
            }
        };
        &mut self.0[idx].1
    }

    /// Iterates over the glyph IDs in ascending order.
    pub fn keys(&self) -> impl Iterator<Item = &GlyphId> {
        self.0.iter().map(|(g, _)| g)
    }

    /// Iterates over `(glyph, chars)` pairs in ascending glyph order.
    pub fn iter(&self) -> impl Iterator<Item = (&GlyphId, &Vec<char>)> {
        self.0.iter().map(|(g, chars)| (g, chars))
    }
}

impl FromIterator<(GlyphId, Vec<char>)> for GlyphSet {
    fn from_iter<I: IntoIterator<Item = (GlyphId, Vec<char>)>>(iter: I) -> Self {
        let mut out = Self::new();
        for (g, chars) in iter {
            out.insert(g, chars);
        }
        out
    }
}

impl<const N: usize> From<[(GlyphId, Vec<char>); N]> for GlyphSet {
    fn from(entries: [(GlyphId, Vec<char>); N]) -> Self {
        entries.into_iter().collect()
    }
}

impl<'a> IntoIterator for &'a GlyphSet {
    type Item = (&'a GlyphId, &'a Vec<char>);
    type IntoIter = std::iter::Map<
        std::slice::Iter<'a, (GlyphId, Vec<char>)>,
        fn(&'a (GlyphId, Vec<char>)) -> (&'a GlyphId, &'a Vec<char>),
    >;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter().map(|(g, chars)| (g, chars))
    }
}

/// A sorted mapping from old glyph IDs to compact subset glyph IDs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GidMap(Vec<(GlyphId, u16)>);

impl GidMap {
    /// Creates a map from pairs already sorted in strictly ascending glyph order.
    #[must_use]
    pub fn from_sorted(entries: Vec<(GlyphId, u16)>) -> Self {
        Self(entries)
    }

    /// Returns the number of mapped glyphs.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Returns whether the map is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Looks up the subset glyph ID for `glyph`.
    #[must_use]
    pub fn get(&self, glyph: &GlyphId) -> Option<&u16> {
        let idx = self.0.binary_search_by_key(glyph, |&(g, _)| g).ok()?;
        Some(&self.0[idx].1)
    }

    /// Iterates over the old glyph IDs in ascending order.
    pub fn keys(&self) -> impl Iterator<Item = &GlyphId> {
        self.0.iter().map(|(g, _)| g)
    }

    /// Iterates over `(old, new)` pairs in ascending glyph order.
    pub fn iter(&self) -> impl Iterator<Item = (&GlyphId, &u16)> {
        self.0.iter().map(|(g, new)| (g, new))
    }
}

impl FromIterator<(GlyphId, u16)> for GidMap {
    fn from_iter<I: IntoIterator<Item = (GlyphId, u16)>>(iter: I) -> Self {
        let mut entries: Vec<(GlyphId, u16)> = iter.into_iter().collect();
        entries.sort_cold_fn(|a, b| a.0.cmp(&b.0));
        entries.dedup_by_key(|e| e.0);
        Self(entries)
    }
}

impl<const N: usize> From<[(GlyphId, u16); N]> for GidMap {
    fn from(entries: [(GlyphId, u16); N]) -> Self {
        entries.into_iter().collect()
    }
}

impl<'a> IntoIterator for &'a GidMap {
    type Item = (&'a GlyphId, &'a u16);
    type IntoIter = std::iter::Map<
        std::slice::Iter<'a, (GlyphId, u16)>,
        fn(&'a (GlyphId, u16)) -> (&'a GlyphId, &'a u16),
    >;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter().map(|(g, new)| (g, new))
    }
}

/// The form of the font program of a [`SubsetFont`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubsetFormat {
    /// A TrueType font file. A PDF embeds it as `/FontFile2` of a
    /// `CIDFontType2` font with `/CIDToGIDMap /Identity`.
    TrueType,
    /// A bare CID-keyed `CFF ` table with the character collection
    /// `Adobe-Identity-0`, where the CID of each glyph is its glyph ID. A
    /// PDF embeds it as `/FontFile3` with `/Subtype /CIDFontType0C` of a
    /// `CIDFontType0` font.
    Cff,
}

/// A subset font and the PDF data that goes with it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubsetFont {
    /// The form of `bytes`.
    pub format: SubsetFormat,
    /// The bytes of the subset font program.
    pub bytes: Vec<u8>,
    /// The new glyph ID of each kept glyph, keyed by the old glyph ID. The
    /// new IDs are compact: 0 (`.notdef`), 1, 2 and so on.
    pub gid_map: GidMap,
    /// The advance width in font units of each new glyph ID, in order.
    pub widths: Vec<(u16, u16)>,
    /// A PDF `/ToUnicode` CMap stream for the new glyph IDs (used as CIDs
    /// with `/Identity-H`).
    pub to_unicode_cmap: Vec<u8>,
    /// The number of font units in one em.
    pub units_per_em: u16,
}

impl SubsetFont {
    /// Returns the PDF CIDFont `/W` array, with widths in 1/1000 em.
    ///
    /// Example: `[0 [750] 1 [278 556 556]]`.
    pub fn w_array(&self) -> String {
        let upem = i64::from(self.units_per_em.max(1));
        let mut out = String::from("[");
        let mut prev: Option<u16> = None;
        for &(gid, adv) in &self.widths {
            let w = (i64::from(adv) * 1000 + upem / 2) / upem;
            if prev.is_some_and(|p| p.checked_add(1) == Some(gid)) {
                out.push(' ');
                push_i64(&mut out, w);
            } else {
                if prev.is_some() {
                    out.push_str("] ");
                }
                push_u64(&mut out, u64::from(gid));
                out.push_str(" [");
                push_i64(&mut out, w);
            }
            prev = Some(gid);
        }
        if prev.is_some() {
            out.push(']');
        }
        out.push(']');
        out
    }
}

#[inline(never)]
pub(crate) fn push_u64(out: &mut String, mut value: u64) {
    let mut digits = [0u8; 20];
    let mut len = 0;
    loop {
        digits[len] = b'0' + (value % 10) as u8;
        len += 1;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    for &byte in digits[..len].iter().rev() {
        out.push(char::from(byte));
    }
}

#[inline(never)]
fn push_i64(out: &mut String, value: i64) {
    if value < 0 {
        out.push('-');
    }
    push_u64(out, value.unsigned_abs());
}

#[inline(never)]
pub(crate) fn push_hex_upper(out: &mut String, value: u32, digits: usize) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    for shift in (0..digits).rev() {
        let nibble = ((value >> (shift * 4)) & 0xF) as usize;
        out.push(HEX[nibble] as char);
    }
}

#[inline(never)]
fn put_u16s(out: &mut Vec<u8>, values: &[u16]) {
    for value in values {
        out.extend_from_slice(&value.to_be_bytes());
    }
}

#[inline(never)]
fn put_u32s(out: &mut Vec<u8>, values: &[u32]) {
    for value in values {
        out.extend_from_slice(&value.to_be_bytes());
    }
}

fn pad(out: &mut Vec<u8>) {
    out.resize(out.len().next_multiple_of(4), 0);
}

fn header(table: &[u8], len: usize, t: [u8; 4]) -> Result<Vec<u8>, FontError> {
    let header = table.get(..len).ok_or(FontError::Truncated(t))?;
    Ok(header.to_vec())
}

fn set_u16(out: &mut [u8], pos: usize, v: u16) {
    if let Some(slot) = out.get_mut(pos..pos + 2) {
        slot.copy_from_slice(&v.to_be_bytes());
    }
}

fn set_u32(out: &mut [u8], pos: usize, v: u32) {
    if let Some(slot) = out.get_mut(pos..pos + 4) {
        slot.copy_from_slice(&v.to_be_bytes());
    }
}

/// Returns the number of a count as `u16`, or an overflow error for `t`.
fn to_u16(n: usize, t: [u8; 4]) -> Result<u16, FontError> {
    u16::try_from(n).map_err(|_| FontError::Overflow(t))
}

fn to_u32(n: usize, t: [u8; 4]) -> Result<u32, FontError> {
    u32::try_from(n).map_err(|_| FontError::Overflow(t))
}

/// Returns searchRange, entrySelector and rangeShift for `n` items of `size`
/// bytes.
fn search_params(n: u16, size: u16) -> [u16; 3] {
    let sel = n.checked_ilog2().unwrap_or(0);
    let total = u32::from(n) * u32::from(size);
    let range = if n == 0 {
        0
    } else {
        u32::from(size).checked_shl(sel).unwrap_or(u32::MAX)
    };
    [
        u16::try_from(range).unwrap_or(u16::MAX),
        sel as u16,
        u16::try_from(total.saturating_sub(range)).unwrap_or(u16::MAX),
    ]
}

/// The traversal state of one glyph in [`closure`].
#[derive(Clone, Copy, PartialEq, Eq)]
enum Visit {
    New,
    /// On the current path: a second visit is a composite cycle.
    Active,
    /// Done, with the number of composite levels at and below the glyph.
    Done(u8),
}

/// Finds all glyphs that the kept glyphs need: `.notdef`, the used glyphs
/// and all components of composite glyphs.
///
/// A composite cycle, or a path of more than `max_depth` composite levels
/// from any kept glyph, gives [`FontError::CompositeTooDeep`]. A component
/// that several composites share is checked on each path that reaches it.
fn closure(face: &Face<'_>, used: &GlyphSet) -> Result<Vec<u16>, FontError> {
    let n = face.num_glyphs();
    let max_depth = face.idx.max_depth;
    let mut state = vec![Visit::New; usize::from(n)];
    visit(face, 0, 0, max_depth, &mut state)?;
    for g in used.keys() {
        if g.0 >= n {
            return Err(FontError::GlyphOutOfRange(g.0));
        }
        visit(face, g.0, 0, max_depth, &mut state)?;
    }
    Ok(state
        .iter()
        .zip(0u16..)
        .filter(|(visit, _)| matches!(visit, Visit::Done(_)))
        .map(|(_, g)| g)
        .collect())
}

/// Visits glyph `g` at `depth` composite levels under a kept glyph and
/// returns its own number of composite levels. The recursion is at most
/// `max_depth + 1` calls deep.
fn visit(
    face: &Face<'_>,
    g: u16,
    depth: u8,
    max_depth: u8,
    state: &mut [Visit],
) -> Result<u8, FontError> {
    let slot = state
        .get_mut(usize::from(g))
        .ok_or(FontError::GlyphOutOfRange(g))?;
    match *slot {
        Visit::Active => return Err(FontError::CompositeTooDeep),
        Visit::Done(height) => {
            return if u16::from(depth) + u16::from(height) > u16::from(max_depth) {
                Err(FontError::CompositeTooDeep)
            } else {
                Ok(height)
            };
        }
        Visit::New => *slot = Visit::Active,
    }
    let mut height = 0u8;
    if let GlyphData::Composite(data) = face.glyph_data(GlyphId(g))? {
        if depth >= max_depth {
            return Err(FontError::CompositeTooDeep);
        }
        for c in parse_composite(data)?.components {
            if c.glyph >= face.num_glyphs() {
                return Err(FontError::GlyphOutOfRange(c.glyph));
            }
            let below = visit(face, c.glyph, depth + 1, max_depth, state)?;
            height = height.max(below.saturating_add(1));
        }
        height = height.max(1);
    }
    if let Some(slot) = state.get_mut(usize::from(g)) {
        *slot = Visit::Done(height);
    }
    Ok(height)
}

/// Builds the `glyf` and `loca` tables without hinting instructions.
fn build_glyf(face: &Face<'_>, keep: &[u16]) -> Result<(Vec<u8>, Vec<u8>, bool), FontError> {
    let mut glyf = Vec::new();
    let mut offsets = vec![0usize];
    for &old in keep {
        match face.glyph_data(GlyphId(old))? {
            GlyphData::Empty => {}
            GlyphData::Simple(data) => {
                let s = parse_simple(data)?;
                let (istart, iend) = s.instructions;
                let head = data
                    .get(..istart - 2)
                    .ok_or(FontError::Truncated(tag::GLYF))?;
                let body = data
                    .get(iend..s.end)
                    .ok_or(FontError::Truncated(tag::GLYF))?;
                glyf.extend_from_slice(head);
                put_u16s(&mut glyf, &[0]);
                glyf.extend_from_slice(body);
            }
            GlyphData::Composite(data) => {
                let c = parse_composite(data)?;
                let mut buf = data
                    .get(..c.end)
                    .ok_or(FontError::Truncated(tag::GLYF))?
                    .to_vec();
                for component in &c.components {
                    let new = keep
                        .binary_search(&component.glyph)
                        .ok()
                        .and_then(|i| u16::try_from(i).ok())
                        .ok_or(FontError::GlyphOutOfRange(component.glyph))?;
                    set_u16(&mut buf, component.glyph_pos, new);
                    let flags = component.flags & !comp::WE_HAVE_INSTRUCTIONS;
                    set_u16(&mut buf, component.glyph_pos - 2, flags);
                }
                glyf.extend_from_slice(&buf);
            }
        }
        pad(&mut glyf);
        offsets.push(glyf.len());
    }
    let long = glyf.len() > 0x1FFFE;
    let mut loca = Vec::with_capacity(offsets.len() * 4);
    for off in offsets {
        if long {
            put_u32s(&mut loca, &[to_u32(off, tag::GLYF)?]);
        } else {
            put_u16s(&mut loca, &[to_u16(off / 2, tag::LOCA)?]);
        }
    }
    Ok((glyf, loca, long))
}

/// Builds a format 4 subtable for the BMP entries, or `None` if it does not
/// fit in the 16-bit length.
fn cmap_format4(entries: &[(u32, u16)]) -> Option<Vec<u8>> {
    let (bmp, _) = entries.split_at(entries.partition_point(|&(c, _)| c < 0xFFFF));
    let mut segments: Vec<[u16; 4]> = Vec::new();
    let mut ids: Vec<u16> = Vec::new();
    let mut id_offsets: Vec<usize> = Vec::new();
    for run in bmp.chunk_by(|a, b| a.0 + 1 == b.0) {
        let (&[(start, first), ..], &[.., (end, _)]) = (run, run) else {
            continue;
        };
        let delta = first.wrapping_sub(start as u16);
        let one_delta = run.iter().all(|&(c, g)| g.wrapping_sub(c as u16) == delta);
        let (delta, marker) = if one_delta {
            (delta, 0)
        } else {
            id_offsets.push(ids.len());
            ids.extend(run.iter().map(|&(_, g)| g));
            (0, id_offsets.len())
        };
        segments.push([end as u16, start as u16, delta, marker as u16]);
    }
    segments.push([0xFFFF, 0xFFFF, 1, 0]);
    let count = segments.len();
    for (idx, seg) in segments.iter_mut().enumerate() {
        if seg[3] != 0 {
            let id_off = id_offsets[usize::from(seg[3] - 1)];
            seg[3] = u16::try_from(2 * (count - idx + id_off)).ok()?;
        }
    }
    let len = u16::try_from(16 + 8 * count + 2 * ids.len()).ok()?;
    let count = count as u16;
    let mut out = Vec::with_capacity(usize::from(len));
    put_u16s(&mut out, &[4, len, 0, 2 * count]);
    put_u16s(&mut out, &search_params(count, 2));
    for column in 0..4 {
        if column == 1 {
            put_u16s(&mut out, &[0]);
        }
        for segment in &segments {
            put_u16s(&mut out, &[segment[column]]);
        }
    }
    put_u16s(&mut out, &ids);
    Some(out)
}

/// Builds a format 12 subtable.
fn cmap_format12(entries: &[(u32, u16)]) -> Result<Vec<u8>, FontError> {
    let mut groups: Vec<[u32; 3]> = Vec::new();
    for &(c, g) in entries {
        let g = u32::from(g);
        match groups.last_mut() {
            Some([start, end, first]) if *end + 1 == c && *first + c - *start == g => *end = c,
            _ => groups.push([c, c, g]),
        }
    }
    let len = to_u32(16 + 12 * groups.len(), tag::CMAP)?;
    let mut out = Vec::new();
    put_u16s(&mut out, &[12, 0]);
    put_u32s(&mut out, &[len, 0, groups.len() as u32]);
    put_u32s(&mut out, groups.as_flattened());
    Ok(out)
}

/// Builds the `cmap` table: format 4 for (0,3) and (3,1) when it fits, and
/// format 12 for (0,4) or (3,10).
pub(crate) fn build_cmap(entries: &[(u32, u16)]) -> Result<Vec<u8>, FontError> {
    let format4 = cmap_format4(entries);
    let format12 = cmap_format12(entries)?;
    let after = format4.as_ref().map_or(0, Vec::len);
    let encodings: &[(u16, u16, usize)] = if format4.is_some() {
        &[(0, 3, 0), (3, 1, 0), (3, 10, after)]
    } else {
        &[(0, 4, 0), (3, 10, 0)]
    };
    let mut out = Vec::new();
    put_u16s(&mut out, &[0, encodings.len() as u16]);
    for &(platform, encoding, offset) in encodings {
        let offset = 4 + 8 * encodings.len() + offset;
        put_u16s(&mut out, &[platform, encoding]);
        put_u32s(&mut out, &[to_u32(offset, tag::CMAP)?]);
    }
    out.extend(format4.unwrap_or_default());
    out.extend(format12);
    Ok(out)
}

/// Returns the checksum of a table (big-endian `u32` sum, zero padded).
fn checksum(data: &[u8]) -> u32 {
    data.chunks(4).fold(0u32, |sum, c| {
        let mut b = [0u8; 4];
        for (dst, src) in b.iter_mut().zip(c) {
            *dst = *src;
        }
        sum.wrapping_add(u32::from_be_bytes(b))
    })
}

/// Writes the tables into a TrueType SFNT file with checksums and
/// `head.checkSumAdjustment`.
#[cfg(test)]
pub(crate) fn build_sfnt(tables: Vec<([u8; 4], Vec<u8>)>) -> Result<Vec<u8>, FontError> {
    build_sfnt_version(0x0001_0000, tables)
}

/// Writes the tables into an SFNT file with the version `version`
/// (`0x00010000`, `true` or `OTTO`), checksums and `head.checkSumAdjustment`.
#[cfg(test)]
pub(crate) fn build_sfnt_version(
    version: u32,
    tables: Vec<([u8; 4], Vec<u8>)>,
) -> Result<Vec<u8>, FontError> {
    let slices: Vec<([u8; 4], &[u8])> = tables.iter().map(|(t, d)| (*t, d.as_slice())).collect();
    build_sfnt_slices(version, slices)
}

pub(crate) fn build_sfnt_slices(
    version: u32,
    mut tables: Vec<([u8; 4], &[u8])>,
) -> Result<Vec<u8>, FontError> {
    tables.sort_cold_by_key(|t| t.0);
    let n = to_u16(tables.len(), tag::SFNT)?;
    let total = tables
        .iter()
        .fold(12 + 16 * tables.len(), |sum, (_, data)| {
            sum.saturating_add(data.len().next_multiple_of(4))
        });
    let mut out = Vec::with_capacity(total);
    put_u32s(&mut out, &[version]);
    put_u16s(&mut out, &[n]);
    put_u16s(&mut out, &search_params(n, 16));
    let mut offset = 12 + 16 * tables.len();
    let mut head_pos = None;
    for &(t, data) in &tables {
        let len = to_u32(data.len(), t)?;
        let off = to_u32(offset, t)?;
        let mut sum = checksum(data);
        if t == tag::HEAD {
            head_pos = Some(offset);
            if let Some(adj) = data.get(8..12) {
                sum = sum.wrapping_sub(u32::from_be_bytes([adj[0], adj[1], adj[2], adj[3]]));
            }
        }
        out.extend_from_slice(&t);
        put_u32s(&mut out, &[sum, off, len]);
        offset += data.len().next_multiple_of(4);
    }
    for &(_, data) in &tables {
        out.extend_from_slice(data);
        pad(&mut out);
    }
    if let Some(pos) = head_pos {
        set_u32(&mut out, pos + 8, 0);
        let adjust = 0xB1B0_AFBAu32.wrapping_sub(checksum(&out));
        set_u32(&mut out, pos + 8, adjust);
    }
    Ok(out)
}

/// Writes a PDF `/ToUnicode` CMap for (new glyph ID, text) pairs.
pub fn to_unicode_cmap(entries: &[(u16, String)]) -> Vec<u8> {
    cmap_with_codes(entries, 4)
}

/// Writes a PDF `/ToUnicode` CMap for a font with single-byte codes (`0x00..=0xFF`).
/// Each entry of `texts` is the text of the code at its index; entries past `0xFF` are ignored.
pub fn to_unicode_cmap_of_bytes(texts: impl IntoIterator<Item = String>) -> Vec<u8> {
    let entries: Vec<(u16, String)> = (0..=0xFF).zip(texts).collect();
    cmap_with_codes(&entries, 2)
}

#[inline(never)]
fn cmap_with_codes(entries: &[(u16, String)], digits: usize) -> Vec<u8> {
    let mut out = String::from(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n\
         /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
         /CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n1 begincodespacerange\n<",
    );
    push_hex_upper(&mut out, 0, digits);
    out.push_str("> <");
    for _ in 0..digits {
        out.push('F');
    }
    out.push_str(">\nendcodespacerange\n");
    let entries: Vec<&(u16, String)> = entries.iter().filter(|(_, s)| !s.is_empty()).collect();
    for block in entries.chunks(100) {
        push_u64(&mut out, block.len() as u64);
        out.push_str(" beginbfchar\n");
        for &(gid, ref text) in block.iter().copied() {
            out.push('<');
            push_hex_upper(&mut out, u32::from(gid), digits);
            out.push_str("> <");
            for unit in text.encode_utf16() {
                push_hex_upper(&mut out, u32::from(unit), 4);
            }
            out.push_str(">\n");
        }
        out.push_str("endbfchar\n");
    }
    out.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    out.into_bytes()
}

/// Makes a subset of `face` with the glyphs of `used`.
///
/// The subset keeps `.notdef` and numbers the kept glyphs 0, 1, 2 and so
/// on in the order of their old IDs.
///
/// A font with `glyf` outlines gives a TrueType font ([`SubsetFormat::TrueType`]).
/// It also keeps all components of kept composite glyphs. It drops the
/// hinting and layout tables and the glyph instructions, and writes
/// `head`, `hhea`, `maxp`, `OS/2`, `hmtx`, `cmap` (formats 4 and 12),
/// `loca`, `glyf`, `name` and `post` (version 3.0).
///
/// A font with `CFF ` or `CFF2` outlines, name-keyed or CID-keyed, gives a
/// CID-keyed `CFF ` table ([`SubsetFormat::Cff`]). The subset has no
/// subroutines: each kept charstring holds the subroutines that it calls.
/// A `CFF2` font gives its default instance.
///
/// # Errors
///
/// Returns an error if the font has only bitmap glyphs, if a used glyph is
/// out of range, if a kept glyph or a table that the subset needs is
/// damaged, or if a glyph goes above a limit (composite depth, subroutine
/// depth, charstring stack or size).
pub fn subset(face: &Face<'_>, used: &GlyphSet) -> Result<SubsetFont, FontError> {
    match face.outline_format() {
        OutlineFormat::TrueType if !face.is_bitmap_only() => subset_glyf(face, used),
        OutlineFormat::Cff => subset_cff(face, used),
        _ => Err(FontError::UnsupportedOutline),
    }
}

/// Makes a CID-keyed `CFF ` subset.
fn subset_cff(face: &Face<'_>, used: &GlyphSet) -> Result<SubsetFont, FontError> {
    let mut keep = vec![0u16];
    for g in used.keys() {
        if g.0 >= face.num_glyphs() {
            return Err(FontError::GlyphOutOfRange(g.0));
        }
        if g.0 != 0 {
            keep.push(g.0);
        }
    }
    let bytes = crate::cff::subset(face, &keep)?;
    let (_, texts) = unicode_texts(face, used, &keep);
    Ok(finish(face, SubsetFormat::Cff, bytes, &keep, texts))
}

/// Returns the subset data that does not depend on the format: the glyph
/// map, the widths and the `/ToUnicode` CMap.
fn finish(
    face: &Face<'_>,
    format: SubsetFormat,
    bytes: Vec<u8>,
    keep: &[u16],
    texts: Vec<(u16, String)>,
) -> SubsetFont {
    let gid_map = GidMap::from_sorted(
        keep.iter()
            .enumerate()
            .map(|(new, &old)| (GlyphId(old), new as u16))
            .collect(),
    );
    let widths = keep
        .iter()
        .zip(0u16..)
        .map(|(&g, new)| (new, face.advance(GlyphId(g))))
        .collect();
    SubsetFont {
        format,
        bytes,
        gid_map,
        widths,
        to_unicode_cmap: to_unicode_cmap(&texts),
        units_per_em: face.units_per_em(),
    }
}

/// The `cmap` entries (character, new glyph ID) of a subset.
type CmapEntries = Vec<(u32, u16)>;
/// The text of each new glyph ID, for the `/ToUnicode` CMap.
type GlyphTexts = Vec<(u16, String)>;

/// Returns the `cmap` entries (character, new glyph ID) that the font
/// itself maps to a kept glyph, and the text of each new glyph ID, both
/// sorted. `keep` is sorted.
fn unicode_texts(face: &Face<'_>, used: &GlyphSet, keep: &[u16]) -> (CmapEntries, GlyphTexts) {
    let mut entries: Vec<(u32, u16)> = Vec::new();
    let mut texts: Vec<(u16, String)> = Vec::new();
    for (g, chars) in used {
        let Ok(new_idx) = keep.binary_search(&g.0) else {
            continue;
        };
        let new = new_idx as u16;
        let mut all_mapped = !chars.is_empty();
        for &c in chars {
            if face.glyph(c) == Some(*g) {
                entries.push((u32::from(c), new));
            } else {
                all_mapped = false;
            }
        }
        // Several characters that each map to the glyph are alternatives
        // (for example U+0020 and U+00A0); a ligature is a sequence.
        let text: String = if all_mapped {
            chars.iter().take(1).collect()
        } else {
            chars.iter().collect()
        };
        texts.push((new, text));
    }
    entries.sort_cold();
    entries.dedup_by_key(|e| e.0);
    texts.sort_cold();
    (entries, texts)
}

/// Makes a TrueType subset.
fn subset_glyf(face: &Face<'_>, used: &GlyphSet) -> Result<SubsetFont, FontError> {
    let keep = closure(face, used)?;
    let num = to_u16(keep.len(), tag::MAXP)?;
    let (glyf, loca, long) = build_glyf(face, &keep)?;

    // Horizontal metrics. Trailing glyphs with the same advance share the
    // last long metric.
    let metrics: Vec<(u16, i16)> = keep
        .iter()
        .map(|&g| (face.advance(GlyphId(g)), face.lsb(GlyphId(g))))
        .collect();
    let last_adv = metrics.last().map_or(0, |m| m.0);
    let mut nhm = metrics.len();
    while nhm >= 2 && metrics.get(nhm - 2).is_some_and(|m| m.0 == last_adv) {
        nhm -= 1;
    }
    let mut hmtx = Vec::new();
    for (i, &(adv, lsb)) in metrics.iter().enumerate() {
        if i < nhm {
            put_u16s(&mut hmtx, &[adv]);
        }
        put_u16s(&mut hmtx, &[lsb.cast_unsigned()]);
    }

    // Character map: the characters that the font itself maps to a kept glyph.
    let (entries, texts) = unicode_texts(face, used, &keep);
    let cmap = build_cmap(&entries)?;

    let mut head = header(face.table(face.idx.head), 54, tag::HEAD)?;
    set_u32(&mut head, 8, 0);
    set_u16(&mut head, 50, u16::from(long));

    let mut hhea = header(face.table(face.idx.hhea), 36, tag::HHEA)?;
    let max_advance = metrics.iter().map(|m| m.0).max();
    set_u16(&mut hhea, 10, max_advance.unwrap_or(0));
    set_u16(&mut hhea, 34, to_u16(nhm, tag::HHEA)?);

    let mut maxp = face.table(face.idx.maxp).to_vec();
    set_u16(&mut maxp, 4, num);

    let os2 = face.idx.os2.map(|span| {
        let mut os2 = face.table(span).to_vec();
        if os2.len() >= 68 {
            for (at, entry) in [(64, entries.first()), (66, entries.last())] {
                let c = entry.map_or(0, |e| e.0);
                set_u16(&mut os2, at, u16::try_from(c).unwrap_or(0xFFFF));
            }
        }
        os2
    });
    let post_src = face.opt_table(face.idx.post);
    let mut post = [0u8; 32];
    set_u32(&mut post, 0, 0x0003_0000);
    for field in [4..8, 8..10, 10..12, 12..16] {
        if let Some(value) = post_src.get(field.clone()) {
            post[field].copy_from_slice(value);
        }
    }
    let mut tables: Vec<([u8; 4], &[u8])> = vec![
        (tag::HEAD, &head),
        (tag::HHEA, &hhea),
        (tag::MAXP, &maxp),
        (tag::HMTX, &hmtx),
        (tag::LOCA, &loca),
        (tag::GLYF, &glyf),
        (tag::CMAP, &cmap),
        (tag::POST, &post),
    ];
    if let Some(ref os2) = os2 {
        tables.push((tag::OS2, os2));
    }
    if let Some(span) = face.idx.name {
        tables.push((tag::NAME, face.table(span)));
    }

    let bytes = build_sfnt_slices(0x0001_0000, tables)?;
    Ok(finish(face, SubsetFormat::TrueType, bytes, &keep, texts))
}

#[cfg(test)]
mod tests {
    use super::search_params;

    #[test]
    fn search_params_handles_large_counts_without_overflow() {
        assert_eq!(search_params(0, 16), [0, 0, 0]);
        assert_eq!(search_params(10, 16), [128, 3, 32]);
        assert_eq!(search_params(16, 4096), [u16::MAX, 4, 0]);
        assert_eq!(search_params(4096, 16), [u16::MAX, 12, 0]);
        assert_eq!(search_params(u16::MAX, 16), [u16::MAX, 15, u16::MAX]);
        assert_eq!(search_params(u16::MAX, u16::MAX), [u16::MAX, 15, u16::MAX]);
    }
}
