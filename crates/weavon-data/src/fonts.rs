//! The embedded core fonts, the sRGB ICC profile and the optional font packs.
//!
//! The core fonts are subsets of the Croscore fonts Arimo (regular and bold)
//! and Cousine (regular) under the Apache-2.0 licence. Together they cover
//! WGL4, Latin Extended-B, Latin Extended Additional (including Vietnamese),
//! Combining Diacritical Marks, Greek and polytonic Greek Extended, Cyrillic,
//! Hebrew, and common math symbols without hinting. `weavon-font` made them
//! with its own subsetter (the `croscore_subset` example). The ICC profile
//! comes from `tools/icc_gen.py` (MIT).
//!
//! The build compresses the files in one bundle. The crate decompresses and
//! caches the bundle on the first request.

use std::sync::OnceLock;

use crate::blob::inflate_zlib;

mod office;
pub use office::{OFFICE_FONTS, OFFICE_GROUP, OFFICE_PACK_LICENSE, OfficeFont, office_font};

static FONTS_BUNDLE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/fonts-bundle.zlib"));

struct FontBundle {
    items: [Vec<u8>; 4],
}

#[derive(Clone, Copy)]
struct Cursor<'a>(&'a [u8]);

impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, tail) = self.0.split_at_checked(n)?;
        self.0 = tail;
        Some(head)
    }
    fn take_array<const N: usize>(&mut self) -> Option<&'a [u8; N]> {
        self.take(N)?.first_chunk()
    }
    fn u8(&mut self) -> Option<u8> {
        self.take(1)?.first().copied()
    }
    fn u16_le(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(*self.take_array()?))
    }
    fn u32_le(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(*self.take_array()?))
    }
    fn i16_be(&mut self) -> Option<i16> {
        Some(i16::from_be_bytes(*self.take_array()?))
    }
    fn varint(&mut self) -> Option<u32> {
        let mut out = 0u32;
        let mut shift = 0u32;
        loop {
            let b = self.u8()?;
            out |= u32::from(b & 0x7F) << shift;
            if b & 0x80 == 0 {
                return Some(out);
            }
            shift += 7;
        }
    }
    fn zigzag(&mut self) -> Option<i32> {
        let u = self.varint()?;
        Some(((u >> 1) as i32) ^ -((u & 1) as i32))
    }
}

fn u16_be(bytes: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_be_bytes(*bytes.get(offset..)?.first_chunk()?))
}

fn u32_be(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_be_bytes(*bytes.get(offset..)?.first_chunk()?))
}

fn put_u16_be(buf: &mut [u8], off: usize, v: u16) -> Option<()> {
    buf.get_mut(off..off + 2)?.copy_from_slice(&v.to_be_bytes());
    Some(())
}

fn put_u32_be(buf: &mut [u8], off: usize, v: u32) -> Option<()> {
    buf.get_mut(off..off + 4)?.copy_from_slice(&v.to_be_bytes());
    Some(())
}

struct FontStreams<'a> {
    headers: Cursor<'a>,
    other: Cursor<'a>,
    cmap_meta: Cursor<'a>,
    cmap_start: Cursor<'a>,
    cmap_len: Cursor<'a>,
    cmap_delta: Cursor<'a>,
    cmap_ro: Cursor<'a>,
    cmap_gids: Cursor<'a>,
    hmtx_adv: Cursor<'a>,
    hmtx_empty_lsb: Cursor<'a>,
    contours: Cursor<'a>,
    endpoints: Cursor<'a>,
    flags: Cursor<'a>,
    x_short: Cursor<'a>,
    x_long_hi: Cursor<'a>,
    x_long_lo: Cursor<'a>,
    y_short: Cursor<'a>,
    y_long_hi: Cursor<'a>,
    y_long_lo: Cursor<'a>,
    composites: Cursor<'a>,
}

#[derive(Default)]
struct TableOffsets {
    hhea_off: usize,
    maxp_off: usize,
    loca_off: usize,
    glyf_off: usize,
    hmtx_off: usize,
    cmap_off: usize,
}

struct Glyphs {
    bboxes: Vec<(i16, i16, i16, i16)>,
    comp_glyphs: Vec<(usize, usize, usize)>,
    first_component_gids: Vec<Option<usize>>,
    empty_lsb: Vec<Option<i16>>,
}

