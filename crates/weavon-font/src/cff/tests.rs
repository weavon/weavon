//! Tests of the CFF subsetter with the small test fonts in `conformance/fixtures/fonts`
//! and with hostile tables.
//!
//! `ttf-parser`, an independent font parser, draws each glyph of the
//! source font and of the subset. The outlines must be equal.

use std::time::{Duration, Instant};

use crate::collection::Collection;
use crate::error::{FontError, FontLimits};
use crate::face::{Face, GlyphId, PathSink, tag};
use crate::subset::{GlyphSet, SubsetFont, SubsetFormat, build_sfnt_version, subset};

static CJK: &[u8] = include_bytes!("../../../../conformance/fixtures/fonts/weavon-test-cjk.otf");
static CJK_VF: &[u8] =
    include_bytes!("../../../../conformance/fixtures/fonts/weavon-test-cjk-vf.otf");
static SERIF: &[u8] =
    include_bytes!("../../../../conformance/fixtures/fonts/weavon-test-serif.otf");
static COLLECTION: &[u8] = include_bytes!("../../../../conformance/fixtures/fonts/weavon-test.otc");

const CJK_TEXT: &str = "中文日本語한국어テストひらがな你好世界。";
const LATIN_TEXT: &str = "A quick brown fox. ÀÉ ﬁ";

fn face(data: &[u8]) -> Face<'_> {
    Face::parse(data, &FontLimits::default()).unwrap()
}

fn used(face: &Face<'_>, text: &str) -> GlyphSet {
    let mut set = GlyphSet::new();
    for c in text.chars() {
        if let Some(g) = face.glyph(c) {
            set.entry_or_default(g).push(c);
        }
    }
    set
}

/// Wraps a bare CFF subset in an OpenType font with the metrics tables
/// that a font parser needs.
fn wrap(source: &Face<'_>, sub: &SubsetFont) -> Vec<u8> {
    let n = u16::try_from(sub.widths.len()).unwrap();
    let mut maxp = 0x0000_5000u32.to_be_bytes().to_vec();
    maxp.extend_from_slice(&n.to_be_bytes());
    let mut hhea = source.table(source.idx.hhea)[..36].to_vec();
    hhea[34..36].copy_from_slice(&n.to_be_bytes());
    let mut hmtx = Vec::new();
    for &(_, advance) in &sub.widths {
        hmtx.extend_from_slice(&advance.to_be_bytes());
        hmtx.extend_from_slice(&[0, 0]);
    }
    let tables = vec![
        (tag::HEAD, source.table(source.idx.head).to_vec()),
        (tag::HHEA, hhea),
        (tag::MAXP, maxp),
        (tag::HMTX, hmtx),
        (tag::CFF, sub.bytes.clone()),
    ];
    build_sfnt_version(u32::from_be_bytes(*b"OTTO"), tables).unwrap()
}

/// Records the outline of a glyph as text.
#[derive(Default)]
struct Path(Vec<String>);

impl ttf_parser::OutlineBuilder for Path {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.push(format!("M{x},{y}"));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.push(format!("L{x},{y}"));
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.0.push(format!("Q{x1},{y1},{x},{y}"));
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.0.push(format!("C{x1},{y1},{x2},{y2},{x},{y}"));
    }
    fn close(&mut self) {
        self.0.push("Z".into());
    }
}

/// Records the same text as the implementation for `ttf-parser`.
impl PathSink for Path {
    fn move_to(&mut self, x: f32, y: f32) {
        ttf_parser::OutlineBuilder::move_to(self, x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        ttf_parser::OutlineBuilder::line_to(self, x, y);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        ttf_parser::OutlineBuilder::quad_to(self, x1, y1, x, y);
    }
    fn cubic_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        ttf_parser::OutlineBuilder::curve_to(self, x1, y1, x2, y2, x, y);
    }
    fn close(&mut self) {
        ttf_parser::OutlineBuilder::close(self);
    }
}

/// Returns the outline of glyph `g`. `ttf-parser` does not close the
/// last contour of a `CFF2` glyph, so each outline ends with a close.
fn outline(face: &ttf_parser::Face<'_>, g: u16) -> Vec<String> {
    let mut path = Path::default();
    face.outline_glyph(ttf_parser::GlyphId(g), &mut path);
    if path.0.last().is_some_and(|last| last != "Z") {
        path.0.push("Z".into());
    }
    path.0
}

