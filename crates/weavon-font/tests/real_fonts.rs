//! Tests with the embedded Croscore subsets and, when they are on disk, the
//! source fonts in `/tmp/weavon-fonts-src`.
#![allow(
    clippy::expect_used,
    reason = "a failed step stops the test with a panic"
)]

use std::sync::Arc;

use weavon_font::{
    Direction, Face, FaceData, FontError, FontLimits, FontStack, GlyphId, GlyphSet, OutlineFormat,
    PathSink, line_break_opportunities, needs_complex_shaper, reorder_bidi, shape, subset,
    to_unicode_cmap, to_unicode_cmap_of_bytes,
};

static ARIMO_REGULAR: &[u8] = include_bytes!("../../weavon-data/data/fonts/arimo-regular.ttf");
static ARIMO_BOLD: &[u8] = include_bytes!("../../weavon-data/data/fonts/arimo-bold.ttf");
static COUSINE_REGULAR: &[u8] = include_bytes!("../../weavon-data/data/fonts/cousine-regular.ttf");

const LIMITS: FontLimits = FontLimits {
    max_font_bytes: 32 * 1024 * 1024,
    max_collection_bytes: 256 * 1024 * 1024,
    max_collection_faces: 1024,
    max_glyphs: u16::MAX,
    max_composite_depth: 16,
    max_table_count: 256,
};

/// Reads a source font, or `None` when it is not on disk.
fn source(name: &str) -> Option<Vec<u8>> {
    std::fs::read(format!("/tmp/weavon-fonts-src/{name}")).ok()
}

/// Records path commands as text.
#[derive(Default)]
struct Recorder(Vec<String>);

impl PathSink for Recorder {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.push(format!("M{x},{y}"));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.push(format!("L{x},{y}"));
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.0.push(format!("Q{x1},{y1},{x},{y}"));
    }
    fn cubic_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.0.push(format!("C{x1},{y1},{x2},{y2},{x},{y}"));
    }
    fn close(&mut self) {
        self.0.push("Z".into());
    }
}

/// A sink that only counts commands.
#[derive(Default)]
struct Counter(usize);

impl PathSink for Counter {
    fn move_to(&mut self, _: f32, _: f32) {
        self.0 += 1;
    }
    fn line_to(&mut self, _: f32, _: f32) {
        self.0 += 1;
    }
    fn quad_to(&mut self, _: f32, _: f32, _: f32, _: f32) {
        self.0 += 1;
    }
    fn cubic_to(&mut self, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32) {
        self.0 += 1;
    }
    fn close(&mut self) {
        self.0 += 1;
    }
}

fn outline(face: &Face<'_>, g: GlyphId) -> Vec<String> {
    let mut rec = Recorder::default();
    face.outline(g, &mut rec).expect("outline");
    rec.0
}

/// Adds the glyph of each character of `text` to a glyph set.
fn glyph_set(face: &Face<'_>, text: &str) -> GlyphSet {
    let mut used = GlyphSet::new();
    for c in text.chars() {
        if let Some(g) = face.glyph(c) {
            let chars = used.entry_or_default(g);
            if !chars.contains(&c) {
                chars.push(c);
            }
        }
    }
    used
}