fn read_table_records(s: &mut FontStreams<'_>) -> Option<(Vec<u8>, TableOffsets)> {
    let file_len = s.headers.u32_le()? as usize;
    let sfnt = s.headers.take(12)?;
    let ntables = usize::from(u16_be(sfnt, 4)?);
    let recs = s.headers.take(ntables * 16)?;

    let mut out = vec![0u8; file_len];
    out.get_mut(..12)?.copy_from_slice(sfnt);
    out.get_mut(12..12 + ntables * 16)?.copy_from_slice(recs);

    let mut t = TableOffsets::default();
    for rec in recs.as_chunks::<16>().0 {
        let tag = rec.first_chunk::<4>()?;
        let off = u32_be(rec, 8)? as usize;
        let len = u32_be(rec, 12)? as usize;
        match tag {
            b"loca" => t.loca_off = off,
            b"glyf" => t.glyf_off = off,
            b"hmtx" => t.hmtx_off = off,
            b"cmap" => t.cmap_off = off,
            _ => {
                if tag == b"maxp" {
                    t.maxp_off = off;
                } else if tag == b"hhea" {
                    t.hhea_off = off;
                }
                let src = s.other.take(len)?;
                out.get_mut(off..off + len)?.copy_from_slice(src);
            }
        }
    }

    Some((out, t))
}

fn write_cmap(out: &mut [u8], cmap_off: usize, s: &mut FontStreams<'_>) -> Option<()> {
    let segc = s.cmap_meta.varint()? as usize;
    let ngids = s.cmap_meta.varint()? as usize;
    let f4_len = 16 + segc * 8 + ngids * 2;
    let f4_off = cmap_off + 28;
    let f12_off = f4_off + f4_len;
    put_u16_be(out, cmap_off, 0)?;
    put_u16_be(out, cmap_off + 2, 3)?;
    // Encoding records: (0,3,28), (3,1,28), (3,10,28+f4_len)
    put_u16_be(out, cmap_off + 4, 0)?;
    put_u16_be(out, cmap_off + 6, 3)?;
    put_u32_be(out, cmap_off + 8, 28)?;
    put_u16_be(out, cmap_off + 12, 3)?;
    put_u16_be(out, cmap_off + 14, 1)?;
    put_u32_be(out, cmap_off + 16, 28)?;
    put_u16_be(out, cmap_off + 20, 3)?;
    put_u16_be(out, cmap_off + 22, 10)?;
    put_u32_be(out, cmap_off + 24, (28 + f4_len) as u32)?;
    // Format 4 header
    let segx2 = (segc * 2) as u16;
    let entry_sel = (segc as u32).ilog2() as u16;
    let search_range = 2u16 << entry_sel;
    let range_shift = segx2.saturating_sub(search_range);
    put_u16_be(out, f4_off, 4)?;
    put_u16_be(out, f4_off + 2, f4_len as u16)?;
    put_u16_be(out, f4_off + 6, segx2)?;
    put_u16_be(out, f4_off + 8, search_range)?;
    put_u16_be(out, f4_off + 10, entry_sel)?;
    put_u16_be(out, f4_off + 12, range_shift)?;
    let mut prev_end = 0u32;
    let mut segs = Vec::with_capacity(segc);
    for i in 0..segc {
        let start = prev_end + s.cmap_start.varint()?;
        let end = start + s.cmap_len.varint()?;
        prev_end = end;
        let delta = s.cmap_delta.zigzag()? as i16;
        let ro = (s.cmap_ro.varint()? * 2) as u16;
        put_u16_be(out, f4_off + 14 + i * 2, end as u16)?;
        put_u16_be(out, f4_off + 16 + segc * 2 + i * 2, start as u16)?;
        put_u16_be(out, f4_off + 16 + segc * 4 + i * 2, delta as u16)?;
        put_u16_be(out, f4_off + 16 + segc * 6 + i * 2, ro)?;
        segs.push((start as u16, end as u16, delta, ro));
    }
    let gids_off = f4_off + 16 + segc * 8;
    let mut prev_gid = 0i32;
    for i in 0..ngids {
        prev_gid += s.cmap_gids.zigzag()?;
        put_u16_be(out, gids_off + i * 2, prev_gid as u16)?;
    }
    // Derive Format 12 groups from Format 4
    let mut groups: Vec<(u32, u32, u32)> = Vec::new();
    let ro_base = f4_off + 16 + segc * 6;
    for (i, &(start, end, delta, ro)) in segs.iter().enumerate() {
        if start == 0xFFFF && end == 0xFFFF {
            continue;
        }
        for c in u32::from(start)..=u32::from(end) {
            let g = if ro == 0 {
                (c as u16).wrapping_add(delta as u16)
            } else {
                let addr =
                    ro_base + i * 2 + usize::from(ro) + ((c as usize) - usize::from(start)) * 2;
                let raw_g = u16_be(out, addr)?;
                if raw_g == 0 {
                    0
                } else {
                    raw_g.wrapping_add(delta as u16)
                }
            };
            if g == 0 {
                continue;
            }
            let g = u32::from(g);
            if let Some(last) = groups.last_mut()
                && c == last.1 + 1
                && g == last.2 + (c - last.0)
            {
                last.1 = c;
            } else {
                groups.push((c, c, g));
            }
        }
    }
    put_u16_be(out, f12_off, 12)?;
    put_u32_be(out, f12_off + 4, (16 + groups.len() * 12) as u32)?;
    put_u32_be(out, f12_off + 12, groups.len() as u32)?;
    for (k, &(sc, ec, sg)) in groups.iter().enumerate() {
        let p = f12_off + 16 + k * 12;
        put_u32_be(out, p, sc)?;
        put_u32_be(out, p + 4, ec)?;
        put_u32_be(out, p + 8, sg)?;
    }

    Some(())
}