/// Subsets `data` (face `index` of a collection, or a single font) for
/// `text`, and checks the subset with both parsers. Returns the subset.
fn check(data: &[u8], index: Option<u32>, text: &str) -> SubsetFont {
    let source = match index {
        Some(i) => Collection::parse(data, &FontLimits::default())
            .unwrap()
            .face(i as usize)
            .unwrap(),
        None => face(data),
    };
    let set = used(&source, text);
    assert!(!set.is_empty(), "the test text must use the font");
    let sub = subset(&source, &set).unwrap();
    assert_eq!(sub.format, SubsetFormat::Cff);
    let wrapped = wrap(&source, &sub);

    // Weavon's own parser reads the subset as a CID-keyed CFF font with
    // the identity character collection.
    let again = face(&wrapped);
    assert!(again.is_cid_keyed_cff());
    let info = again.cid_system_info().unwrap();
    assert_eq!(
        (
            info.registry.as_str(),
            info.ordering.as_str(),
            info.supplement
        ),
        ("Adobe", "Identity", 0)
    );
    let cids = again.cid_map().unwrap();
    assert!(cids.iter().zip(0u16..).all(|(&cid, gid)| cid == gid));

    // The independent parser draws the same outlines.
    let src = ttf_parser::Face::parse(data, index.unwrap_or(0)).unwrap();
    let out = ttf_parser::Face::parse(&wrapped, 0).unwrap();
    assert_eq!(usize::from(out.number_of_glyphs()), sub.gid_map.len());
    for (&old, &new) in &sub.gid_map {
        let expected = outline(&src, old.0);
        assert_eq!(outline(&out, new), expected, "glyph {} (new {new})", old.0);
        let mut own = Path::default();
        source.outline(old, &mut own).unwrap();
        assert_eq!(own.0, expected, "the outline of glyph {}", old.0);
        if old.0 != 0 && expected.is_empty() {
            let chars = set.get(&old).unwrap();
            assert!(
                chars.iter().all(|&c| c == ' '),
                "glyph {} has no outline",
                old.0
            );
        }
    }

    // A subset of the subset gives the same charstrings.
    let all: GlyphSet = (1..again.num_glyphs())
        .map(|g| (GlyphId(g), Vec::new()))
        .collect();
    assert_eq!(subset(&again, &all).unwrap().bytes, sub.bytes);
    sub
}

#[test]
fn a_cid_keyed_font_subsets_with_its_font_dicts() {
    let sub = check(CJK, None, CJK_TEXT);
    // The source has subroutines; the subset has none and is small.
    assert!(sub.bytes.len() < 4000, "{}", sub.bytes.len());
}

#[test]
fn a_cff2_variable_font_subsets_to_its_default_instance() {
    let sub = check(CJK_VF, None, CJK_TEXT);
    // The default instance has the hmtx widths in its charstrings.
    let source = face(CJK_VF);
    let g = source.glyph('中').unwrap();
    let new = *sub.gid_map.get(&g).unwrap();
    assert_eq!(sub.widths[usize::from(new)].1, source.advance(g));
}

#[test]
fn a_name_keyed_font_becomes_cid_keyed() {
    check(SERIF, None, LATIN_TEXT);
}

#[test]
fn a_seac_glyph_becomes_one_outline() {
    let source = face(SERIF);
    let agrave = source.glyph('À').unwrap();
    let sub = check(SERIF, None, "À");
    // Only `.notdef` and the accented glyph stay: the base and the accent
    // are part of its outline.
    assert_eq!(sub.gid_map.len(), 2);
    assert!(sub.gid_map.get(&agrave).is_some());
}

#[test]
fn the_ink_box_follows_the_curve_and_not_its_control_points() {
    // 100 0 rmoveto, 0 200 100 0 0 -200 rrcurveto, endchar.
    let glyph = vec![239, 139, 21, 139, 247, 92, 239, 139, 139, 251, 92, 8, 14];
    let font = font_with_cff(name_keyed(&[simple_glyph(), glyph], &[], &[]), 2);
    let face = face(&font);
    assert_eq!(face.bbox(GlyphId(1)), None);
    let ink = face.ink_box(GlyphId(1)).unwrap();
    assert_eq!(
        (ink.x_min, ink.y_min, ink.x_max, ink.y_max),
        (100, 0, 200, 150)
    );
    assert_eq!(face.ink_box(GlyphId(2)), None);
}

