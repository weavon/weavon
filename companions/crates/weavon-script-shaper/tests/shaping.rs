//! One generated font for each shaping rule.
pub mod common;
use common::*;
use weavon_script_shaper::*;

type Row = (u16, usize, i32, i32, i32);
/// Every glyph is 500 units wide. Mark classes come from Unicode.
fn face(map: &[(char, u16)], extra: Vec<(Tag, Bytes)>) -> Bytes {
    let mut tables = vec![
        (*b"cmap", cmap(map)),
        (*b"GDEF", words(&[1, 0, 0, 0, 0, 0])),
    ];
    tables.extend(extra);
    sfnt(tables)
}
fn gsub(lookups: Vec<(Tag, Bytes)>) -> (Tag, Bytes) {
    (*b"GSUB", tagged(lookups))
}
/// Lookups for one script, each with its own feature.
fn gsub_for(script: &Tag, lookups: Vec<(Tag, Bytes)>) -> (Tag, Bytes) {
    let (tags, tables): (Vec<_>, _) = lookups.into_iter().unzip();
    let features = tags.into_iter().zip((0..).map(|i| vec![i]));
    let features = features.collect::<Vec<_>>();
    (*b"GSUB", layout_for(script, &features, tables))
}
fn shaped(data: &[u8], text: &str) -> Shaped {
    let f = &mut fuel();
    let font = Font::parse(data, f).unwrap();
    font.shape(text, &Options::default(), f).unwrap()
}
fn rows(data: &[u8], text: &str) -> Vec<Row> {
    let glyphs = shaped(data, text).glyphs;
    let row = |g: &Glyph| (g.id, g.start, g.advance, g.x, g.y);
    glyphs.iter().map(row).collect()
}
fn ids(data: &[u8], text: &str) -> Vec<u16> {
    rows(data, text).iter().map(|r| r.0).collect()
}

#[test]
fn a_space_that_the_font_lacks_keeps_its_unicode_width() {
    let font = face(&[(' ', 3), ('a', 1), ('\u{2010}', 4)], vec![]);
    let text = "\u{2003}\u{2002}\u{2004}\u{2009}\u{200a}\u{202f}\u{205f}\u{a0}\u{2007}\u{2011}";
    let widths = rows(&font, text)
        .iter()
        .map(|r| (r.0, r.2))
        .collect::<Vec<_>>();
    let expected = [
        (3, 1000),
        (3, 500),
        (3, 333),
        (3, 200),
        (3, 63),
        (3, 250),
        (3, 222),
        (3, 500),
        (3, 500),
        (4, 500),
    ];
    assert_eq!(widths, expected);
    let own = face(&[(' ', 3), ('\u{2003}', 5)], vec![]);
    assert_eq!(rows(&own, "\u{2003}"), [(5, 0, 500, 0, 0)]);
}

fn devanagari() -> Vec<(char, u16)> {
    let letters = "किऱ्ंᳵॅअ◌";
    letters.chars().zip(1..).collect()
}
const CIRCLE: u16 = 10;

#[test]
fn a_sign_without_a_letter_gets_a_dotted_circle() {
    let font = face(&devanagari(), vec![]);
    assert_eq!(ids(&font, "ि"), [2, CIRCLE]);
    assert_eq!(ids(&font, "ं"), [CIRCLE, 6]);
    assert_eq!(ids(&font, "र्ि"), [2, CIRCLE, 3, 4]);
    assert_eq!(ids(&font, "क़़़"), [1, 5, 5, CIRCLE, 5]);
    assert_eq!(ids(&font, "किंं"), [2, 1, 6, 6]);
}

#[test]
fn a_vowel_sequence_that_unicode_discourages_has_no_dotted_circle() {
    let font = face(&devanagari(), vec![]);
    assert_eq!(ids(&font, "अॅ"), [9, 8]);
    assert_eq!(ids(&font, "अ\u{200d}ॅ"), [9, 8]);
}

#[test]
fn a_superscript_digit_after_a_stop_has_no_dotted_circle() {
    let font = face(&[('க', 1), ('.', 2), ('²', 3), ('◌', CIRCLE)], vec![]);
    assert_eq!(ids(&font, "க.² க²"), [1, 2, 3, 0, 1, 3]);
}

