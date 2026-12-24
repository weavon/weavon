//! Comprehensive CJK (Chinese, Japanese, Korean) layout, typography, portrait
//! merged-column table, Latin byte-invariance, and bounded-time tests for the
//! embedded PDF engine.

#![cfg(test)]

use std::collections::BTreeMap;
use std::io::Read as _;
use std::path::Path;
use std::time::Instant;

use flate2::read::ZlibDecoder;
use weavon_ast::{
    Alignment, Attr, Block, Caption, Cell, ColSpec, ColWidth, Format, Inline, MathType, Meta,
    MetaValue, Pandoc, Row, Table, TableBody, TableFoot, TableHead,
};
use weavon_core::{CompatMode, Context, NativeHost, PureHost, ReaderOptions};
use weavon_font::{LineBreakStrictness, is_no_line_end, is_no_line_start};
use weavon_pdf::{
    ComplianceStandard, EmbeddedPdfOptions, check_pdf_compliance, read_pdf, write_embedded_pdf,
};

#[path = "shared/glyph_strings.rs"]
mod glyph_strings;
use glyph_strings::with_hex_codes;

// ---------------------------------------------------------------------------
// Synthetic TrueType CJK test font generator (deterministic, runs on all OSes)
// ---------------------------------------------------------------------------

fn is_open_punct(c: char) -> bool {
    matches!(
        c,
        '（' | '［'
            | '｛'
            | '｟'
            | '「'
            | '『'
            | '【'
            | '〔'
            | '〖'
            | '〘'
            | '〚'
            | '〈'
            | '《'
            | '〝'
            | '“'
            | '‘'
    )
}

fn is_close_or_stop_punct(c: char) -> bool {
    matches!(
        c,
        '）' | '］'
            | '｝'
            | '｠'
            | '」'
            | '』'
            | '】'
            | '〕'
            | '〗'
            | '〙'
            | '〛'
            | '〉'
            | '》'
            | '〟'
            | '〞'
            | '”'
            | '’'
            | '。'
            | '．'
            | '，'
            | '、'
            | '：'
            | '；'
            | '！'
            | '？'
    )
}

fn is_tc_centered_punct(c: char) -> bool {
    matches!(c, '。' | '，' | '、' | '：' | '；')
}

fn is_middle_dot(c: char) -> bool {
    matches!(c, '・' | '·' | '‧')
}

/// Builds a valid, subsettable TrueType font covering every non-ASCII character
/// in `chars` with realistic 1000-UPEM fullwidth `hmtx`/`glyf` bounding boxes:
/// - Opening fullwidth brackets: ink in right half `[500..920]`
/// - Closing/stop/comma marks: ink in left half `[60..460]` (or centered
///   `[360..640]` when `centered_tc` is `true`)
/// - Middle dots: centered `[380..620]`
/// - Ideographs, kana, Hangul: full square `[50..950]`
fn build_synthetic_cjk_ttf(chars: &str, centered_tc: bool) -> Vec<u8> {
    let ps_name = if centered_tc {
        "SyntheticCJKTC"
    } else {
        "SyntheticCJK"
    };
    build_synthetic_named_ttf(chars, ps_name, centered_tc, 400, None, false)
}