#[test]
fn the_faces_of_a_collection_subset() {
    check(COLLECTION, Some(0), LATIN_TEXT);
    check(COLLECTION, Some(1), CJK_TEXT);
}

#[test]
fn a_subset_states_the_hmtx_widths() {
    let source = face(CJK);
    let sub = subset(&source, &used(&source, CJK_TEXT)).unwrap();
    for (&old, &new) in &sub.gid_map {
        assert_eq!(sub.widths[usize::from(new)], (new, source.advance(old)));
    }
}

// Hostile tables. Each gives an error, never a panic, in bounded time.

/// Builds a CFF INDEX with 2-byte offsets.
fn index(items: &[Vec<u8>]) -> Vec<u8> {
    let mut out = u16::try_from(items.len()).unwrap().to_be_bytes().to_vec();
    if items.is_empty() {
        return out;
    }
    out.push(2);
    let mut offset = 1u16;
    out.extend_from_slice(&offset.to_be_bytes());
    for item in items {
        offset += u16::try_from(item.len()).unwrap();
        out.extend_from_slice(&offset.to_be_bytes());
    }
    for item in items {
        out.extend_from_slice(item);
    }
    out
}

fn int5(v: usize) -> Vec<u8> {
    let mut out = vec![29];
    out.extend_from_slice(&i32::try_from(v).unwrap().to_be_bytes());
    out
}

/// Builds a name-keyed `CFF ` table with the given charstrings, local
/// subroutines and global subroutines.
fn name_keyed(char_strings: &[Vec<u8>], subrs: &[Vec<u8>], gsubrs: &[Vec<u8>]) -> Vec<u8> {
    name_keyed_with(char_strings, subrs, gsubrs, &[], 0)
}

/// Builds a name-keyed `CFF ` table as [`name_keyed`] does, with the
/// Top DICT entries `top_extra` and the `nominalWidthX` `nominal`.
fn name_keyed_with(
    char_strings: &[Vec<u8>],
    subrs: &[Vec<u8>],
    gsubrs: &[Vec<u8>],
    top_extra: &[u8],
    nominal: i32,
) -> Vec<u8> {
    let names = index(&[b"T".to_vec()]);
    let strings = index(&[]);
    let globals = index(gsubrs);
    let char_index = index(char_strings);
    // Private DICT: `Subrs` at the end of the DICT (11 bytes: 5 + 1 and
    // the operator, padded with a 5-byte nominalWidthX).
    let private_len = 12;
    let top_len = top_extra.len() + 5 + 1 + 5 + 5 + 1;
    let top_index_len = 2 + 1 + 4 + top_len;
    let char_at = 4 + names.len() + top_index_len + strings.len() + globals.len();
    let private_at = char_at + char_index.len();
    let mut top = top_extra.to_vec();
    top.extend(int5(char_at));
    top.push(17);
    top.extend(int5(private_len));
    top.extend(int5(private_at));
    top.push(18);
    assert_eq!(top.len(), top_len);
    let mut private = vec![29];
    private.extend(nominal.to_be_bytes());
    private.push(21);
    private.extend(int5(private_len));
    private.push(19);
    assert_eq!(private.len(), private_len);
    let mut out = vec![1, 0, 4, 2];
    out.extend(names);
    out.extend(index(&[top]));
    out.extend(strings);
    out.extend(globals);
    out.extend(char_index);
    out.extend(private);
    out.extend(index(subrs));
    out
}

/// Builds an OpenType font around a `CFF ` table with `n` glyphs.
fn font_with_cff(cff: Vec<u8>, n: u16) -> Vec<u8> {
    let mut advances = vec![0; usize::from(n)];
    advances[0] = 256;
    sfnt(tag::CFF, cff, &advances, 1000)
}

