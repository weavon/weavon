pub mod common;
use common::*;
use weavon_layout_fit::*;
use weavon_office_metrics::LineMetrics;

struct TallFallback;
impl Shaper for TallFallback {
    fn shape_segment(
        &mut self,
        text: &str,
        style: &TextStyle<'_>,
        dir: TextDirection,
        lang: Option<&str>,
        f: &mut Fuel,
    ) -> Result<BoundedVec<ShapedGlyph>> {
        Font.shape_segment(text, style, dir, lang, f)
    }
    fn line_box(
        &mut self,
        style: &TextStyle<'_>,
        compat: &Compat,
        grid: bool,
        f: &mut Fuel,
    ) -> Result<LineBox> {
        if style.family != "Noto" {
            return Font.line_box(style, compat, grid, f);
        }
        f.step(1)?;
        Ok(LineMetrics {
            units_per_em: 1000.try_into().unwrap(),
            ascent: 950,
            descent: 250,
            leading: 0,
        }
        .line_box(style.size, compat))
    }
    fn font_metrics_digest(&self) -> Digest32 {
        Sha256::digest(b"tall-fallback")
    }
}

fn measured(i: &ValidatedFit, font: &mut dyn Shaper, limit: usize) -> Fit {
    let d = Domain::default();
    let mut f = Fuel::new(limit, 1_500_000_000, 96);
    let bytes = f.bytes_left();
    let steps = f.steps_left();
    let result = fit(i, &d, font, &mut labels(&mut Font, i.language), &mut f);
    println!(
        "fit_bytes={} steps={}",
        bytes - f.bytes_left(),
        steps - f.steps_left()
    );
    let fit = result.unwrap();
    verify(i, &d, &fit, &mut fuel()).unwrap();
    assert!(matches!(fit, Fit::Feasible { .. }));
    fit
}

#[test]
fn wrapped_rows() {
    let cell = |s: &str| Cell {
        span: 1,
        paragraph: Paragraph::literal(Language::En, s),
        inset: Sp::ZERO,
        nested: None,
    };
    for n in [14, 20] {
        let table = Table {
            rows: vec![vec![cell("river bank"), cell("water level")]; n],
            header_rows: 0,
            split_rows: true,
            widths: vec![pt(80)],
            grids_twips: vec![],
        };
        let i = base(pt(80), pt(2000), pt(10), vec![Block::Table(table)], 1);
        let fit = measured(&i, &mut Font, 1 << 20);
        assert_eq!(fit.frame().pages[0].placements.len(), n);
    }
}

#[test]
fn tall_fallback() {
    let words = (0..150)
        .map(|n| if n % 7 == 6 { "東京" } else { "river" })
        .collect::<Vec<_>>()
        .join(" ");
    let mut i = base(
        pt(150),
        pt(400),
        pt(10),
        vec![paragraph(Language::En, &words)],
        1,
    );
    i.policy.font_digest = TallFallback.font_metrics_digest();
    let fit = measured(&i, &mut TallFallback, 20 << 20);
    let lines = &fit.frame().pages[0].placements;
    assert!(lines.iter().any(|l| l.unit.height == pt(12)));
    assert!(lines.iter().any(|l| l.unit.height == pt(10)));
    let text = lines
        .iter()
        .map(|p| match &p.unit.content {
            Content::Text(l) => l.logical.as_str(),
            _ => unreachable!(),
        })
        .collect::<Vec<_>>()
        .join(" ");
    assert_eq!(text.replace("東 京", "東京"), words);
}

#[test]
fn ruby_bands() {
    let content = (0..200)
        .map(|k| {
            if k % 11 == 10 {
                Inline::Ruby {
                    base: "東".into(),
                    reading: "と".into(),
                }
            } else {
                Inline::Literal("山".into())
            }
        })
        .collect();
    let block = Block::Paragraph(Paragraph {
        language: Language::Ja,
        content,
    });
    let mut i = base(pt(100), pt(400), pt(10), vec![block], 1);
    i.language = Language::Ja;
    let fit = measured(&i, &mut Font, 4 << 20);
    assert_eq!(fit.frame().pages[0].used, pt(290));
}

#[test]
fn equal_height_breakings_can_need_different_pages() {
    let block = Block::Paragraph(Paragraph {
        language: Language::Ja,
        content: vec![
            Inline::Literal("雨山".into()),
            Inline::Ruby {
                base: "東".into(),
                reading: "と".into(),
            },
            Inline::Literal("京川空".into()),
        ],
    });
    let mut i = base(pt(40), pt(15), pt(10), vec![block], 2);
    i.language = Language::Ja;
    i.design.capacities = vec![pt(10), pt(15)];
    let fit = measured(&i, &mut Font, 1 << 20);
    assert_eq!(fit.frame().pages[0].used, pt(10));
    assert_eq!(fit.frame().pages[1].used, pt(15));
}

#[test]
fn figure_keeps_the_full_width_prefix() {
    let words: Vec<_> = (0..40).map(|k| format!("word{k:02}")).collect();
    let mut i = base(
        pt(300),
        pt(100),
        pt(10),
        vec![paragraph(Language::En, &words.join(" "))],
        2,
    );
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
    let fit = measured(&i, &mut Font, 8 << 20);
    for (page, expected) in fit.frame().pages.iter().zip([&words[..24], &words[24..]]) {
        let lines: Vec<_> = page
            .placements
            .iter()
            .map(|p| {
                if page.number == 2 {
                    assert!(p.bounds.right().unwrap() <= pt(200));
                }
                let Content::Text(line) = &p.unit.content else {
                    unreachable!()
                };
                line.logical.as_str()
            })
            .collect();
        assert_eq!(lines.join(" "), expected.join(" "));
    }
}

#[test]
fn arabic_closing_quote_stays_with_the_comma() {
    let mut i = base(
        pt(50),
        pt(100),
        pt(10),
        vec![paragraph(Language::Ar, "قال «نعم،» ثم خرج")],
        1,
    );
    i.language = Language::Ar;
    i.policy.mirror_spreads = true;
    let fit = measured(&i, &mut Font, 1 << 20);
    assert!(fit.frame().pages[0].placements.iter().any(|p| {
        matches!(&p.unit.content,Content::Text(line) if line.logical.contains("«نعم،»"))
    }));
}
