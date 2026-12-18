//! Compresses the embedded data files in groups of up to 16 texts.
//! The index gives the compressed range of each group and the range of each
//! text in that group. The label texts store their shared term names separately.

use std::env;
use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::PathBuf;

/// The files that only the crate reads, with the name of the constant that
/// holds their slot.
const PRIVATE: &[(&str, &str)] = &[
    ("babel_aliases.tsv", "BABEL_ALIASES"),
    ("csl/locales.tsv", "CSL_LOCALES"),
    ("csl/weavon-author-date.csl", "CSL_STYLE"),
];

/// The binary files in the compressed bundle that `fonts.rs` embeds.
const BINARIES: &[&str] = &[
    "fonts/arimo-regular.ttf",
    "fonts/arimo-bold.ttf",
    "fonts/cousine-regular.ttf",
    "srgb_v2.icc",
];

/// The limit for the compressed size of all binary files together.
const MAX_BINARY_BYTES: usize = 115_000;

/// The label table: a header row, then tag, term and value.
const TERMS: &str = "terms.tsv";

/// The values of each tag of the label table, in the order of the file, and
/// the terms of the first tag.
type Labels = (Vec<(String, String)>, Vec<String>);

/// Splits the label table into the values of each tag. The build stops if
/// a tag does not have the same terms in the same order as the first tag.
fn labels(table: &str) -> io::Result<Labels> {
    let mut tags: Vec<(String, Vec<String>, String)> = Vec::new();
    for row in table.lines().skip(1) {
        let mut cells = row.split('\t');
        let (Some(tag), Some(term), Some(value), None) =
            (cells.next(), cells.next(), cells.next(), cells.next())
        else {
            return Err(io::Error::other(format!("{TERMS}: bad row {row:?}")));
        };
        match tags.last_mut() {
            Some((last, terms, values)) if last == tag => {
                terms.push(term.to_string());
                values.push('\n');
                values.push_str(value);
            }
            _ => tags.push((tag.to_string(), vec![term.to_string()], value.to_string())),
        }
    }
    let first = tags
        .first()
        .map(|(_, terms, _)| terms.clone())
        .unwrap_or_default();
    let mut lower: Vec<String> = Vec::new();
    for (tag, terms, _) in &tags {
        if *terms != first {
            return Err(io::Error::other(format!(
                "{TERMS}: the terms of {tag} differ"
            )));
        }
        lower.push(tag.to_ascii_lowercase());
    }
    lower.sort();
    if lower.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(io::Error::other(format!(
            "{TERMS}: a tag occurs in two places"
        )));
    }
    let values = tags
        .into_iter()
        .map(|(tag, _, values)| (tag, values))
        .collect();
    Ok((values, first))
}

/// Writes the compressed groups and the end offsets of their texts.
fn compress(texts: &[(String, bool)]) -> io::Result<(Vec<u8>, String, String)> {
    const MAX_ITEMS: usize = 512;
    const MAX_BYTES: usize = 256 * 1024;
    let mut texts = texts.iter().peekable();
    let mut blob = Vec::new();
    let mut groups = String::new();
    let mut slots = String::new();
    let mut slot_count = 0usize;
    while let Some((text, standalone)) = texts.next() {
        let start = blob.len();
        let mut raw = text.as_bytes().to_vec();
        let mut end = raw.len();
        writeln!(slots, "    {end},").map_err(io::Error::other)?;
        slot_count += 1;
        for _ in 1..MAX_ITEMS {
            let Some((next, _)) = texts.next_if(|(next, separate)| {
                !standalone && !separate && end + next.len() <= MAX_BYTES
            }) else {
                break;
            };
            end += next.len();
            raw.extend_from_slice(next.as_bytes());
            writeln!(slots, "    {end},").map_err(io::Error::other)?;
            slot_count += 1;
        }
        blob.extend(weavon_buildutil::lzma_compress(&raw)?);
        writeln!(
            groups,
            "    ({start}, {}, {end}, {slot_count}),",
            blob.len()
        )
        .map_err(io::Error::other)?;
    }
    Ok((blob, groups, slots))
}

