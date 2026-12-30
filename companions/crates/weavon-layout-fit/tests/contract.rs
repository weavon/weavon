use weavon_layout_fit::*;
use weavon_office_metrics::LineMetrics;
#[path = "../../../tests/heap.rs"]
mod heap;
#[derive(Clone, Copy, PartialEq)]
enum Context {
    None,
    Joining,
    Kerning,
}
#[derive(Clone, Copy)]
struct Font {
    ascent: i16,
    ink: bool,
    context: Context,
}
const PLAIN: Font = Font {
    ascent: 750,
    ink: false,
    context: Context::None,
};
fn em(style: &TextStyle<'_>) -> i64 {
    (style.size * SP_PER_PT as f64) as i64
}
impl Shaper for Font {
    fn shape_segment(
        &mut self,
        text: &str,
        style: &TextStyle<'_>,
        dir: TextDirection,
        _: Option<&str>,
        f: &mut Fuel,
    ) -> Result<BoundedVec<ShapedGlyph>> {
        let em = em(style);
        let arabic = |c: Option<&(usize, char)>| c.is_some_and(|c| matches!(c.1, 'ا'..='ي'));
        let chars: Vec<_> = text.char_indices().collect();
        let mut glyphs = BoundedVec::new();
        let mut cluster = 0;
        for (k, &(at, c)) in chars.iter().enumerate() {
            let mark = matches!(c, '\u{301}' | '\u{200d}' | '\u{e0100}'..='\u{e01ef}');
            if !mark {
                cluster = at as u32;
            }
            let wide = matches!(c, '\u{3000}'..='\u{9fff}' | '\u{ff00}'..='\u{ff60}');
            let before = k.checked_sub(1).map(|k| chars[k].1);
            let advance = match (self.context, c) {
                _ if mark => 0,
                (Context::Joining, _) if arabic(chars.get(k)) && arabic(chars.get(k + 1)) => em / 4,
                (Context::Kerning, 'V') if before == Some(' ') => em / 2 + em / 10,
                _ if wide => em,
                (_, ' ') => em / 4,
                _ => em / 2,
            };
            glyphs.push(
                ShapedGlyph {
                    glyph_id: (c as u32 % 65000 + 1) as u16,
                    cluster_byte: cluster,
                    x_advance_sp: Sp(advance),
                    x_offset_sp: Sp::ZERO,
                    y_offset_sp: Sp::ZERO,
                    is_breakable_space: c == ' ',
                    is_cjk_ideograph: wide,
                },
                f,
            )?;
        }
        if dir == TextDirection::Rtl {
            glyphs.reverse();
        }
        Ok(glyphs)
    }
    fn line_box(
        &mut self,
        style: &TextStyle<'_>,
        compat: &Compat,
        _: bool,
        f: &mut Fuel,
    ) -> Result<LineBox> {
        f.step(1)?;
        Ok(LineMetrics {
            units_per_em: 1000.try_into().unwrap(),
            ascent: self.ascent as _,
            descent: 250,
            leading: 0,
        }
        .line_box(style.size, compat))
    }
    fn glyph_ink(
        &mut self,
        style: &TextStyle<'_>,
        g: &ShapedGlyph,
        _: &mut Fuel,
    ) -> Result<Option<BboxSp>> {
        let em = em(style);
        Ok((self.ink && g.x_advance_sp.0 > 0).then(|| {
            BboxSp::new(Sp(0), Sp(-em * 7 / 10), g.x_advance_sp, Sp(em * 9 / 10)).unwrap()
        }))
    }
    fn font_metrics_digest(&self) -> Digest32 {
        Sha256::digest(b"layout-sample-font")
    }
}