/// Builds a valid, subsettable TrueType font with configurable PostScript name,
/// `OS/2` weight class, optional serif/sans `sFamilyClass` + `PANOSE`, and
/// optional ASCII coverage (for synthetic Latin body fonts).
fn build_synthetic_named_ttf(
    chars: &str,
    ps_name: &str,
    centered_tc: bool,
    weight: u16,
    serif: Option<bool>,
    include_ascii: bool,
) -> Vec<u8> {
    let mut uniq: Vec<char> = chars
        .chars()
        .filter(|c| include_ascii || !c.is_ascii())
        .collect();
    if include_ascii {
        for b in 32u8..=126 {
            uniq.push(char::from(b));
        }
    }
    uniq.sort_unstable();
    uniq.dedup();
    let n = u16::try_from(1 + uniq.len()).unwrap_or(1);

    let make_rect = |x0: i16, y0: i16, x1: i16, y1: i16| -> Vec<u8> {
        let pts = [(x0, y0), (x0, y1), (x1, y1), (x1, y0)];
        let mut g = Vec::new();
        g.extend(1i16.to_be_bytes());
        for v in [x0, y0, x1, y1] {
            g.extend(v.to_be_bytes());
        }
        g.extend(3u16.to_be_bytes());
        g.extend(0u16.to_be_bytes());
        g.extend([1u8; 4]);
        let mut px = 0i16;
        for &(x, _) in &pts {
            g.extend((x - px).to_be_bytes());
            px = x;
        }
        let mut py = 0i16;
        for &(_, y) in &pts {
            g.extend((y - py).to_be_bytes());
            py = y;
        }
        g
    };

    let mut glyf = Vec::new();
    let mut loca = Vec::new();
    let mut hmtx = Vec::new();
    let mut push_glyph = |adv: u16, x0: i16, y0: i16, x1: i16, y1: i16| {
        loca.extend(u32::try_from(glyf.len()).unwrap_or(0).to_be_bytes());
        glyf.extend(make_rect(x0, y0, x1, y1));
        while !glyf.len().is_multiple_of(4) {
            glyf.push(0);
        }
        hmtx.extend(adv.to_be_bytes());
        hmtx.extend(x0.to_be_bytes());
    };
    push_glyph(500, 50, 0, 450, 700); // GID 0: .notdef
    for &c in &uniq {
        if c.is_ascii() {
            let adv = if c == ' ' { 278 } else { 556 };
            push_glyph(adv, 40, 0, (adv as i16) - 40, 700);
            continue;
        }
        let (x0, x1) = if is_open_punct(c) {
            (500, 920)
        } else if centered_tc && is_tc_centered_punct(c) {
            (360, 640)
        } else if is_close_or_stop_punct(c) {
            (60, 460)
        } else if is_middle_dot(c) {
            (380, 620)
        } else {
            (50, 950)
        };
        push_glyph(1000, x0, 0, x1, 800);
    }
    loca.extend(u32::try_from(glyf.len()).unwrap_or(0).to_be_bytes());

    let mut sub = Vec::new();
    sub.extend(12u16.to_be_bytes());
    sub.extend(0u16.to_be_bytes());
    let sub_len = u32::try_from(16 + uniq.len() * 12).unwrap_or(16);
    sub.extend(sub_len.to_be_bytes());
    sub.extend(0u32.to_be_bytes());
    sub.extend(u32::try_from(uniq.len()).unwrap_or(0).to_be_bytes());
    for (i, &c) in uniq.iter().enumerate() {
        let cp = u32::from(c);
        sub.extend(cp.to_be_bytes());
        sub.extend(cp.to_be_bytes());
        sub.extend(u32::try_from(i + 1).unwrap_or(1).to_be_bytes());
    }
    let mut cmap = Vec::new();
    for v in [0u16, 1, 3, 10] {
        cmap.extend(v.to_be_bytes());
    }
    cmap.extend(12u32.to_be_bytes());
    cmap.extend(sub);

    let mut head = vec![0u8; 54];
    head[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    head[12..16].copy_from_slice(&0x5F0F_3CF5u32.to_be_bytes());
    head[18..20].copy_from_slice(&1000u16.to_be_bytes());
    head[36..38].copy_from_slice(&0i16.to_be_bytes());
    head[38..40].copy_from_slice(&(-120i16).to_be_bytes());
    head[40..42].copy_from_slice(&1000i16.to_be_bytes());
    head[42..44].copy_from_slice(&880i16.to_be_bytes());
    head[50..52].copy_from_slice(&1u16.to_be_bytes());

    let mut hhea = vec![0u8; 36];
    hhea[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    hhea[4..6].copy_from_slice(&880i16.to_be_bytes());
    hhea[6..8].copy_from_slice(&(-120i16).to_be_bytes());
    hhea[34..36].copy_from_slice(&n.to_be_bytes());

    let mut maxp = vec![0u8; 32];
    maxp[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    maxp[4..6].copy_from_slice(&n.to_be_bytes());

    let mut os2 = vec![0u8; 96];
    os2[0..2].copy_from_slice(&4u16.to_be_bytes());
    os2[4..6].copy_from_slice(&weight.to_be_bytes());
    os2[6..8].copy_from_slice(&5u16.to_be_bytes()); // normal width
    if let Some(is_serif) = serif {
        let sfc: u16 = if is_serif { 0x0403 } else { 0x0801 };
        os2[30..32].copy_from_slice(&sfc.to_be_bytes());
        os2[32] = 2;
        os2[33] = if is_serif { 4 } else { 11 };
    }
    os2[68..70].copy_from_slice(&880i16.to_be_bytes());
    os2[70..72].copy_from_slice(&(-120i16).to_be_bytes());
    os2[74..76].copy_from_slice(&880u16.to_be_bytes());
    os2[76..78].copy_from_slice(&120u16.to_be_bytes());

    let mut post = vec![0u8; 32];
    post[0..4].copy_from_slice(&0x0003_0000u32.to_be_bytes());

    // Minimal valid `name` table (family + PostScript name for PDF/A compliance).
    let utf16_name: Vec<u8> = ps_name
        .encode_utf16()
        .flat_map(|u| u.to_be_bytes())
        .collect();
    let mut name_tbl = Vec::new();
    let rec_count = 3u16; // nameIDs 1, 4, 6
    let str_offset = 6 + rec_count * 12;
    for v in [0u16, rec_count, str_offset] {
        name_tbl.extend(v.to_be_bytes());
    }
    let name_len = u16::try_from(utf16_name.len()).unwrap_or(0);
    for id in [1u16, 4, 6] {
        for v in [3u16, 1, 0x0409, id, name_len, 0] {
            name_tbl.extend(v.to_be_bytes());
        }
    }
    name_tbl.extend(utf16_name);

    let mut tables: Vec<([u8; 4], Vec<u8>)> = vec![
        (*b"OS/2", os2),
        (*b"cmap", cmap),
        (*b"glyf", glyf),
        (*b"head", head),
        (*b"hhea", hhea),
        (*b"hmtx", hmtx),
        (*b"loca", loca),
        (*b"maxp", maxp),
        (*b"name", name_tbl),
        (*b"post", post),
    ];
    tables.sort_by_key(|(tag, _)| *tag);
    let num_tables = u16::try_from(tables.len()).unwrap_or(0);
    let mut out = Vec::new();
    out.extend(0x0001_0000u32.to_be_bytes());
    out.extend(num_tables.to_be_bytes());
    out.extend(128u16.to_be_bytes());
    out.extend(3u16.to_be_bytes());
    out.extend((num_tables * 16).saturating_sub(128).to_be_bytes());
    let mut offset = 12usize + tables.len() * 16;
    let mut body = Vec::new();
    for (tag, data) in tables {
        let len = u32::try_from(data.len()).unwrap_or(0);
        let mut sum = 0u32;
        for chunk in data.chunks(4) {
            let mut b = [0u8; 4];
            b[..chunk.len()].copy_from_slice(chunk);
            sum = sum.wrapping_add(u32::from_be_bytes(b));
        }
        out.extend(tag);
        out.extend(sum.to_be_bytes());
        out.extend(u32::try_from(offset).unwrap_or(0).to_be_bytes());
        out.extend(len.to_be_bytes());
        body.extend(&data);
        while !body.len().is_multiple_of(4) {
            body.push(0);
        }
        offset = 12 + usize::from(num_tables) * 16 + body.len();
    }
    out.extend(body);
    out
}

// ---------------------------------------------------------------------------
// Real PDF content-stream geometry inspector (glyph positions, widths, grids)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct PlacedGlyph {
    text: String,
    x: f64,
    y: f64,
    width_pt: f64,
    font_size: f64,
    tz: f64,
    base_font: String,
}

#[derive(Clone, Debug)]
struct VisualLine {
    y: f64,
    glyphs: Vec<PlacedGlyph>,
}

impl VisualLine {
    fn text(&self) -> String {
        self.glyphs.iter().map(|g| g.text.as_str()).collect()
    }

    fn left_x(&self) -> f64 {
        self.glyphs
            .iter()
            .map(|g| g.x)
            .fold(f64::INFINITY, f64::min)
    }
}

#[derive(Clone, Debug)]
struct GridRect {
    x: f64,
    w: f64,
}

#[derive(Default)]
struct FontMetricsMap {
    to_unicode: BTreeMap<u16, String>,
    widths_1000: BTreeMap<u16, f64>,
    default_width_1000: f64,
    base_font: String,
}

fn inflate_pdf_objects(pdf: &[u8]) -> BTreeMap<usize, String> {
    let mut objects = BTreeMap::new();
    let mut pos = 0usize;
    while pos < pdf.len() {
        let Some(obj_rel) = find_bytes(&pdf[pos..], b" 0 obj\n") else {
            break;
        };
        let obj_tag_pos = pos + obj_rel;
        let mut id_start = obj_tag_pos;
        while id_start > pos && pdf[id_start - 1].is_ascii_digit() {
            id_start -= 1;
        }
        let id = std::str::from_utf8(&pdf[id_start..obj_tag_pos])
            .ok()
            .and_then(|s| s.parse::<usize>().ok());
        let body_start = obj_tag_pos + 7;
        let Some(end_rel) = find_bytes(&pdf[body_start..], b"\nendobj\n") else {
            break;
        };
        let body_end = body_start + end_rel;
        let body = &pdf[body_start..body_end];
        if let Some(id) = id {
            let decoded = if let Some(stream_rel) = find_bytes(body, b"stream\n")
                && let Some(endstream_rel) = find_bytes(body, b"\nendstream")
                && endstream_rel >= stream_rel + 7
            {
                let dict = &body[..stream_rel];
                let raw = &body[stream_rel + 7..endstream_rel];
                if find_bytes(dict, b"/FlateDecode").is_some()
                    && find_bytes(dict, b"/Subtype /Image").is_none()
                    && find_bytes(dict, b"/FontFile").is_none()
                    && find_bytes(dict, b"/Length1").is_none()
                {
                    let mut out = Vec::new();
                    let mut dec = ZlibDecoder::new(raw);
                    if dec.read_to_end(&mut out).is_ok() {
                        let out = with_hex_codes(out);
                        format!(
                            "{}stream\n{}\nendstream",
                            String::from_utf8_lossy(dict),
                            String::from_utf8_lossy(&out)
                        )
                    } else {
                        String::from_utf8_lossy(body).into_owned()
                    }
                } else {
                    String::from_utf8_lossy(body).into_owned()
                }
            } else {
                String::from_utf8_lossy(body).into_owned()
            };
            objects.insert(id, decoded);
        }
        pos = body_end + 8;
    }
    objects
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn parse_cid_widths(cid_dict: &str) -> (BTreeMap<u16, f64>, f64) {
    let mut map = BTreeMap::new();
    let default_w = cid_dict
        .find("/DW ")
        .and_then(|at| cid_dict[at + 4..].split_whitespace().next())
        .and_then(|t| t.parse::<f64>().ok())
        .unwrap_or(1000.0);
    let Some(w_start) = cid_dict.find("/W [") else {
        return (map, default_w);
    };
    let rest = &cid_dict[w_start + 4..];
    // Find matching closing `]` of outer `/W [ ... ]`.
    let mut depth = 1usize;
    let mut end_idx = rest.len();
    for (i, b) in rest.bytes().enumerate() {
        match b {
            b'[' => depth += 1,
            b']' => {
                depth -= 1;
                if depth == 0 {
                    end_idx = i;
                    break;
                }
            }
            _ => {}
        }
    }
    let inner = &rest[..end_idx];
    let bytes = inner.as_bytes();
    let mut i = 0usize;
    let skip_ws = |idx: &mut usize| {
        while *idx < bytes.len() && bytes[*idx].is_ascii_whitespace() {
            *idx += 1;
        }
    };
    let read_tok = |idx: &mut usize| -> Option<&str> {
        skip_ws(idx);
        let s = *idx;
        while *idx < bytes.len()
            && !bytes[*idx].is_ascii_whitespace()
            && bytes[*idx] != b'['
            && bytes[*idx] != b']'
        {
            *idx += 1;
        }
        if *idx > s {
            std::str::from_utf8(&bytes[s..*idx]).ok()
        } else {
            None
        }
    };
    while i < bytes.len() {
        skip_ws(&mut i);
        let Some(first_tok) = read_tok(&mut i) else {
            break;
        };
        let Ok(first_cid) = first_tok.parse::<u16>() else {
            break;
        };
        skip_ws(&mut i);
        if i < bytes.len() && bytes[i] == b'[' {
            i += 1;
            let mut cid = first_cid;
            while i < bytes.len() {
                skip_ws(&mut i);
                if i < bytes.len() && bytes[i] == b']' {
                    i += 1;
                    break;
                }
                let Some(w_tok) = read_tok(&mut i) else {
                    break;
                };
                if let Ok(w) = w_tok.parse::<f64>() {
                    map.insert(cid, w);
                }
                cid = cid.saturating_add(1);
            }
        } else if let Some(last_tok) = read_tok(&mut i)
            && let Some(w_tok) = read_tok(&mut i)
            && let (Ok(last_cid), Ok(w)) = (last_tok.parse::<u16>(), w_tok.parse::<f64>())
        {
            for cid in first_cid..=last_cid {
                map.insert(cid, w);
            }
        }
    }
    (map, default_w)
}

fn parse_tounicode_cmap(cmap: &str) -> BTreeMap<u16, String> {
    let mut map = BTreeMap::new();
    for line in cmap.lines() {
        let parts: Vec<&str> = line
            .split(['<', '>'])
            .filter(|p| !p.trim().is_empty())
            .collect();
        if let [glyph, unicode] = parts[..]
            && glyph.len() == 4
            && let Ok(gid) = u16::from_str_radix(glyph, 16)
        {
            let units: Vec<u16> = unicode
                .as_bytes()
                .chunks(4)
                .filter_map(|chunk| u16::from_str_radix(std::str::from_utf8(chunk).ok()?, 16).ok())
                .collect();
            map.insert(gid, String::from_utf16_lossy(&units));
        }
    }
    map
}

fn build_font_maps(objects: &BTreeMap<usize, String>) -> BTreeMap<String, FontMetricsMap> {
    let mut out = BTreeMap::new();
    for body in objects.values() {
        let Some(font_pos) = body.find("/Font <<") else {
            continue;
        };
        let rest = &body[font_pos + 8..];
        let end = rest.find(">>").unwrap_or(rest.len());
        let toks: Vec<&str> = rest[..end].split_whitespace().collect();
        for chunk in toks.chunks(4) {
            let [name, id_str, _, _] = chunk else {
                continue;
            };
            let Ok(font_obj_id) = id_str.parse::<usize>() else {
                continue;
            };
            let Some(font_dict) = objects.get(&font_obj_id) else {
                continue;
            };
            let mut fm = FontMetricsMap {
                default_width_1000: 1000.0,
                ..FontMetricsMap::default()
            };
            if let Some(at) = font_dict.find("/BaseFont /")
                && let Some(bf) = font_dict[at + 11..]
                    .split(|c: char| c.is_ascii_whitespace() || c == '/' || c == '>')
                    .next()
            {
                fm.base_font = bf.to_owned();
            }
            if let Some(at) = font_dict.find("/ToUnicode ")
                && let Some(cid_str) = font_dict[at + 11..].split_whitespace().next()
                && let Ok(cmap_id) = cid_str.parse::<usize>()
                && let Some(cmap_body) = objects.get(&cmap_id)
            {
                fm.to_unicode = parse_tounicode_cmap(cmap_body);
            }
            if let Some(at) = font_dict.find("/DescendantFonts [")
                && let Some(desc_str) = font_dict[at + 18..].split_whitespace().next()
                && let Ok(desc_id) = desc_str.parse::<usize>()
                && let Some(desc_body) = objects.get(&desc_id)
            {
                let (w, dw) = parse_cid_widths(desc_body);
                fm.widths_1000 = w;
                fm.default_width_1000 = dw;
            }
            out.insert((*name).to_owned(), fm);
        }
    }
    out
}

fn page_content_streams(objects: &BTreeMap<usize, String>) -> Vec<String> {
    let mut streams = Vec::new();
    for body in objects.values() {
        if !body.contains("/Type /Page ") && !body.contains("/Type /Page\n") {
            continue;
        }
        if let Some(at) = body.find("/Contents ")
            && let Some(cid_str) = body[at + 10..].split_whitespace().next()
            && let Ok(cid) = cid_str.parse::<usize>()
            && let Some(stream_obj) = objects.get(&cid)
            && let Some(s) = stream_obj.find("stream\n")
            && let Some(e) = stream_obj.rfind("\nendstream")
            && e >= s + 7
        {
            streams.push(stream_obj[s + 7..e].to_owned());
        }
    }
    streams
}

/// Parses every placed glyph and stroked grid rectangle on one page stream.
fn inspect_page_stream(
    stream: &str,
    fonts: &BTreeMap<String, FontMetricsMap>,
) -> (Vec<PlacedGlyph>, Vec<GridRect>) {
    let mut glyphs = Vec::new();
    let mut rects = Vec::new();

    let mut in_text = false;
    let mut in_artifact = false;
    let mut artifact_depth = 0usize;
    let mut cur_font = String::new();
    let mut cur_size = 10.0f64;
    let mut cur_tz = 100.0f64;
    let mut cur_tc = 0.0f64;
    let mut cur_x = 0.0f64;
    let mut cur_y = 0.0f64;

    for raw_line in stream.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with("/Artifact") && (line.contains("BMC") || line.contains("BDC")) {
            in_artifact = true;
            artifact_depth += 1;
        } else if line.contains("BMC") || line.contains("BDC") {
            if in_artifact {
                artifact_depth += 1;
            }
        } else if line == "EMC" && in_artifact {
            artifact_depth = artifact_depth.saturating_sub(1);
            if artifact_depth == 0 {
                in_artifact = false;
            }
        }

        // Capture stroked rectangles: `x y w h re S`
        if line.ends_with(" re S") {
            let nums: Vec<f64> = line
                .split_whitespace()
                .filter_map(|t| t.parse::<f64>().ok())
                .collect();
            if nums.len() >= 4 {
                let n = nums.len();
                rects.push(GridRect {
                    x: nums[n - 4],
                    w: nums[n - 2],
                });
            }
        }

        // Parse text blocks (skip headers/footers marked `/Artifact`).
        if in_artifact {
            continue;
        }

        // Tokenize line preserving `[...]` arrays and `<...>` hex strings.
        let mut rest = line;
        while !rest.is_empty() {
            rest = rest.trim_start();
            if !in_text {
                if let Some(bt_pos) = rest.find("BT")
                    && (bt_pos == 0 || rest.as_bytes()[bt_pos - 1].is_ascii_whitespace())
                    && rest
                        .as_bytes()
                        .get(bt_pos + 2)
                        .is_none_or(u8::is_ascii_whitespace)
                {
                    in_text = true;
                    cur_x = 0.0;
                    cur_y = 0.0;
                    cur_tz = 100.0;
                    cur_tc = 0.0;
                    rest = &rest[bt_pos + 2..];
                    continue;
                }
                break;
            }
            if rest.starts_with("ET") && rest.as_bytes().get(2).is_none_or(u8::is_ascii_whitespace)
            {
                in_text = false;
                rest = &rest[2..];
                continue;
            }

            // Skip inline `/Span << ... >> BDC` marked-content wrappers (such as
            // discretionary hyphen `/ActualText <FEFF00AD>`) before reading Tf/Tj.
            if rest.starts_with("/Span")
                && let Some(bdc) = rest.find(" BDC")
            {
                rest = &rest[bdc + 4..];
                continue;
            }
            if rest.starts_with("EMC") && rest.as_bytes().get(3).is_none_or(u8::is_ascii_whitespace)
            {
                rest = &rest[3..];
                continue;
            }

            // Look for `/F... <size> Tf`
            if rest.starts_with("/F") {
                let toks: Vec<&str> = rest.split_whitespace().take(3).collect();
                if toks.len() == 3
                    && toks[2] == "Tf"
                    && let Ok(sz) = toks[1].parse::<f64>()
                {
                    cur_font = toks[0].to_owned();
                    cur_size = sz;
                    if let Some(p) = rest.find(" Tf") {
                        rest = &rest[p + 3..];
                        continue;
                    }
                }
            }

            // Look for `[ ... ] TJ`
            if rest.starts_with('[')
                && let Some(close) = rest.find("] TJ")
            {
                let inner = &rest[1..close];
                emit_tj_array(
                    inner,
                    &cur_font,
                    cur_size,
                    cur_tz,
                    cur_tc,
                    &mut cur_x,
                    cur_y,
                    fonts,
                    &mut glyphs,
                );
                rest = &rest[close + 4..];
                continue;
            }

            // Look for `<hex> Tj`
            if rest.starts_with('<')
                && let Some(close) = rest.find("> Tj")
            {
                let hex = &rest[1..close];
                emit_hex_run(
                    hex,
                    &cur_font,
                    cur_size,
                    cur_tz,
                    cur_tc,
                    &mut cur_x,
                    cur_y,
                    fonts,
                    &mut glyphs,
                );
                rest = &rest[close + 4..];
                continue;
            }

            // Parse numeric prefix operators: `Tz`, `Td`, `Tm`, `rg`, `Tr`
            let mut toks = rest.split_whitespace();
            let Some(t0) = toks.next() else { break };
            if let Ok(v0) = t0.parse::<f64>() {
                let t1 = toks.next();
                if t1 == Some("Tz") {
                    cur_tz = v0;
                    if let Some(p) = rest.find(" Tz") {
                        rest = &rest[p + 3..];
                        continue;
                    }
                }
                if t1 == Some("Tc") {
                    cur_tc = v0;
                    if let Some(p) = rest.find(" Tc") {
                        rest = &rest[p + 3..];
                        continue;
                    }
                }
                if let Some(t1_s) = t1
                    && let Ok(v1) = t1_s.parse::<f64>()
                {
                    let t2 = toks.next();
                    if t2 == Some("Td") {
                        cur_x += v0;
                        cur_y += v1;
                        if let Some(p) = rest.find(" Td") {
                            rest = &rest[p + 3..];
                            continue;
                        }
                    }
                    if let Some(t2_s) = t2
                        && let Some(t3_s) = toks.next()
                        && let Some(t4_s) = toks.next()
                        && let Some(t5_s) = toks.next()
                        && toks.next() == Some("Tm")
                        && let (Ok(tx), Ok(ty)) = (t4_s.parse::<f64>(), t5_s.parse::<f64>())
                    {
                        let _ = (t2_s, t3_s);
                        cur_x = tx;
                        cur_y = ty;
                        if let Some(p) = rest.find(" Tm") {
                            rest = &rest[p + 3..];
                            continue;
                        }
                    }
                }
            }
            // Advance past one token.
            rest = rest.get(t0.len()..).unwrap_or("");
        }
    }

    (glyphs, rects)
}

#[expect(
    clippy::too_many_arguments,
    reason = "PDF TJ array decoder updates text cursor and records placed glyphs"
)]
fn emit_tj_array(
    inner: &str,
    font_name: &str,
    font_size: f64,
    tz: f64,
    tc: f64,
    cur_x: &mut f64,
    cur_y: f64,
    fonts: &BTreeMap<String, FontMetricsMap>,
    out: &mut Vec<PlacedGlyph>,
) {
    let bytes = inner.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        if bytes[i] == b'<' {
            let start = i + 1;
            while i < bytes.len() && bytes[i] != b'>' {
                i += 1;
            }
            let hex = &inner[start..i];
            emit_hex_run(hex, font_name, font_size, tz, tc, cur_x, cur_y, fonts, out);
            if i < bytes.len() {
                i += 1;
            }
        } else {
            let start = i;
            while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'<' {
                i += 1;
            }
            if let Ok(adj) = inner[start..i].parse::<f64>() {
                // PDF spec §9.4.4: TJ adjustment shifts left by adj / 1000 * font_size * tz/100.
                *cur_x -= (adj / 1000.0) * font_size * (tz / 100.0);
            }
        }
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "PDF hex glyph run decoder updates text cursor and records placed glyphs"
)]
fn emit_hex_run(
    hex: &str,
    font_name: &str,
    font_size: f64,
    tz: f64,
    tc: f64,
    cur_x: &mut f64,
    cur_y: f64,
    fonts: &BTreeMap<String, FontMetricsMap>,
    out: &mut Vec<PlacedGlyph>,
) {
    let fm = fonts.get(font_name);
    for chunk in hex.as_bytes().chunks(4) {
        if chunk.len() < 4 {
            break;
        }
        let Ok(hex_str) = std::str::from_utf8(chunk) else {
            continue;
        };
        let Ok(gid) = u16::from_str_radix(hex_str, 16) else {
            continue;
        };
        let w_1000 = fm
            .and_then(|m| m.widths_1000.get(&gid).copied())
            .unwrap_or_else(|| fm.map_or(1000.0, |m| m.default_width_1000));
        let adv = (w_1000 / 1000.0) * font_size * (tz / 100.0);
        let text = fm
            .and_then(|m| m.to_unicode.get(&gid).cloned())
            .unwrap_or_default();
        if !text.is_empty() {
            let base_font = fm.map(|m| m.base_font.clone()).unwrap_or_default();
            out.push(PlacedGlyph {
                text,
                x: *cur_x,
                y: cur_y,
                width_pt: adv,
                font_size,
                tz,
                base_font,
            });
        }
        *cur_x += adv + tc * (tz / 100.0);
    }
}