/// Splits the `glyf` and `loca` tables of a TrueType font into homogeneous
/// streams (similar to WOFF2) so solid LZMA shares dictionary matches across
/// the three bundled Croscore fonts. The decoder in `fonts.rs` reconstructs
/// every byte identically, including `loca` and simple-glyph bounding boxes.
struct FontStreams {
    headers: Vec<u8>,
    other: Vec<u8>,
    cmap_meta: Vec<u8>,
    cmap_start: Vec<u8>,
    cmap_len: Vec<u8>,
    cmap_delta: Vec<u8>,
    cmap_ro: Vec<u8>,
    cmap_gids: Vec<u8>,
    hmtx_adv: Vec<u8>,
    hmtx_empty_lsb: Vec<u8>,
    nconts: Vec<u8>,
    endpts: Vec<u8>,
    flags: Vec<u8>,
    xs1: Vec<u8>,
    xs2_hi: Vec<u8>,
    xs2_lo: Vec<u8>,
    ys1: Vec<u8>,
    ys2_hi: Vec<u8>,
    ys2_lo: Vec<u8>,
    comp_data: Vec<u8>,
}

fn push_varint(out: &mut Vec<u8>, mut u: u32) {
    while u >= 128 {
        out.push((u as u8 & 0x7F) | 0x80);
        u >>= 7;
    }
    out.push(u as u8);
}

fn push_zigzag(out: &mut Vec<u8>, v: i32) {
    let u = ((v << 1) ^ (v >> 31)) as u32;
    push_varint(out, u);
}

fn read_u16_be(bytes: &[u8], off: usize) -> io::Result<u16> {
    let s = bytes
        .get(off..off + 2)
        .ok_or_else(|| io::Error::other("truncated u16"))?;
    Ok(u16::from_be_bytes([s[0], s[1]]))
}

fn read_i16_be(bytes: &[u8], off: usize) -> io::Result<i16> {
    Ok(read_u16_be(bytes, off)? as i16)
}

