pub mod common;
use common::*;
use weavon_layout_fit::*;
#[test]
fn spreads() {
    for lang in [Language::En, Language::De, Language::Ja, Language::Ar] {
        for target in [2, 1] {
            let i = spread(lang, target, 2);
            let d = Domain::default();
            let fit = run(&i, &d).unwrap_or_else(|e| panic!("{lang:?} {target} {e:?}"));
            println!("{lang:?} {target} {:?}", fit.frame().stats);
            assert_eq!(fit.frame().pages.len(), 2);
            assert_eq!(target == 1, fit.infeasibility().is_some());
            verify(&i, &d, &fit, &mut fuel()).unwrap();
        }
    }
}

fn lines(result: &Fit) -> Vec<&Line> {
    result
        .frame()
        .pages
        .iter()
        .flat_map(|p| &p.placements)
        .filter_map(|p| {
            if let Content::Text(l) = &p.unit.content {
                Some(l)
            } else {
                None
            }
        })
        .collect()
}
fn chart(result: &Fit) -> &ChartGeometry {
    result
        .frame()
        .pages
        .iter()
        .flat_map(|p| &p.placements)
        .find_map(|p| {
            if let Content::Chart(c) = &p.unit.content {
                Some(c)
            } else {
                None
            }
        })
        .unwrap()
}
fn cells(result: &Fit) -> Vec<&[PlacedCell]> {
    result
        .frame()
        .pages
        .iter()
        .flat_map(|p| &p.placements)
        .filter_map(|p| {
            if let Content::TableRow { cells, .. } = &p.unit.content {
                Some(cells.as_slice())
            } else {
                None
            }
        })
        .collect()
}
#[test]
fn localized_table_legend_and_german_expansion() {
    let d = Domain::default();
    let en = run(&spread(Language::En, 2, 2), &d).unwrap();
    let de = run(&spread(Language::De, 2, 2), &d).unwrap();
    assert_eq!(lines(&de)[0].width.0 * 4, lines(&en)[0].width.0 * 5);
    assert!(chart(&de).labels.iter().any(|l| l.text == "Mittelwert"));
    assert!(chart(&de).labels.iter().any(|l| l.text == "Monat"));
    assert_eq!(cells(&de)[1][0].lines[0].logical, "Flusseinzugsgebiet");
    let mut updated = spread(Language::En, 2, 2);
    let Block::Table(t) = &mut updated.blocks[2] else {
        panic!()
    };
    t.rows[1][0].paragraph = Paragraph::literal(Language::En, "UpstreamCatchmentArea");
    let Block::Chart(c) = &mut updated.blocks[3] else {
        panic!()
    };
    c.xml = c.xml.replace("Average", "Monthly average");
    c.required_labels[0] = "Monthly average".into();
    let result = run(&updated, &d).unwrap();
    assert_ne!(cells(&en)[1][0].width, cells(&result)[1][0].width);
    assert_ne!(chart(&en).boxes, chart(&result).boxes);
    chart(&result).check_labels(&mut fuel()).unwrap();
    verify(&updated, &d, &result, &mut fuel()).unwrap();
}
#[test]
fn arabic_reflection_preserves_order_and_numbers() {
    let i = spread(Language::Ar, 2, 2);
    let result = run(&i, &Domain::default()).unwrap();
    let frame = result.frame();
    assert_eq!(frame.design.reflected().unwrap(), i.design);
    assert_eq!(frame.design.margins(1).left, pt(20));
    assert_eq!(frame.design.margins(2).right, pt(25));
    let a = &frame.design.anchors[0];
    assert_eq!(a.bounds, rect(27, 12, 23, 24));
    assert_eq!(a.alignment, Align::Start);
    assert_eq!(a.contour[1], rect(27, 20, 16, 16));
    assert_eq!(a.connector[0].0, pt(50));
    assert_eq!(a.clip, Some(a.bounds));
    let heading = &frame.pages[0].placements[0];
    assert_eq!(heading.bounds.right().unwrap(), pt(360));
    let blocks: Vec<_> = frame
        .pages
        .iter()
        .flat_map(|p| p.placements.iter().map(|v| v.block))
        .collect();
    assert_eq!(blocks, [0, 1, 2, 2, 2, 3]);
    let row = cells(&result)[0];
    assert_eq!((row[0].start, row[0].end), (1, 3));
    assert_eq!((row[1].start, row[1].end), (0, 1));
    assert!(row[0].x > row[1].x);
    assert_eq!(row[0].lines[0].logical, lines(&result)[0].logical);
    let text = lines(&result)[1];
    assert!(text.logical.starts_with("المجموع"));
    assert!(
        text.runs
            .iter()
            .any(|r| r.text.contains("120.5") && r.direction == TextDirection::Ltr)
    );
    assert!(
        text.runs
            .iter()
            .any(|r| r.text.contains("٢٠٢٦") && r.direction == TextDirection::Ltr)
    );
    assert!(
        text.runs.iter().any(
            |r| r.direction == TextDirection::Rtl && r.glyphs.iter().any(|g| g.glyph_id > 4096)
        )
    );
    let c = chart(&result);
    c.check_labels(&mut fuel()).unwrap();
    let original = c.reflected().unwrap();
    assert_eq!(original.reflected().unwrap(), *c);
    let x = |label: &str| c.labels.iter().find(|l| l.text == label).unwrap().bounds.x;
    assert!(x("أبريل") > x("مايو"));
    assert!(c.labels.iter().any(|l| l.text == "10"));
    for ((role, id, b), (_, other, r)) in c.boxes.iter().zip(&original.boxes) {
        assert_eq!(id, other);
        assert_eq!(b.x.0, c.emu_width - r.x.0 - r.width.0, "{role:?}");
    }
    let mut fixed_art = i;
    let Block::Chart(chart) = &mut fixed_art.blocks[3] else {
        panic!()
    };
    chart.mirror_categories = false;
    let result = run(&fixed_art, &Domain::default()).unwrap();
    assert_eq!(self::chart(&result), &original);
}
#[test]
fn strict_and_loose_japanese_ruby_and_punctuation() {
    let mut i = base(
        pt(20),
        pt(120),
        pt(10),
        vec![paragraph(Language::Ja, "雨きゃ山")],
        1,
    );
    i.language = Language::Ja;
    let d = Domain::default();
    let strict = run(&i, &d).unwrap();
    let text = |fit: &Fit| {
        lines(fit)
            .iter()
            .map(|l| l.logical.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(text(&strict), ["雨", "きゃ", "山"]);
    i.policy.kinsoku = KinsokuMode::Loose;
    let loose = run(&i, &d).unwrap();
    assert_eq!(text(&loose), ["雨き", "ゃ山"]);
    for mode in [KinsokuMode::Strict, KinsokuMode::Loose] {
        let mut spread = spread(Language::Ja, 2, 1);
        spread.policy.kinsoku = mode;
        let fit = run(&spread, &d).unwrap();
        assert_eq!(lines(&fit)[1].ruby[0].reading, "とうきょう");
        assert!(lines(&fit)[1].height > pt(12));
        verify(&spread, &d, &fit, &mut fuel()).unwrap();
        i.policy.kinsoku = mode;
        i.blocks = vec![paragraph(Language::Ja, "雨「山」")];
        assert_eq!(run(&i, &d).unwrap_err(), Error::Unbreakable);
        i.blocks = vec![paragraph(Language::Ja, "雨山々川")];
        assert!(
            lines(&run(&i, &d).unwrap())
                .iter()
                .all(|l| !l.logical.starts_with('々'))
        );
        i.blocks = vec![Block::Paragraph(Paragraph {
            language: Language::Ja,
            content: vec![
                Inline::Literal("雨".into()),
                Inline::Ruby {
                    base: "東京".into(),
                    reading: "とうきょう".into(),
                },
            ],
        })];
        assert_eq!(run(&i, &d).unwrap_err(), Error::Unbreakable);
    }
}
#[test]
fn dictionary_terms_optical_debit_and_tracking() {
    let mut i = base(
        pt(35),
        pt(100),
        pt(10),
        vec![paragraph(Language::De, "Regenwasser")],
        1,
    );
    i.language = Language::De;
    let d = Domain::default();
    assert_eq!(run(&i, &d).unwrap_err(), Error::Unbreakable);
    let dictionary =
        std::collections::BTreeMap::from([(String::from("Regenwasser"), vec![5usize])]);
    i.policy
        .pin_word(&dictionary, "Regenwasser", &mut fuel())
        .unwrap();
    let hyphen = run(&i, &d).unwrap();
    assert!(lines(&hyphen)[0].hyphenated);
    assert_eq!(lines(&hyphen)[0].logical, "Regen-");
    assert_eq!(lines(&hyphen)[1].logical, "wasser");
    i.blocks = vec![Block::Paragraph(Paragraph {
        language: Language::De,
        content: vec![Inline::Nonbreaking("Regenwasser".into())],
    })];
    assert_eq!(run(&i, &d).unwrap_err(), Error::Unbreakable);
    i.blocks = vec![paragraph(Language::En, "Wonder.")];
    i.design.spread.left_page_margins.right = pt(2);
    i.design.spread.right_page_margins.right = pt(2);
    i.policy.optical_limit = pt(1);
    assert_eq!(run(&i, &d).unwrap_err(), Error::Unbreakable);
    i.policy.optical_limit = pt(2);
    let result = run(&i, &d).unwrap();
    assert_eq!(lines(&result)[0].protrusion, pt(2));
    assert_eq!(result.frame().design.width().unwrap(), pt(33));
    i.blocks = vec![paragraph(Language::En, "Wonders")];
    assert_eq!(run(&i, &d).unwrap_err(), Error::Unbreakable);
    let tight = Domain {
        tracking: Axis::fixed(-50, 1000),
        ..d
    };
    assert_eq!(lines(&run(&i, &tight).unwrap())[0].width, pt(32));
}
#[test]
fn looseness_is_a_global_choice() {
    let mut i = base(
        pt(120),
        pt(10),
        pt(10),
        vec![paragraph(Language::En, "red fox jumps")],
        2,
    );
    let d = Domain::default();
    assert_eq!(run(&i, &d).unwrap_err(), Error::SurplusTarget);
    i.policy.looseness = vec![-1, 0, 1, 2];
    let fit = run(&i, &d).unwrap();
    assert_eq!(fit.frame().selected.looseness, [1]);
    assert_eq!(fit.frame().pages.len(), 2);
    assert_eq!(fit.frame().frontier[0].page_count, 1);
    assert_eq!(fit.frame().rows.len(), 3);
}
#[test]
fn one_hundred_linked_variants() {
    let mut i = spread(Language::En, 2, 100);
    for (j, c) in i.candidates.iter_mut().enumerate() {
        c.penalty = 99 - j as u64;
    }
    let d = Domain::default();
    let fit = run(&i, &d).unwrap();
    let frame = fit.frame();
    assert_eq!(frame.selected.choices, [i.candidates[99].choice.clone()]);
    assert_eq!(lines(&fit)[0].logical, "Rainfall 99");
    assert_eq!(cells(&fit)[0][0].lines[0].logical, "Rainfall 99");
    assert_eq!(
        frame
            .rows
            .iter()
            .map(|r| &r.choices)
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        100
    );
    verify(&i, &d, &fit, &mut fuel()).unwrap();
}
#[test]
fn tamper_rejected_against_fresh_measurements() {
    let i = spread(Language::Ar, 1, 2);
    let d = Domain::default();
    let fit = run(&i, &d).unwrap();
    let inv = measure_domain(
        &i,
        &d,
        &mut Font,
        &mut labels(&mut Font, i.language),
        &mut fuel(),
    )
    .unwrap();
    verify_against(&inv, &fit, &mut fuel()).unwrap();
    for test in 0..12 {
        let mut bad = fit.clone();
        let Fit::TooFull {
            frame,
            witness,
            domain_table,
            rfc13_json,
            too_full_cert_json,
            realized_optimum_cert_json,
        } = &mut bad
        else {
            panic!()
        };
        match test {
            0 => {
                frame.bytes[0] ^= 1;
            }
            1 => {
                frame.pages[0].placements[0].bounds.x.0 += 1;
            }
            2 => {
                frame.rows.pop();
            }
            3 => {
                frame.rows[0].layers[1].clear();
            }
            4 => {
                witness.required_reduction_sp += 1;
            }
            5 => {
                witness.cases.pop();
            }
            6 => {
                *domain_table = Sha256::digest(b"unrelated");
            }
            7 => {
                *rfc13_json =
                    rfc13_json.replace("\"freshness\":\"exact\"", "\"freshness\":\"pending\"");
            }
            8 => {
                too_full_cert_json.push(' ');
            }
            9 => {
                *realized_optimum_cert_json = too_full_cert_json.clone();
            }
            10 => {
                *realized_optimum_cert_json =
                    realized_optimum_cert_json.replace("\"byte_size\":", "\"byte_size\":1");
                let new = Sha256::digest(realized_optimum_cert_json.as_bytes());
                *rfc13_json = rfc13_json.replace(
                    &Sha256::digest(fit.optimum().as_bytes()).to_string(),
                    &new.to_string(),
                );
            }
            _ => {
                frame.selected.total_cost += 1;
            }
        }
        assert!(verify_against(&inv, &bad, &mut fuel()).is_err(), "{test}");
    }
    let mut stale = i;
    stale.source.push(1);
    assert!(verify(&stale, &d, &fit, &mut fuel()).is_err());
}

#[test]
fn fuel_missing_glyph_and_collisions_are_not_infeasibility() {
    let mut i = spread(Language::En, 1, 1);
    let d = Domain::default();
    assert!(matches!(
        fit(
            &i,
            &d,
            &mut Font,
            &mut labels(&mut Font, i.language),
            &mut Fuel::new(1_000_000, 0, 64)
        ),
        Err(Error::Budget(_))
    ));
    let Block::Chart(c) = &mut i.blocks[3] else {
        panic!()
    };
    c.sizes.truncate(1);
    assert_eq!(run(&i, &d).unwrap_err(), Error::LabelCollision);
    i.blocks[1] = paragraph(Language::En, "∅");
    assert_eq!(run(&i, &d).unwrap_err(), Error::MissingGlyph);
    i.candidates.push(i.candidates[0].clone());
    assert!(matches!(run(&i, &d), Err(Error::Invalid(_))));
}

#[test]
fn actual_ink_and_grapheme_tracking() {
    let mut i = base(
        pt(100),
        pt(20),
        pt(10),
        vec![paragraph(Language::En, "a\u{301}b")],
        1,
    );
    let mut d = Domain {
        tracking: Axis::fixed(50, 1000),
        ..Default::default()
    };
    let result = run(&i, &d).unwrap();
    let line = lines(&result)[0];
    assert_eq!(line.width, Sp(10 * SP_PER_PT + SP_PER_PT / 2));
    assert_eq!(
        line.runs[0]
            .glyphs
            .iter()
            .map(|g| g.x_advance_sp.0)
            .sum::<i64>(),
        line.width.0
    );
    i.blocks[0] = paragraph(Language::En, "II");
    let result = run(&i, &d).unwrap();
    let run_ink = &lines(&result)[0].runs[0].ink;
    assert_eq!(run_ink[1].unwrap().x, Sp(5 * SP_PER_PT + SP_PER_PT / 2));
    d.leading = Axis::fixed(85, 100);
    assert_eq!(run(&i, &d).unwrap_err(), Error::ClippedInk);
    i.blocks[0] = paragraph(Language::Ar, "غرب");
    assert_eq!(lines(&run(&i, &d).unwrap())[0].width, pt(15));
}

#[test]
fn nested_isolates_keep_numeric_order_and_restore_fuel_depth() {
    let text = "شرق \u{2068}A \u{2067}غرب ١٢٫٣\u{2069} B\u{2069} نهاية";
    let runs = visual_runs(text, TextDirection::Rtl, &mut fuel()).unwrap();
    let parts: Vec<_> = runs
        .iter()
        .map(|r| (&text[r.start..r.end], r.direction()))
        .collect();
    assert_eq!(
        parts,
        [
            (" نهاية", TextDirection::Rtl),
            ("A ", TextDirection::Ltr),
            ("١٢٫٣", TextDirection::Ltr),
            ("غرب ", TextDirection::Rtl),
            (" B", TextDirection::Ltr),
            ("شرق ", TextDirection::Rtl)
        ]
    );
    let mut tiny = Fuel::new(10000, 10000, 1);
    assert!(matches!(
        visual_runs(text, TextDirection::Rtl, &mut tiny),
        Err(Error::Budget(_))
    ));
    assert_eq!(tiny.depth(), 0);
}
#[test]
fn exclusion_threshold_changes_the_minimum_increase() {
    let mut i = base(
        pt(10),
        pt(10),
        pt(1),
        vec![
            Block::Fixed {
                width: pt(9),
                height: pt(4)
            };
            2
        ],
        1,
    );
    i.design.anchors.push(Anchor {
        id: "float".into(),
        page: 1,
        bounds: rect(0, 0, 4, 4),
        alignment: Align::Start,
        clip: None,
        contour: vec![rect(0, 0, 3, 4)],
        connector: vec![],
    });
    let d = Domain::default();
    let fit = run(&i, &d).unwrap();
    let Fit::TooFull { witness, frame, .. } = &fit else {
        panic!()
    };
    assert_eq!(frame.pages[0].placements[0].bounds.y, pt(4));
    assert_eq!(witness.required_reduction_sp, pt(2).0);
    verify(&i, &d, &fit, &mut fuel()).unwrap();
}
#[test]
fn header_repetition_row_splits_and_nested_placement() {
    let row = |s: &str| {
        vec![Cell {
            span: 1,
            paragraph: Paragraph::literal(Language::En, s),
            inset: pt(1),
            nested: None,
        }]
    };
    let mut table = Table {
        rows: vec![row("Row"), row("blue green amber")],
        header_rows: 1,
        split_rows: true,
        widths: vec![pt(30)],
        grids_twips: vec![],
    };
    let mut i = base(pt(32), pt(20), pt(10), vec![Block::Table(table.clone())], 2);
    let d = Domain::default();
    let fit = run(&i, &d).unwrap();
    let Fit::TooFull { witness, frame, .. } = &fit else {
        panic!()
    };
    assert_eq!(witness.minimum_achievable_pages, 3);
    assert_eq!(witness.required_reduction_sp, pt(10).0);
    for p in &frame.pages {
        assert_eq!(p.placements.len(), 2);
        assert_eq!(p.placements[0].repeated, p.number != 1);
    }
    verify(&i, &d, &fit, &mut fuel()).unwrap();
    table.rows[1] = row("Row");
    table.rows[1][0].nested = Some(Box::new(Table {
        rows: vec![row("X")],
        header_rows: 0,
        split_rows: false,
        widths: vec![pt(12)],
        grids_twips: vec![],
    }));
    i.blocks[0] = Block::Table(table);
    i.target = 1;
    i.language = Language::Ar;
    i.policy.mirror_spreads = true;
    i.design.spread.page_height = pt(40);
    i.design.capacities = vec![pt(40)];
    let fit = run(&i, &d).unwrap();
    let nested = &cells(&fit)[1][0];
    assert_eq!(nested.nested.len(), 1);
    assert_eq!(nested.nested_x, pt(16));
    verify(&i, &d, &fit, &mut fuel()).unwrap();
}

#[test]
fn overflow_and_replay_are_separate_from_resource_failure() {
    let d = Domain::default();
    let mut i = base(Sp(100), Sp(10), Sp(1), vec![fixed(100, 11)], 1);
    assert_eq!(run(&i, &d).unwrap_err(), Error::Overset);
    i.blocks = vec![fixed(1, 8), fixed(1, 8)];
    let fit = run(&i, &d).unwrap();
    assert!(matches!(
        verify(&i, &d, &fit, &mut Fuel::new(10, 0, 1)),
        Err(Error::Budget(_))
    ));
    let mut bad = i.clone();
    bad.policy.font_digest = Sha256::digest(b"different font");
    assert!(run(&bad, &d).is_err());
    assert!(verify(&bad, &d, &fit, &mut fuel()).is_err());
    bad = i.clone();
    bad.generation += 1;
    assert!(verify(&bad, &d, &fit, &mut fuel()).is_err());
}

#[test]
fn blank_before_two_content_pages_keeps_the_minimum_reachable() {
    let mut i = base(pt(10), pt(10), pt(1), vec![fixed(pt(10).0, pt(6).0); 2], 1);
    i.policy.allow_blanks = true;
    i.design.anchors.push(Anchor {
        id: "cover".into(),
        page: 1,
        bounds: rect(0, 0, 10, 10),
        alignment: Align::Start,
        clip: None,
        contour: vec![],
        connector: vec![],
    });
    let d = Domain::default();
    let result = run(&i, &d).unwrap();
    let Fit::TooFull { frame, witness, .. } = &result else {
        panic!()
    };
    assert_eq!(frame.selected.breaks, [0, 1, 2]);
    assert_eq!(witness.minimum_achievable_pages, 3);
    assert_eq!(witness.required_reduction_sp, pt(12).0);
    verify(&i, &d, &result, &mut fuel()).unwrap();
    let inv = measure_domain(
        &i,
        &d,
        &mut Font,
        &mut labels(&mut Font, i.language),
        &mut fuel(),
    )
    .unwrap();
    let table = frame.domain_bytes(&mut fuel()).unwrap();
    replay_detached(
        &inv,
        Detached {
            source: &i.source,
            frame: &frame.bytes,
            table: &table,
            layout: result.layout(),
            optimum: result.optimum(),
            infeasibility: result.infeasibility(),
        },
        &mut fuel(),
    )
    .unwrap();
}

#[test]
fn ruby_ink_must_fit_the_annotation_band() {
    let mut i = base(
        pt(100),
        pt(30),
        pt(10),
        vec![Block::Paragraph(Paragraph {
            language: Language::Ja,
            content: vec![Inline::Ruby {
                base: "一".into(),
                reading: "I".into(),
            }],
        })],
        1,
    );
    i.language = Language::Ja;
    assert_eq!(
        run(&i, &Domain::default()).map(|v| v.frame().selected.page_count),
        Err(Error::ClippedInk)
    );
}

#[test]
fn paragraph_recovers_full_measure_below_a_float() {
    let mut i = base(
        pt(40),
        pt(20),
        pt(10),
        vec![paragraph(Language::En, "one two four")],
        1,
    );
    i.design.anchors.push(Anchor {
        id: "float".into(),
        page: 1,
        bounds: rect(15, 0, 25, 10),
        alignment: Align::End,
        clip: None,
        contour: vec![],
        connector: vec![],
    });
    let d = Domain::default();
    let result = run(&i, &d).unwrap();
    assert_eq!(result.frame().selected.page_count, 1);
    let body = lines(&result);
    assert_eq!(body.len(), 2);
    assert_eq!(body[0].logical, "one");
    assert_eq!(body[1].logical, "two four");
    verify(&i, &d, &result, &mut fuel()).unwrap();
}

#[test]
fn column_edges_round_once_even_for_fractional_twips() {
    for language in [Language::En, Language::Ar] {
        let row = (0..3)
            .map(|_| Cell {
                span: 1,
                paragraph: Paragraph::literal(language, "1"),
                inset: Sp::ZERO,
                nested: None,
            })
            .collect();
        let table = Table {
            rows: vec![row],
            header_rows: 0,
            split_rows: false,
            widths: vec![pt(50)],
            grids_twips: vec![vec![333, 333, 334]],
        };
        let mut i = base(pt(50), pt(18), pt(10), vec![Block::Table(table)], 1);
        i.language = language;
        i.policy.mirror_spreads = language == Language::Ar;
        let result = run(&i, &Domain::default()).unwrap();
        let item = &result.frame().pages[0].placements[0].unit;
        let Content::TableRow { columns, cells } = &item.content else {
            panic!()
        };
        for c in cells {
            assert_eq!(columns[..c.start].iter().map(|v| v.0).sum::<i64>(), c.x.0);
            assert_eq!(columns[c.start], c.width);
        }
        assert_eq!(columns.iter().map(|v| v.0).sum::<i64>(), item.width.0);
    }
}