fn group_visual_lines(glyphs: &[PlacedGlyph]) -> Vec<VisualLine> {
    let mut lines: Vec<VisualLine> = Vec::new();
    for g in glyphs {
        if let Some(line) = lines.iter_mut().find(|l| (l.y - g.y).abs() < 0.8) {
            line.glyphs.push(g.clone());
        } else {
            lines.push(VisualLine {
                y: g.y,
                glyphs: vec![g.clone()],
            });
        }
    }
    lines.sort_by(|a, b| b.y.total_cmp(&a.y));
    for line in &mut lines {
        line.glyphs.sort_by(|a, b| a.x.total_cmp(&b.x));
    }
    lines
}

fn inspect_pdf_pages(pdf: &[u8]) -> Vec<(Vec<VisualLine>, Vec<GridRect>)> {
    let objects = inflate_pdf_objects(pdf);
    let fonts = build_font_maps(&objects);
    let streams = page_content_streams(&objects);
    streams
        .iter()
        .map(|s| {
            let (glyphs, rects) = inspect_page_stream(s, &fonts);
            (group_visual_lines(&glyphs), rects)
        })
        .collect()
}

// ---------------------------------------------------------------------------
// AST construction helpers
// ---------------------------------------------------------------------------

fn words(s: &str) -> Vec<Inline> {
    let mut out = Vec::new();
    for (i, w) in s.split(' ').enumerate() {
        if i > 0 {
            out.push(Inline::Space);
        }
        if !w.is_empty() {
            out.push(Inline::Str(w.into()));
        }
    }
    out
}