/// Subsets `data`, parses the subset again and checks the advance, the
/// bounding box and the outline of each kept glyph.
fn round_trip(data: &[u8], text: &str) -> weavon_font::SubsetFont {
    let face = Face::parse(data, &LIMITS).expect("parse");
    let used = glyph_set(&face, text);
    let subset = subset(&face, &used).expect("subset");
    let sub = Face::parse(&subset.bytes, &LIMITS).expect("parse subset");
    assert_eq!(usize::from(sub.num_glyphs()), subset.gid_map.len());
    assert_eq!(sub.family_name(), face.family_name());
    for (&old, &new) in &subset.gid_map {
        let new = GlyphId(new);
        assert_eq!(face.advance(old), sub.advance(new), "advance {old:?}");
        assert_eq!(face.lsb(old), sub.lsb(new), "lsb {old:?}");
        assert_eq!(face.bbox(old), sub.bbox(new), "bbox {old:?}");
        assert_eq!(outline(&face, old), outline(&sub, new), "outline {old:?}");
    }
    for c in text.chars() {
        if let Some(g) = face.glyph(c) {
            let new = subset.gid_map.get(&g).copied().map(GlyphId);
            assert_eq!(sub.glyph(c), new, "cmap {c:?}");
        }
    }
    // Table checksums and the whole-file checksum.
    let n = usize::from(u16::from_be_bytes([subset.bytes[4], subset.bytes[5]]));
    let sum = |d: &[u8]| {
        d.chunks(4).fold(0u32, |s, c| {
            let mut b = [0u8; 4];
            b[..c.len()].copy_from_slice(c);
            s.wrapping_add(u32::from_be_bytes(b))
        })
    };
    for i in 0..n {
        let rec = &subset.bytes[12 + 16 * i..28 + 16 * i];
        let stored = u32::from_be_bytes([rec[4], rec[5], rec[6], rec[7]]);
        let off = u32::from_be_bytes([rec[8], rec[9], rec[10], rec[11]]) as usize;
        let len = u32::from_be_bytes([rec[12], rec[13], rec[14], rec[15]]) as usize;
        let mut table = subset.bytes[off..off + len].to_vec();
        if &rec[..4] == b"head" {
            table[8..12].fill(0);
        }
        assert_eq!(sum(&table), stored, "checksum {:?}", &rec[..4]);
    }
    assert_eq!(sum(&subset.bytes), 0xB1B0_AFBA);
    subset
}

#[test]
fn embedded_subsets_parse_with_names_and_metrics() {
    for (data, family, ps, fixed) in [
        (ARIMO_REGULAR, "Arimo", "Arimo-Regular", false),
        (ARIMO_BOLD, "Arimo", "Arimo-Bold", false),
        (COUSINE_REGULAR, "Cousine", "Cousine-Regular", true),
    ] {
        let face = Face::parse(data, &LIMITS).expect("parse");
        assert_eq!(face.outline_format(), OutlineFormat::TrueType);
        assert_eq!(face.family_name().as_deref(), Some(family));
        assert_eq!(face.postscript_name().as_deref(), Some(ps));
        assert_eq!(face.units_per_em(), 2048);
        let m = face.metrics();
        assert_eq!(m.is_fixed_pitch, fixed, "{ps}");
        assert!(m.ascender > 0 && m.descender < 0, "{ps}");
        assert!(m.cap_height > m.x_height && m.x_height > 0, "{ps}");
        assert!(face.num_glyphs() > 900 && face.num_glyphs() < 2000, "{ps}");
        for c in "Aé€ΩαאשЖ∑√∞≤≠→…‰ﬁếệơư₫șț".chars() {
            assert!(face.glyph(c).is_some(), "{ps} lacks {c:?}");
        }
        assert_eq!(face.glyph('日'), None);
        assert!(face.glyph(' ').is_some() && face.glyph('\u{a0}').is_some());
        // No hinting or layout tables are left.
        for t in [b"fpgm", b"prep", b"cvt ", b"GPOS", b"GSUB", b"hdmx"] {
            assert!(!data.windows(4).take(12 + 16 * 12).any(|w| w == t), "{ps}");
        }
        // Each glyph has a valid outline.
        for g in 0..face.num_glyphs() {
            let mut sink = Counter::default();
            face.outline(GlyphId(g), &mut sink).expect("outline");
        }
    }
    let cousine = Face::parse(COUSINE_REGULAR, &LIMITS).expect("parse");
    let widths: Vec<u16> = "Wil."
        .chars()
        .filter_map(|c| cousine.glyph(c))
        .map(|g| cousine.advance(g))
        .collect();
    assert!(widths.windows(2).all(|w| w[0] == w[1]), "{widths:?}");
}

#[test]
fn subset_round_trips_latin_greek_hebrew_and_math() {
    let text = "Hello, Wörld! Ωμέγα שָׁלוֹם ∑√∞ ÁÅǺ ﬁ €";
    let subset = round_trip(ARIMO_REGULAR, text);
    let face = Face::parse(ARIMO_REGULAR, &LIMITS).expect("parse");
    // Composite closure: the accented capitals need components that the
    // text does not name.
    let used = glyph_set(&face, text);
    assert!(
        subset.gid_map.len() > used.len() + 1,
        "{} {}",
        subset.gid_map.len(),
        used.len()
    );
    let cmap = String::from_utf8(subset.to_unicode_cmap.clone()).expect("ascii");
    let a = *subset.gid_map.get(&face.glyph('H').expect("H")).expect("H");
    assert!(cmap.contains(&format!("<{a:04X}> <0048>")), "{cmap}");
    let shin = *subset
        .gid_map
        .get(&face.glyph('ש').expect("shin"))
        .expect("shin");
    assert!(cmap.contains(&format!("<{shin:04X}> <05E9>")));
    assert!(cmap.contains("beginbfchar") && cmap.contains("endcmap"));
    assert_eq!(subset.widths.first().map(|width| width.0), Some(0));
}