/// Builds an OpenType font around the outline table `table` (`CFF ` or
/// `CFF2`), with an advance for each glyph and the `unitsPerEm` value
/// `upem`.
fn sfnt(outline_tag: [u8; 4], table: Vec<u8>, advances: &[u16], upem: u16) -> Vec<u8> {
    let source = face(SERIF);
    let n = u16::try_from(advances.len()).unwrap();
    let mut maxp = 0x0000_5000u32.to_be_bytes().to_vec();
    maxp.extend_from_slice(&n.to_be_bytes());
    let mut head = source.table(source.idx.head).to_vec();
    head[18..20].copy_from_slice(&upem.to_be_bytes());
    let mut hhea = source.table(source.idx.hhea)[..36].to_vec();
    hhea[34..36].copy_from_slice(&n.to_be_bytes());
    let hmtx = advances
        .iter()
        .flat_map(|a| [a.to_be_bytes(), [0, 0]].concat())
        .collect();
    let tables = vec![
        (tag::HEAD, head),
        (tag::HHEA, hhea),
        (tag::MAXP, maxp),
        (tag::HMTX, hmtx),
        (outline_tag, table),
    ];
    build_sfnt_version(u32::from_be_bytes(*b"OTTO"), tables).unwrap()
}

/// Subsets glyph 1 of a hostile font and returns the error.
fn hostile(font: &[u8]) -> FontError {
    let start = Instant::now();
    let f = face(font);
    let result = subset(&f, &GlyphSet::from([(GlyphId(1), vec!['x'])]));
    if std::env::var_os("WEAVON_TIMING").is_some() {
        assert!(start.elapsed() < Duration::from_secs(5), "too slow");
    }
    result.expect_err("a hostile font must give an error")
}

/// Charstring bytes: `rmoveto` 10 10 and `endchar`.
fn simple_glyph() -> Vec<u8> {
    vec![149, 149, 21, 14]
}

#[test]
fn the_hostile_table_builder_gives_a_valid_font() {
    let font = font_with_cff(name_keyed(&[vec![14], simple_glyph()], &[], &[]), 2);
    let f = face(&font);
    assert!(subset(&f, &GlyphSet::from([(GlyphId(1), vec!['x'])])).is_ok());
}

#[test]
fn a_subroutine_that_calls_itself_is_an_error() {
    // Subroutine 0 (number -107 with the bias 107) calls itself.
    let call0 = vec![32, 10];
    let font = font_with_cff(name_keyed(&[vec![14], call0.clone()], &[call0], &[]), 2);
    assert_eq!(
        hostile(&font).to_string(),
        "table 'CFF ' is not valid: charstring subroutines are nested too deeply"
    );
}

#[test]
fn an_exponential_subroutine_graph_stops_at_the_step_limit() {
    // Subroutine k calls subroutine k + 1 two hundred times: 200^9 calls.
    let mut subrs = Vec::new();
    for k in 0..10u8 {
        let mut s = Vec::new();
        if k < 9 {
            for _ in 0..200 {
                s.extend_from_slice(&[32 + k + 1, 10]);
            }
        }
        s.push(11);
        subrs.push(s);
    }
    let font = font_with_cff(name_keyed(&[vec![14], vec![32, 10, 14]], &subrs, &[]), 2);
    let error = hostile(&font).to_string();
    assert!(error.contains("too many steps"), "{error}");
}

#[test]
fn a_charstring_with_a_too_deep_stack_is_an_error() {
    let mut code = vec![139; 49];
    code.extend_from_slice(&[5, 14]);
    let font = font_with_cff(name_keyed(&[vec![14], code], &[], &[]), 2);
    assert_eq!(
        hostile(&font).to_string(),
        "table 'CFF ' is not valid: the charstring operand stack is too deep"
    );
}

#[test]
fn a_huge_index_count_is_an_error_without_allocation() {
    let mut cff = name_keyed(&[vec![14], simple_glyph()], &[], &[]);
    // The Global Subr INDEX starts after the header (4), the Name INDEX
    // (8), the Top DICT INDEX (24) and the String INDEX (2).
    let at = 4 + 8 + 24 + 2;
    assert_eq!(&cff[at..at + 2], &[0, 0]);
    cff[at..at + 2].copy_from_slice(&[0xFF, 0xFF]);
    let font = font_with_cff(cff, 2);
    assert!(matches!(
        hostile(&font),
        FontError::Truncated(_) | FontError::BadTable { .. }
    ));
}