fn html_inline(raw: &str) -> Inline {
    Inline::RawInline(Box::new((Format("html".into()), raw.into())))
}

fn render_with_synth_font(
    doc: &Pandoc,
    corpus: &str,
    centered_tc: bool,
    extra_css: Option<&str>,
) -> (Vec<u8>, Context) {
    let mut host = PureHost::default();
    host.files.insert(
        "/fonts/synth_cjk.ttf".into(),
        build_synthetic_cjk_ttf(corpus, centered_tc),
    );
    let mut d = doc.clone();
    d.meta.0.insert(
        "CJKmainfont".into(),
        MetaValue::MetaString("/fonts/synth_cjk.ttf".into()),
    );
    let mut ctx = Context::new(Box::new(host)).with_compat(CompatMode::Native);
    ctx.set_source_date_epoch(Some(1_700_000_000));
    let opts = EmbeddedPdfOptions {
        font_size_pt: 10.0,
        margin_pt: 72.0,
        css: extra_css.map(str::to_owned),
        ..EmbeddedPdfOptions::default()
    };
    let pdf = write_embedded_pdf(&d, &opts, &mut ctx).unwrap();
    (pdf, ctx)
}

fn find_system_font(candidates: &[&str]) -> Option<Vec<u8>> {
    candidates.iter().find_map(|path| std::fs::read(path).ok())
}