#[test]
fn subset_round_trips_cousine_and_the_bold_font() {
    round_trip(COUSINE_REGULAR, "fn main() { println!(\"Ωx ≤ 3\"); }");
    round_trip(ARIMO_BOLD, "Bold ÆØÅ æøå ←→");
}

#[test]
fn to_unicode_uses_surrogate_pairs_and_ligature_text() {
    let cmap = to_unicode_cmap(&[(1, "𝐀".into()), (2, "fi".into()), (3, String::new())]);
    let text = String::from_utf8(cmap).expect("ascii");
    assert!(text.contains("<0001> <D835DC00>"), "{text}");
    assert!(text.contains("<0002> <00660069>"));
    assert!(text.contains("2 beginbfchar"));
    let many: Vec<(u16, String)> = (0..250).map(|i| (i, "a".to_string())).collect();
    let text = String::from_utf8(to_unicode_cmap(&many)).expect("ascii");
    assert_eq!(text.matches("beginbfchar").count(), 3);
    assert!(text.contains("100 beginbfchar") && text.contains("50 beginbfchar"));
}

#[test]
fn to_unicode_of_a_simple_font_has_codes_of_one_byte() {
    let texts = ["A", "", "𝐀"].map(str::to_owned);
    let text = String::from_utf8(to_unicode_cmap_of_bytes(texts)).expect("ascii");
    assert!(
        text.contains("1 begincodespacerange\n<00> <FF>\n"),
        "{text}"
    );
    assert!(text.contains("2 beginbfchar\n<00> <0041>\n<02> <D835DC00>\n"));
}

#[test]
fn source_fonts_parse_when_present() {
    for name in [
        "Arimo-Regular.ttf",
        "Arimo-Bold.ttf",
        "Cousine-Regular.ttf",
        "DroidNaskh-Regular.ttf",
        "Kosugi-Regular.ttf",
    ] {
        let Some(data) = source(name) else { continue };
        let face = Face::parse(&data, &LIMITS).expect(name);
        assert_eq!(face.outline_format(), OutlineFormat::TrueType, "{name}");
        assert!(face.family_name().is_some(), "{name}");
    }
    if let Some(data) = source("Kosugi-Regular.ttf") {
        let face = Face::parse(&data, &LIMITS).expect("kosugi");
        assert!(face.glyph('日').is_some());
        assert!(face.num_glyphs() > 7000);
        round_trip(&data, "日本語のテキスト、カタカナ。");
    }
    if let Some(data) = source("Arimo-Regular.ttf") {
        let face = Face::parse(&data, &LIMITS).expect("arimo");
        let (a, v) = (face.glyph('A').expect("A"), face.glyph('V').expect("V"));
        assert!(face.kern(a, v) < 0, "{}", face.kern(a, v));
        round_trip(&data, "AVATAR Ŵŷ ﬁ");
    }
    if let Some(data) = source("STIXTwoMath-Regular.otf") {
        let face = Face::parse(&data, &LIMITS).expect("stix");
        assert_eq!(face.outline_format(), OutlineFormat::Cff);
        let g = face.glyph('∑').expect("sum");
        assert!(face.advance(g) > 0);
        assert_eq!(face.bbox(g), None);
        let mut sink = Counter::default();
        assert_eq!(
            face.outline(g, &mut sink),
            Err(FontError::UnsupportedOutline)
        );
        let used = GlyphSet::from([(g, vec!['∑'])]);
        assert_eq!(
            subset(&face, &used).err(),
            Some(FontError::UnsupportedOutline)
        );
        let data = FaceData::new(data, &LIMITS).expect("facedata");
        assert!(data.is_cff());
        assert_eq!(data.family_name(), Some("STIX Two Math"));
    }
}