fn decode_glyphs(
    out: &mut [u8],
    t: &TableOffsets,
    num_glyphs: usize,
    s: &mut FontStreams<'_>,
) -> Option<Glyphs> {
    let mut gpos = 0usize;
    let mut fl_list = Vec::new();
    let mut x_buf = Vec::new();
    let mut y_buf = Vec::new();
    let mut bboxes: Vec<(i16, i16, i16, i16)> = vec![(0, 0, 0, 0); num_glyphs];
    let mut comp_glyphs: Vec<(usize, usize, usize)> = Vec::new();
    let mut first_component_gids: Vec<Option<usize>> = vec![None; num_glyphs];
    let mut empty_lsb: Vec<Option<i16>> = vec![None; num_glyphs];

    for g in 0..num_glyphs {
        let loca_slot = t.loca_off + g * 2;
        put_u16_be(out, loca_slot, u16::try_from(gpos / 2).ok()?)?;
        let nc = s.contours.i16_be()?;
        if nc == 0 {
            empty_lsb[g] = Some(s.hmtx_empty_lsb.zigzag()? as i16);
            continue;
        }
        let start = t.glyf_off + gpos;
        if nc < 0 {
            let rlen = usize::from(s.composites.u16_le()?);
            let rest = s.composites.take(rlen)?;
            first_component_gids[g] = Some(usize::from(u16_be(rest, 2)?));
            let dst = out.get_mut(start..start + 10 + rlen)?;
            dst.get_mut(..2)?.copy_from_slice(&nc.to_be_bytes());
            dst.get_mut(10..)?.copy_from_slice(rest);
            comp_glyphs.push((g, start, rlen));
            gpos += 10 + rlen;
            continue;
        }
        let nc_u = usize::try_from(nc).ok()?;
        let mut p = start + 10;
        let mut prev_ep = -1i32;
        for _ in 0..nc_u {
            let b0 = u16::from(s.endpoints.u8()?);
            let delta = if b0 & 0x80 != 0 {
                (b0 & 0x7F) | (u16::from(s.endpoints.u8()?) << 7)
            } else {
                b0
            };
            prev_ep += i32::from(delta);
            put_u16_be(out, p, u16::try_from(prev_ep).ok()?)?;
            p += 2;
        }
        let npts = usize::try_from(prev_ep + 1).ok()?;
        // instructionLength = 0 (already zero-initialized)
        p += 2;

        fl_list.clear();
        let f_start = s.flags.0;
        let mut f_consumed = 0usize;
        while fl_list.len() < npts {
            let fl = s.flags.u8()?;
            f_consumed += 1;
            fl_list.push(fl);
            if fl & 0x08 != 0 {
                let rep = usize::from(s.flags.u8()?);
                f_consumed += 1;
                fl_list.resize(fl_list.len() + rep, fl);
            }
        }
        out.get_mut(p..p + f_consumed)?
            .copy_from_slice(f_start.get(..f_consumed)?);
        p += f_consumed;

        x_buf.clear();
        let (mut x, mut cxmin, mut cxmax) = (0i32, i32::MAX, i32::MIN);
        for &fl in &fl_list {
            let dx = if fl & 0x02 != 0 {
                let v = s.x_short.u8()?;
                x_buf.push(v);
                if fl & 0x10 != 0 {
                    i32::from(v)
                } else {
                    -i32::from(v)
                }
            } else if fl & 0x10 != 0 {
                0
            } else {
                let bytes = [s.x_long_hi.u8()?, s.x_long_lo.u8()?];
                x_buf.extend_from_slice(&bytes);
                i32::from(i16::from_be_bytes(bytes))
            };
            x += dx;
            cxmin = cxmin.min(x);
            cxmax = cxmax.max(x);
        }
        out.get_mut(p..p + x_buf.len())?.copy_from_slice(&x_buf);
        p += x_buf.len();

        y_buf.clear();
        let (mut y, mut cymin, mut cymax) = (0i32, i32::MAX, i32::MIN);
        for &fl in &fl_list {
            let dy = if fl & 0x04 != 0 {
                let v = s.y_short.u8()?;
                y_buf.push(v);
                if fl & 0x20 != 0 {
                    i32::from(v)
                } else {
                    -i32::from(v)
                }
            } else if fl & 0x20 != 0 {
                0
            } else {
                let bytes = [s.y_long_hi.u8()?, s.y_long_lo.u8()?];
                y_buf.extend_from_slice(&bytes);
                i32::from(i16::from_be_bytes(bytes))
            };
            y += dy;
            cymin = cymin.min(y);
            cymax = cymax.max(y);
        }
        out.get_mut(p..p + y_buf.len())?.copy_from_slice(&y_buf);
        p += y_buf.len();

        bboxes[g] = (cxmin as i16, cymin as i16, cxmax as i16, cymax as i16);
        let header = out.get_mut(start..start + 10)?;
        let bounds = [nc, cxmin as i16, cymin as i16, cxmax as i16, cymax as i16];
        for (dst, value) in header.as_chunks_mut::<2>().0.iter_mut().zip(bounds) {
            *dst = value.to_be_bytes();
        }

        let glyph_len = p - start;
        let pad = (4 - (glyph_len & 3)) & 3;
        gpos += glyph_len + pad;
    }
    let last_loca = t.loca_off + num_glyphs * 2;
    put_u16_be(out, last_loca, u16::try_from(gpos / 2).ok()?)?;

    Some(Glyphs {
        bboxes,
        comp_glyphs,
        first_component_gids,
        empty_lsb,
    })
}