fn pt(n: i64) -> Sp {
    Sp(n * SP_PER_PT)
}
fn input(language: Language, width: Sp, height: Sp, blocks: Vec<Block>) -> ValidatedFit {
    let margins = PageMarginsSp {
        left: Sp::ZERO,
        right: Sp::ZERO,
        top: Sp::ZERO,
        bottom: Sp::ZERO,
    };
    let mut policy = Policy::new(pt(10), PLAIN.font_metrics_digest());
    policy.mirror_spreads = language == Language::Ar;
    ValidatedFit {
        source: b"layout sample".to_vec(),
        revision: "v1".into(),
        generation: 1,
        language,
        target: 1,
        design: Design {
            spread: SpreadLayout {
                page_width: width,
                page_height: height,
                left_page_margins: margins,
                right_page_margins: margins,
                direction: TextDirection::Ltr,
            },
            capacities: vec![height],
            anchors: vec![],
        },
        policy,
        blocks,
        candidates: vec![],
    }
}
fn text(language: Language, s: &str) -> Block {
    Block::Paragraph(Paragraph::literal(language, s))
}
fn content(language: Language, content: Vec<Inline>) -> Paragraph {
    Paragraph { language, content }
}
fn literal(s: &str) -> Inline {
    Inline::Literal(s.into())
}
fn ruby(base: &str, reading: &str) -> Inline {
    Inline::Ruby {
        base: base.into(),
        reading: reading.into(),
    }
}
fn cell(paragraph: Paragraph) -> Cell {
    Cell {
        span: 1,
        paragraph,
        inset: Sp::ZERO,
        nested: None,
    }
}
fn solve_with(i: &ValidatedFit, d: &Domain, mut font: Font, f: &mut Fuel) -> Result<Fit> {
    let mut label_font = font;
    let mut labels = ShaperLabels {
        shaper: &mut label_font,
        language: i.language,
        compat: Compat::default(),
        grid_600dpi: false,
    };
    fit(i, d, &mut font, &mut labels, f)
}
fn run(i: &ValidatedFit, font: Font) -> Result<Fit> {
    let fuel = &mut Fuel::new(1_500_000_000, 1_500_000_000, 96);
    solve_with(i, &Domain::default(), font, fuel)
}
/// Page count of a fit that meets its target, or the reason it does not.
fn pages(r: Result<Fit>) -> std::result::Result<usize, String> {
    match r {
        Ok(Fit::Feasible { frame, .. }) => Ok(frame.pages.len()),
        Ok(Fit::TooFull { witness, .. }) => Err(format!(
            "TooFull min_pages={} reduction_sp={}",
            witness.minimum_achievable_pages, witness.required_reduction_sp
        )),
        Err(e) => Err(format!("{e:?}")),
    }
}
fn lines(r: Result<Fit>) -> std::result::Result<Vec<(String, f64)>, String> {
    let fit = r.map_err(|e| format!("{e:?}"))?;
    let placed = fit.frame().pages.iter().flat_map(|p| &p.placements);
    Ok(placed
        .filter_map(|p| match &p.unit.content {
            Content::Text(l) => Some((l.logical.clone(), l.width.0 as f64 / SP_PER_PT as f64)),
            _ => None,
        })
        .collect())
}
fn japanese(s: &str, width: i64) -> std::result::Result<Vec<String>, String> {
    let i = input(
        Language::Ja,
        pt(width),
        pt(400),
        vec![text(Language::Ja, s)],
    );
    lines(run(&i, PLAIN)).map(|v| v.into_iter().map(|l| l.0).collect())
}

#[test]
fn m1_a_paragraph_does_not_open_with_a_short_line() {
    let i = input(
        Language::Ja,
        pt(100),
        pt(400),
        vec![text(Language::Ja, &"山".repeat(41))],
    );
    let widths: Vec<_> = lines(run(&i, PLAIN)).unwrap().iter().map(|l| l.1).collect();
    assert_eq!(widths.len(), 5);
    assert!(
        widths[..4].iter().all(|&w| w >= 80.),
        "four full lines and one kanji are legal, got {widths:?}"
    );
}

#[test]
fn m2_every_legal_break_is_searched_before_too_full() {
    // Two 10 pt lines and one 5 pt ruby band fill the page. Each paragraph has a
    // legal break that keeps both ruby bases on one line.
    let mut lost = Vec::new();
    for (story, ruby_at) in [("雨山東京川空", 2), ("雨山川空東京花鳥風", 4)] {
        let kanji: Vec<_> = story.chars().map(String::from).collect();
        let build = |cut: usize| {
            let inline = |(k, s): (usize, &String)| match k.wrapping_sub(ruby_at) {
                0 | 1 => ruby(s, "と"),
                _ => literal(s),
            };
            let all: Vec<_> = kanji.iter().enumerate().map(inline).collect();
            let (a, b) = all.split_at(cut);
            let parts = [a, b].into_iter().filter(|p| !p.is_empty());
            let block = |p: &[Inline]| Block::Paragraph(content(Language::Ja, p.to_vec()));
            input(Language::Ja, pt(50), pt(25), parts.map(block).collect())
        };
        assert_eq!(pages(run(&build(4), PLAIN)), Ok(1), "control");
        if let Err(e) = pages(run(&build(kanji.len()), PLAIN)) {
            lost.push((story, e));
        }
    }
    assert!(lost.is_empty(), "{lost:?}");
}