#[test]
fn arabic_shaping_uses_gsub_forms_and_lam_alef() {
    let Some(data) = source("DroidNaskh-Regular.ttf") else {
        return;
    };
    let face = Arc::new(FaceData::new(data, &LIMITS).expect("parse"));
    let mut stack = FontStack::new();
    stack.push(face.clone());
    let f = face.face();
    // سلام: seen (init), lam-alef (rlig), meem (isolated after alef).
    let run = shape("سلام", &stack, Direction::Rtl);
    assert!(run.missing_chars.is_empty());
    assert_eq!(run.glyphs.len(), 3, "{:?}", run.glyphs);
    // Visual order: the last logical glyph comes first.
    let seen = run.glyphs.last().expect("seen");
    assert_eq!(seen.cluster, 0..2);
    assert_ne!(
        Some(seen.glyph),
        f.glyph('س'),
        "seen must use its initial form"
    );
    let lam_alef = &run.glyphs[1];
    assert_eq!(lam_alef.cluster, 2..6);
    assert_ne!(Some(lam_alef.glyph), f.glyph('ل'));
    // Isolated letter: the nominal glyph.
    let run = shape("ب", &stack, Direction::Rtl);
    assert_eq!(run.glyphs.first().map(|g| g.glyph), f.glyph('ب'));
    // Medial form differs from the initial and the final forms.
    let run = shape("ببب", &stack, Direction::Rtl);
    let ids: Vec<GlyphId> = run.glyphs.iter().map(|g| g.glyph).collect();
    assert_eq!(ids.len(), 3);
    assert!(
        ids[0] != ids[1] && ids[1] != ids[2] && ids[0] != ids[2],
        "{ids:?}"
    );
    // A subset keeps the shaped glyphs.
    let mut used = GlyphSet::new();
    for g in &run.glyphs {
        used.insert(g.glyph, vec!['ب']);
    }
    let subset = subset(&f, &used).expect("subset");
    Face::parse(&subset.bytes, &LIMITS).expect("reparse");
}

#[test]
fn font_stack_falls_back_and_reports_missing_characters() {
    let mut stack = FontStack::new();
    stack.push(Arc::new(
        FaceData::new(ARIMO_REGULAR.to_vec(), &LIMITS).expect("arimo"),
    ));
    stack.push(Arc::new(
        FaceData::new(COUSINE_REGULAR.to_vec(), &LIMITS).expect("cousine"),
    ));
    if let Some(data) = source("Kosugi-Regular.ttf") {
        stack.push(Arc::new(FaceData::new(data, &LIMITS).expect("kosugi")));
        assert_eq!(stack.resolve_char('日').map(|r| r.0), Some(2));
    }
    assert_eq!(stack.resolve_char('A').map(|r| r.0), Some(0));
    assert_eq!(stack.resolve_char('\u{10FFFD}'), None);
    let run = shape("Aनमस्ते\u{200D}\u{10FFFD}\u{10FFFD}", &stack, Direction::Ltr);
    assert_eq!(run.complex_scripts, ["Devanagari"]);
    assert!(run.missing_chars.contains(&'\u{10FFFD}'));
    assert!(run.missing_chars.contains(&'न'));
    assert_eq!(
        run.missing_chars
            .iter()
            .filter(|c| **c == '\u{10FFFD}')
            .count(),
        1
    );
    // The zero width joiner gives no glyph; each missing character gives
    // `.notdef` of the first font.
    let notdef = run.glyphs.iter().filter(|g| g.glyph == GlyphId(0)).count();
    assert_eq!(run.glyphs.len(), 1 + notdef);
    assert!(run.glyphs.iter().all(|g| g.face == 0));
    let empty = shape("abc", &FontStack::new(), Direction::Ltr);
    assert!(empty.glyphs.is_empty());
    assert_eq!(empty.missing_chars, ['a', 'b', 'c']);
}

