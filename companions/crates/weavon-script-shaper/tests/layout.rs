pub mod common;
use common::*;
use weavon_script_shaper::*;

fn shape(data: &[u8], text: &str) -> Vec<Glyph> {
    let f = &mut fuel();
    Font::parse(data, f)
        .unwrap()
        .shape(text, &options(), f)
        .unwrap()
        .glyphs
}
fn ids(g: &[Glyph]) -> Vec<u16> {
    g.iter().map(|g| g.id).collect()
}
fn fixture(pos: bool, lookup: Bytes, others: Vec<Bytes>) -> Bytes {
    let mut list = vec![lookup];
    list.extend(others);
    let (table, tag) = if pos {
        (*b"GPOS", *b"kern")
    } else {
        (*b"GSUB", *b"liga")
    };
    sfnt(vec![(table, layout(&[(tag, vec![0])], list))])
}
#[test]
fn sfnt_metrics_cmaps_and_gdef() {
    let bytes = sfnt(vec![(*b"cmap", cmap4())]);
    let f = &mut fuel();
    let font = Font::parse(&bytes, f).unwrap();
    assert_eq!(font.metrics().typo, Some([740, 0, 0]));
    assert_eq!(font.metrics().weight, Some(400));
    assert_eq!(font.horizontal(127), Ok((500, 0)));
    assert_eq!(
        (font.glyph('A'), font.glyph('B'), font.glyph('C')),
        (Ok(1), Ok(2), Ok(0))
    );
    let bytes = demo();
    let font = Font::parse(&bytes, f).unwrap();
    assert_eq!(font.glyph('𝑥'), Ok(13));
    assert_eq!(font.glyph_class(8), Ok(2));
    assert_eq!(font.mark_class(10), Ok(2));
    assert_eq!(font.mark_set(0, 9), Ok(true));
    assert_eq!(font.mark_set(0, 10), Ok(false));
    assert_eq!(font.attachments(1, f).unwrap(), [4, 7]);
    assert_eq!(
        font.carets(8, f).unwrap(),
        [
            Caret::Coordinate(230),
            Caret::Point(17),
            Caret::Coordinate(290)
        ]
    );
}
#[test]
fn gsub_single_multiple_alternate_ligature_extension_reverse() {
    let delta = table(&[1, 0, 2], vec![(2, words(&[2, 1, 1, 2, 0]))]);
    let extension = [words(&[1, 1, 0, 8]), single(1, 55)].concat();
    let reverse = table(
        &[1, 0, 1, 0, 1, 0, 1, 4],
        vec![(2, cov(&[2])), (6, cov(&[1])), (10, cov(&[3]))],
    );
    let directional = table(&[1, 0, 0, 1, 0, 1, 4], vec![(2, cov(&[1])), (8, cov(&[1]))]);
    for (k, t, text, want) in [
        (8, directional, "AAA", vec![1, 4, 1]),
        (1, delta, "AB", vec![3, 4]),
        (1, single(1, 5), "AB", vec![5, 2]),
        (2, seq(1, &[6, 7, 8]), "AB", vec![6, 7, 8, 2]),
        (2, seq(1, &[]), "AAB", vec![2]),
        (3, seq(1, &[3, 4]), "A", vec![3]),
        (4, lig(&[1, 2, 3], 7), "ABCD", vec![7, 4]),
        (7, extension, "A", vec![55]),
        (8, reverse, "ABCBC", vec![1, 4, 3, 2, 3]),
    ] {
        assert_eq!(
            ids(&shape(&fixture(false, lookup(k, 0, t), vec![]), text)),
            want,
            "lookup {k}"
        )
    }
    let bytes = sfnt(vec![(
        *b"GSUB",
        tagged(vec![(*b"salt", lookup(3, 0, seq(1, &[8, 12])))]),
    )]);
    let f = &mut fuel();
    let font = Font::parse(&bytes, f).unwrap();
    assert_eq!(
        ids(&font
            .shape(
                "A",
                &Options {
                    features: &[(*b"salt", 2)],
                    ..Options::default()
                },
                f
            )
            .unwrap()
            .glyphs),
        [12]
    )
}
fn context(fmt: u16, chain: bool, link: u16) -> Bytes {
    if fmt == 3 {
        if chain {
            return table(
                &[3, 1, 0, 2, 0, 0, 1, 0, 1, 1, link],
                vec![
                    (4, cov(&[1])),
                    (8, cov(&[2])),
                    (10, cov(&[3])),
                    (14, cov(&[4])),
                ],
            );
        }
        return table(
            &[3, 2, 1, 0, 0, 1, link],
            vec![(6, cov(&[2])), (8, cov(&[3]))],
        );
    }
    let rule = if chain {
        words(&[1, 1, 2, 3, 1, 4, 1, 1, link])
    } else {
        words(&[2, 1, 3, 1, link])
    };
    let set = table(&[1, 0], vec![(2, rule)]);
    if fmt == 1 {
        return table(&[1, 0, 1, 0], vec![(2, cov(&[2])), (6, set)]);
    }
    let class = words(&[1, 1, 4, 1, 2, 3, 4]);
    if chain {
        table(
            &[2, 0, 0, 0, 0, 3, 0, 0, 0],
            vec![
                (2, cov(&[2])),
                (4, class.clone()),
                (6, class.clone()),
                (8, class),
                (16, set),
            ],
        )
    } else {
        table(
            &[2, 0, 0, 3, 0, 0, 0],
            vec![(2, cov(&[2])), (4, class), (12, set)],
        )
    }
}
#[test]
fn both_contextual_families_and_all_six_formats_per_table() {
    for pos in [false, true] {
        for chain in [false, true] {
            for fmt in 1..=3 {
                let kind = if pos { 7 } else { 5 } + u16::from(chain);
                let child = if pos {
                    table(&[1, 0, 1, 17], vec![(2, cov(&[3]))])
                } else {
                    single(3, 9)
                };
                let bytes = fixture(
                    pos,
                    lookup(kind, 0, context(fmt, chain, 1)),
                    vec![lookup(1, 0, child)],
                );
                for (text, hit) in [
                    ("ABCD", true),
                    ("ABCA", !chain),
                    ("DBCD", !chain),
                    ("ABAD", false),
                ] {
                    let g = shape(&bytes, text);
                    if pos {
                        assert_eq!(g[2].x, if hit { 17 } else { 0 })
                    } else {
                        assert_eq!(
                            g[2].id,
                            if hit {
                                9
                            } else if text == "ABAD" {
                                1
                            } else {
                                3
                            }
                        )
                    }
                }
            }
        }
    }
}
#[test]
fn gpos_single_device_deltas_pairs_classes_and_extension() {
    let d = words(&[10, 10, 1, 0x4000]);
    let s = table(
        &[1, 0, 255, 1, 2, 3, 4, 0, 0, 0, 0],
        vec![
            (2, cov(&[1])),
            (14, d.clone()),
            (16, d.clone()),
            (18, d.clone()),
            (20, d),
        ],
    );
    let bytes = fixture(true, lookup(1, 0, s), vec![]);
    let f = &mut fuel();
    let g = Font::parse(&bytes, f)
        .unwrap()
        .shape(
            "A",
            &Options {
                ppem: Some(10),
                ..Options::default()
            },
            f,
        )
        .unwrap()
        .glyphs[0];
    assert_eq!((g.x, g.y, g.advance, g.y_advance), (101, 102, 603, 0));
    let s = table(&[2, 0, 4, 2, 6, 11], vec![(2, cov(&[1, 2]))]);
    let ext = [words(&[1, 1, 0, 8]), s.clone()].concat();
    for (k, sub) in [(1, s), (9, ext)] {
        let g = shape(&fixture(true, lookup(k, 0, sub), vec![]), "AB");
        assert_eq!((g[0].advance, g[1].advance), (506, 511))
    }
    let pair = table(
        &[2, 0, 4, 1, 0, 0, 2, 2, 0, 0, 0, 0, 0, 0, (-45i16) as u16, 7],
        vec![
            (2, cov(&[1])),
            (8, words(&[1, 1, 1, 1])),
            (10, words(&[2, 1, 2, 2, 1])),
        ],
    );
    let g = shape(&fixture(true, lookup(2, 0, pair), vec![]), "AB");
    assert_eq!((g[0].advance, g[1].x), (455, 7));
    let g = shape(&demo(), "AV fi a1");
    assert_eq!(g[0].advance, 440);
    assert_eq!(ids(&g), [1, 5, 45, 8, 45, 80, 81]);
}
#[test]
fn flags_filter_marks_and_ignore_bases_ligatures() {
    for (flags, input, expected) in [
        (8, "f́i", 8),
        (16, "f́i", 6),
        (16, "f̂i", 8),
        (256, "f̂i", 8),
        (512, "f̂i", 6),
        (2, "fi", 6),
    ] {
        let bytes = fixture(false, lookup(4, flags, lig(&[6, 7], 8)), vec![]);
        assert_eq!(shape(&bytes, input)[0].id, expected)
    }
    let bytes = sfnt(vec![(
        *b"GSUB",
        tagged(vec![
            (*b"liga", lookup(4, 0, lig(&[6, 7], 8))),
            (*b"liga", lookup(1, 4, single(8, 3))),
        ]),
    )]);
    assert_eq!(shape(&bytes, "fi")[0].id, 8)
}
#[test]
fn ligature_components_stacked_marks_and_cluster_spans() {
    let g = shape(&demo(), "f́í");
    assert_eq!(ids(&g), [8, 9, 9]);
    assert_eq!((g[0].start, g[0].end, g[0].components), (0, 6, 2));
    assert_eq!((g[1].component, g[2].component), (1, 2));
    assert_eq!(g[1].ligature, g[0].ligature);
    assert_eq!((g[1].x, g[2].x), (-410, -210));
    let g = shape(&demo(), "Á̂");
    assert_eq!((g[1].x, g[1].y, g[2].x, g[2].y), (-380, 230, -350, 380))
}
#[test]
fn arabic_forms_cursive_lam_alef_and_vocalization() {
    let font = demo();
    let g = shape(&font, "ببب");
    assert_eq!(ids(&g), [25, 24, 23]);
    let g = shape(&font, "بب");
    assert_eq!((g[0].advance, g[1].advance, g[1].y), (50, 100, -70));
    let g = shape(&font, "لَّا");
    assert_eq!(ids(&g), [17, 18, 22]);
    assert_eq!(g[1].component, 1);
    assert_eq!((g[1].x, g[1].y, g[0].x, g[0].y), (90, 180, 140, 270));
    assert_eq!(ids(&shape(&font, "ب\u{200c}ب")), [19, 19]);
    assert_eq!(shape(&font, "ܕܐ")[0].form, *b"fin3")
}
#[test]
fn indic_prebase_reph_conjunct_and_marks() {
    let g = shape(&demo(), "र्क्षिं");
    assert_eq!(ids(&g), [30, 34, 33, 31]);
    assert!(g.iter().all(|g| g.start == 0 && g.end == "र्क्षिं".len()));
    assert_eq!(g[3].y, 530);
    let g = shape(&demo(), "क्षु");
    assert_eq!(ids(&g), [34, 32]);
    assert_eq!(g[1].y, -220);
    assert_eq!(ids(&shape(&demo(), "कि कि")), [30, 28, 45, 30, 28])
}
#[test]
fn unicode_isolates_pairs_scripts_kinsoku_ruby() {
    let f = &mut fuel();
    let m = bidi_map("a (אב) b", None, f).unwrap();
    assert_eq!(m.visual_to_logical, [0, 1, 2, 4, 3, 5, 6, 7]);
    let m = bidi_map("A\u{2067}א\u{2066}BC\u{2069}ב\u{2069}D", None, f).unwrap();
    assert_eq!(m.visual_to_logical, [0, 1, 7, 6, 4, 5, 3, 2, 8, 9]);
    for (i, &j) in m.visual_to_logical.iter().enumerate() {
        assert_eq!(m.logical_to_visual[j], Some(i))
    }
    assert_eq!(bidi_map("\u{2069}א", None, f).unwrap().base, 1);
    assert_eq!(mirrored('('), ')');
    let runs = itemize("AΩя日", None, f).unwrap();
    assert_eq!(
        runs.iter().map(|r| r.script).collect::<Vec<_>>(),
        [*b"latn", *b"grek", *b"cyrl", *b"hani"]
    );
    let breaks = line_breaks("「日本」。日", f).unwrap();
    assert_eq!(
        breaks.iter().map(|b| b.byte).collect::<Vec<_>>(),
        [6, 15, 18]
    );
    let g = shape(&demo(), "「日本」。");
    assert_eq!((g[0].advance, g[0].x, g[4].advance), (250, -250, 250));
    assert_eq!(ruby_spacing(500, 800).unwrap().base_offset, 150);
}
#[test]
fn math_dimensions_staircases_scripts_assemblies_and_matrix() {
    use MathNode::*;
    let data = demo();
    let f = &mut fuel();
    let m = Font::parse(&data, f).unwrap().math(f).unwrap();
    assert_eq!(m.constants()[Constant::RadicalDegreeBottomRaisePercent], 60);
    assert_eq!(m.constants()[Constant::AxisHeight], 250);
    assert!(m.info(43).unwrap().extended);
    assert_eq!(m.info(13).unwrap().italic, 35);
    assert_eq!(m.kern(13, Corner::TopRight, 399), Ok(-60));
    assert_eq!(m.kern(13, Corner::TopRight, 400), Ok(20));
    let x = Atom(13);
    let y = Atom(14);
    let row = m.layout(&Row(&[x, y]), f).unwrap();
    assert_eq!((row.width, row.glyphs[1].x), (1000, 500));
    let root = m.layout(&Radical(&x), f).unwrap();
    assert_eq!(
        root.rules,
        [Rule {
            x: 500,
            y: 800,
            width: 500,
            height: 40
        }]
    );
    assert_eq!(root.ascent, 900);
    let b = m.layout(&Sup(&x, &y), f).unwrap();
    assert_eq!((b.glyphs[1].x, b.glyphs[1].y), (483, 400));
    let b = m.layout(&Sub(&x, &y), f).unwrap();
    assert_eq!(b.glyphs[1].x, 448);
    let b = m.layout(&Frac(&x, &y), f).unwrap();
    assert_eq!(
        b.rules,
        [Rule {
            x: 0,
            y: 230,
            width: 500,
            height: 40
        }]
    );
    assert_eq!((b.glyphs[0].y, b.glyphs[1].y), (550, -550));
    let b = m.layout(&Accent(&x, 44), f).unwrap();
    assert_eq!(b.glyphs[1].x, 110);
    let b = m
        .layout(
            &LargeOp {
                glyph: 43,
                lower: Some(&x),
                upper: Some(&y),
            },
            f,
        )
        .unwrap();
    assert_eq!(b.glyphs[0].id, 62);
    assert!(b.glyphs[1].y > b.glyphs[0].y && b.glyphs[0].y > b.glyphs[2].y);
    let b = m.stretch(41, true, 3000, f).unwrap();
    assert_eq!(b.ascent + b.descent, 3000);
    assert!(b.glyphs.len() > 4);
    for w in b.glyphs.windows(2) {
        let size = if w[0].id == 70 { 400 } else { 300 };
        let overlap = w[0].y + size - w[1].y;
        assert!((40..=100).contains(&overlap));
    }
    let b = m.stretch(44, false, 2000, f).unwrap();
    assert_eq!(b.width, 2000);
    assert_eq!(b.glyphs[0].id, 75);
    let b = formula(&m, f).unwrap();
    assert_eq!(b.rules.len(), 4);
    assert!(b.glyphs.iter().filter(|g| g.id == 71).count() > 8);
    let b = m.layout(&Matrix(&[&[x, y], &[y, x]]), f).unwrap();
    assert_eq!((b.glyphs[0].x, b.glyphs[1].x), (0, 1000));
    assert_eq!(b.glyphs[0].x, b.glyphs[2].x)
}
#[test]
fn bounds_budget_depth_and_cycle() {
    let data = demo();
    for i in 0..data.len() {
        assert!(Font::parse(&data[..i], &mut fuel()).is_err(), "{i}")
    }
    let cyclic = fixture(
        false,
        lookup(5, 0, table(&[3, 1, 1, 0, 0, 0], vec![(6, cov(&[1]))])),
        vec![],
    );
    let f = &mut Fuel::new(8192, 10000, 4);
    let font = Font::parse(&cyclic, f).unwrap();
    assert_eq!(
        font.shape("A", &Options::default(), f),
        Err(Error::Budget(BudgetError::DepthExceeded))
    );
    assert_eq!(f.depth(), 0);
    let data = fixture(false, lookup(2, 0, seq(1, &[3; 1024])), vec![]);
    let f = &mut Fuel::new(4096, 10000, 10);
    let font = Font::parse(&data, f).unwrap();
    assert_eq!(
        font.shape("A", &Options::default(), f),
        Err(Error::Budget(BudgetError::BytesExhausted))
    );
    assert_eq!(
        font.shape("AAAA", &options(), &mut Fuel::new(4096, 2, 10)),
        Err(Error::Budget(BudgetError::StepsExhausted))
    );
    let data = demo();
    let m = Font::parse(&data, &mut fuel())
        .unwrap()
        .math(&mut fuel())
        .unwrap();
    assert_eq!(
        m.stretch(41, true, i64::MAX, &mut fuel()),
        Err(Error::Limit)
    );
    assert_eq!(
        formula(&m, &mut Fuel::new(1024, 10000, 1)),
        Err(Error::Budget(BudgetError::DepthExceeded))
    )
}
#[test]
fn altered_offsets_and_counts_do_not_panic() {
    let mut bytes = demo();
    for j in 0..bytes.len() {
        let old = bytes[j];
        bytes[j] = 255;
        let f = &mut Fuel::new(64000, 15000, 6);
        if let Ok(font) = Font::parse(&bytes, f) {
            let _ = font.shape("AV f́i لَّا र्क्षिं", &options(), f);
            if let Ok(m) = font.math(f) {
                let _ = formula(&m, f);
            }
        }
        assert_eq!(f.depth(), 0);
        bytes[j] = old
    }
}
#[test]
fn unclassified_spacing_matra_is_visible_to_filtered_lookup() {
    let sub = tagged(vec![(*b"pres", lookup(1, 16, single(30, 83)))]);
    let bytes = sfnt(vec![(*b"GSUB", sub)]);
    assert_eq!(ids(&shape(&bytes, "कि")), [83, 28])
}
#[test]
fn rtl_paragraphs_do_not_reverse_each_other() {
    let bytes = demo();
    let result = Font::parse(&bytes, &mut fuel())
        .unwrap()
        .shape("אב\nבא", &options(), &mut fuel())
        .unwrap();
    assert_eq!(ids(&result.glyphs), [47, 46, 46, 47]);
    assert_eq!(result.clusters, [Some(1), Some(0), None, Some(3), Some(2)])
}
#[test]
fn combining_marks_share_a_cluster() {
    let bytes = demo();
    let result = Font::parse(&bytes, &mut fuel())
        .unwrap()
        .shape("Á̂", &options(), &mut fuel())
        .unwrap();
    assert_eq!(result.clusters, [Some(0); 3]);
    assert!(result.glyphs.iter().all(|g| g.start == 0 && g.end == 5));
}
#[test]
fn filtered_cursive_chain_retains_the_previous_base() {
    let subtable = table(
        &[1, 0, 3, 0, 0, 0, 0, 0, 0],
        vec![
            (2, cov(&[1, 2, 3])),
            (8, words(&[1, 400, 100])),
            (10, words(&[1, 50, 30])),
            (12, words(&[1, 400, 100])),
            (14, words(&[1, 50, 30])),
        ],
    );
    let bytes = fixture(true, lookup(3, 9, subtable), vec![]);
    let g = shape(&bytes, "ÁBC");
    assert_eq!((g[0].y, g[2].y, g[3].y), (-140, -70, 0))
}
#[test]
fn split_then_ligate_gives_distinct_ligature_identifiers() {
    let sub = tagged(vec![
        (*b"ccmp", lookup(2, 0, seq(1, &[6, 7, 6, 7]))),
        (*b"liga", lookup(4, 0, lig(&[6, 7], 8))),
    ]);
    let g = shape(&sfnt(vec![(*b"GSUB", sub)]), "A");
    assert_eq!(ids(&g), [8, 8]);
    assert_ne!(g[0].ligature, g[1].ligature)
}
#[test]
fn canonical_pairs_preserve_original_spans() {
    let font = demo();
    let g = shape(&font, "Ä");
    assert_eq!(ids(&g), [84]);
    assert_eq!((g[0].start, g[0].end), (0, 3));
    assert_eq!(ids(&shape(&font, "Á")), [1, 9]);
}