fn patch_composite_bboxes(
    out: &mut [u8],
    comp_glyphs: &[(usize, usize, usize)],
    bboxes: &mut [(i16, i16, i16, i16)],
) -> Option<()> {
    for &(g, start, rlen) in comp_glyphs {
        let mut pos = start + 10;
        let end = pos + rlen;
        let (mut xmin, mut ymin, mut xmax, mut ymax) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
        while pos + 4 <= end {
            let fl = u16_be(out, pos)?;
            let gid = usize::from(u16_be(out, pos + 2)?);
            pos += 4;
            let (dx, dy) = if fl & 1 != 0 {
                let a1 = i16::from_be_bytes(*out.get(pos..)?.first_chunk()?);
                let a2 = i16::from_be_bytes(*out.get(pos + 2..)?.first_chunk()?);
                pos += 4;
                (i32::from(a1), i32::from(a2))
            } else {
                let a1 = *out.get(pos)? as i8;
                let a2 = *out.get(pos + 1)? as i8;
                pos += 2;
                (i32::from(a1), i32::from(a2))
            };
            if let Some(&(bx0, by0, bx1, by1)) = bboxes.get(gid) {
                xmin = xmin.min(i32::from(bx0) + dx);
                ymin = ymin.min(i32::from(by0) + dy);
                xmax = xmax.max(i32::from(bx1) + dx);
                ymax = ymax.max(i32::from(by1) + dy);
            }
            if fl & 8 != 0 {
                pos += 2;
            } else if fl & 64 != 0 {
                pos += 4;
            } else if fl & 128 != 0 {
                pos += 8;
            }
            if fl & 32 == 0 {
                break;
            }
        }
        bboxes[g] = (xmin as i16, ymin as i16, xmax as i16, ymax as i16);
        let bounds = [xmin as i16, ymin as i16, xmax as i16, ymax as i16];
        for (dst, value) in out
            .get_mut(start + 2..start + 10)?
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .zip(bounds)
        {
            *dst = value.to_be_bytes();
        }
    }

    Some(())
}