fn maybe_dump_pdf(name: &str, pdf: &[u8]) {
    let dir = std::env::var("WEAVON_CJK_DUMP_DIR").unwrap_or_default();
    if !dir.is_empty() {
        let p = Path::new(&dir);
        let _ = std::fs::create_dir_all(p);
        let _ = std::fs::write(p.join(name), pdf);
    }
}

fn assert_no_kinsoku_violations(pages: &[(Vec<VisualLine>, Vec<GridRect>)], doc_name: &str) {
    for (p_idx, (lines, _)) in pages.iter().enumerate() {
        for line in lines {
            let trimmed: String = line.text().trim().to_owned();
            if trimmed.chars().count() < 2 {
                continue;
            }
            if let Some(first) = trimmed.chars().next() {
                assert!(
                    !is_no_line_start(first, LineBreakStrictness::Normal),
                    "{doc_name} page {}: forbidden line-start character {first:?} on line {:?}",
                    p_idx + 1,
                    trimmed
                );
            }
            if let Some(last) = trimmed.chars().next_back() {
                assert!(
                    !is_no_line_end(last),
                    "{doc_name} page {}: forbidden line-end character {last:?} on line {:?}",
                    p_idx + 1,
                    trimmed
                );
            }
        }
    }
}

fn mk_cell(text: &str, col_span: i64, row_span: i64, align: Alignment) -> Cell {
    Cell {
        attr: Attr::default(),
        align,
        row_span,
        col_span,
        content: vec![Block::Plain(words(text))],
    }
}