#[test]
fn a_stacking_sign_shares_the_syllable_of_the_next_letter() {
    let font = face(&devanagari(), vec![]);
    let runs = itemize("ᳵकि", None, &mut fuel()).unwrap();
    assert_eq!(
        runs.iter().map(|r| r.script).collect::<Vec<_>>(),
        [*b"deva"]
    );
    assert_eq!(ids(&font, "ᳵकि"), [2, 7, 1]);
    assert_eq!(ids(&font, "ᳵि"), [7, 2, CIRCLE]);
}

#[test]
fn a_later_left_vowel_sign_goes_further_left() {
    let font = face(&[('ക', 1), ('െ', 2), ('േ', 3)], vec![]);
    assert_eq!(ids(&font, "കെേ"), [3, 2, 1]);
}

#[test]
fn a_mark_and_a_leading_joiner_share_the_run_of_the_base() {
    let runs = itemize("\u{200d}\u{25cc}\u{93f}", None, &mut fuel()).unwrap();
    assert_eq!(runs.len(), 1);
    assert_eq!(
        (runs[0].start, runs[0].end, runs[0].script),
        (0, 9, *b"deva")
    );
    let font = face(&devanagari(), vec![]);
    assert_eq!(rows(&font, "\u{200d}\u{25cc}\u{93f}")[0].1, 0);
}

#[test]
fn syriac_alaph_has_three_more_forms() {
    let forms = [
        (*b"isol", 11),
        (*b"fina", 12),
        (*b"fin2", 13),
        (*b"fin3", 14),
        (*b"med2", 15),
    ];
    let lookups = forms.map(|(tag, id)| (tag, lookup(1, 0, single(1, id))));
    let table = gsub_for(b"syrc", lookups.to_vec());
    let map = [('ܐ', 1), ('ܒ', 2), ('ܕ', 3), ('ܙ', 4)];
    let font = face(&map, vec![table]);
    assert_eq!(ids(&font, "ܐ"), [11]);
    assert_eq!(ids(&font, "ܒܐ"), [12, 2]);
    assert_eq!(ids(&font, "ܙܐ"), [13, 4]);
    assert_eq!(ids(&font, "ܕܐ"), [14, 3]);
    assert_eq!(ids(&font, "ܒܐܒ"), [2, 15, 2]);
    assert_eq!(ids(&font, "ܙܐܒ"), [2, 11, 4]);
}

#[test]
fn a_joiner_keeps_arabic_letters_apart_and_latin_letters_together() {
    let map = [('ل', 1), ('م', 2), ('f', 3), ('i', 4), ('\u{200d}', 5)];
    let pairs = vec![
        (*b"liga", lookup(4, 0, lig(&[1, 2], 11))),
        (*b"liga", lookup(4, 0, lig(&[3, 4], 12))),
    ];
    let font = face(&map, vec![gsub(pairs)]);
    assert_eq!(ids(&font, "لم"), [11]);
    assert_eq!(ids(&font, "ل\u{200d}م"), [2, 1]);
    assert_eq!(ids(&font, "f\u{200d}i"), [12]);
}

#[test]
fn arabic_calt_and_rclt_run_as_one_stage() {
    let lookups = vec![
        (*b"rclt", lookup(1, 0, single(5, 6))),
        (*b"calt", lookup(1, 0, single(1, 5))),
    ];
    let font = face(&[('د', 1), ('a', 1)], vec![gsub(lookups)]);
    assert_eq!(ids(&font, "د"), [5]);
}

#[test]
fn conjoining_jamo_skip_calt() {
    let lookups = vec![(*b"calt", lookup(1, 0, single(1, 5)))];
    let font = face(&[('\u{1100}', 1), ('a', 1)], vec![gsub(lookups)]);
    assert_eq!(ids(&font, "\u{1100}"), [1]);
    assert_eq!(ids(&font, "a"), [5]);
}

#[test]
fn a_tone_mark_stands_before_its_syllable_or_a_dotted_circle() {
    let map = [('가', 1), ('\u{1100}', 2), ('\u{302e}', 3), ('◌', 4)];
    let font = face(&map, vec![]);
    assert_eq!(ids(&font, "가\u{302e}"), [3, 1]);
    assert_eq!(ids(&font, "가\u{302e}\u{302e}"), [3, 1, 3, 4]);
    assert_eq!(ids(&font, "\u{1100}\u{302e}"), [2, 3, 4]);
}

