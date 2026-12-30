use weavon_again::*;

fn inspect(
    text: &str,
    raw: &str,
    unit: Unit,
    target: Target,
    old: i128,
    new: i128,
) -> Vec<StoryFlip> {
    let slot = Slot::new(
        Revision::new("doc", text.as_bytes(), "v1").unwrap(),
        "metric",
        42,
        "Sales",
        target,
        Number::parse(raw, unit, 0).unwrap(),
    )
    .unwrap()
    .on_page(3)
    .unwrap()
    .in_text(text, text.find(raw).unwrap())
    .unwrap();
    let old = Decimal::new(old, 0).unwrap();
    let new = Decimal::new(new, 0).unwrap();
    inspect_story(
        &slot,
        StoryChange {
            old_delta: Some(old),
            new_delta: new,
            old_level: old,
            new_level: new,
        },
        "9",
    )
}
fn detect(cue: &str, old: i128, new: i128) -> Vec<StoryFlip> {
    inspect(
        &format!("Sales {cue} 8."),
        "8",
        Unit::Dimensionless,
        Target::Level,
        old,
        new,
    )
}
#[test]
fn upward_and_downward_lexicon() {
    for (sign, cues) in [
        (
            1,
            &[
                "rose",
                "increased",
                "grew",
                "climbed",
                "gained",
                "expanded",
                "accelerated",
                "above",
                "exceeded",
                "up",
                "surplus",
                "profit",
            ][..],
        ),
        (
            -1,
            &[
                "fell",
                "declined",
                "dropped",
                "decreased",
                "shrank",
                "contracted",
                "slipped",
                "below",
                "fell short",
                "down",
                "deficit",
                "loss",
            ][..],
        ),
    ] {
        for cue in cues {
            for new in [-sign, 0] {
                let flips = detect(cue, sign, new);
                assert_eq!(flips.len(), 1, "{cue}");
                assert_eq!(flips[0].cue, *cue);
                assert_eq!(flips[0].new_delta.amount(), new);
            }
            assert!(detect(cue, sign, sign * 2).is_empty(), "{cue}");
            assert!(detect(cue, -sign, -sign).is_empty(), "{cue}");
        }
    }
}
#[test]
fn flat_and_materiality() {
    for cue in ["held steady", "unchanged", "steady", "flat"] {
        assert_eq!(detect(cue, 0, -1).len(), 1);
        assert!(detect(cue, 0, 0).is_empty());
    }
    let slot = Slot::new(
        Revision::new("doc", b"10", "v1").unwrap(),
        "s",
        1,
        "Sales",
        Target::Level,
        Number::parse("10", Unit::Dimensionless, 0).unwrap(),
    )
    .unwrap()
    .in_text("Flat at 10", 8)
    .unwrap();
    let zero = Decimal::new(0, 0).unwrap();
    let tiny = Decimal::new(4, -1).unwrap();
    let change = StoryChange {
        old_delta: Some(zero),
        new_delta: tiny,
        old_level: zero,
        new_level: tiny,
    };
    assert!(inspect_story(&slot, change, "10.4").is_empty());
}
#[test]
fn negation_keeps_zero_in_scope() {
    for (cue, sign) in [
        ("did not rise", 1),
        ("no longer fell", -1),
        ("failed to grow", 1),
        ("didn't increase", 1),
        ("did not fall", -1),
    ] {
        assert!(detect(cue, -sign, 0).is_empty());
        assert!(detect(cue, -sign, -sign).is_empty());
        assert_eq!(detect(cue, -sign, sign)[0].cue, cue);
    }
}
#[test]
fn metric_and_sentence_offsets_are_exact() {
    let text = "Préface. Sales rose to 1,230.5, while costs fell to 98.1. Sales rose again.";
    let flips = inspect(text, "1,230.5", Unit::Dimensionless, Target::Level, 10, -5);
    assert_eq!(flips.len(), 1);
    let f = &flips[0];
    assert_eq!(f.locator, "doc#p3/b42");
    assert_eq!(f.quote, "Sales rose to 1,230.5, while costs fell to 98.1.");
    assert_eq!(f.old_delta.unwrap().amount(), 10);
    assert_eq!(&text[f.sentence.clone()], f.quote);
    assert_eq!(&text[f.number.clone()], "1,230.5");
    assert_eq!(&text[f.cue_range.clone()], "rose");
    assert!(inspect(text, "98.1", Unit::Dimensionless, Target::Level, -1, -2).is_empty());
    assert!(
        inspect(
            "Sales rose to 5 and costs were 7.",
            "7",
            Unit::Dimensionless,
            Target::Level,
            1,
            -1
        )
        .is_empty()
    );
}
#[test]
fn distinct_rate_units_and_unchanged_direction() {
    for (suffix, unit) in [
        ("percent", Unit::Percent),
        ("percentage points", Unit::PercentagePoints),
        ("basis points", Unit::BasisPoints),
    ] {
        let text = format!("Margin grew by 5 {suffix}.");
        let f = inspect(&text, "5", unit.clone(), Target::Change, 1, -1);
        assert_eq!(f[0].unit, unit);
        assert!(inspect(&text, "5", unit, Target::Change, 1, 2).is_empty());
    }
    let text = "Margin grew by 5 percentage points.";
    let slot = Slot::new(
        Revision::new("doc", text.as_bytes(), "v1").unwrap(),
        "margin",
        1,
        "Margin",
        Target::Change,
        Number::parse("5", Unit::Percent, 0).unwrap(),
    )
    .unwrap();
    assert!(matches!(
        slot.in_text(text, text.find('5').unwrap()),
        Err(Error::Input)
    ));
}
#[test]
fn profit_and_loss_use_levels() {
    let text = "A profit of 5.";
    assert_eq!(
        inspect(text, "5", Unit::Dimensionless, Target::Level, 5, -3)[0].cue,
        "profit"
    );
    assert!(
        inspect(
            "Profit fell to 5.",
            "5",
            Unit::Dimensionless,
            Target::Level,
            -1,
            -2
        )
        .is_empty()
    );
    assert!(
        inspect(
            "Our setup was 5.",
            "5",
            Unit::Dimensionless,
            Target::Level,
            1,
            -1
        )
        .is_empty()
    );
}