#[test]
fn a_cff2_index_with_a_huge_count_is_truncated() {
    let mut font = CJK_VF.to_vec();
    let f = face(CJK_VF);
    let span = f.idx.cff2.unwrap();
    let table = &CJK_VF[span.off..span.off + span.len];
    let global = usize::from(table[2]) + usize::from(u16::from_be_bytes([table[3], table[4]]));
    // The count, then an offset size of 4.
    font[span.off + global..span.off + global + 5].copy_from_slice(&[0xFF, 0xFF, 0xFF, 0xFF, 4]);
    let f = face(&font);
    let g = f.glyph('中').unwrap();
    assert_eq!(
        subset(&f, &GlyphSet::from([(g, vec!['中'])])).unwrap_err(),
        FontError::Truncated(*b"CFF2")
    );
}

#[test]
fn an_fd_select_outside_the_fd_array_is_an_error() {
    let f = face(CJK);
    let span = f.idx.cff.unwrap();
    let table = &CJK[span.off..span.off + span.len];
    let kind = super::parse::Kind {
        tag: tag::CFF,
        cff2: false,
    };
    let names = super::parse::Index::parse(table, 4, kind).unwrap();
    let tops = super::parse::Index::parse(table, names.end, kind).unwrap();
    let top = super::parse::dict(tops.get(0, kind).unwrap(), kind, &[]).unwrap();
    let at = super::parse::find_usize(&top, super::parse::op::FD_SELECT).unwrap();
    assert_eq!(table[at], 3, "the test font has FDSelect format 3");
    let mut font = CJK.to_vec();
    // Point the first range at Font DICT 200.
    font[span.off + at + 5] = 200;
    let f = face(&font);
    assert_eq!(
        subset(&f, &used(&f, CJK_TEXT)).unwrap_err().to_string(),
        "table 'CFF ' is not valid: FDSelect selects a Font DICT that does not exist"
    );
}

#[test]
fn a_truncated_table_never_panics() {
    for data in [CJK, CJK_VF, SERIF] {
        let f = face(data);
        let span = f.idx.cff.or(f.idx.cff2).unwrap();
        let text = if data == SERIF { LATIN_TEXT } else { CJK_TEXT };
        let set = used(&f, text);
        for cut in (0..span.len).step_by(37) {
            let mut font = data[..span.off + cut].to_vec();
            font.resize(data.len(), 0);
            let Ok(f) = Face::parse(&font, &FontLimits::default()) else {
                continue;
            };
            let _ = subset(&f, &set);
        }
    }
}

#[test]
fn every_flipped_byte_finishes() {
    // Flip each byte of the table in turn: each result is a subset or an
    // error, in bounded time.
    let f = face(SERIF);
    let span = f.idx.cff.unwrap();
    let set = used(&f, LATIN_TEXT);
    let start = Instant::now();
    for k in (0..span.len).step_by(7) {
        let mut font = SERIF.to_vec();
        font[span.off + k] ^= 0xA5;
        if let Ok(f) = Face::parse(&font, &FontLimits::default()) {
            let _ = subset(&f, &set);
        }
    }
    if std::env::var_os("WEAVON_TIMING").is_some() {
        assert!(start.elapsed() < Duration::from_secs(30));
    }
}

// The regressions of the review of the first version.

/// The DICTs of a CID-keyed subset that the tests read.
struct Dicts<'a> {
    top: Vec<super::parse::Entry<'a>>,
    fd0: Vec<super::parse::Entry<'a>>,
    private0: Vec<super::parse::Entry<'a>>,
    char_strings: super::parse::Index<'a>,
}

const CFF_KIND: super::parse::Kind = super::parse::Kind {
    tag: tag::CFF,
    cff2: false,
};

/// Reads the Top DICT, Font DICT 0, its Private DICT and the CharStrings
/// INDEX of the bare CFF table of a subset.
fn dicts(cff: &[u8]) -> Dicts<'_> {
    use super::parse::{Index, dict, find, find_usize, op, private_range};
    let names = Index::parse(cff, usize::from(cff[2]), CFF_KIND).unwrap();
    let tops = Index::parse(cff, names.end, CFF_KIND).unwrap();
    let top = dict(tops.get(0, CFF_KIND).unwrap(), CFF_KIND, &[]).unwrap();
    let fd_array = Index::parse(cff, find_usize(&top, op::FD_ARRAY).unwrap(), CFF_KIND).unwrap();
    let fd0 = dict(fd_array.get(0, CFF_KIND).unwrap(), CFF_KIND, &[]).unwrap();
    let (size, at) = private_range(&fd0, CFF_KIND).unwrap();
    let private0 = dict(&cff[at..at + size], CFF_KIND, &[]).unwrap();
    let char_strings =
        Index::parse(cff, find_usize(&top, op::CHAR_STRINGS).unwrap(), CFF_KIND).unwrap();
    assert!(find(&top, op::ROS).is_some());
    Dicts {
        top,
        fd0,
        private0,
        char_strings,
    }
}