fn kerned(map: &[(char, u16)]) -> Bytes {
    let kern = words(&[0, 1, 0, 20, 1, 1, 0, 0, 0, 1, 2, (-51i16) as u16]);
    face(map, vec![(*b"kern", kern)])
}
#[test]
fn a_kern_pair_is_split_between_its_glyphs() {
    let latin = kerned(&[('a', 1), ('b', 2), ('\u{301}', 3)]);
    let apart = [(1, 0, 474, 0, 0), (2, 1, 475, -25, 0)];
    assert_eq!(rows(&latin, "ab"), apart);
    let marked = [(1, 0, 474, 0, 0), (3, 0, 0, -500, 0), (2, 3, 475, -25, 0)];
    assert_eq!(rows(&latin, "a\u{301}b"), marked);
    let hebrew = kerned(&[('א', 1), ('ב', 2)]);
    let mirrored = [(1, 2, 474, 0, 0), (2, 0, 475, -25, 0)];
    assert_eq!(rows(&hebrew, "בא"), mirrored);
}

#[test]
fn a_mark_without_anchors_stands_over_the_letter_before_it() {
    let font = face(&[('a', 1), ('\u{301}', 2)], vec![]);
    assert_eq!(
        rows(&font, "a\u{301}"),
        [(1, 0, 500, 0, 0), (2, 0, 0, -500, 0)]
    );
}

#[test]
fn a_mark_with_a_single_decomposition_uses_it() {
    let font = face(&[('a', 1), ('\u{300}', 2)], vec![]);
    assert_eq!(ids(&font, "a\u{340}"), [1, 2]);
}

#[test]
fn hebrew_and_arabic_marks_follow_the_order_of_type_design() {
    let hebrew = [('ש', 1), ('\u{5b0}', 2), ('\u{5bc}', 3), ('\u{5c1}', 4)];
    let font = face(&hebrew, vec![]);
    assert_eq!(ids(&font, "ש\u{5b0}\u{5bc}\u{5c1}"), [2, 3, 4, 1]);
    let hebrew = [('ל', 1), ('\u{5b7}', 2), ('\u{5b4}', 3), ('\u{5bd}', 4)];
    let font = face(&hebrew, vec![]);
    assert_eq!(ids(&font, "ל\u{5b4}\u{5b7}\u{5bd}"), [3, 4, 2, 1]);
    assert_eq!(ids(&font, "ל\u{5b4}\u{5bd}"), [4, 3, 1]);
    let arabic = [('ب', 1), ('\u{64e}', 2), ('\u{651}', 3)];
    let font = face(&arabic, vec![]);
    assert_eq!(ids(&font, "ب\u{64e}\u{651}"), [2, 3, 1]);
}

#[test]
fn a_filter_without_a_mark_set_hides_nothing() {
    let mut rule = lookup(4, 16, lig(&[1, 2], 11));
    let end = rule.len() - lig(&[1, 2], 11).len();
    set(&mut rule, end - 2, 7);
    let map = [('a', 1), ('b', 2), ('\u{301}', 3)];
    let font = face(&map, vec![gsub(vec![(*b"liga", rule)])]);
    assert_eq!(ids(&font, "ab"), [11]);
    assert_eq!(ids(&font, "a\u{301}b"), [1, 3, 2]);
}

#[test]
fn a_context_does_not_call_a_reverse_lookup() {
    let context = table(&[3, 1, 1, 0, 0, 1], vec![(6, cov(&[1]))]);
    let reverse = table(&[1, 0, 0, 0, 1, 9], vec![(2, cov(&[1]))]);
    let lists = vec![lookup(5, 0, context), lookup(8, 0, reverse)];
    let nested = layout(&[(*b"liga", vec![0])], lists.clone());
    let font = face(&[('a', 1)], vec![(*b"GSUB", nested)]);
    assert_eq!(ids(&font, "a"), [1]);
    let direct = layout(&[(*b"liga", vec![1])], lists);
    let font = face(&[('a', 1)], vec![(*b"GSUB", direct)]);
    assert_eq!(ids(&font, "a"), [9]);
}