#[test]
fn m3_tight_leading_keeps_ink_that_fits_the_line() {
    let lines = vec![
        text(Language::En, "good dog"),
        text(Language::En, "good dog"),
    ];
    let i = input(Language::En, pt(100), pt(22), lines);
    let d = Domain {
        leading: Axis::fixed(90, 100),
        ..Domain::default()
    };
    let tall = Font {
        ascent: 950,
        ..PLAIN
    };
    let go = |ink| {
        let fuel = &mut Fuel::new(1 << 30, 1 << 30, 96);
        pages(solve_with(&i, &d, Font { ink, ..tall }, fuel))
    };
    assert_eq!(go(false), Ok(1), "control");
    assert_eq!(go(true), Ok(1), "9 pt of ink fits a 10.8 pt line");
}

type Pages = std::result::Result<usize, String>;
fn split(split_rows: bool, language: Language, em: Sp, size: (Sp, Sp), row: Vec<Cell>) -> Pages {
    let grid = if row.len() == 2 {
        vec![vec![400, 400]]
    } else {
        vec![]
    };
    let table = Table {
        rows: vec![row],
        header_rows: 0,
        split_rows,
        widths: vec![size.0],
        grids_twips: grid,
    };
    let mut i = input(language, size.0, size.1, vec![Block::Table(table)]);
    i.policy.em = em;
    pages(run(&i, PLAIN))
}

#[test]
fn m4_permission_to_split_does_not_enlarge_a_whole_row() {
    use Language::Ja;
    let row = || {
        let (a, b) = (ruby("東", "と"), literal("山川空"));
        vec![
            cell(content(Ja, vec![a.clone(), b.clone()])),
            cell(content(Ja, vec![b, a])),
        ]
    };
    let go = |s| split(s, Ja, pt(10), (pt(40), pt(25)), row());
    assert_eq!(go(false), Ok(1), "control");
    assert_eq!(go(true), Ok(1));
}

#[test]
fn m4_line_rounding_does_not_enlarge_a_whole_row() {
    let em = Sp(pt(10).0 + 700);
    let row = || {
        vec![cell(Paragraph::literal(
            Language::En,
            ["aaaa"; 10].join(" "),
        ))]
    };
    let size = (pt(25), Sp(em.0 * 10 + 3277));
    let go = |s| split(s, Language::En, em, size, row());
    assert_eq!(go(false), Ok(1), "control");
    assert_eq!(go(true), Ok(1));
}

#[test]
fn m5_one_float_does_not_exhaust_the_budget() {
    let story = ["river"; 60].join(" ");
    let mut i = input(
        Language::En,
        pt(300),
        pt(400),
        vec![text(Language::En, &story)],
    );
    assert_eq!(pages(run(&i, PLAIN)), Ok(1), "control");
    i.design.anchors.push(Anchor {
        id: "photo".into(),
        page: 1,
        bounds: BboxSp::new(pt(200), pt(0), pt(100), pt(60)).unwrap(),
        alignment: Align::End,
        contour: vec![],
        clip: None,
        connector: vec![],
    });
    assert_eq!(pages(run(&i, PLAIN)), Ok(1));
}

#[test]
fn m6_a_variation_selector_stays_with_its_kanji() {
    let got = japanese("葛\u{e0100}城", 10).unwrap();
    assert_eq!(got, ["葛\u{e0100}", "城"]);
}

#[test]
fn m6_numbers_and_accented_words_stay_whole() {
    let mut split = Vec::new();
    for (s, whole, width) in [
        ("約3.14倍", "3.14", 20),
        ("金10,000円", "10,000", 30),
        ("山cafés川", "cafés", 25),
        ("山it's川", "it's", 20),
    ] {
        let got = japanese(s, width).unwrap();
        if !got.iter().any(|l| l.contains(whole)) {
            split.push(got);
        }
    }
    assert!(split.is_empty(), "{split:?}");
}

#[test]
fn m6_combining_marks_and_emoji_are_accepted() {
    for s in ["cafe\u{301}s山", "山👨\u{200d}👩川"] {
        let got = japanese(s, 40);
        assert!(got.is_ok(), "{s:?} gives {got:?}");
    }
}