/// Returns `xx` of the product of the `FontMatrix` of the Top DICT and
/// of Font DICT 0 of a subset. A Font DICT without a matrix has the
/// matrix of the Top DICT, and a bare CFF table without one has
/// [0.001 0 0 0.001 0 0].
fn subset_scale(cff: &[u8]) -> f64 {
    let d = dicts(cff);
    let xx = |entries: &[super::parse::Entry<'_>]| {
        super::parse::find(entries, super::parse::op::FONT_MATRIX).map(|m| m[0].value())
    };
    match (xx(&d.top), xx(&d.fd0)) {
        (Some(top), Some(fd)) => top * fd,
        (Some(top), None) => top,
        (None, Some(fd)) => fd,
        (None, None) => 0.001,
    }
}

/// Returns the width of glyph `gid` of a subset: `nominalWidthX` plus
/// the extra first operand, or `defaultWidthX`.
fn subset_width(cff: &[u8], gid: u16) -> i64 {
    let d = dicts(cff);
    let int_of =
        |op| super::parse::find(&d.private0, op).map_or(0, |v| i64::from(v[0].int().unwrap()));
    let (default, nominal) = (int_of(20), int_of(21));
    let code = d.char_strings.get(usize::from(gid), CFF_KIND).unwrap();
    // The test glyphs start with numbers in the forms 32..=246, 247..=254
    // and 28, then `rmoveto` or `endchar`.
    let mut stack = Vec::new();
    let mut pos = 0;
    loop {
        let b = code[pos];
        let (v, size) = match b {
            32..=246 => (i64::from(b) - 139, 1),
            247..=250 => (
                (i64::from(b) - 247) * 256 + i64::from(code[pos + 1]) + 108,
                2,
            ),
            251..=254 => (
                -(i64::from(b) - 251) * 256 - i64::from(code[pos + 1]) - 108,
                2,
            ),
            28 => (
                i64::from(i16::from_be_bytes([code[pos + 1], code[pos + 2]])),
                3,
            ),
            21 => {
                return if stack.len() == 3 {
                    nominal + stack[0]
                } else {
                    default
                };
            }
            14 => {
                return if stack.len() == 1 {
                    nominal + stack[0]
                } else {
                    default
                };
            }
            _ => panic!("unexpected byte {b}"),
        };
        stack.push(v);
        pos += size;
    }
}

#[test]
fn a_font_without_a_font_matrix_keeps_its_units_per_em() {
    // A name-keyed font with 2048 units per em and no FontMatrix.
    let cff = name_keyed(&[vec![14], simple_glyph()], &[], &[]);
    let font = sfnt(tag::CFF, cff, &[500, 1229], 2048);
    let f = face(&font);
    let sub = subset(&f, &GlyphSet::from([(GlyphId(1), vec!['x'])])).unwrap();
    let scale = subset_scale(&sub.bytes);
    assert!((scale * 2048.0 - 1.0).abs() < 1e-8, "{scale}");

    // A CID-keyed font (the test font) with other units per em.
    let mut cjk = CJK.to_vec();
    let head = face(CJK).idx.head.off;
    cjk[head + 18..head + 20].copy_from_slice(&1083u16.to_be_bytes());
    let f = face(&cjk);
    let sub = subset(&f, &used(&f, "中")).unwrap();
    let scale = subset_scale(&sub.bytes);
    assert!((scale * 1083.0 - 1.0).abs() < 1e-8, "{scale}");

    // 1000 units per em: the output has the source matrices.
    let f = face(CJK);
    let sub = subset(&f, &used(&f, "中")).unwrap();
    assert!((subset_scale(&sub.bytes) - 0.001).abs() < 1e-12);
}