/// Add a feature variation that applies when the first axis is in `range`.
fn varied(mut base: Bytes, range: [i16; 2], lookup: u16) -> Bytes {
    for at in [4, 6, 8] {
        let offset = u16::from_be_bytes([base[at], base[at + 1]]);
        set(&mut base, at, offset + 4)
    }
    set(&mut base, 2, 1);
    let end = base.len() as u16 + 4;
    base.splice(10..10, words(&[0, end]));
    base.extend(words(&[1, 0, 0, 1, 0, 16, 0, 30]));
    base.extend(words(&[1, 0, 6, 1, 0, range[0] as u16, range[1] as u16]));
    base.extend(words(&[1, 0, 1, 0, 0, 12, 0, 1, lookup]));
    base
}
#[test]
fn feature_variations_apply_at_the_default_instance() {
    let lookups = vec![lookup(1, 0, single(1, 5)), lookup(1, 0, single(1, 6))];
    let base = layout(&[(*b"liga", vec![0])], lookups);
    let glyph = |range| {
        let table = varied(base.clone(), range, 1);
        ids(&face(&[('a', 1)], vec![(*b"GSUB", table)]), "a")[0]
    };
    assert_eq!(glyph([-8192, 8192]), 6);
    assert_eq!(glyph([4096, 8192]), 5);
}

#[test]
fn a_script_without_its_syllable_rules_is_reported() {
    let font = face(&[('\u{1780}', 1)], vec![]);
    let reported = |text| shaped(&font, text).unsupported;
    assert_eq!(reported("\u{1780}\u{17d2}\u{1780}"), [*b"khmr"]);
    let tibetan_and_buginese = "\u{f56}\u{f40}\u{fb2} \u{1a15}\u{1a17}";
    assert_eq!(reported(tibetan_and_buginese), [*b"tibt", *b"bugi"]);
    for text in [
        "\u{1780}",
        "เก็บ",
        "ເກັບ",
        "क्षि",
        "a\u{20f0}",
        "ש\u{5c1}\u{5b8}",
    ] {
        assert!(reported(text).is_empty(), "{text}")
    }
}

fn formula(data: &[u8], node: &MathNode<'_>) -> MathBox {
    let f = &mut fuel();
    let font = Font::parse(data, f).unwrap();
    font.math(f).unwrap().layout(node, f).unwrap()
}
#[test]
fn a_stack_is_a_fraction_without_a_rule() {
    use MathNode::*;
    let data = demo();
    let (x, y) = (Atom(13), Atom(14));
    let stack = formula(&data, &Stack(&x, &y));
    let fraction = formula(&data, &Frac(&x, &y));
    assert_eq!((stack.rules.len(), fraction.rules.len()), (0, 1));
    let ids = |b: &MathBox| b.glyphs.iter().map(|g| g.id).collect::<Vec<_>>();
    assert_eq!(ids(&stack), ids(&fraction));
    assert!(stack.glyphs[0].y > stack.glyphs[1].y);
}

#[test]
fn a_root_raises_its_degree_and_leaves_the_radicand_alone() {
    use MathNode::*;
    let data = demo();
    let (x, three) = (Atom(13), Atom(57));
    let plain = formula(&data, &Radical(&x));
    let root = formula(&data, &Root(&three, &x));
    let degree = root.glyphs.iter().find(|g| g.id == 57).unwrap();
    assert!(degree.y > 0 && degree.percent == 60);
    assert_eq!(root.glyphs.len(), plain.glyphs.len() + 1);
    assert_eq!(root.rules[0].width, plain.rules[0].width);
}

#[test]
fn a_style_changes_the_size_of_an_operator_and_of_a_script() {
    use MathNode::*;
    let data = demo();
    let sum = LargeOp {
        glyph: 43,
        lower: None,
        upper: None,
    };
    assert_ne!(formula(&data, &sum).glyphs[0].id, 43);
    let text = Styled(MathStyle::Text, &sum);
    assert_eq!(formula(&data, &text).glyphs[0].id, 43);
    let x = Atom(13);
    let percent = |style| formula(&data, &Styled(style, &x)).glyphs[0].percent;
    let sizes = [
        MathStyle::Display,
        MathStyle::Text,
        MathStyle::Script,
        MathStyle::ScriptScript,
    ];
    assert_eq!(sizes.map(percent), [100, 100, 80, 60]);
}

#[test]
fn a_math_table_can_leave_out_glyph_data() {
    let whole = math();
    let constants = usize::from(u16::from_be_bytes([whole[4], whole[5]]));
    let mut only = words(&[1, 0, 10, 0, 0]);
    only.extend(&whole[constants..constants + 214]);
    let data = sfnt(vec![(*b"MATH", only)]);
    let x = MathNode::Atom(13);
    let b = formula(&data, &MathNode::Delimited(41, &x, 42));
    assert_eq!(
        b.glyphs.iter().map(|g| g.id).collect::<Vec<_>>(),
        [41, 13, 42]
    );
}