#[test]
fn bidi_runs_are_in_visual_order() {
    let text = "abc אבג def";
    let runs = reorder_bidi(text, None);
    assert_eq!(runs.len(), 3, "{runs:?}");
    assert_eq!(runs[1].direction, Direction::Rtl);
    assert_eq!(&text[runs[1].range.clone()], "אבג");
    assert_eq!(runs[0].level, 0);
    assert_eq!(runs[1].level, 1);

    let text = "אבג abc";
    let runs = reorder_bidi(text, None);
    let first = runs.first().expect("run");
    let last = runs.last().expect("run");
    assert_eq!(first.direction, Direction::Ltr);
    assert_eq!(&text[first.range.clone()], "abc");
    assert_eq!(last.direction, Direction::Rtl);
    assert!(text[last.range.clone()].contains("אבג"));

    // A forced LTR base keeps the Hebrew word as an RTL run on the left.
    let runs = reorder_bidi("אבג abc", Some(Direction::Ltr));
    assert_eq!(runs.first().map(|r| r.direction), Some(Direction::Rtl));
    let runs = reorder_bidi("abc", Some(Direction::Rtl));
    assert_eq!(runs.first().map(|r| r.level), Some(2));
    // Two paragraphs keep their logical order.
    let runs = reorder_bidi("abc\nאבג", None);
    assert_eq!(runs.len(), 2);
    assert_eq!(runs[1].direction, Direction::Rtl);
}

#[test]
fn line_breaks_follow_uax14_and_kinsoku() {
    let breaks = line_break_opportunities("Hello world");
    let pairs: Vec<(usize, bool)> = breaks.iter().map(|b| (b.offset, b.mandatory)).collect();
    assert_eq!(pairs, [(6, false), (11, true)]);
    let breaks = line_break_opportunities("a\nb");
    assert_eq!(
        breaks.first().map(|b| (b.offset, b.mandatory)),
        Some((2, true))
    );

    let text = "日本語。テスト（例）です、ァ";
    let breaks = line_break_opportunities(text);
    assert!(breaks.len() > 3);
    for b in &breaks {
        let next = text[b.offset..].chars().next();
        let prev = text[..b.offset].chars().next_back();
        if b.offset < text.len() {
            assert!(
                !next.is_some_and(|c| "。）、ァ".contains(c)),
                "break before {next:?}"
            );
            assert!(prev != Some('（'), "break after （");
        }
    }
    // A break between two ideographs is allowed.
    assert!(breaks.iter().any(|b| b.offset == "日".len()));
}

#[test]
fn cjk_kinsoku_indivisible_strictness_and_keep_all() {
    use weavon_font::{
        LineBreakStrictness, WordBreak, is_indivisible_pair, is_no_line_end, is_no_line_start,
        line_break_opportunities_with,
    };

    // Simplified Chinese curly quotes, middle dot, and indivisible dashes/ellipses.
    let zh = "中文“引文”阿尔伯特·爱因斯坦——测试……结束！？";
    let breaks = line_break_opportunities(zh);
    for b in &breaks {
        if b.offset == zh.len() {
            continue;
        }
        let prev = zh[..b.offset].chars().next_back().unwrap();
        let next = zh[b.offset..].chars().next().unwrap();
        assert!(
            !is_no_line_start(next, LineBreakStrictness::Normal),
            "forbidden line start {next:?} after {prev:?}"
        );
        assert!(
            !is_no_line_end(prev),
            "forbidden line end {prev:?} before {next:?}"
        );
        assert!(
            !is_indivisible_pair(prev, next),
            "split indivisible pair ({prev:?}, {next:?})"
        );
    }
    // Never splits inside ——, ……, or ！？.
    let dash_mid = zh.find("——").unwrap() + '—'.len_utf8();
    assert!(!breaks.iter().any(|b| b.offset == dash_mid));
    let ellip_mid = zh.find("……").unwrap() + '…'.len_utf8();
    assert!(!breaks.iter().any(|b| b.offset == ellip_mid));
    let div_mid = zh.find("！？").unwrap() + '！'.len_utf8();
    assert!(!breaks.iter().any(|b| b.offset == div_mid));
    // Allows breaking before opening “ and after closing ” in CJK context (Unicode 15.1 LB19a).
    let open_q = zh.find('“').unwrap();
    let after_close_q = zh.find('”').unwrap() + '”'.len_utf8();
    assert!(breaks.iter().any(|b| b.offset == open_q));
    assert!(breaks.iter().any(|b| b.offset == after_close_q));

    // Japanese iteration marks, small kana (ヵ/ヶ), and currency prefixes.
    let ja = "人々々￥100円ヶ所";
    let ja_breaks = line_break_opportunities(ja);
    for b in &ja_breaks {
        if b.offset == ja.len() {
            continue;
        }
        let prev = ja[..b.offset].chars().next_back().unwrap();
        let next = ja[b.offset..].chars().next().unwrap();
        assert!(!matches!(next, '々' | 'ヶ'), "broke before {next:?}");
        assert_ne!(prev, '￥', "broke after ￥");
    }

    // Loose relaxes small kana and iteration marks; Strict forbids wave dash at line start.
    let kana_sample = "人々っ〜波";
    let loose =
        line_break_opportunities_with(kana_sample, LineBreakStrictness::Loose, WordBreak::Normal);
    let strict =
        line_break_opportunities_with(kana_sample, LineBreakStrictness::Strict, WordBreak::Normal);
    let iter_pos = kana_sample.find('々').unwrap();
    let wave_pos = kana_sample.find('〜').unwrap();
    assert!(loose.iter().any(|b| b.offset == iter_pos));
    assert!(!strict.iter().any(|b| b.offset == iter_pos));
    assert!(!strict.iter().any(|b| b.offset == wave_pos));

    // Korean word-break: keep-all (KLReq word-based wrapping) breaks only at spaces.
    let ko = "한국어 레이아웃 테스트입니다.";
    let ko_normal =
        line_break_opportunities_with(ko, LineBreakStrictness::Normal, WordBreak::Normal);
    let ko_keep_all =
        line_break_opportunities_with(ko, LineBreakStrictness::Normal, WordBreak::KeepAll);
    assert!(ko_normal.len() > ko_keep_all.len());
    let keep_offsets: Vec<usize> = ko_keep_all.iter().map(|b| b.offset).collect();
    let expected_spaces: Vec<usize> = ko
        .match_indices(' ')
        .map(|(i, _)| i + 1)
        .chain(std::iter::once(ko.len()))
        .collect();
    assert_eq!(keep_offsets, expected_spaces);
}