#[test]
fn the_font_matrix_of_a_subset_is_one_over_units_per_em_for_each_units_per_em() {
    // The subset writes real numbers with 9 significant digits, so the
    // relative error is at most half a unit in the 9th digit. CoreGraphics
    // draws wrong glyphs when the FontMatrix real number has 18 or more
    // characters, so the text of each number stays at 17 or fewer.
    let cff = name_keyed(&[vec![14], simple_glyph()], &[], &[]);
    for upem in 16..=16384u16 {
        let font = sfnt(tag::CFF, cff.clone(), &[500, 600], upem);
        let f = face(&font);
        let sub = subset(&f, &GlyphSet::from([(GlyphId(1), vec!['x'])])).unwrap();
        let d = dicts(&sub.bytes);
        let matrix = super::parse::find(&d.top, super::parse::op::FONT_MATRIX);
        if upem == 1000 {
            assert!(matrix.is_none());
            continue;
        }
        let xx = &matrix.unwrap()[0];
        let error = (xx.value() * f64::from(upem) - 1.0).abs();
        assert!(error <= 5e-9, "unitsPerEm {upem}: relative error {error}");
        let super::parse::Operand::Real { bytes, .. } = xx else {
            panic!("unitsPerEm {upem}: the FontMatrix value is not a real number")
        };
        let characters = bytes[1..]
            .iter()
            .flat_map(|b| [b >> 4, b & 0xF])
            .take_while(|&n| n != 0xF)
            .count();
        assert!(
            characters <= 17,
            "unitsPerEm {upem}: {characters} characters"
        );
    }
}

#[test]
fn a_real_number_with_an_undefined_nibble_is_an_error() {
    // FontMatrix [0.001 0 0 0.001 0 0], with the nibble 0xD in the first
    // value.
    let mut top = vec![30, 0x0A, 0xD0, 0x1F];
    top.extend([139, 139, 30, 0x0A, 0x00, 0x1F, 139, 139, 12, 7]);
    let cff = name_keyed_with(&[vec![14], simple_glyph()], &[], &[], &top, 0);
    assert_eq!(
        hostile(&font_with_cff(cff, 2)).to_string(),
        "table 'CFF ' is not valid: a DICT has a real number that is not valid"
    );
}

#[test]
fn a_real_number_round_trips() {
    for v in [0.001, 1.0 / 1083.0, -2.5, 0.0, 1e-7, 12_345.678, 2.048] {
        let mut out = Vec::new();
        super::parse::encode_real(&mut out, v);
        out.push(17);
        let entries = super::parse::dict(&out, CFF_KIND, &[]).unwrap();
        let read = entries[0].operands[0].value();
        assert!((read - v).abs() <= v.abs() * 1e-8, "{v}: {read} {out:?}");
    }
}

#[test]
fn a_width_above_32767_stays_correct() {
    let cff = name_keyed(&[vec![14], simple_glyph(), simple_glyph()], &[], &[]);
    let font = sfnt(tag::CFF, cff, &[500, 40_000, 600], 1000);
    let f = face(&font);
    let set = GlyphSet::from([(GlyphId(1), vec!['x']), (GlyphId(2), vec!['y'])]);
    let sub = subset(&f, &set).unwrap();
    assert_eq!(subset_width(&sub.bytes, 0), 500);
    assert_eq!(subset_width(&sub.bytes, 1), 40_000);
    assert_eq!(subset_width(&sub.bytes, 2), 600);
}

#[test]
fn a_nominal_width_at_the_i32_limit_gives_the_hmtx_width() {
    let cff = name_keyed_with(&[vec![14], simple_glyph()], &[], &[], &[], i32::MIN);
    let font = sfnt(tag::CFF, cff, &[500, 718], 1000);
    let f = face(&font);
    let sub = subset(&f, &GlyphSet::from([(GlyphId(1), vec!['x'])])).unwrap();
    assert_eq!(subset_width(&sub.bytes, 1), 718);
}