fn decode_hmtx(
    out: &mut [u8],
    hmtx_off: usize,
    num_glyphs: usize,
    num_hmetrics: usize,
    glyphs: &Glyphs,
    s: &mut FontStreams<'_>,
) -> Option<()> {
    let Glyphs {
        bboxes,
        first_component_gids,
        empty_lsb,
        ..
    } = glyphs;
    let mut advs = vec![0i32; num_hmetrics];
    let mut prev_adv = 0i32;
    let mut pending_comp = Vec::new();
    for g in 0..num_hmetrics {
        let d = s.hmtx_adv.zigzag()?;
        if let Some(base) = first_component_gids[g]
            && base < num_hmetrics
        {
            pending_comp.push((g, base, d));
        } else {
            prev_adv += d;
            advs[g] = prev_adv;
        }
    }
    for (g, base, d) in pending_comp {
        advs[g] = advs[base] + d;
    }
    for g in 0..num_glyphs {
        let lsb = empty_lsb[g].unwrap_or(bboxes[g].0);
        if g < num_hmetrics {
            put_u16_be(out, hmtx_off + g * 4, advs[g] as u16)?;
            put_u16_be(out, hmtx_off + g * 4 + 2, lsb as u16)?;
        } else {
            put_u16_be(
                out,
                hmtx_off + num_hmetrics * 4 + (g - num_hmetrics) * 2,
                lsb as u16,
            )?;
        }
    }

    Some(())
}

fn decode_ttf(s: &mut FontStreams<'_>) -> Option<Vec<u8>> {
    let (mut out, t) = read_table_records(s)?;
    write_cmap(&mut out, t.cmap_off, s)?;
    let num_glyphs = usize::from(u16_be(&out, t.maxp_off + 4)?);
    let num_hmetrics = usize::from(u16_be(&out, t.hhea_off + 34)?);
    let mut glyphs = decode_glyphs(&mut out, &t, num_glyphs, s)?;
    patch_composite_bboxes(&mut out, &glyphs.comp_glyphs, &mut glyphs.bboxes)?;
    decode_hmtx(&mut out, t.hmtx_off, num_glyphs, num_hmetrics, &glyphs, s)?;
    Some(out)
}

fn decode_bundle(raw: &[u8]) -> Option<[Vec<u8>; 4]> {
    let mut head = Cursor(raw);
    let mut lengths = [0usize; 20];
    for len in &mut lengths {
        *len = head.u32_le()? as usize;
    }
    let icc_len = head.u32_le()? as usize;
    let mut cursors = [Cursor(&[]); 20];
    for (cursor, len) in cursors.iter_mut().zip(lengths) {
        *cursor = Cursor(head.take(len)?);
    }
    let icc = head.take(icc_len)?.to_vec();
    let [
        headers,
        other,
        cmap_meta,
        cmap_start,
        cmap_len,
        cmap_delta,
        cmap_ro,
        cmap_gids,
        hmtx_adv,
        hmtx_empty_lsb,
        contours,
        endpoints,
        flags,
        x_short,
        x_long_hi,
        x_long_lo,
        y_short,
        y_long_hi,
        y_long_lo,
        composites,
    ] = cursors;
    let mut streams = FontStreams {
        headers,
        other,
        cmap_meta,
        cmap_start,
        cmap_len,
        cmap_delta,
        cmap_ro,
        cmap_gids,
        hmtx_adv,
        hmtx_empty_lsb,
        contours,
        endpoints,
        flags,
        x_short,
        x_long_hi,
        x_long_lo,
        y_short,
        y_long_hi,
        y_long_lo,
        composites,
    };
    let f0 = decode_ttf(&mut streams)?;
    let f1 = decode_ttf(&mut streams)?;
    let f2 = decode_ttf(&mut streams)?;
    Some([f0, f1, f2, icc])
}

fn bundle() -> &'static FontBundle {
    static CELL: OnceLock<FontBundle> = OnceLock::new();
    CELL.get_or_init(|| {
        let raw = inflate_zlib(FONTS_BUNDLE).unwrap_or_default();
        let items = decode_bundle(&raw).unwrap_or_default();
        FontBundle { items }
    })
}

