use weavon_layout_fit::*;
use weavon_office_metrics::LineMetrics;

pub fn fuel() -> Fuel {
    Fuel::new(1_500_000_000, 1_500_000_000, 96)
}
pub fn pt(n: i64) -> Sp {
    Sp(n * SP_PER_PT)
}
pub fn rect(x: i64, y: i64, w: i64, h: i64) -> BboxSp {
    BboxSp::new(pt(x), pt(y), pt(w), pt(h)).unwrap()
}
pub struct Font;
impl Shaper for Font {
    fn shape_segment(
        &mut self,
        text: &str,
        style: &TextStyle<'_>,
        dir: TextDirection,
        _lang: Option<&str>,
        f: &mut Fuel,
    ) -> Result<BoundedVec<ShapedGlyph>> {
        let mut glyphs = BoundedVec::new();
        let mut cluster = 0;
        let em = (style.size * SP_PER_PT as f64) as i64;
        let mut chars = text.char_indices().peekable();
        let mut previous = false;
        while let Some((i, c)) = chars.next() {
            let mark = matches!(c, '\u{64b}'..='\u{65f}' | '\u{3099}' | '\u{301}');
            if !mark {
                cluster = i as u32;
            }
            let arabic = matches!(c, 'ا'..='ي');
            let form = if arabic {
                u16::from(previous)
                    + 2 * u16::from(chars.peek().is_some_and(|(_, c)| matches!(c, 'ا'..='ي')))
            } else {
                0
            };
            if !mark {
                previous = arabic;
            }
            let wide = matches!(c, '\u{3000}'..='\u{9fff}');
            let w = match c {
                'Ω' => 101,
                '¤' => 50,
                '∅' => 0,
                _ if mark => 0,
                _ if wide => em,
                ' ' => em / 4,
                _ => em / 2,
            };
            let glyph_id = if c == '∅' {
                0
            } else {
                (c as u16).wrapping_add(form * 4096)
            };
            glyphs.push(
                ShapedGlyph {
                    glyph_id,
                    cluster_byte: cluster,
                    x_advance_sp: Sp(w),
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
        _grid: bool,
        f: &mut Fuel,
    ) -> Result<LineBox> {
        f.step(1)?;
        Ok(LineMetrics {
            units_per_em: 1000.try_into().unwrap(),
            ascent: 750,
            descent: 250,
            leading: 0,
        }
        .line_box(style.size, compat))
    }
    fn glyph_ink(
        &mut self,
        _: &TextStyle<'_>,
        glyph: &ShapedGlyph,
        _: &mut Fuel,
    ) -> Result<Option<BboxSp>> {
        if glyph.glyph_id == 73 {
            Ok(Some(rect(0, -7, 5, 9)))
        } else {
            Ok(None)
        }
    }
    fn font_metrics_digest(&self) -> Digest32 {
        Sha256::digest(b"synthetic-metrics-v1")
    }
}
pub fn labels(shaper: &mut Font, language: Language) -> ShaperLabels<'_> {
    ShaperLabels {
        shaper,
        language,
        compat: Compat::default(),
        grid_600dpi: false,
    }
}
pub fn run(i: &ValidatedFit, d: &Domain) -> Result<Fit> {
    fit(
        i,
        d,
        &mut Font,
        &mut labels(&mut Font, i.language),
        &mut fuel(),
    )
}
pub fn base(width: Sp, height: Sp, em: Sp, blocks: Vec<Block>, target: usize) -> ValidatedFit {
    let zero = PageMarginsSp {
        left: Sp::ZERO,
        right: Sp::ZERO,
        top: Sp::ZERO,
        bottom: Sp::ZERO,
    };
    ValidatedFit {
        source: b"measured test document".to_vec(),
        revision: "v1".into(),
        generation: 1,
        language: Language::En,
        target,
        design: Design {
            spread: SpreadLayout {
                page_width: width,
                page_height: height,
                left_page_margins: zero,
                right_page_margins: zero,
                direction: TextDirection::Ltr,
            },
            capacities: vec![height],
            anchors: vec![],
        },
        policy: Policy::new(em, Font.font_metrics_digest()),
        blocks,
        candidates: vec![],
    }
}
pub fn fixed(w: i64, h: i64) -> Block {
    Block::Fixed {
        width: Sp(w),
        height: Sp(h),
    }
}
pub fn wording(slot: &str, id: usize, text: &str, language: Language, penalty: u64) -> Candidate {
    Candidate {
        choice: Choice {
            slot: SlotId(slot.into()),
            candidate: CandidateId(format!("cand_{id:03}")),
        },
        text: text.into(),
        language,
        penalty,
    }
}
pub fn paragraph(lang: Language, text: &str) -> Block {
    Block::Paragraph(Paragraph::literal(lang, text))
}
pub fn chart_xml(legend: &str, cats: [&str; 2], axis: &str) -> String {
    format!(
        r#"<chartSpace><chart><legend><legendPos val="r"/></legend><plotArea>
    <barChart><barDir val="col"/><ser><tx><v>{legend}</v></tx>
    <cat><strLit><ptCount val="2"/><pt idx="0"><v>{}</v></pt><pt idx="1"><v>{}</v></pt></strLit></cat>
    <val><numLit><ptCount val="2"/><pt idx="0"><v>12</v></pt><pt idx="1"><v>18</v></pt></numLit></val>
    </ser><axId val="x"/><axId val="y"/></barChart>
    <catAx><axId val="x"/><axPos val="b"/><crossAx val="y"/><title><tx><rich><p><r><t>{axis}</t></r></p></rich></tx></title></catAx>
    <valAx><axId val="y"/><axPos val="l"/><crossAx val="x"/><scaling><min val="0"/><max val="20"/></scaling><majorUnit val="10"/></valAx>
    </plotArea></chart></chartSpace>"#,
        cats[0], cats[1]
    )
}
pub fn spread(language: Language, target: usize, count: usize) -> ValidatedFit {
    use Language::*;
    let (title, legend, axis, cats, body, cell) = match language {
        En => (
            "Rainfall",
            "Average",
            "Month",
            ["April", "May"],
            "Rain fell across the valley.",
            "River basin",
        ),
        De => (
            "Regenmenge",
            "Mittelwert",
            "Monat",
            ["April", "Mai"],
            "Regen fiel im gesamten Tal.",
            "Flusseinzugsgebiet",
        ),
        Ja => (
            "降水量",
            "平均",
            "月",
            ["四月", "五月"],
            "「雨」が降った。",
            "流域",
        ),
        Ar => (
            "هطول المطر",
            "المتوسط",
            "الشهر",
            ["أبريل", "مايو"],
            "المجموع \u{2066}120.5 mm\u{2069} في ٢٠٢٦",
            "حوض النهر",
        ),
    };
    let slot = Inline::Slot(SlotId("title".into()));
    let mut lead = Paragraph::literal(language, body);
    if language == Ja {
        lead.content.insert(
            0,
            Inline::Ruby {
                base: "東京".into(),
                reading: "とうきょう".into(),
            },
        );
    }
    let head = Paragraph {
        language,
        content: vec![slot],
    };
    let make = |span, paragraph| Cell {
        span,
        paragraph,
        inset: pt(2),
        nested: None,
    };
    let cell_text = |s| Paragraph::literal(language, s);
    let table = Table {
        rows: vec![
            vec![make(2, head.clone()), make(1, cell_text(legend))],
            vec![
                make(1, cell_text(cell)),
                make(1, cell_text(cats[0])),
                make(1, cell_text("12")),
            ],
            vec![
                make(1, cell_text(cell)),
                make(1, cell_text(cats[1])),
                make(1, cell_text("18")),
            ],
        ],
        header_rows: 1,
        split_rows: true,
        widths: vec![pt(310)],
        grids_twips: vec![vec![3500, 1600, 1100]],
    };
    let xml = chart_xml(legend, cats, axis);
    let chart = Chart {
        xml: xml.clone(),
        sizes: vec![(pt(45), pt(50)), (pt(320), pt(150))],
        mirror_categories: true,
        required_labels: vec![
            legend.into(),
            axis.into(),
            cats[0].into(),
            cats[1].into(),
            "10".into(),
        ],
    };
    let blocks = vec![
        Block::Paragraph(head),
        Block::Paragraph(lead),
        Block::Table(table),
        Block::Chart(chart),
    ];
    let mut i = base(pt(400), pt(240), pt(12), blocks, target);
    i.language = language;
    i.source = format!("{title}\n{body}\n{cell}\n{xml}").into_bytes();
    i.revision = format!("spread.{}", language.tag());
    i.policy.mirror_spreads = language == Ar;
    let spread = &mut i.design.spread;
    spread.left_page_margins = PageMarginsSp {
        left: pt(25),
        right: pt(35),
        top: pt(18),
        bottom: pt(12),
    };
    spread.right_page_margins = PageMarginsSp {
        left: pt(40),
        right: pt(20),
        top: pt(12),
        bottom: pt(18),
    };
    i.design.capacities = vec![pt(190), pt(198)];
    i.design.anchors.push(Anchor {
        id: "watermark".into(),
        page: 1,
        bounds: rect(350, 12, 23, 24),
        alignment: Align::End,
        contour: vec![rect(350, 12, 23, 8), rect(357, 20, 16, 16)],
        clip: Some(rect(350, 12, 23, 24)),
        connector: vec![(pt(350), pt(12)), (pt(373), pt(36))],
    });
    for id in 0..count {
        let text = if id == 0 {
            title.into()
        } else {
            format!("{title} {id}")
        };
        i.candidates
            .push(wording("title", id, &text, language, id as u64));
    }
    i
}
