use weavon_diff_matrix::*;

fn fuel() -> Fuel {
    Fuel::new(32 << 20, 64 << 20, 64)
}

fn reference(a: &[&str], b: &[&str]) -> u32 {
    if a.is_empty() || b.is_empty() {
        return (a.len() + b.len()) as u32;
    }
    let replace = reference(&a[1..], &b[1..]) + u32::from(a[0] != b[0]);
    replace
        .min(1 + reference(&a[1..], b))
        .min(1 + reference(a, &b[1..]))
}

#[test]
fn exhaustive_words_and_reversal() -> Result<()> {
    let texts: Vec<_> = (1..32)
        .map(|i: u32| {
            (0..i.ilog2())
                .map(|b| if i & (1 << b) == 0 { "a" } else { "b" })
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect();
    for a in &texts {
        for b in &texts {
            let eval = |a: &str, b: &str| -> Result<Score> {
                let m = compare(
                    &[Document::markdown("Y", b), Document::markdown("X", a)],
                    Options::default(),
                    &mut fuel(),
                )?;
                assert_eq!(m.score(0, 1), m.score(1, 0).map(Score::reverse));
                Ok(m.pairs()[0].score)
            };
            let score = eval(a, b)?;
            assert_eq!(score, eval(b, a)?.reverse());
            assert_eq!(
                score.words.distance,
                reference(
                    &a.split_whitespace().collect::<Vec<_>>(),
                    &b.split_whitespace().collect::<Vec<_>>()
                )
            );
        }
    }
    Ok(())
}

#[test]
fn moves_and_copies() -> Result<()> {
    let a = "A B\nC\nD";
    let b = "D\nA   B\nC\nE";
    let mut docs = [
        Document::markdown("a", a),
        Document::markdown("b", b),
        Document::markdown("c", a),
        Document::markdown("d", b),
    ];
    let matrix = compare(&docs, Options::default(), &mut fuel())?;
    docs.reverse();
    assert_eq!(matrix, compare(&docs, Options::default(), &mut fuel())?);
    assert_eq!(matrix.pairs().len(), 6);
    let s = matrix.pairs()[0].score;
    assert_eq!(
        s.blocks,
        Edits {
            added: 1,
            moved: 1,
            distance: 2,
            ..Edits::default()
        }
    );
    assert_eq!(s.words.moved, 1);
    assert_eq!(matrix.score(1, 2), Some(s.reverse()));
    assert_eq!(matrix.score(2, 3), Some(s));
    assert!(matrix.pairs()[1].score.exact);
    assert_eq!(matrix.score(0, 4), None);
    Ok(())
}

#[test]
fn limits_and_identity() -> Result<()> {
    let labels: Vec<_> = (0..65).map(|i| i.to_string()).collect();
    let docs: Vec<_> = labels
        .iter()
        .map(|label| Document::markdown(label, label))
        .collect();
    let opts = Options::default();
    assert_eq!(compare(&docs, opts, &mut fuel()), Err(Error::DocumentLimit));
    assert_eq!(compare(&docs[..64], opts, &mut fuel())?.pairs().len(), 2016);
    assert_eq!(
        compare(
            &docs[..2],
            Options {
                max_documents: 1,
                ..opts
            },
            &mut fuel()
        ),
        Err(Error::DocumentLimit)
    );
    for mut f in [Fuel::new(0, 10000, 5), Fuel::new(10000, 1, 5)] {
        assert!(matches!(
            compare(&docs[..2], opts, &mut f),
            Err(Error::Limit(_))
        ));
    }
    assert_eq!(
        compare(&[docs[0], docs[0]], opts, &mut fuel()),
        Err(Error::DuplicateLabel)
    );
    let abc = Document::markdown("x", "abc");
    let m = compare(&[abc], opts, &mut fuel())?;
    assert_eq!(
        m.versions()[0].digest.to_string(),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(
        compare(
            &[
                abc,
                Document {
                    label: "z",
                    text: "x",
                    ..abc
                }
            ],
            opts,
            &mut fuel()
        ),
        Err(Error::InconsistentText)
    );
    assert!(compare(&[], opts, &mut fuel())?.pairs().is_empty());
    Ok(())
}

#[test]
fn exact_copies_skip_quadratic_work_and_budget_errors_propagate() -> Result<()> {
    let body = "alpha beta ".repeat(500);
    let other = "gamma delta ".repeat(500);
    let a = Document::markdown("a", &body);
    let b = Document::markdown("b", &body);
    let c = Document::markdown("b", &other);
    let budget = || Fuel::new(1 << 20, 100_000, 32);
    assert!(
        compare(&[a, b], Options::default(), &mut budget())?.pairs()[0]
            .score
            .exact
    );
    assert_eq!(
        compare(&[a, c], Options::default(), &mut budget()),
        Err(Error::Limit(BudgetError::StepsExhausted))
    );
    Ok(())
}

#[test]
fn same_words_different_structure() -> Result<()> {
    let docs = [
        Document::markdown("A", "one   two\r\n\nthree"),
        Document::markdown("B", "one two three"),
    ];
    let m = compare(&docs, Options::default(), &mut fuel())?;
    let s = m.pairs()[0].score;
    assert_eq!(s.words.distance, 0);
    assert_eq!(s.blocks.distance, 2);
    assert_eq!(s.similarity_bp, 6000);
    assert!(!s.exact);
    Ok(())
}

#[test]
fn unspaced_runs_preserve_blocks_and_neighboring_words() -> Result<()> {
    for run in [
        "汉字",
        "𠀀漢",
        "かな",
        "カナ",
        "ภาษา",
        "ພາສາ",
        "ភាសា",
        "မြန်မာ",
    ] {
        let a = format!("before{run}after");
        let b = format!(
            "before {} after",
            run.chars()
                .map(|c| c.to_string())
                .collect::<Vec<_>>()
                .join(" ")
        );
        let matrix = compare(
            &[Document::markdown("a", &a), Document::markdown("b", &b)],
            Options::default(),
            &mut fuel(),
        )?;
        let score = matrix.pairs()[0].score;
        assert_eq!(score.words, Edits::default(), "{run}");
        assert_eq!(score.blocks.distance, 1);
        assert_eq!(
            score.similarity_bp,
            (10_000 - 10_000_usize.div_ceil(run.chars().count() + 3)) as u16
        );
    }
    Ok(())
}
