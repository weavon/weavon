#![no_std]
#![forbid(unsafe_code)]
#![doc = include_str!("../README.md")]
extern crate alloc;
use alloc::{
    collections::{BTreeMap as Map, BTreeSet as Set},
    string::String,
    vec,
    vec::Vec,
};
use core::cell::RefCell;
use weavon_base::hash::Sha256;
pub use weavon_base::{BudgetError, Fuel};
mod binary;
mod cff;
mod cmap;
mod colour;
mod glyf;
mod layout;
mod pdf;
mod unicode;
mod var;

use binary::*;
pub use pdf::to_unicode;
use var::Instance;

pub type Tag = [u8; 4];
pub type Result<T> = core::result::Result<T, Error>;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Invalid,
    Missing(Tag),
    Unsupported(Tag),
    BadGlyph(u16),
    Cycle,
    Limit,
    Budget(BudgetError),
}
impl From<BudgetError> for Error {
    fn from(e: BudgetError) -> Self {
        Self::Budget(e)
    }
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SubsetProfile {
    /// Retain requested glyphs and their drawing dependencies without live layout or hints.
    PdfCompact,
    /// Keep live OpenType rules for shaping the selected characters.
    #[default]
    FullLayout,
}
#[derive(Debug, Clone, Default)]
pub struct SubsetRequest {
    /// Zero-based collection face. Standalone fonts require zero.
    pub face_index: u32,
    pub codepoints: Set<char>,
    pub glyph_ids: Set<u16>,
    /// None selects every referenced feature. An empty set selects none.
    pub features: Option<Set<Tag>>,
    pub profile: SubsetProfile,
    /// Design coordinates in signed 16.16 units. Unspecified axes use the default.
    pub variations: Map<Tag, i32>,
    /// Explicit text for each original glyph overrides inferred text.
    pub unicode: Map<u16, Vec<char>>,
    /// Retain hint programs in a full layout subset.
    pub keep_hints: bool,
    /// Keep format 2 PostScript names in a full layout subset.
    pub keep_names: bool,
}
impl SubsetRequest {
    /// Build a compact request from original glyph IDs and their source text.
    /// The first nonempty string for a glyph wins. Empty strings retain only the glyph.
    pub fn shaped<'a>(clusters: impl IntoIterator<Item = (u16, &'a str)>) -> Self {
        let mut request = Self {
            profile: SubsetProfile::PdfCompact,
            ..Self::default()
        };
        for (gid, text) in clusters {
            request.glyph_ids.insert(gid);
            if !text.is_empty() {
                request
                    .unicode
                    .entry(gid)
                    .or_insert_with(|| text.chars().collect());
            }
        }
        request
    }
    pub fn text(s: &str) -> Self {
        Self {
            codepoints: s.chars().collect(),
            ..Self::default()
        }
    }
}
#[derive(Debug, Clone, PartialEq)]
pub struct SubsetReport {
    /// Requested characters without a direct mapping or variation selector entry.
    pub unmapped_codepoints: Set<char>,
    /// Omitted optional data as (table, lookup, subtable). `kern` and `kerx` use lookup zero.
    /// A missing lookup index uses u16::MAX. Whole tables use that value for both indices.
    pub dropped_subtables: Set<(Tag, u16, u16)>,
    pub original_bytes: usize,
    pub subset_bytes: usize,
    /// Output bytes divided by input bytes.
    pub compression_ratio: f64,
    pub retained_glyphs: usize,
    pub tables: Map<Tag, usize>,
    pub pruned_local_subrs: usize,
    pub pruned_global_subrs: usize,
    pub coordinates: Map<Tag, i32>,
    pub font_sha256: [u8; 32],
    pub to_unicode_sha256: [u8; 32],
}
#[derive(Debug, Clone, PartialEq)]
pub struct Subset {
    /// Complete SFNT file, including checksums.
    pub font: Vec<u8>,
    pub old_to_new: Map<u16, u16>,
    pub new_to_unicode: Map<u16, Vec<char>>,
    pub to_unicode: String,
    /// PDF /W entry for two-byte CIDs equal to the new glyph IDs.
    pub widths: String,
    /// Descriptor entries in PDF units. StemV is an estimate based on weight.
    pub descriptor: String,
    pub report: SubsetReport,
}
type Dropped = Set<(Tag, u16, u16)>;
type Tables = Map<Tag, Vec<u8>>;
type Gids = Map<u16, u16>;
type Metrics = Vec<(u16, i16)>;
type Meter = RefCell<Fuel>;
fn charge(m: &Meter, n: usize, bytes: usize) -> Result<()> {
    let mut f = m.try_borrow_mut().map_err(|_| Error::Limit)?;
    f.step(n)?;
    f.reserve(bytes)?;
    Ok(())
}
fn scoped<T>(m: &Meter, run: impl FnOnce() -> Result<T>) -> Result<T> {
    {
        let mut f = m.try_borrow_mut().map_err(|_| Error::Limit)?;
        if f.depth() >= 32 {
            return Err(Error::Limit);
        }
        f.enter()?;
    }
    let r = run();
    m.try_borrow_mut().map_err(|_| Error::Limit)?.leave()?;
    r
}
fn metered<T>(f: &mut Fuel, run: impl FnOnce(&Meter) -> Result<T>) -> Result<T> {
    let m = RefCell::new(core::mem::replace(f, Fuel::new(0, 0, 0)));
    let result = run(&m);
    *f = m.into_inner();
    result
}
fn write_metrics(t: &mut Tables, metrics: &Metrics, vertical: bool) -> Result<()> {
    let mut count = metrics.len();
    while count > 1 && metrics[count - 1].0 == metrics[count - 2].0 {
        count -= 1
    }
    let h = t
        .get_mut(if vertical { b"vhea" } else { b"hhea" })
        .ok_or(Error::Invalid)?;
    put(h, 34, small(count)?)?;
    put(
        h,
        10,
        metrics.iter().map(|p| p.0).max().ok_or(Error::Invalid)?,
    )?;
    let mut out = Vec::new();
    for (i, &(w, x)) in metrics.iter().enumerate() {
        if i < count {
            push(&mut out, w)
        }
        push(&mut out, x as u16)
    }
    t.insert(if vertical { *b"vmtx" } else { *b"hmtx" }, out);
    Ok(())
}
fn vertical(
    face: &Face<'_>,
    gids: &Gids,
    tables: &mut Tables,
    delta: impl Fn(u16) -> Result<[i32; 2]>,
) -> Result<()> {
    if let Some(&header) = face.tables.get(b"vhea")
        && face.tables.contains_key(b"vmtx")
    {
        let mut metrics = Vec::new();
        for &g in gids.keys() {
            let (w, b) = face.metric(g, true)?;
            let [advance, bearing] = delta(g)?;
            metrics.push((
                u16::try_from(i32::from(w) + advance).map_err(|_| Error::Limit)?,
                signed(i32::from(b) + bearing)?,
            ));
        }
        tables.insert(*b"vhea", header.copy()?);
        write_metrics(tables, &metrics, true)?;
    }
    if let Some(&v) = face.tables.get(b"VORG") {
        let mut out = v.cut(0, 8)?.copy()?;
        v.work(v.n(6)?, 4)?;
        for i in 0..v.n(6)? {
            if let Some(&id) = gids.get(&v.u(8 + i * 4)?) {
                push(&mut out, id);
                push(&mut out, v.u(10 + i * 4)?);
            }
        }
        let count = small((out.len() - 8) / 4)?;
        put(&mut out, 6, count)?;
        tables.insert(*b"VORG", out);
    }
    Ok(())
}
fn post(face: &Face<'_>, gids: &Gids, names: bool) -> Result<Vec<u8>> {
    let Some(&d) = face.tables.get(b"post") else {
        let mut b = vec![0; 32];
        put32(&mut b, 0, 0x30000)?;
        return Ok(b);
    };
    let mut b = d.cut(0, 32)?.copy()?;
    if !names || d.long(0)? != 0x20000 {
        put32(&mut b, 0, 0x30000)?;
        return Ok(b);
    }
    let n = d.n(32)?;
    let mut p = 34 + 2 * n;
    let mut strings = Vec::new();
    d.work(d.0.len(), 4)?;
    let mut used = Map::new();
    let mut extra: Vec<u8> = Vec::new();
    push(&mut b, small(gids.len())?);
    for &g in gids.keys() {
        if g as usize >= n {
            return Err(Error::Invalid);
        }
        let id = d.n(34 + 2 * g as usize)?;
        if id < 258 {
            push(&mut b, id as u16);
            continue;
        }
        while strings.len() <= id - 258 {
            let len = 1 + d.b(p)? as usize;
            strings.push(d.bytes(p, len)?);
            p += len
        }
        let new = small(258 + used.len())?;
        let idx = used.entry(id).or_insert_with(|| {
            extra.extend(strings[id - 258]);
            new
        });
        push(&mut b, *idx)
    }
    b.extend(extra);
    Ok(b)
}
fn name(d: Data<'_>, ids: &Set<u16>) -> Result<Vec<u8>> {
    let mut b = words(&[0, 0, 0]);
    let mut data: Vec<u8> = Vec::new();
    let mut seen = Map::new();
    let mut count = 0;
    for i in 0..d.n(2)? {
        let p = 6 + i * 12;
        let id = d.u(p + 6)?;
        if !ids.contains(&id) {
            continue;
        }
        let text = d.bytes(d.n(4)? + d.n(p + 10)?, d.n(p + 8)?)?;
        d.work(1, 128)?;
        b.extend(d.bytes(p, 10)?);
        let off = if let Some(&off) = seen.get(text) {
            off
        } else {
            d.work(text.len(), 2)?;
            let pos = small(data.len())?;
            seen.insert(text, pos);
            data.extend(text);
            pos
        };
        push(&mut b, off);
        count += 1
    }
    let off = small(b.len())?;
    put(&mut b, 2, count)?;
    put(&mut b, 4, off)?;
    b.extend(data);
    Ok(b)
}
/// Create a standalone static SFNT and the associated two-byte PDF character mappings.
pub fn subset(font: &[u8], request: &SubsetRequest, fuel: &mut Fuel) -> Result<Subset> {
    metered(fuel, |m| build(Data(font, m), request))
}
fn build(root: Data<'_>, req: &SubsetRequest) -> Result<Subset> {
    root.work(1, 4096)?;
    let face = Face::parse(root, req.face_index)?;
    if face.tables.contains_key(b"CFF2") {
        return Err(Error::Unsupported(*b"CFF2"));
    }
    let mut dropped_subtables = Set::new();
    let inst = Instance::new(&face, req, &mut dropped_subtables)?;
    let full = req.profile == SubsetProfile::FullLayout;
    let expanded;
    let selected = if full {
        expanded = unicode::closure(&req.codepoints, root.1)?;
        &expanded
    } else {
        &req.codepoints
    };
    let chars = cmap::Unicode::read(face.get(b"cmap")?, selected, &req.glyph_ids)?;
    root.work(face.count as usize, 96)?;
    let mut keep = Set::from([0]);
    let mut text = Map::new();
    let mut fallback = Map::new();
    let unmapped_codepoints = req
        .codepoints
        .iter()
        .copied()
        .filter(|&c| {
            !chars.base.contains_key(&(c as u32)) && !chars.variants.contains_key(&(c as u32))
        })
        .collect();
    for (&c, &g) in &chars.base {
        keep.insert(g);
        let c = char::from_u32(c).ok_or(Error::Invalid)?;
        if c.is_control() {
            continue;
        }
        let dest = if req.codepoints.contains(&c) {
            &mut text
        } else {
            &mut fallback
        };
        let old = dest.entry(g).or_insert_with(|| vec![c]);
        if unicode::compatibility(old[0]) && !unicode::compatibility(c) {
            old[0] = c;
        }
    }
    for (&sel, bases) in &chars.variants {
        for (&c, &g) in bases {
            if let Some(g) = g {
                keep.insert(g);
                text.insert(
                    g,
                    vec![
                        char::from_u32(c).ok_or(Error::Invalid)?,
                        char::from_u32(sel).ok_or(Error::Invalid)?,
                    ],
                );
            }
        }
    }
    for &g in &req.glyph_ids {
        root.work(1, 0)?;
        keep.insert(g);
    }
    for (&g, s) in &req.unicode {
        root.work(s.len(), 8)?;
        keep.insert(g);
        text.insert(g, s.clone());
    }
    let mut seen = Set::new();
    let hints = req.keep_hints && full;
    let mut cff = if face.cff {
        Some(cff::Cff::parse(face.get(b"CFF ")?, hints, face.count)?)
    } else {
        None
    };
    let bitmap_only = !face.tables.contains_key(b"glyf") && face.tables.contains_key(b"CBDT");
    let mut outlines = |keep: &mut Set<u16>| -> Result<()> {
        colour::expand(&face, keep)?;
        if let Some(cff) = &mut cff {
            cff.expand(keep)?;
        } else if !bitmap_only {
            glyf::expand(&face, keep, &mut seen)?;
        }
        Ok(())
    };
    let mut layout = layout::Layout::new(&face, req, &inst, &mut dropped_subtables)?;
    let requested_glyphs = (!full).then(|| keep.clone());
    loop {
        let before = (keep.len(), text.len());
        if let Some(&g) = keep.last()
            && g >= face.count
        {
            return Err(Error::BadGlyph(g));
        }
        if full {
            outlines(&mut keep)?
        }
        root.work(keep.len(), 48)?;
        if full || req.glyph_ids.iter().any(|g| !text.contains_key(g)) {
            layout.expand(&mut keep, &mut text, &mut dropped_subtables)?;
        }
        if before == (keep.len(), text.len()) {
            if fallback.is_empty() {
                break;
            }
            for (g, seq) in core::mem::take(&mut fallback) {
                text.entry(g)
                    .or_insert_with(|| unicode::source(seq[0], &req.codepoints));
            }
            if before.1 == text.len() {
                break;
            }
        }
    }
    if let Some(requested) = requested_glyphs {
        keep = requested;
        loop {
            let len = keep.len();
            outlines(&mut keep)?;
            if len == keep.len() {
                break;
            }
        }
    }
    root.work(keep.len(), 640)?;
    let old_to_new: Gids = keep
        .iter()
        .enumerate()
        .map(|(i, &g)| (g, i as u16))
        .collect();
    let mut new_to_unicode = Map::new();
    for (old, seq) in text {
        if let Some(&g) = old_to_new.get(&old) {
            new_to_unicode.insert(g, seq);
        }
    }
    let mut t = Tables::new();
    for k in [b"head", b"hhea", b"maxp"] {
        t.insert(*k, face.get(k)?.copy()?);
    }
    put32(t.get_mut(b"head").ok_or(Error::Invalid)?, 8, 0)?;
    put(
        t.get_mut(b"maxp").ok_or(Error::Invalid)?,
        4,
        small(keep.len())?,
    )?;
    if let Some(&os) = face.tables.get(b"OS/2") {
        let mut o = os.copy()?;
        if let (Some((&a, _)), Some((&b, _))) =
            (chars.base.first_key_value(), chars.base.last_key_value())
        {
            put(&mut o, 64, a.min(65535) as u16)?;
            put(&mut o, 66, b.min(65535) as u16)?
        }
        t.insert(*b"OS/2", o);
    }
    let mut ids = Set::from([1, 2, 4, 6]);
    if full {
        ids.extend([0, 13, 14]);
        inst.style(&face, &mut t, &mut ids)?
    }
    if let Some(&n) = face.tables.get(b"name") {
        t.insert(*b"name", name(n, &ids)?);
    }
    t.insert(*b"post", post(&face, &old_to_new, req.keep_names && full)?);
    t.insert(*b"cmap", chars.encode(&old_to_new, root.1)?);

    let mut pruned = (0, 0);
    colour::write(&face, &old_to_new, &mut t)?;
    let metrics = if face.cff || bitmap_only {
        if let Some(cff) = cff {
            let (bytes, local, global) = cff.build(&old_to_new, !full)?;
            pruned = (local, global);
            t.insert(*b"CFF ", bytes);
        }
        vertical(&face, &old_to_new, &mut t, |_| Ok([0; 2]))?;
        keep.iter()
            .map(|&g| inst.adjust(g, face.metric(g, false)?, [0; 2]))
            .collect::<Result<Metrics>>()?
    } else {
        glyf::build(&face, &inst, &old_to_new, hints, &mut t)?
    };
    if full {
        layout.write(&mut t, &old_to_new, &inst, &mut dropped_subtables)?
    }
    layout.drops(&mut dropped_subtables);
    write_metrics(&mut t, &metrics, false)?;
    inst.global(&face, &mut t)?;
    let (widths, descriptor) = pdf::properties(&t, &metrics, root.1)?;
    let to_unicode = pdf::encode(&new_to_unicode, root.1)?;
    let font = serialize(&t, root.1)?;
    root.work(font.len() + to_unicode.len(), 0)?;
    let report = SubsetReport {
        unmapped_codepoints,
        dropped_subtables,
        original_bytes: root.0.len(),
        subset_bytes: font.len(),
        compression_ratio: font.len() as f64 / root.0.len() as f64,
        retained_glyphs: keep.len(),
        tables: t.iter().map(|(&k, b)| (k, b.len())).collect(),
        pruned_local_subrs: pruned.0,
        pruned_global_subrs: pruned.1,
        coordinates: inst.coords,
        font_sha256: Sha256::digest(&font).into_bytes(),
        to_unicode_sha256: Sha256::digest(to_unicode.as_bytes()).into_bytes(),
    };
    Ok(Subset {
        font,
        old_to_new,
        new_to_unicode,
        to_unicode,
        widths,
        descriptor,
        report,
    })
}
