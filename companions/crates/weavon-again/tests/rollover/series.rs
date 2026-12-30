use super::*;

fn amount(series: usize, metric: usize, p: usize) -> usize {
    10000 * (series + 1) + 100 * metric + p * (1 + series % 7)
}
fn row(metric: usize) -> Vec<String> {
    vec![
        format!("Division {}", metric / 5),
        format!("Metric {}", metric % 5),
    ]
}
fn snapshot(series: usize, p: usize) -> Workbook {
    let mut sheets = Vec::new();
    for (name, metrics) in [("Main", 0..42), ("Changed", 42..44)] {
        let mut rows = Vec::new();
        let mut cells = Vec::new();
        for m in metrics {
            rows.push(row(m));
            let value = amount(series, m, p);
            let decoy =
                if p < 4 && ((m < 22 && m % 2 == 0) || m == 38 || m == 39 || (m == 40 && p == 1)) {
                    value
                } else {
                    value + 50
                };
            let cell = if m == 41 && p == 4 {
                Cell::Stale
            } else {
                val(&value.to_string())
            };
            cells.push(vec![cell, val(&decoy.to_string())]);
        }
        if p == 4 && name == "Changed" {
            rows.insert(0, vec!["New row".into()]);
            cells.insert(0, vec![val("99"), val("100")]);
        }
        sheets.push(
            Sheet::new(
                name,
                (series + 1, series + 1),
                rows,
                labels(&["Actual", "Decoy"]),
                cells,
            )
            .unwrap(),
        );
    }
    Workbook::new(
        rev(&format!("source{series}.xlsx"), p),
        &format!("Month {p}"),
        sheets,
    )
    .unwrap()
}

#[test]
fn thirty_series() {
    let (mut confirmed, mut inferred, mut asked, mut refused, mut errors) = (0, 0, 0, 0, 0);
    for series in 0..30 {
        let books: Vec<_> = (1..=4).map(|p| snapshot(series, p)).collect();
        for m in 0..44 {
            let slots: Vec<_> = (1..=3)
                .map(|p| {
                    Slot::new(
                        rev(&format!("report{series}.docx"), p),
                        &format!("slot-{m}"),
                        m as u32 + 1,
                        &format!("Metric {}", m % 5),
                        Target::Table,
                        n(&amount(series, m, p).to_string()),
                    )
                    .unwrap()
                })
                .collect();
            let past: Vec<_> = slots.iter().zip(&books).map(|(s, b)| pair(s, b)).collect();
            let key = SemanticKey {
                sheet: if m < 42 { "Main" } else { "Changed" }.into(),
                row_label_path: row(m),
                col_label_path: vec!["Actual".into()],
            };
            let explicit = !(22..41).contains(&m);
            let saved = explicit.then(|| ConfirmedBinding::confirm(past[2], &key).unwrap());
            let history = match m {
                0..=21 | 36 | 41..=43 => &past[2..],
                37 => &past[1..],
                _ => &past[..],
            };
            let r = run(history, &books[3], saved.as_ref());
            match r.resolution {
                Resolution::Unique(p) => {
                    if explicit {
                        confirmed += 1
                    } else {
                        inferred += 1
                    }
                    let expected = 10000 * (series + 1) + 100 * m + 4 * (series % 7 + 1);
                    if m >= 36
                        || p.binding().key() != &key
                        || p.replacement() != expected.to_string()
                    {
                        errors += 1
                    }
                }
                Resolution::Ask(candidates) => {
                    assert!((36..=40).contains(&m));
                    assert_eq!(candidates.len(), if (38..=39).contains(&m) { 2 } else { 1 });
                    asked += 1
                }
                Resolution::Refused(reason) => {
                    assert!(m >= 41);
                    assert_eq!(
                        reason.code(),
                        if m == 41 {
                            "E_STALE_CACHE"
                        } else {
                            "E_NO_MATCH"
                        }
                    );
                    refused += 1
                }
            }
        }
    }
    println!(
        "series=30 slots=1320 auto={} confirmed={confirmed} inferred={inferred} ask={asked} refused={refused} silent_errors={errors}",
        confirmed + inferred
    );
    assert_eq!(
        (confirmed, inferred, asked, refused, errors),
        (660, 420, 150, 90, 0)
    );
}