#[test]
fn complex_scripts_are_detected() {
    assert_eq!(needs_complex_shaper('क'), Some("Devanagari"));
    assert_eq!(needs_complex_shaper('ก'), Some("Thai"));
    assert_eq!(needs_complex_shaper('ក'), Some("Khmer"));
    assert_eq!(needs_complex_shaper('த'), Some("Tamil"));
    assert_eq!(needs_complex_shaper('ම'), Some("Sinhala"));
    assert_eq!(needs_complex_shaper('A'), None);
    assert_eq!(needs_complex_shaper('ب'), None);
    assert_eq!(needs_complex_shaper('日'), None);
}

#[test]
fn malformed_fonts_give_errors() {
    assert!(Face::parse(&[], &LIMITS).is_err());
    assert_eq!(
        Face::parse(b"wOFF0000", &LIMITS).err(),
        Some(FontError::BadMagic(0x774F_4646))
    );
    assert_eq!(
        Face::parse(b"ttcf\0\0\0\0", &LIMITS).err(),
        Some(FontError::BadCollection("the version is not 1.0 or 2.0"))
    );
    let mut many = vec![0, 1, 0, 0, 0xFF, 0xFF];
    many.extend([0; 6]);
    assert_eq!(
        Face::parse(&many, &LIMITS).err(),
        Some(FontError::TooManyTables(0xFFFF))
    );
    let mut short = vec![0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
    short.extend(b"head");
    short.extend([0, 0, 0, 0, 0, 0, 0, 12, 0xFF, 0xFF, 0xFF, 0xFF]);
    assert_eq!(
        Face::parse(&short, &LIMITS).err(),
        Some(FontError::Truncated(*b"head"))
    );
    let err = Face::parse(&ARIMO_REGULAR[..200], &LIMITS).expect_err("error");
    assert!(!err.to_string().is_empty());
}

/// Exercises every public lookup of a font that may be damaged.
fn exercise(data: &[u8]) {
    let Ok(face) = Face::parse(data, &LIMITS) else {
        return;
    };
    let _ = face.metrics();
    let _ = face.family_name();
    let _ = face.postscript_name();
    let n = face.num_glyphs();
    for g in (0..n.saturating_add(2)).step_by(7) {
        let g = GlyphId(g);
        let _ = face.advance(g);
        let _ = face.lsb(g);
        let _ = face.bbox(g);
        let _ = face.kern(g, GlyphId(g.0.wrapping_add(1)));
        let _ = face.gsub_single(*b"init", g);
        let _ = face.outline(g, &mut Counter::default());
    }
    let used = glyph_set(&face, "Aé Ω∑ אב ﬁ 01");
    if let Ok(subset) = subset(&face, &used) {
        let sub = Face::parse(&subset.bytes, &LIMITS).expect("a subset always parses");
        for g in 0..sub.num_glyphs() {
            let _ = sub.outline(GlyphId(g), &mut Counter::default());
        }
    }
}

#[test]
fn truncated_and_corrupted_fonts_never_panic() {
    let base = COUSINE_REGULAR;
    for len in (0..base.len()).step_by(251) {
        exercise(&base[..len]);
    }
    // A small deterministic generator for the corrupted bytes.
    let mut state = 0x2545_F491_4F6C_DD1Du64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for _ in 0..300 {
        let mut data = base.to_vec();
        for _ in 0..12 {
            let pos = (next() as usize) % data.len();
            data[pos] = next() as u8;
        }
        // Corrupt the table directory more often: it holds the offsets.
        let pos = (next() as usize) % 200;
        data[pos] = next() as u8;
        exercise(&data);
    }
}

/// Reads a system font collection, or `None` when it is not on disk.
fn system_collection(paths: &[&str]) -> Option<Vec<u8>> {
    paths.iter().find_map(|path| std::fs::read(path).ok())
}

#[test]
fn system_truetype_collections_select_subset_and_extract_faces() {
    // Menlo (macOS) has Regular, Bold, Italic and Bold Italic TrueType faces.
    let Some(data) = system_collection(&["/System/Library/Fonts/Menlo.ttc"]) else {
        return;
    };
    let collection = weavon_font::Collection::parse(&data, &LIMITS).unwrap();
    assert!(collection.is_collection() && collection.len() >= 4);
    let bold = collection.best_match(weavon_font::FaceStyle::BOLD).unwrap();
    let regular = collection
        .best_match(weavon_font::FaceStyle::REGULAR)
        .unwrap();
    assert_ne!(bold, regular);
    let face = collection.face(bold).unwrap();
    assert!(face.style().is_bold() && !face.style().italic);
    assert_eq!(face.outline_format(), OutlineFormat::TrueType);
    let mut used = GlyphSet::new();
    for c in "Weavon TTC".chars() {
        if let Some(g) = face.glyph(c) {
            used.entry_or_default(g).push(c);
        }
    }
    assert_eq!(used.len(), 9);
    let subset = subset(&face, &used).unwrap();
    let sub = Face::parse(&subset.bytes, &LIMITS).unwrap();
    assert!(sub.style().is_bold());
    let alone = face.standalone_sfnt().unwrap();
    let alone = Face::parse(&alone, &LIMITS).unwrap();
    assert_eq!(alone.postscript_name(), face.postscript_name());
    assert_eq!(alone.glyph('W'), face.glyph('W'));
}

#[test]
fn system_cid_keyed_cff_collections_map_glyphs_to_cids() {
    // Hiragino (macOS) collections have CID-keyed CFF faces.
    let Some(data) = system_collection(&[
        "/System/Library/Fonts/Hiragino Sans GB.ttc",
        "/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc",
    ]) else {
        return;
    };
    let collection = weavon_font::Collection::parse(&data, &LIMITS).unwrap();
    let face = collection
        .face(
            collection
                .best_match(weavon_font::FaceStyle::REGULAR)
                .unwrap(),
        )
        .unwrap();
    assert_eq!(face.outline_format(), OutlineFormat::Cff);
    assert!(face.is_cid_keyed_cff());
    let cids = face.cid_map().unwrap();
    assert_eq!(cids.len(), usize::from(face.num_glyphs()));
    let han = face.glyph('中').unwrap();
    assert!(cids[usize::from(han.0)] > 0);
    let alone = face.standalone_sfnt().unwrap();
    assert_eq!(&alone[..4], b"OTTO");
    let alone = Face::parse(&alone, &LIMITS).unwrap();
    assert_eq!(alone.cid_map(), Some(cids));
}
