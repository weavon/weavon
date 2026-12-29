use Finding::*;
use weavon_diff_matrix::*;

fn run<'a>(docs: &[Document<'a>]) -> Result<Matrix<'a>> {
    compare(
        docs,
        Options::default(),
        &mut Fuel::new(10 << 20, 10 << 20, 20),
    )
}

#[test]
fn diamond_and_ties() -> Result<()> {
    let m = run(&[
        Document::markdown("A", "---\nmodified: 2022-01-01T00:00:00Z\n---\nred\nblue"),
        Document::markdown("B", "---\nmodified: 2022-01-02T00:00:00Z\n---\ngreen\nblue"),
        Document::markdown("C", "---\nmodified: 2022-01-02T00:00:00Z\n---\nred\ngold"),
        Document::markdown("D", "---\nmodified: 2022-01-03T00:00:00Z\n---\ngreen\ngold"),
    ])?;
    let l = m.lineage();
    assert_eq!(l.tree.len(), 3);
    assert_eq!(l.candidates.len(), 4);
    assert_eq!(l.chronology, [0, 1, 2, 3]);
    assert!(l.findings.contains(&Fork {
        base: 0,
        left: 1,
        right: 2,
        join: Some(3)
    }));
    assert!(l.findings.contains(&TimestampTie(1, 2)));
    assert!(l.findings.contains(&ParentTie(3)));
    Ok(())
}

#[test]
fn inversion_is_evidence_not_a_direction() -> Result<()> {
    let m = run(&[
        Document::markdown("A", "---\nmodified: 2022-01-02T00:00:00Z\n---\nx y"),
        Document::markdown("B", "---\nmodified: 2022-01-01T00:00:00Z\n---\nx z"),
        Document::markdown("C", "---\nmodified: 2022-01-03T00:00:00Z\n---\nw z"),
    ])?;
    assert_eq!(m.lineage().chronology, [1, 0, 2]);
    assert!(m.lineage().findings.contains(&Inversion {
        middle: 1,
        left: 0,
        right: 2
    }));
    Ok(())
}

#[test]
fn conflict_and_absence() -> Result<()> {
    let a = Document::markdown("A", "copy");
    let m = run(&[
        Document {
            fallback: Some(ExternalTimestamp(Utc::parse("2020-01-01")?)),
            ..a
        },
        Document {
            label: "B",
            fallback: Some(ExternalTimestamp(Utc::parse("2019-01-01")?)),
            ..a
        },
        Document::markdown(
            "C",
            "---\nmodified: 2021-03-01T01:02:03Z\ncreated: 2021-03-01T01:02:03Z\n---\ncopy",
        ),
        Document::markdown("D", "no time"),
    ])?;
    assert_eq!(m.lineage().chronology, [1, 0, 2, 3]);
    assert!(m.lineage().candidates.is_empty());
    assert!(m.lineage().tree.iter().all(|e| !e.directed));
    for finding in [
        CreatedEqualsModified(2),
        MissingModified(0),
        MissingModified(3),
        IdenticalContentDifferentDates(0, 1),
        IdenticalContentDifferentDates(1, 2),
    ] {
        assert!(m.lineage().findings.contains(&finding));
    }
    assert_eq!(m.versions()[1].representative, 0);
    assert_eq!(m.versions()[2].cluster, 0);
    assert!(m.versions()[3].outlier);
    Ok(())
}

#[test]
fn near_class_and_exact_class_differ() -> Result<()> {
    let a = "the clerk must file a copy of each completed order with the regional office before the final collection on the following monday";
    let b = "the clerk must file a copy of each completed order with the regional office before the final collection on the following tuesday";
    let m = run(&[
        Document::markdown("a", a),
        Document::markdown("b", b),
        Document::markdown("c", a),
    ])?;
    assert!(m.pairs()[0].near);
    assert_eq!(m.pairs()[0].score.similarity_bp, 9130);
    assert_eq!(m.versions()[1].representative, 1);
    assert_eq!(m.versions()[1].cluster, 0);
    assert_eq!(m.versions()[2].representative, 0);
    Ok(())
}

#[test]
fn rank_ties_do_not_supply_direction_or_candidates() -> Result<()> {
    let a = Document::markdown("a", "---\nmodified: 2024-01-01\n---\nx");
    let b = Document::markdown("b", "---\nmodified: 2024-01-03\n---\ny");
    let c = Document::markdown("c", "---\nmodified: 2024-01-02\n---\nz");
    let matrix = run(&[b, c, a])?;
    assert_eq!(matrix, run(&[a, b, c])?);
    let l = matrix.lineage();
    assert_eq!(l.chronology, [0, 2, 1]);
    assert_eq!(
        l.tree,
        [
            Edge {
                a: 0,
                b: 2,
                directed: false
            },
            Edge {
                a: 1,
                b: 2,
                directed: false
            }
        ]
    );
    assert!(l.candidates.is_empty());
    Ok(())
}

#[test]
fn fork_inversion_and_input_rules() -> Result<()> {
    let docs = [
        Document::markdown("a", "---\nmodified: 2024-01-01T00:00:00Z\n---\nx\ny"),
        Document::markdown("b", "---\nmodified: 2024-01-02T00:00:00Z\n---\nx\nq"),
        Document::markdown("c", "---\nmodified: 2024-01-02T00:00:00Z\n---\np\ny"),
    ];
    let m = run(&docs)?;
    assert!(m.lineage().findings.contains(&Fork {
        base: 0,
        left: 1,
        right: 2,
        join: None
    }));
    assert!(m.lineage().findings.contains(&Inversion {
        middle: 0,
        left: 1,
        right: 2
    }));
    for (outlier_bp, near_bp) in [(3, 2), (1, 10001)] {
        assert_eq!(
            compare(
                &docs,
                Options {
                    near_bp,
                    outlier_bp,
                    ..Options::default()
                },
                &mut Fuel::new(1 << 20, 1 << 20, 64)
            ),
            Err(Error::InvalidOptions)
        );
    }
    let d = Document::markdown(
        "a",
        "---\ndate: 2023-01-01\nmodified: 2024-01-01T00:00:00Z\n---\nx",
    );
    let m = run(&[d, docs[1]])?;
    assert!(m.versions()[0].dates.uncertain);
    assert!(!m.lineage().tree[0].directed);
    Ok(())
}