fn slice_at(index: usize) -> &'static [u8] {
    bundle().items.get(index).map_or(&[], Vec::as_slice)
}

/// Returns the Arimo Regular subset (TrueType, Apache-2.0).
pub fn arimo_regular() -> &'static [u8] {
    slice_at(0)
}

/// Returns the Arimo Bold subset (TrueType, Apache-2.0).
pub fn arimo_bold() -> &'static [u8] {
    slice_at(1)
}

/// Returns the Cousine Regular subset (monospaced TrueType, Apache-2.0).
pub fn cousine_regular() -> &'static [u8] {
    slice_at(2)
}

/// Returns the ICC v2.1 sRGB display profile (MIT).
pub fn srgb_v2_icc() -> &'static [u8] {
    slice_at(3)
}

/// Returns the compressed size in bytes of the three core fonts and the
/// ICC profile together, as the binary embeds them.
pub fn compressed_size() -> usize {
    FONTS_BUNDLE.len()
}

/// A font pack that the program can download on demand.
///
/// The URL names an exact commit, so its content does not change. A
/// download must have the SHA-256 digest `sha256`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FontPackSpec {
    /// The pack name, for example `cjk`.
    pub id: &'static str,
    /// The file name of the font.
    pub filename: &'static str,
    /// The download URL at a fixed commit.
    pub url: &'static str,
    /// The SHA-256 digest of the file in lowercase hexadecimal.
    pub sha256: &'static str,
    /// The SPDX licence identifier.
    pub license: &'static str,
    /// What the pack covers.
    pub description: &'static str,
    /// The path of the font file in the archive at `url`, or `None` when
    /// `url` is the font file. `sha256` is the digest of the font file.
    pub member: Option<&'static str>,
}

/// The font packs for scripts that the core fonts do not cover, in the
/// default fallback order of the embedded PDF engine. The engine moves the
/// pack of the document's CJK language first.
///
/// Each file is a static TrueType or name-keyed OpenType font, because the
/// engine cannot embed CID-keyed CFF fonts and the default instance of a
/// variable CJK font is often its thinnest weight.
pub const FONT_PACKS: &[FontPackSpec] = &[
    FontPackSpec {
        id: "japanese",
        filename: "Kosugi-Regular.ttf",
        url: "https://raw.githubusercontent.com/google/fonts/9fc4eac722cec1cbb58b3c85c2f687bc39eda180/apache/kosugi/Kosugi-Regular.ttf",
        sha256: "f5e81d6a6b865d9b88c54d2d3c16bcaa3b239dfcefaf2a62976ac9dc7574bab7",
        license: "Apache-2.0",
        description: "Kosugi Regular: Japanese kana and JIS kanji",
        member: None,
    },
    FontPackSpec {
        id: "chinese",
        filename: "ChocolateClassicalSans-Regular.ttf",
        url: "https://raw.githubusercontent.com/google/fonts/4662aa00aa3cbe69de11428b65ead922c2ab9683/ofl/chocolateclassicalsans/ChocolateClassicalSans-Regular.ttf",
        sha256: "e6345f3d92c7a9b7044c31a87d9b61f50220b08c0f1dcc2736e94c2aa587ce03",
        license: "OFL-1.1",
        description: "Chocolate Classical Sans Regular: Simplified and Traditional Chinese (GB 2312 and Big5 ideographs)",
        member: None,
    },
    FontPackSpec {
        id: "korean",
        filename: "NanumGothic-Regular.ttf",
        url: "https://raw.githubusercontent.com/google/fonts/4662aa00aa3cbe69de11428b65ead922c2ab9683/ofl/nanumgothic/NanumGothic-Regular.ttf",
        sha256: "76f45ef4a6bcff344c837c95a7dcc26e017e38b5846d5ae0cdcb5b86be2e2d31",
        license: "OFL-1.1",
        description: "Nanum Gothic Regular: Korean Hangul (all 11,172 syllables)",
        member: None,
    },
    FontPackSpec {
        id: "arabic",
        filename: "DroidNaskh-Regular.ttf",
        url: "https://raw.githubusercontent.com/google/fonts/90abd17b4f97671435798b6147b698aa9087612f/apache/droidarabicnaskh/DroidNaskh-Regular.ttf",
        sha256: "5f8a99466db9566c5248677741870b3d15c678d9c6e53bf803bc908063f0848b",
        license: "Apache-2.0",
        description: "Droid Naskh Regular: Arabic script",
        member: None,
    },
    FontPackSpec {
        id: "math",
        filename: "STIXTwoMath-Regular.otf",
        url: "https://raw.githubusercontent.com/stipub/stixfonts/744a22a4dd626cd14d75728aef34fc8ad7c85db0/fonts/static_otf/STIXTwoMath-Regular.otf",
        sha256: "3a5f3f26f40d5698b3c62dd085d48d6663696a3f80825aab8b553d5097518e8c",
        license: "OFL-1.1",
        description: "STIX Two Math: OpenType MATH font with CFF outlines",
        member: None,
    },
];