#[test]
fn level_after_an_explicit_baseline() {
    let text = "Sales rose from 10 to 12.";
    let detect = |raw| inspect(text, raw, Unit::Dimensionless, Target::Level, 2, -1);
    assert!(detect("10").is_empty());
    assert_eq!(detect("12")[0].cue, "rose");
    assert_eq!(
        inspect(
            "Sales rose by 5% to 12.",
            "12",
            Unit::Dimensionless,
            Target::Level,
            2,
            -1
        )[0]
        .cue,
        "rose"
    );
}

#[test]
fn m5_levels_and_movements_are_independent_claims() {
    for (text, noun) in [
        ("Profit fell to 5.", "Profit"),
        ("Surplus declined to 5.", "Surplus"),
    ] {
        let flips = inspect(text, "5", Unit::Dimensionless, Target::Level, 5, -10);
        let cues: Vec<_> = flips.iter().map(|f| f.cue.as_str()).collect();
        assert_eq!(cues, [noun], "{text}");
    }
    let flips = inspect(
        "Profit rose to 5.",
        "5",
        Unit::Dimensionless,
        Target::Level,
        5,
        -10,
    );
    assert_eq!(flips.len(), 2);
}

#[test]
fn m5_loss_verbs_describe_magnitude() {
    for (verb, old, new, delta) in [
        ("widened", -50, -10, -5),
        ("narrowed", -20, -80, 5),
        ("increased", -50, -10, -5),
        ("fell", -20, -80, 5),
    ] {
        let raw = format!("({})", -old);
        let text = format!("Net loss {verb} to {raw}.");
        let slot = Slot::new(
            Revision::new("report", text.as_bytes(), "v1").unwrap(),
            "loss",
            1,
            "Net loss",
            Target::Level,
            Number::parse(&raw, Unit::Dimensionless, 0).unwrap(),
        )
        .unwrap()
        .in_text(&text, text.find(&raw).unwrap())
        .unwrap();
        let change = StoryChange {
            old_delta: Some(Decimal::new(delta, 0).unwrap()),
            new_delta: Decimal::new(new - old, 0).unwrap(),
            old_level: Decimal::new(old, 0).unwrap(),
            new_level: Decimal::new(new, 0).unwrap(),
        };
        let flips = inspect_story(&slot, change, "next");
        assert_eq!(flips.len(), 1, "{verb}");
        assert_eq!(flips[0].cue, verb);
        assert_eq!(flips[0].new_delta, change.new_delta);
        assert!(
            inspect_story(
                &slot,
                StoryChange {
                    new_delta: change.old_delta.unwrap(),
                    ..change
                },
                "next"
            )
            .is_empty()
        );
    }
}

#[test]
fn m5_negation_parity_preserves_the_full_quote() {
    let phrase = "did not fail to rise";
    let flips = detect(phrase, 2, -5);
    assert_eq!(flips.len(), 1);
    assert_eq!(flips[0].cue, phrase);
    assert!(detect(phrase, -2, 3).is_empty());
}

#[test]
fn m5_periods_and_initials_do_not_break_cues() {
    for (text, raw, unit, target) in [
        (
            "Sales rose in Q4 by 5%.",
            "5%",
            Unit::Percent,
            Target::Change,
        ),
        (
            "Revenue increased in 2026 to approximately 12.",
            "12",
            Unit::Dimensionless,
            Target::Level,
        ),
        (
            "Revenue rose in the U.S. to 10.",
            "10",
            Unit::Dimensionless,
            Target::Level,
        ),
    ] {
        let flips = inspect(text, raw, unit, target, 2, -3);
        assert_eq!(flips.len(), 1, "{text}");
        assert_eq!(flips[0].quote, text);
    }
}

#[test]
fn d3_en_dash_ends_the_clause() {
    assert!(detect("expanded – headcount was", 1, -1).is_empty());
}

#[test]
fn d3_inflections_and_modifier_apostrophe() {
    for (cue, sign) in [
        ("risen", 1),
        ("fallen", -1),
        ("grown", 1),
        ("rising", 1),
        ("increases", 1),
        ("declines", -1),
        ("drops", -1),
        ("decreases", -1),
        ("didnʼt rise", -1),
    ] {
        let flips = detect(cue, sign, -sign);
        assert_eq!(flips.len(), 1, "{cue}");
        assert_eq!(flips[0].cue, cue);
    }
}