#[test]
fn rejects_aliased_tables_and_wrong_table_versions() {
    let mut data = demo();
    let address = data[20..24].to_vec();
    data[36..40].copy_from_slice(&address);
    assert!(matches!(
        Font::parse(&data, &mut fuel()),
        Err(Error::Invalid)
    ));
    let bytes = sfnt(vec![(*b"maxp", words(&[0, 0, 128]))]);
    assert!(matches!(
        Font::parse(&bytes, &mut fuel()),
        Err(Error::Invalid)
    ));
}

#[test]
fn every_feature_toggle_works_and_can_be_disabled() {
    for tag in [
        *b"smcp", *b"tnum", *b"onum", *b"frac", *b"dlig", *b"salt", *b"liga", *b"kern",
    ] {
        let pos = &tag == b"kern";
        let sub = if pos {
            table(&[1, 0, 4, 20], vec![(2, cov(&[1]))])
        } else {
            single(1, 87)
        };
        let bytes = sfnt(vec![(
            if pos { *b"GPOS" } else { *b"GSUB" },
            tagged(vec![(tag, lookup(1, 0, sub))]),
        )]);
        let font = Font::parse(&bytes, &mut fuel()).unwrap();
        for enabled in [0, 1] {
            let opt = Options {
                features: &[(tag, enabled)],
                ..Options::default()
            };
            let g = font.shape("A", &opt, &mut fuel()).unwrap().glyphs[0];
            if pos {
                assert_eq!(g.advance, 500 + 20 * i32::from(enabled))
            } else {
                assert_eq!(g.id, if enabled == 1 { 87 } else { 1 })
            }
        }
    }
}