fn read_u32_be(bytes: &[u8], off: usize) -> io::Result<u32> {
    let s = bytes
        .get(off..off + 4)
        .ok_or_else(|| io::Error::other("truncated u32"))?;
    Ok(u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}

#[derive(Default)]
struct TableOffsets {
    head_off: usize,
    hhea_off: usize,
    maxp_off: usize,
    loca_off: usize,
    glyf_off: usize,
    glyf_len: usize,
    hmtx_off: usize,
    hmtx_len: usize,
    cmap_off: usize,
    cmap_len: usize,
}

fn read_table_directory(bytes: &[u8], s: &mut FontStreams) -> io::Result<TableOffsets> {
    let ntables = usize::from(read_u16_be(bytes, 4)?);
    let dir_end = 12 + ntables * 16;
    let file_len = u32::try_from(bytes.len()).map_err(io::Error::other)?;
    s.headers.extend_from_slice(&file_len.to_le_bytes());
    s.headers.extend_from_slice(
        bytes
            .get(..dir_end)
            .ok_or_else(|| io::Error::other("truncated font directory"))?,
    );

    let mut t = TableOffsets::default();
    for i in 0..ntables {
        let rec = 12 + i * 16;
        let tag = &bytes[rec..rec + 4];
        let off = read_u32_be(bytes, rec + 8)? as usize;
        let len = read_u32_be(bytes, rec + 12)? as usize;
        match tag {
            b"head" => {
                t.head_off = off;
                s.other.extend_from_slice(&bytes[off..off + len]);
            }
            b"hhea" => {
                t.hhea_off = off;
                s.other.extend_from_slice(&bytes[off..off + len]);
            }
            b"maxp" => {
                t.maxp_off = off;
                s.other.extend_from_slice(&bytes[off..off + len]);
            }
            b"loca" => t.loca_off = off,
            b"glyf" => {
                t.glyf_off = off;
                t.glyf_len = len;
            }
            b"hmtx" => {
                t.hmtx_off = off;
                t.hmtx_len = len;
            }
            b"cmap" => {
                t.cmap_off = off;
                t.cmap_len = len;
            }
            _ => s.other.extend_from_slice(&bytes[off..off + len]),
        }
    }
    Ok(t)
}

fn encode_cmap_format4(cmap: &[u8], s: &mut FontStreams) -> io::Result<()> {
    let f4_off = read_u32_be(cmap, 8)? as usize;
    let f4_len = usize::from(read_u16_be(cmap, f4_off + 2)?);
    let segc = usize::from(read_u16_be(cmap, f4_off + 6)?) / 2;
    let gids_off = f4_off + 16 + segc * 8;
    let ngids = (f4_off + f4_len - gids_off) / 2;
    push_varint(&mut s.cmap_meta, segc as u32);
    push_varint(&mut s.cmap_meta, ngids as u32);
    let mut prev_end = 0u32;
    for i in 0..segc {
        let end = u32::from(read_u16_be(cmap, f4_off + 14 + i * 2)?);
        let start = u32::from(read_u16_be(cmap, f4_off + 16 + segc * 2 + i * 2)?);
        let delta = i32::from(read_i16_be(cmap, f4_off + 16 + segc * 4 + i * 2)?);
        let ro = u32::from(read_u16_be(cmap, f4_off + 16 + segc * 6 + i * 2)?);
        if ro & 1 != 0 {
            return Err(io::Error::other("odd idRangeOffset in cmap"));
        }
        push_varint(
            &mut s.cmap_start,
            start
                .checked_sub(prev_end)
                .ok_or_else(|| io::Error::other("unsorted cmap"))?,
        );
        push_varint(&mut s.cmap_len, end - start);
        prev_end = end;
        push_zigzag(&mut s.cmap_delta, delta);
        push_varint(&mut s.cmap_ro, ro / 2);
    }
    let mut prev_gid = 0i32;
    for i in 0..ngids {
        let g = i32::from(read_u16_be(cmap, gids_off + i * 2)?);
        push_zigzag(&mut s.cmap_gids, g - prev_gid);
        prev_gid = g;
    }

    Ok(())
}

fn encode_glyphs(
    bytes: &[u8],
    loca_off: usize,
    glyf: &[u8],
    hmtx: &[u8],
    num_glyphs: usize,
    num_hmetrics: usize,
    s: &mut FontStreams,
) -> io::Result<Vec<Option<usize>>> {
    let mut first_component_gids: Vec<Option<usize>> = vec![None; num_glyphs];
    for (g, first_component_gid) in first_component_gids.iter_mut().enumerate() {
        let start = usize::from(read_u16_be(bytes, loca_off + g * 2)?) * 2;
        let end = usize::from(read_u16_be(bytes, loca_off + (g + 1) * 2)?) * 2;
        let gd = glyf
            .get(start..end)
            .ok_or_else(|| io::Error::other("bad glyph slice"))?;
        let lsb = if g < num_hmetrics {
            read_i16_be(hmtx, g * 4 + 2)?
        } else {
            read_i16_be(hmtx, num_hmetrics * 4 + (g - num_hmetrics) * 2)?
        };
        if gd.is_empty() {
            s.nconts.extend_from_slice(&0i16.to_be_bytes());
            push_zigzag(&mut s.hmtx_empty_lsb, i32::from(lsb));
            continue;
        }
        let nc = read_i16_be(gd, 0)?;
        let xmin = read_i16_be(gd, 2)?;
        let ymin = read_i16_be(gd, 4)?;
        let xmax = read_i16_be(gd, 6)?;
        let ymax = read_i16_be(gd, 8)?;
        if lsb != xmin {
            return Err(io::Error::other(format!(
                "glyph {g} lsb {lsb} != xmin {xmin}"
            )));
        }
        s.nconts.extend_from_slice(&nc.to_be_bytes());
        if nc < 0 {
            let rest = &gd[10..];
            *first_component_gid = Some(usize::from(read_u16_be(rest, 2)?));
            let rlen = u16::try_from(rest.len()).map_err(io::Error::other)?;
            s.comp_data.extend_from_slice(&rlen.to_le_bytes());
            s.comp_data.extend_from_slice(rest);
            continue;
        }
        let nc_u = usize::try_from(nc).map_err(io::Error::other)?;
        let mut pos = 10usize;
        let mut prev_ep = -1i32;
        for _ in 0..nc_u {
            let ep = i32::from(read_u16_be(gd, pos)?);
            pos += 2;
            let delta = u16::try_from(ep - prev_ep).map_err(io::Error::other)?;
            if delta < 128 {
                s.endpts.push(delta as u8);
            } else {
                s.endpts.push((delta as u8 & 0x7F) | 0x80);
                s.endpts.push((delta >> 7) as u8);
            }
            prev_ep = ep;
        }
        let npts = usize::try_from(prev_ep + 1).map_err(io::Error::other)?;
        let ilen = read_u16_be(gd, pos)?;
        if ilen != 0 {
            return Err(io::Error::other("non-empty glyph instructions"));
        }
        pos += 2;
        let f_start = pos;
        let mut fl_list = Vec::with_capacity(npts);
        while fl_list.len() < npts {
            let fl = gd[pos];
            pos += 1;
            fl_list.push(fl);
            if fl & 0x08 != 0 {
                let rep = usize::from(gd[pos]);
                pos += 1;
                fl_list.resize(fl_list.len() + rep, fl);
            }
        }
        s.flags.extend_from_slice(&gd[f_start..pos]);
        let (mut x, mut cxmin, mut cxmax) = (0i32, i32::MAX, i32::MIN);
        for &fl in &fl_list {
            let dx = if fl & 0x02 != 0 {
                let v = gd[pos];
                pos += 1;
                s.xs1.push(v);
                if fl & 0x10 != 0 {
                    i32::from(v)
                } else {
                    -i32::from(v)
                }
            } else if fl & 0x10 != 0 {
                0
            } else {
                let v = read_i16_be(gd, pos)?;
                s.xs2_hi.push(gd[pos]);
                s.xs2_lo.push(gd[pos + 1]);
                pos += 2;
                i32::from(v)
            };
            x += dx;
            cxmin = cxmin.min(x);
            cxmax = cxmax.max(x);
        }
        let (mut y, mut cymin, mut cymax) = (0i32, i32::MAX, i32::MIN);
        for &fl in &fl_list {
            let dy = if fl & 0x04 != 0 {
                let v = gd[pos];
                pos += 1;
                s.ys1.push(v);
                if fl & 0x20 != 0 {
                    i32::from(v)
                } else {
                    -i32::from(v)
                }
            } else if fl & 0x20 != 0 {
                0
            } else {
                let v = read_i16_be(gd, pos)?;
                s.ys2_hi.push(gd[pos]);
                s.ys2_lo.push(gd[pos + 1]);
                pos += 2;
                i32::from(v)
            };
            y += dy;
            cymin = cymin.min(y);
            cymax = cymax.max(y);
        }
        let pad = (4 - (pos & 3)) & 3;
        if pos + pad != gd.len() || gd[pos..].iter().any(|&b| b != 0) {
            return Err(io::Error::other(format!(
                "unexpected glyph {g} tail padding"
            )));
        }
        if (cxmin, cymin, cxmax, cymax)
            != (
                i32::from(xmin),
                i32::from(ymin),
                i32::from(xmax),
                i32::from(ymax),
            )
        {
            return Err(io::Error::other(format!("glyph {g} bbox mismatch")));
        }
    }
    Ok(first_component_gids)
}

fn encode_hmtx(
    hmtx: &[u8],
    first_component_gids: &[Option<usize>],
    num_hmetrics: usize,
    s: &mut FontStreams,
) -> io::Result<()> {
    let mut advs = Vec::with_capacity(num_hmetrics);
    for g in 0..num_hmetrics {
        advs.push(i32::from(read_u16_be(hmtx, g * 4)?));
    }
    let mut prev_adv = 0i32;
    for g in 0..num_hmetrics {
        if let Some(base) = first_component_gids[g]
            && base < num_hmetrics
        {
            push_zigzag(&mut s.hmtx_adv, advs[g] - advs[base]);
        } else {
            push_zigzag(&mut s.hmtx_adv, advs[g] - prev_adv);
            prev_adv = advs[g];
        }
    }
    Ok(())
}

fn encode_ttf(bytes: &[u8], s: &mut FontStreams) -> io::Result<()> {
    let t = read_table_directory(bytes, s)?;
    let cmap = bytes
        .get(t.cmap_off..t.cmap_off + t.cmap_len)
        .ok_or_else(|| io::Error::other("bad cmap range"))?;
    encode_cmap_format4(cmap, s)?;

    let loc_fmt = read_i16_be(bytes, t.head_off + 50)?;
    if loc_fmt != 0 {
        return Err(io::Error::other(format!(
            "unsupported loca format {loc_fmt}"
        )));
    }
    let num_glyphs = usize::from(read_u16_be(bytes, t.maxp_off + 4)?);
    let num_hmetrics = usize::from(read_u16_be(bytes, t.hhea_off + 34)?);
    let hmtx = bytes
        .get(t.hmtx_off..t.hmtx_off + t.hmtx_len)
        .ok_or_else(|| io::Error::other("bad hmtx range"))?;
    let glyf = bytes
        .get(t.glyf_off..t.glyf_off + t.glyf_len)
        .ok_or_else(|| io::Error::other("bad glyf range"))?;

    let first_component_gids =
        encode_glyphs(bytes, t.loca_off, glyf, hmtx, num_glyphs, num_hmetrics, s)?;
    encode_hmtx(hmtx, &first_component_gids, num_hmetrics, s)
}

/// Compresses the embedded fonts and ICC profile into one solid LZMA stream
/// using split TrueType outline streams so the Arimo regular/bold and Cousine
/// tables share dictionary hits.
/// The build stops if the compressed size is above `MAX_BINARY_BYTES`.
fn compress_binaries(data: &std::path::Path, out: &std::path::Path) -> io::Result<()> {
    let mut streams = FontStreams {
        headers: Vec::new(),
        other: Vec::new(),
        cmap_meta: Vec::new(),
        cmap_start: Vec::new(),
        cmap_len: Vec::new(),
        cmap_delta: Vec::new(),
        cmap_ro: Vec::new(),
        cmap_gids: Vec::new(),
        hmtx_adv: Vec::new(),
        hmtx_empty_lsb: Vec::new(),
        nconts: Vec::new(),
        endpts: Vec::new(),
        flags: Vec::new(),
        xs1: Vec::new(),
        xs2_hi: Vec::new(),
        xs2_lo: Vec::new(),
        ys1: Vec::new(),
        ys2_hi: Vec::new(),
        ys2_lo: Vec::new(),
        comp_data: Vec::new(),
    };
    for path in &BINARIES[..3] {
        println!("cargo:rerun-if-changed=data/{path}");
        let bytes = fs::read(data.join(path))?;
        encode_ttf(&bytes, &mut streams)?;
    }
    let icc_path = BINARIES[3];
    println!("cargo:rerun-if-changed=data/{icc_path}");
    let icc = fs::read(data.join(icc_path))?;

    let parts: [&[u8]; 21] = [
        &streams.headers,
        &streams.other,
        &streams.cmap_meta,
        &streams.cmap_start,
        &streams.cmap_len,
        &streams.cmap_delta,
        &streams.cmap_ro,
        &streams.cmap_gids,
        &streams.hmtx_adv,
        &streams.hmtx_empty_lsb,
        &streams.nconts,
        &streams.endpts,
        &streams.flags,
        &streams.xs1,
        &streams.xs2_hi,
        &streams.xs2_lo,
        &streams.ys1,
        &streams.ys2_hi,
        &streams.ys2_lo,
        &streams.comp_data,
        &icc,
    ];
    let mut bundle = Vec::new();
    for part in parts {
        let len = u32::try_from(part.len()).map_err(io::Error::other)?;
        bundle.extend_from_slice(&len.to_le_bytes());
    }
    for part in parts {
        bundle.extend_from_slice(part);
    }
    let stream = weavon_buildutil::lzma_compress(&bundle)?;
    let total = stream.len();
    if total > MAX_BINARY_BYTES {
        return Err(io::Error::other(format!(
            "the compressed fonts and ICC profile have {total} bytes, more than {MAX_BINARY_BYTES}"
        )));
    }
    fs::write(out.join("fonts-bundle.lzma"), stream)?;
    Ok(())
}

fn public_templates(data: &std::path::Path) -> io::Result<Vec<String>> {
    let mut public = vec!["dzslides/template.html".to_string()];
    for entry in fs::read_dir(data.join("templates"))? {
        let name = entry?
            .file_name()
            .into_string()
            .map_err(|name| io::Error::other(format!("template name is not UTF-8: {name:?}")))?;
        if !name.starts_with('.') {
            public.push(format!("templates/{name}"));
        }
    }
    public.sort();
    Ok(public)
}

// Group files by format family before packing into LZMA streams so sibling
// templates share 32 KiB LZ77 dictionary matches.
fn family_key(path: &str) -> (u8, &str) {
    let group = if path.ends_with(".html")
        || path.ends_with(".html4")
        || path.ends_with(".html5")
        || path.ends_with(".epub2")
        || path.ends_with(".epub3")
        || path.ends_with(".chunkedhtml")
        || path.ends_with(".revealjs")
        || path.ends_with(".slidy")
        || path.ends_with(".slideous")
        || path.ends_with(".s5")
        || path.ends_with(".dzslides")
    {
        0
    } else if path.ends_with(".latex") || path.ends_with(".beamer") || path.ends_with(".context") {
        1
    } else if path.ends_with(".jats")
        || path.ends_with(".jats_archiving")
        || path.ends_with(".jats_articleauthoring")
        || path.ends_with(".jats_publishing")
        || path.ends_with(".docbook4")
        || path.ends_with(".docbook5")
        || path.ends_with(".tei")
        || path.ends_with(".opml")
        || path.ends_with(".icml")
        || path.ends_with(".opendocument")
        || path.ends_with(".openxml")
        || path.ends_with(".csl")
    {
        2
    } else if path.ends_with(".tsv") {
        4
    } else {
        3
    };
    (group, path)
}

struct TextSlots {
    public: Vec<(String, usize)>,
    private: Vec<(String, usize)>,
    tags: Vec<(String, usize)>,
    terms: Vec<String>,
}

fn pack_texts(
    data: &std::path::Path,
    public: &[String],
) -> io::Result<(Vec<(String, bool)>, TextSlots)> {
    let mut ordered: Vec<(String, bool)> = public
        .iter()
        .map(|p| (p.clone(), true))
        .chain(PRIVATE.iter().map(|(p, _)| ((*p).to_string(), false)))
        .collect();
    ordered.sort_by(|a, b| family_key(&a.0).cmp(&family_key(&b.0)));

    let mut texts = Vec::new();
    let mut public_slots: Vec<(String, usize)> = Vec::with_capacity(public.len());
    let mut private_slots: Vec<(String, usize)> = Vec::with_capacity(PRIVATE.len());
    for (path, is_public) in &ordered {
        println!("cargo:rerun-if-changed=data/{path}");
        let slot = texts.len();
        if *is_public {
            public_slots.push((path.clone(), slot));
        } else {
            private_slots.push((path.clone(), slot));
        }
        let text = fs::read_to_string(data.join(path))?.replace("\r\n", "\n");
        texts.push((text, false));
    }
    public_slots.sort_by(|a, b| a.0.cmp(&b.0));
    println!("cargo:rerun-if-changed=data/{TERMS}");
    let (values, terms) = labels(&fs::read_to_string(data.join(TERMS))?)?;
    let mut tags = Vec::new();
    for (tag, text) in values {
        tags.push((tag.to_ascii_lowercase(), texts.len()));
        texts.push((text, false));
    }
    tags.sort();
    let text_slots = TextSlots {
        public: public_slots,
        private: private_slots,
        tags,
        terms,
    };
    Ok((texts, text_slots))
}

fn write_index(
    count: usize,
    text_slots: &TextSlots,
    groups: &str,
    slots: &str,
) -> io::Result<String> {
    let TextSlots {
        public: public_slots,
        private: private_slots,
        tags,
        terms,
    } = text_slots;
    let mut index = String::new();
    let fmt = io::Error::other;
    let mut index_text = String::new();
    let to_u16 = |n: usize| u16::try_from(n).map_err(io::Error::other);
    let mut intern = |s: &str| -> io::Result<(u16, u16)> {
        if let Some(pos) = index_text.find(s) {
            Ok((to_u16(pos)?, to_u16(pos + s.len())?))
        } else {
            let start = to_u16(index_text.len())?;
            index_text.push_str(s);
            let end = to_u16(index_text.len())?;
            Ok((start, end))
        }
    };
    let term_spans: Vec<(u16, u16)> = terms.iter().map(|t| intern(t)).collect::<io::Result<_>>()?;
    let tag_spans: Vec<((u16, u16), usize)> = tags
        .iter()
        .map(|(tag, slot)| Ok((intern(tag)?, *slot)))
        .collect::<io::Result<_>>()?;
    let file_spans: Vec<((u16, u16), usize)> = public_slots
        .iter()
        .map(|(path, slot)| Ok((intern(path)?, *slot)))
        .collect::<io::Result<_>>()?;
    writeln!(index, "/// The number of texts.").map_err(fmt)?;
    writeln!(index, "const COUNT: usize = {count};").map_err(fmt)?;
    writeln!(
        index,
        "/// The packed text of `TERM_NAMES`, `TERM_TAGS` and `FILES`."
    )
    .map_err(fmt)?;
    writeln!(index, "const INDEX_TEXT: &str = {index_text:?};").map_err(fmt)?;
    writeln!(
        index,
        "pub(crate) fn index_text((start, end): (u16, u16)) -> &'static str {{"
    )
    .map_err(fmt)?;
    writeln!(
        index,
        "    INDEX_TEXT.get(usize::from(start)..usize::from(end)).unwrap_or_default()"
    )
    .map_err(fmt)?;
    writeln!(index, "}}").map_err(fmt)?;
    writeln!(
        index,
        "/// The terms of the label table, in the order of each stream."
    )
    .map_err(fmt)?;
    writeln!(
        index,
        "pub(crate) static TERM_NAMES: [(u16, u16); {}] = [",
        term_spans.len()
    )
    .map_err(fmt)?;
    for (start, end) in &term_spans {
        writeln!(index, "    ({start}, {end}),").map_err(fmt)?;
    }
    writeln!(index, "];").map_err(fmt)?;
    writeln!(index, "/// The number of tags of the label table.").map_err(fmt)?;
    writeln!(index, "pub(crate) const TAG_COUNT: usize = {};", tags.len()).map_err(fmt)?;
    writeln!(
        index,
        "/// Each tag of the label table in ASCII lowercase and its slot, sorted by tag."
    )
    .map_err(fmt)?;
    writeln!(
        index,
        "pub(crate) static TERM_TAGS: [((u16, u16), u16); TAG_COUNT] = ["
    )
    .map_err(fmt)?;
    for ((start, end), slot) in &tag_spans {
        writeln!(index, "    (({start}, {end}), {slot}),").map_err(fmt)?;
    }
    writeln!(index, "];").map_err(fmt)?;
    writeln!(
        index,
        "/// The path of each public file and its slot, sorted by path."
    )
    .map_err(fmt)?;
    writeln!(
        index,
        "pub(crate) static FILES: [((u16, u16), u16); {}] = [",
        file_spans.len()
    )
    .map_err(fmt)?;
    for ((start, end), slot) in &file_spans {
        writeln!(index, "    (({start}, {end}), {slot}),").map_err(fmt)?;
    }
    writeln!(index, "];").map_err(fmt)?;
    for (path, name) in PRIVATE {
        let slot = private_slots
            .iter()
            .find(|(p, _)| p == path)
            .map(|(_, slot)| *slot)
            .ok_or_else(|| io::Error::other(format!("missing private slot for {path}")))?;
        writeln!(index, "/// The slot of `data/{path}`.").map_err(fmt)?;
        writeln!(index, "pub(crate) const {name}: usize = {slot};").map_err(fmt)?;
    }
    writeln!(index, "/// The end offset of each text within its group.").map_err(fmt)?;
    writeln!(index, "static SLOTS: [u32; COUNT] = [\n{slots}];").map_err(fmt)?;
    writeln!(
        index,
        "/// The compressed start and end of each group, its uncompressed length, and its exclusive end slot."
    )
    .map_err(fmt)?;
    writeln!(
        index,
        "static GROUPS: &[(u32, u32, u32, u16)] = &[\n{groups}];"
    )
    .map_err(fmt)?;
    Ok(index)
}

fn main() -> io::Result<()> {
    let manifest = env::var_os("CARGO_MANIFEST_DIR")
        .ok_or_else(|| io::Error::other("CARGO_MANIFEST_DIR is missing"))?;
    let data = PathBuf::from(manifest).join("data");
    println!("cargo:rerun-if-changed=data");
    let public = public_templates(&data)?;
    let aliases = fs::read_to_string(data.join("babel_aliases.tsv"))?;
    let keys = aliases
        .lines()
        .skip(1)
        .filter_map(|row| row.split_once('\t').map(|(key, _)| key));
    if !keys.is_sorted() {
        return Err(io::Error::other("Babel aliases are out of order"));
    }
    let (texts, text_slots) = pack_texts(&data, &public)?;
    let (blob, groups, slots) = compress(&texts)?;
    let index = write_index(texts.len(), &text_slots, &groups, &slots)?;
    let out = PathBuf::from(
        env::var_os("OUT_DIR").ok_or_else(|| io::Error::other("OUT_DIR is missing"))?,
    );
    compress_binaries(&data, &out)?;
    pack_cold_tables(&data, &out)?;
    pack_csl_terms(&data, &out)?;
    fs::write(out.join("data.lzma"), &blob)?;
    fs::write(out.join("data-index.rs"), index)
}

fn pack_csl_terms(data: &std::path::Path, out: &std::path::Path) -> io::Result<()> {
    use std::collections::BTreeMap;
    let path = data.join("csl/terms.tsv");
    println!("cargo:rerun-if-changed=data/csl/terms.tsv");
    let raw = fs::read_to_string(&path)?.replace("\r\n", "\n");
    let mut by_tag: BTreeMap<String, Vec<[String; 7]>> = BTreeMap::new();
    let mut name_set = std::collections::BTreeSet::new();
    for line in raw.lines().skip(1) {
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() != 9 {
            return Err(io::Error::other(format!("csl/terms.tsv: bad row {line:?}")));
        }
        if !matches!(cols[8], "linguistic" | "style-manual" | "observed") {
            return Err(io::Error::other(format!(
                "csl/terms.tsv: bad source {}",
                cols[8]
            )));
        }
        name_set.insert(cols[1].to_string());
        by_tag.entry(cols[0].to_string()).or_default().push([
            cols[1].to_string(),
            cols[2].to_string(),
            cols[3].to_string(),
            cols[4].to_string(),
            cols[5].to_string(),
            cols[6].to_string(),
            cols[7].to_string(),
        ]);
    }
    let names: Vec<String> = name_set.into_iter().collect();
    if names.len() > 255 {
        return Err(io::Error::other("csl/terms.tsv: too many term names"));
    }
    let mut buf = Vec::new();
    for (i, tag) in by_tag.keys().enumerate() {
        if i > 0 {
            buf.push(b'\n');
        }
        buf.extend_from_slice(tag.as_bytes());
    }
    buf.push(0);
    for (i, name) in names.iter().enumerate() {
        if i > 0 {
            buf.push(b'\n');
        }
        buf.extend_from_slice(name.as_bytes());
    }
    buf.push(0);
    let mut col_name = Vec::new();
    let mut col_fm = Vec::new();
    let mut col_gm = Vec::new();
    let mut col_single = Vec::new();
    let mut col_mult = Vec::new();
    for rows in by_tag.values() {
        let count = u16::try_from(rows.len()).map_err(io::Error::other)?;
        buf.extend_from_slice(&count.to_le_bytes());
        for [name, form, single, multiple, gender, gender_form, matching] in rows {
            let nidx = names
                .binary_search(name)
                .map_err(|_| io::Error::other("missing name"))?;
            col_name.push(nidx as u8);
            let f: u8 = match form.as_str() {
                "long" => 0,
                "short" => 1,
                "verb" => 2,
                "verb-short" => 3,
                "symbol" => 4,
                other => return Err(io::Error::other(format!("bad form {other}"))),
            };
            let mm: u8 = if multiple.is_empty() {
                0
            } else if multiple == single {
                1
            } else {
                2
            };
            col_fm.push(f | (mm << 3));
            let enc_g = |s: &str| -> io::Result<u8> {
                match s {
                    "" => Ok(0),
                    "masculine" => Ok(1),
                    "feminine" => Ok(2),
                    other => Err(io::Error::other(format!("bad gender {other}"))),
                }
            };
            let m: u8 = match matching.as_str() {
                "" => 0,
                "last-digit" => 1,
                "last-two-digits" => 2,
                "whole-number" => 3,
                other => return Err(io::Error::other(format!("bad match {other}"))),
            };
            col_gm.push(enc_g(gender)? | (enc_g(gender_form)? << 2) | (m << 4));
            let sb = single.as_bytes();
            col_single.extend_from_slice(sb);
            col_single.push(0);
            if mm == 2 {
                let mb = multiple.as_bytes();
                let mut lcp = 0usize;
                let lim = sb.len().min(mb.len()).min(255);
                while lcp < lim && sb[lcp] == mb[lcp] {
                    lcp += 1;
                }
                // Ensure UTF-8 boundary for clean slicing in decoder
                while lcp > 0 && !single.is_char_boundary(lcp) {
                    lcp -= 1;
                }
                col_mult.push(lcp as u8);
                col_mult.extend_from_slice(&mb[lcp..]);
                col_mult.push(0);
            }
        }
    }
    buf.extend_from_slice(&col_name);
    buf.extend_from_slice(&col_fm);
    buf.extend_from_slice(&col_gm);
    buf.extend_from_slice(&col_single);
    buf.extend_from_slice(&col_mult);
    fs::write(
        out.join("csl-terms.lzma"),
        weavon_buildutil::lzma_compress(&buf)?,
    )
}

fn pack_cold_tables(data: &std::path::Path, out: &std::path::Path) -> io::Result<()> {
    let dir = data.join("cold");
    println!("cargo:rerun-if-changed=data/cold");
    let mut names: Vec<String> = Vec::new();
    for entry in fs::read_dir(&dir)? {
        let entry = entry?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| io::Error::other("non-UTF-8 cold table file name"))?;
        if !name.starts_with('.') && name.ends_with(".txt") {
            println!("cargo:rerun-if-changed=data/cold/{name}");
            names.push(name);
        }
    }
    names.sort_by(|a, b| {
        let group = |s: &str| -> u8 {
            if s.starts_with("odt_")
                || s.starts_with("docx_")
                || s.starts_with("pptx_")
                || s.starts_with("epub_")
            {
                0
            } else if s.starts_with("cli_") || s.starts_with("srv_") {
                1
            } else {
                2
            }
        };
        (group(a), a).cmp(&(group(b), b))
    });
    let mut raw = Vec::new();
    let mut index = String::new();
    let mut slots = String::from("    0,\n");
    for (id, name) in names.iter().enumerate() {
        let stem = name.strip_suffix(".txt").unwrap_or(name);
        let const_name = stem.to_ascii_uppercase();
        let text = fs::read_to_string(dir.join(name))?.replace("\r\n", "\n");
        raw.extend_from_slice(text.as_bytes());
        let end = raw.len();
        writeln!(index, "pub const {const_name}: usize = {id};").map_err(io::Error::other)?;
        writeln!(slots, "    {end},").map_err(io::Error::other)?;
    }
    writeln!(index, "const UNCOMPRESSED_LEN: usize = {};", raw.len()).map_err(io::Error::other)?;
    writeln!(index, "static SLOTS: &[u32] = &[\n{slots}];").map_err(io::Error::other)?;
    let compressed = weavon_buildutil::lzma_compress(&raw)?;
    fs::write(out.join("cold-tables.lzma"), &compressed)?;
    fs::write(out.join("cold-tables.rs"), &index)?;
    Ok(())
}