#[test]
fn m6_strict_kinsoku_covers_closing_and_opening_marks() {
    let mut bad = String::new();
    for c in "〻〜゠‼⁇⁈⁉｠»｡｣､･ｰﾞﾟゕゖㇰㇷㇿｧｯ)]},.!?%％°℃".chars()
    {
        let got = japanese(&format!("川山{c}"), 20);
        if got.is_ok_and(|l| l.iter().any(|l| l.starts_with(c))) {
            bad.push(c);
        }
    }
    for c in "｟«｢([{$£€¥№".chars() {
        let got = japanese(&format!("川{c}山"), 20);
        if got.is_ok_and(|l| l.iter().any(|l| l.ends_with(c))) {
            bad.push(c);
        }
    }
    assert_eq!(bad, "", "forbidden at a line edge");
}

fn visual(s: &str) -> String {
    let fuel = &mut Fuel::new(1 << 24, 1 << 24, 96);
    let mut out = String::new();
    for r in visual_runs(s, TextDirection::Rtl, fuel).unwrap() {
        let part = s[r.start..r.end].chars();
        if r.direction() == TextDirection::Rtl {
            out.extend(part.rev());
        } else {
            out.extend(part);
        }
    }
    out
}

#[test]
fn m7_brackets_follow_uax9_rule_n0() {
    assert_eq!(visual("iPhone (128GB)"), "iPhone (128GB)");
}

#[test]
fn m7_a_percent_sign_follows_uax9_rule_w5() {
    assert_eq!(visual("100% قطن"), "نطق 100%");
}

#[test]
fn m8_text_inside_an_isolate_wraps() {
    let isolated = "قال \u{2066}the quick brown fox jumps over the lazy dog\u{2069} ثم";
    let bare = isolated.replace(['\u{2066}', '\u{2069}'], "");
    let go = |s: &str| {
        let i = input(Language::Ar, pt(100), pt(200), vec![text(Language::Ar, s)]);
        pages(run(&i, PLAIN))
    };
    assert_eq!(go(&bare), Ok(1), "control");
    assert_eq!(go(isolated), Ok(1));
}

#[test]
fn m9_the_byte_budget_bounds_live_memory() {
    let (small, glyphs, budget) = (8, 10_000, 8 << 20);
    let mut row: Vec<_> = (0..small)
        .map(|_| cell(Paragraph::literal(Language::En, "a a")))
        .collect();
    let long = Inline::Nonbreaking("a".repeat(glyphs));
    row.push(cell(content(Language::En, vec![long])));
    let wide = 5 * glyphs as i64;
    let width = pt(20 * small as i64 + wide + 20);
    let mut grid = vec![400; small];
    grid.push(20 * (wide + 10));
    let table = Table {
        rows: vec![row],
        header_rows: 0,
        split_rows: false,
        widths: vec![width],
        grids_twips: vec![grid],
    };
    let mut i = input(Language::En, width, pt(9000), vec![Block::Table(table)]);
    i.policy.looseness = vec![0, 1];
    let fuel = &mut Fuel::new(budget, 400_000_000, 96);
    let (_, peak) = heap::measure(|| solve_with(&i, &Domain::default(), PLAIN, fuel));
    assert!(peak <= 2 * budget, "budget {budget}, peak live {peak}");
}

#[test]
fn m10_a_line_that_grows_when_shaped_moves_its_break() {
    let story = vec![text(Language::En, "aa Va aa")];
    let i = input(Language::En, Sp(pt(45).0 / 2), pt(200), story);
    assert_eq!(pages(run(&i, PLAIN)), Ok(1), "control");
    let context = Context::Kerning;
    assert_eq!(pages(run(&i, Font { context, ..PLAIN })), Ok(1));
}

#[test]
fn m10_a_word_that_shrinks_when_shaped_still_fits() {
    use Language::Ar;
    let context = Context::Joining;
    let mut i = input(Ar, pt(15), pt(200), vec![text(Ar, "المطر")]);
    assert_eq!(pages(run(&i, Font { context, ..PLAIN })), Ok(1), "control");
    let slot = SlotId("rain".into());
    let parts = vec![literal("ال"), Inline::Slot(slot.clone())];
    i.blocks = vec![Block::Paragraph(content(Ar, parts))];
    i.candidates.push(Candidate {
        choice: Choice {
            slot,
            candidate: CandidateId("cand_000".into()),
        },
        text: "مطر".into(),
        language: Ar,
        penalty: 0,
    });
    assert_eq!(pages(run(&i, Font { context, ..PLAIN })), Ok(1));
}