/// The names that select more than one font pack, with the packs that
/// each one selects. `cjk` selects all packs for Chinese, Japanese and
/// Korean text.
pub const FONT_PACK_GROUPS: &[(&str, &[&str])] = &[
    ("cjk", &["japanese", "chinese", "korean"]),
    ("hangul", &["korean"]),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn source(name: &str) -> Vec<u8> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("data")
            .join(name);
        std::fs::read(path).unwrap_or_default()
    }

    #[test]
    fn each_blob_inflates_to_its_source() {
        type Getter = fn() -> &'static [u8];
        let cases: [(&str, Getter); 4] = [
            ("fonts/arimo-regular.ttf", arimo_regular),
            ("fonts/arimo-bold.ttf", arimo_bold),
            ("fonts/cousine-regular.ttf", cousine_regular),
            ("srgb_v2.icc", srgb_v2_icc),
        ];
        for (name, get) in cases {
            let expected = source(name);
            assert!(!expected.is_empty(), "{name}");
            assert_eq!(get(), expected.as_slice(), "{name}");
            // The second call gives the cached bytes.
            assert_eq!(get().as_ptr(), get().as_ptr(), "{name}");
        }
    }

    #[test]
    fn compressed_blobs_fit_the_size_budget() {
        let total = compressed_size();
        assert!(total <= 115_000, "{total}");
        assert!(total > 0);
    }

    #[test]
    fn fonts_are_truetype_files() {
        for font in [arimo_regular(), arimo_bold(), cousine_regular()] {
            assert_eq!(font.get(..4), Some(&[0, 1, 0, 0][..]));
        }
    }

    #[test]
    fn icc_profile_header_is_valid() {
        let icc = srgb_v2_icc();
        let size = icc
            .get(..4)
            .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]));
        assert_eq!(size, u32::try_from(icc.len()).ok());
        assert_eq!(icc.get(8..12), Some(&[2, 0x10, 0, 0][..]));
        assert_eq!(icc.get(12..24), Some(&b"mntrRGB XYZ "[..]));
        assert_eq!(icc.get(36..40), Some(&b"acsp"[..]));
        assert!(icc.len() < 1024);
    }

    #[test]
    fn font_packs_are_pinned() {
        let ids: Vec<&str> = FONT_PACKS.iter().map(|p| p.id).collect();
        assert_eq!(ids, ["japanese", "chinese", "korean", "arabic", "math"]);
        for pack in FONT_PACKS {
            assert_eq!(pack.sha256.len(), 64, "{}", pack.id);
            assert!(
                pack.sha256
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            );
            assert!(pack.url.starts_with("https://raw.githubusercontent.com/"));
            assert!(pack.url.ends_with(pack.filename), "{}", pack.id);
            // The URL has a full 40-digit commit after the owner and repository.
            let commit = pack.url.split('/').nth(5).unwrap_or_default();
            assert_eq!(commit.len(), 40, "{}", pack.id);
            assert!(commit.bytes().all(|b| b.is_ascii_hexdigit()));
            assert!(
                matches!(pack.license, "Apache-2.0" | "OFL-1.1"),
                "{}",
                pack.id
            );
        }
    }

    #[test]
    fn each_group_names_known_packs() {
        for (group, members) in FONT_PACK_GROUPS {
            assert!(!members.is_empty(), "{group}");
            assert!(FONT_PACKS.iter().all(|pack| pack.id != *group), "{group}");
            for member in *members {
                assert!(FONT_PACKS.iter().any(|pack| pack.id == *member), "{member}");
            }
        }
        let cjk = FONT_PACK_GROUPS.iter().find(|(name, _)| *name == "cjk");
        assert_eq!(
            cjk.map(|(_, members)| *members),
            Some(&["japanese", "chinese", "korean"][..])
        );
    }
}
