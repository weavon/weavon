mod common;
use common::{cases, pdf::pdf};
use weavon_pdf_decompile::*;

#[test]
fn labeled_documents() {
    for case in cases() {
        let mut f = default_fuel();
        let pdf = extract_pdf(&case.bytes, &mut f).unwrap();
        let doc = recover(&pdf, &mut f).unwrap();
        let md = doc.markdown(&mut f).unwrap();
        let blocks = doc
            .blocks
            .iter()
            .filter(|b| !b.kind.chrome())
            .collect::<Vec<_>>();
        assert_eq!(
            blocks.iter().map(|b| b.text.as_str()).collect::<Vec<_>>(),
            case.expected,
            "{} {md}",
            case.name
        );
        let coverage = doc.exact_text_coverage(&pdf, &mut f).unwrap();
        assert_eq!(coverage.retained + coverage.discretionary, coverage.input);
        for (a, b, joined) in case.joins {
            assert_eq!(
                blocks
                    .iter()
                    .any(|v| v.text.contains(a) && v.text.contains(b)),
                joined
            )
        }
        match case.name {
            "academic" => {
                assert_eq!(doc.columns, 2);
                assert!(md.starts_with("# A study"));
                assert_eq!(blocks[3].column, 2)
            }
            "legal" => {
                assert_eq!(doc.blocks.iter().filter(|b| b.kind.chrome()).count(), 4);
                assert!(!md.contains("Service terms"));
                assert!(
                    md.contains("conditions[^1]") && md.contains("[^1]: The schedule applies."),
                    "{md}"
                );
                assert_eq!(
                    blocks
                        .iter()
                        .filter_map(|b| if let Kind::Item { depth, .. } = b.kind {
                            Some(depth)
                        } else {
                            None
                        })
                        .collect::<Vec<_>>(),
                    [0, 1, 2, 0]
                );
            }
            "ruled" | "financial" => {
                let Kind::Table(t) = &blocks[1].kind else {
                    panic!("{md}")
                };
                assert_eq!(t.grid(&mut f).unwrap(), case.grid);
                assert_eq!(t.decimal_columns, [1, 2]);
            }
            "book" => {
                assert_eq!(coverage.discretionary, 1);
                assert!(!md.contains("Coastal records"))
            }
            "technical" => assert!(
                md.contains("mc^{2}")
                    && md.contains("$x = 3$")
                    && md.contains("```")
                    && md.contains("![]"),
                "{md}"
            ),
            _ => unreachable!(),
        }
    }
}

#[test]
fn detects_missing_extra_and_changed_text() {
    let p = extract_pdf(&cases()[0].bytes, &mut default_fuel()).unwrap();
    let original = recover(&p, &mut default_fuel()).unwrap();
    for i in 0..3 {
        let mut doc = original.clone();
        match i {
            0 => {
                doc.blocks.remove(0);
            }
            1 => doc.blocks.push(doc.blocks[1].clone()),
            _ => doc.blocks[1].text.push('X'),
        }
        assert_eq!(
            doc.exact_text_coverage(&p, &mut default_fuel()),
            Err(Error::Coverage)
        );
    }
}

#[test]
fn spanning_cells_and_fraction() {
    let data = pdf(&[
        r"40 500 300 90 re S 40 530 m 190 530 l 40 560 m 340 560 l 190 500 m 190 560 l S
         BT /F 12 Tf 60 570 Td (All products) Tj 0 -30 Td (East) Tj 160 0 Td (Total) Tj -160 -30 Td (West) Tj
         1 0 0 1 100 400 Tm (x) Tj 0 -20 Td (y) Tj ET 90 392 m 118 392 l S",
    ]);
    let mut f = default_fuel();
    let d = decompile_pdf(&data, &mut f).unwrap();
    let Kind::Table(t) = &d.blocks[0].kind else {
        panic!()
    };
    assert!(
        t.cells
            .iter()
            .any(|c| c.col_span == 2 && c.text == "All products")
    );
    assert!(t.cells.iter().any(|c| c.row_span == 2 && c.text == "Total"));
    assert!(d.markdown(&mut f).unwrap().contains("\\frac{x}{y}"));
}

#[test]
fn live_reflow() {
    for case in cases() {
        let mut f = default_fuel();
        let doc = decompile_pdf(&case.bytes, &mut f).unwrap();
        let mut lengths = Vec::new();
        for width in [Width::Narrow, Width::Original, Width::Wide] {
            let result = doc.reflow(width, &mut f);
            let layout = result.unwrap_or_else(|e| panic!("{} {width:?} {e:?}", case.name));
            lengths.push(layout.lines.len());
            let mut altered = layout.clone();
            altered.lines[0].text.push('z');
            assert_eq!(altered.verify(&doc, &mut f), Err(Error::Coverage));
            altered = layout.clone();
            altered.lines[1].bounds = altered.lines[0].bounds;
            assert!(altered.verify(&doc, &mut f).is_err());
        }
        if case.name == "academic" {
            assert!(lengths[0] > lengths[2], "{lengths:?}");
            let mut changed = doc.clone();
            changed.blocks[2].text.push_str(&" inserted".repeat(20));
            let rerun = changed.reflow(Width::Original, &mut f).unwrap();
            assert!(rerun.lines.len() > lengths[1]);
        }
    }
}

#[test]
fn page_port_and_long_edit() {
    let p = extract_pdf(&cases()[0].bytes, &mut default_fuel()).unwrap();
    let pages = p.pages.as_slice();
    let mut doc = recover(pages, &mut default_fuel()).unwrap();
    doc.blocks[2].text.push_str(&" twelve birds".repeat(250));
    let mut f = default_fuel();
    let layout = doc.reflow(Width::Narrow, &mut f).unwrap();
    assert!(layout.pages.len() > 1);
    layout.verify(&doc, &mut f).unwrap();
    let mut budget = Fuel::new(8000, 20000, 4);
    assert!(matches!(recover(pages, &mut budget), Err(Error::Budget(_))));
    assert_eq!(budget.depth(), 0);
}

#[test]
fn separate_marginalia_and_chrome() {
    let bytes = pdf(&[
        r"BT /F 12 Tf 50 590 Td (The long body text in the main column) Tj 0 -15 TD (continues here.) Tj /F 9 Tf 1 0 0 1 480 590 Tm (Side note) Tj ET",
    ]);
    let doc = decompile_pdf(&bytes, &mut default_fuel()).unwrap();
    assert_eq!(doc.blocks.len(), 2);
    assert_eq!(doc.blocks[1].kind, Kind::Sidenote);
    assert_eq!(
        doc.blocks[0].text,
        "The long body text in the main column continues here."
    );
}