#[test]
fn a_reph_needs_a_letter_that_no_joiner_leaves_open() {
    let lookups = vec![
        (*b"rphf", lookup(4, 0, lig(&[3, 4], 11))),
        (*b"half", lookup(4, 0, lig(&[1, 4], 12))),
    ];
    let font = face(&devanagari(), vec![gsub_for(b"dev2", lookups)]);
    assert_eq!(ids(&font, "र्क"), [1, 11]);
    assert_eq!(ids(&font, "र्क्\u{200d}क"), [12, 1, 11]);
    assert_eq!(ids(&font, "र्क्\u{200d}"), [3, 4, 1, 4]);
    assert_eq!(ids(&font, "क्\u{200d}"), [12]);
}

#[test]
fn a_telugu_reph_rule_can_name_the_joiner() {
    let map = [('ర', 1), ('్', 2), ('\u{200d}', 3), ('ప', 4)];
    let lookups = vec![(*b"rphf", lookup(4, 0, lig(&[1, 2, 3], 11)))];
    let font = face(&map, vec![gsub_for(b"tel2", lookups)]);
    assert_eq!(ids(&font, "ర్\u{200d}ప"), [4, 11]);
    assert_eq!(ids(&font, "ర్ప"), [1, 2, 4]);
}

#[test]
fn gurmukhi_ii_follows_a_bindi_without_a_dotted_circle() {
    let map = [('ਕ', 1), ('\u{a02}', 2), ('ੀ', 3), ('ਾ', 4), ('◌', 5)];
    let font = face(&map, vec![]);
    assert_eq!(ids(&font, "ਕ\u{a02}ੀ"), [1, 2, 3]);
    assert_eq!(ids(&font, "ਕ\u{a02}ਾ"), [1, 2, 5, 4]);
}

#[test]
fn yakash_is_the_base_of_its_syllable() {
    let map = [('ਕ', 1), ('੍', 2), ('ਯ', 3), ('ੵ', 4)];
    let lookups = vec![(*b"pstf", lookup(4, 0, lig(&[2, 3], 11)))];
    let font = face(&map, vec![gsub_for(b"gur2", lookups)]);
    assert_eq!(ids(&font, "ਕ੍ਯ"), [1, 11]);
    assert_eq!(ids(&font, "ਕ੍ਯੵ"), [1, 2, 3, 4]);
}

#[test]
fn a_letter_below_a_kannada_stacker_follows_the_vowel_sign() {
    let map = [('\u{cf1}', 1), ('ಮ', 2), ('ೆ', 3), ('್', 4)];
    let lookups = vec![(*b"blwf", lookup(4, 0, lig(&[4, 2], 11)))];
    let font = face(&map, vec![gsub_for(b"knd2", lookups)]);
    assert_eq!(ids(&font, "\u{cf1}ಮೆ"), [1, 3, 2]);
}

#[test]
fn a_non_joiner_stops_the_contexts_of_syllable_features() {
    let context = table(
        &[3, 1, 0, 1, 0, 0, 1, 0, 1],
        vec![(4, cov(&[2])), (8, cov(&[4]))],
    );
    for (feature, joined) in [(*b"psts", 4), (*b"calt", 9)] {
        let lists = vec![lookup(6, 0, context.clone()), lookup(1, 0, single(4, 9))];
        let table = layout_for(b"dev2", &[(feature, vec![0])], lists);
        let map = [('क', 1), ('\u{93e}', 2), ('\u{200c}', 3), ('\u{902}', 4)];
        let font = face(&map, vec![(*b"GSUB", table)]);
        assert_eq!(ids(&font, "का\u{902}"), [1, 2, 9]);
        assert_eq!(ids(&font, "का\u{200c}\u{902}"), [1, 2, joined]);
    }
}

#[test]
fn a_long_run_costs_as_much_per_letter_as_a_short_one() {
    let join = lookup(4, 0, lig(&[1, 2], 7));
    let split = lookup(2, 0, seq(7, &[3, 4, 5]));
    let font = sfnt(vec![gsub(vec![(*b"ccmp", join), (*b"liga", split)])]);
    let steps = |count: usize| {
        let f = &mut Fuel::new(1 << 28, 1 << 40, 32);
        let face = Font::parse(&font, f).unwrap();
        let before = f.steps_left();
        let shaped = face.shape(&"AB".repeat(count), &options(), f).unwrap();
        assert_eq!(shaped.glyphs.len(), 3 * count);
        before - f.steps_left()
    };
    assert!(steps(8_000) < 9 * steps(1_000))
}
