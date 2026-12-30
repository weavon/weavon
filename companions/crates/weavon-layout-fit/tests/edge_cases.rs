pub mod common;
use common::*;
use weavon_layout_fit::*;

fn pages(i: &ValidatedFit) -> std::result::Result<usize, String> {
    match run(i, &Domain::default()) {
        Ok(Fit::Feasible { frame, .. }) => Ok(frame.pages.len()),
        Ok(Fit::TooFull { witness, .. }) => Err(format!(
            "TooFull min_pages={}",
            witness.minimum_achievable_pages
        )),
        Err(e) => Err(format!("{e:?}")),
    }
}
fn lines(language: Language, s: &str, width: i64) -> Vec<String> {
    let mut i = base(pt(width), pt(400), pt(10), vec![paragraph(language, s)], 1);
    i.language = language;
    let fit = run(&i, &Domain::default()).unwrap();
    let placed = fit.frame().pages.iter().flat_map(|p| &p.placements);
    placed
        .filter_map(|p| match &p.unit.content {
            Content::Text(l) => Some(l.logical.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn r1_split_permission_does_not_exhaust_a_twenty_row_table() {
    let cell = |s: &str| Cell {
        span: 1,
        paragraph: Paragraph::literal(Language::En, s),
        inset: Sp::ZERO,
        nested: None,
    };
    let go = |split_rows| {
        let table = Table {
            rows: vec![vec![cell("river bank"), cell("water level")]; 20],
            header_rows: 0,
            split_rows,
            widths: vec![pt(80)],
            grids_twips: vec![],
        };
        pages(&base(
            pt(80),
            pt(2000),
            pt(10),
            vec![Block::Table(table)],
            1,
        ))
    };
    assert_eq!(go(false), Ok(1), "control");
    assert_eq!(go(true), Ok(1));
}

#[test]
fn r2_sparse_ruby_does_not_exhaust_a_paragraph() {
    let go = |every: usize| {
        let inline = |k: usize| match k % every {
            10 => Inline::Ruby {
                base: "東".into(),
                reading: "と".into(),
            },
            _ => Inline::Literal("山".into()),
        };
        let content = (0..200).map(inline).collect();
        let language = Language::Ja;
        let block = Block::Paragraph(Paragraph { language, content });
        let mut i = base(pt(100), pt(400), pt(10), vec![block], 1);
        i.language = language;
        pages(&i)
    };
    assert_eq!(go(200), Ok(1), "control with one ruby base");
    assert_eq!(go(11), Ok(1));
}

#[test]
fn r3_punctuation_and_signs_stay_with_their_word() {
    let mut bad = Vec::new();
    for (language, s, word, width) in [
        (Language::En, "said “yes,” he left", "“yes,”", 48),
        (Language::En, "asked \"why?\" and left", "\"why?\"", 53),
        (Language::En, "it was (really!) good", "(really!)", 70),
        (Language::De, "er sagte „warum?“ und ging", "„warum?“", 75),
        (Language::En, "fell to -5 today", "-5", 40),
        (Language::En, "on 2026-12-28 we", "2026-12-28", 53),
    ] {
        let got = lines(language, s, width);
        if !got.iter().any(|l| l.contains(word)) {
            bad.push(got);
        }
    }
    assert!(bad.is_empty(), "{bad:?}");
}

#[test]
fn r4_a_paragraph_can_narrow_beside_a_figure_on_its_second_page() {
    let words: Vec<_> = (0..40).map(|k| format!("word{k:02}")).collect();
    let go = |parts: Vec<&[String]>| {
        let block = |w: &[String]| paragraph(Language::En, &w.join(" "));
        let blocks = parts.into_iter().map(block).collect();
        let mut i = base(pt(300), pt(100), pt(10), blocks, 2);
        i.design.capacities = vec![pt(30)];
        i.design.anchors.push(Anchor {
            id: "photo".into(),
            page: 2,
            bounds: rect(200, 0, 100, 60),
            alignment: Align::End,
            contour: vec![],
            clip: None,
            connector: vec![],
        });
        pages(&i)
    };
    assert_eq!(go(vec![&words[..24], &words[24..]]), Ok(2), "control");
    assert_eq!(go(vec![&words]), Ok(2));
}