fn classify_pdf_base_font_is_serif(base_font: &str) -> Option<bool> {
    // Strip optional 6-char subset prefix (`ABCDEF+FontName`).
    let name = base_font
        .split_once('+')
        .map_or(base_font, |(_, rest)| rest)
        .to_ascii_lowercase();
    if [
        "serif",
        "song",
        "ming",
        "mincho",
        "hiramin",
        "myungjo",
        "myeongjo",
        "batang",
        "times",
        "georgia",
        "garamond",
        "palatino",
        "baskerville",
        "charter",
        "cambria",
        "fangsong",
        "kai",
    ]
    .iter()
    .any(|tok| name.contains(tok))
    {
        return Some(true);
    }
    if [
        "sans",
        "hei",
        "gothic",
        "kaku",
        "maru",
        "pingfang",
        "yahei",
        "jhenghei",
        "meiryo",
        "gulim",
        "dotum",
        "malgun",
        "dengxian",
        "arimo",
        "helvetica",
        "arial",
        "inter",
    ]
    .iter()
    .any(|tok| name.contains(tok))
    {
        return Some(false);
    }
    None
}

/// Minimal FIPS 180-4 SHA-256 digest formatted as lowercase hex for CI baseline checks.
fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a_2f98,
        0x7137_4491,
        0xb5c0_fbcf,
        0xe9b5_dba5,
        0x3956_c25b,
        0x59f1_11f1,
        0x923f_82a4,
        0xab1c_5ed5,
        0xd807_aa98,
        0x1283_5b01,
        0x2431_85be,
        0x550c_7dc3,
        0x72be_5d74,
        0x80de_b1fe,
        0x9bdc_06a7,
        0xc19b_f174,
        0xe49b_69c1,
        0xefbe_4786,
        0x0fc1_9dc6,
        0x240c_a1cc,
        0x2de9_2c6f,
        0x4a74_84aa,
        0x5cb0_a9dc,
        0x76f9_88da,
        0x983e_5152,
        0xa831_c66d,
        0xb003_27c8,
        0xbf59_7fc7,
        0xc6e0_0bf3,
        0xd5a7_9147,
        0x06ca_6351,
        0x1429_2967,
        0x27b7_0a85,
        0x2e1b_2138,
        0x4d2c_6dfc,
        0x5338_0d13,
        0x650a_7354,
        0x766a_0abb,
        0x81c2_c92e,
        0x9272_2c85,
        0xa2bf_e8a1,
        0xa81a_664b,
        0xc24b_8b70,
        0xc76c_51a3,
        0xd192_e819,
        0xd699_0624,
        0xf40e_3585,
        0x106a_a070,
        0x19a4_c116,
        0x1e37_6c08,
        0x2748_774c,
        0x34b0_bcb5,
        0x391c_0cb3,
        0x4ed8_aa4a,
        0x5b9c_ca4f,
        0x682e_6ff3,
        0x748f_82ee,
        0x78a5_636f,
        0x84c8_7814,
        0x8cc7_0208,
        0x90be_fffa,
        0xa450_6ceb,
        0xbef9_a3f7,
        0xc671_78f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09_e667,
        0xbb67_ae85,
        0x3c6e_f372,
        0xa54f_f53a,
        0x510e_527f,
        0x9b05_688c,
        0x1f83_d9ab,
        0x5be0_cd19,
    ];
    let bit_len = (data.len() as u64) * 8;
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for (i, bytes) in chunk.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*bytes);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (slot, delta) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *slot = slot.wrapping_add(delta);
        }
    }
    let mut hex = String::with_capacity(64);
    for word in h {
        use std::fmt::Write as _;
        let _ = write!(hex, "{word:08x}");
    }
    hex
}

#[path = "cjk_layout/gaps_and_faults.rs"]
mod gaps_and_faults;
#[path = "cjk_layout/items.rs"]
mod items;
#[path = "cjk_layout/system_page.rs"]
mod system_page;