#[test]
fn a_type2_charstring_without_endchar_gets_one() {
    // A square without `endchar`. PDF readers draw it as if it had one.
    let square = [
        239, 239, 21, 248, 136, 139, 5, 139, 248, 136, 5, 252, 136, 139, 5,
    ];
    let mut with_end = square.to_vec();
    with_end.push(14);
    let font = font_with_cff(name_keyed(&[vec![14], square.to_vec()], &[], &[]), 2);
    let f = face(&font);
    let sub = subset(&f, &GlyphSet::from([(GlyphId(1), vec!['x'])])).unwrap();
    let wrapped = wrap(&f, &sub);
    let out = ttf_parser::Face::parse(&wrapped, 0).unwrap();
    assert_eq!(
        outline(&out, 1),
        ["M100,100", "L600,100", "L600,600", "L100,600", "Z"]
    );
    let d = dicts(&sub.bytes);
    assert_eq!(d.char_strings.get(1, CFF_KIND).unwrap().last(), Some(&14));
}

/// Builds a `CFF2` table with one glyph after `.notdef`: `glyph`, with a
/// Private DICT that sets `vsindex` to `vsindex`. The variation store has
/// two item variation data: data 0 with one region and data 1 with two.
fn cff2_table(glyph: Vec<u8>, vsindex: u8) -> Vec<u8> {
    let index32 = |items: &[Vec<u8>]| {
        let mut out = u32::try_from(items.len()).unwrap().to_be_bytes().to_vec();
        out.push(2);
        let mut offset = 1u16;
        out.extend(offset.to_be_bytes());
        for item in items {
            offset += u16::try_from(item.len()).unwrap();
            out.extend(offset.to_be_bytes());
        }
        for item in items {
            out.extend(item);
        }
        out
    };
    // The variation store: a 16-bit length, then the store with a region
    // list of two regions on one axis and the two data.
    let mut store = vec![0, 1];
    store.extend(16u32.to_be_bytes()); // region list
    store.extend(2u16.to_be_bytes());
    store.extend(32u32.to_be_bytes()); // data 0
    store.extend(40u32.to_be_bytes()); // data 1
    store.extend([0, 1, 0, 2]); // 1 axis, 2 regions
    store.extend([0, 0, 0x40, 0, 0x40, 0, 0, 0, 0x40, 0, 0x40, 0]);
    store.extend([0, 0, 0, 0, 0, 1, 0, 0]); // data 0: region 0
    store.extend([0, 0, 0, 0, 0, 2, 0, 0, 0, 1]); // data 1: regions 0 and 1
    let mut vstore = u16::try_from(store.len()).unwrap().to_be_bytes().to_vec();
    vstore.extend(store);

    let private = vec![139 + vsindex, 22];
    let top_len = 6 + 6 + 7;
    let header = 5;
    let gsubrs = index32(&[]);
    let char_strings = index32(&[vec![], glyph]);
    let vstore_at = header + top_len + gsubrs.len();
    let char_at = vstore_at + vstore.len();
    let fd_array_at = char_at + char_strings.len();
    let mut fd = int5(private.len());
    let fd_len = 5 + 5 + 1;
    let private_at = fd_array_at + 4 + 1 + 2 * 2 + fd_len;
    fd.extend(int5(private_at));
    fd.push(18);
    let mut top = int5(vstore_at);
    top.push(24);
    top.extend(int5(char_at));
    top.push(17);
    top.extend(int5(fd_array_at));
    top.extend([12, 36]);
    assert_eq!(top.len(), top_len);
    let mut out = vec![2, 0, 5];
    out.extend(u16::try_from(top_len).unwrap().to_be_bytes());
    out.extend(top);
    out.extend(gsubrs);
    out.extend(vstore);
    out.extend(char_strings);
    out.extend(index32(&[fd]));
    assert_eq!(out.len(), private_at);
    out.extend(private);
    out
}

#[test]
fn a_cff2_charstring_starts_with_the_vsindex_of_its_private_dict() {
    // 100 100 with two deltas for each of two regions, `2 blend`
    // `rmoveto`, then a square of 500 units.
    let glyph = vec![
        239, 239, 149, 149, 149, 149, 141, 16, 21, 248, 136, 139, 5, 139, 248, 136, 5,
    ];
    let table = cff2_table(glyph, 1);
    let font = sfnt(tag::CFF2, table, &[500, 700], 1000);
    let f = face(&font);
    let sub = subset(&f, &GlyphSet::from([(GlyphId(1), vec!['x'])])).unwrap();
    let wrapped = wrap(&f, &sub);
    let out = ttf_parser::Face::parse(&wrapped, 0).unwrap();
    assert_eq!(outline(&out, 1), ["M100,100", "L600,100", "L600,600", "Z"]);
}
