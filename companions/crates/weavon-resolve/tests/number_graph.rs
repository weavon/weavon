//! Attacks on the number graph: false sums, mixed units, columns that do not
//! add up, cycles, coincidences and tolerances that hide an error.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a broken fixture stops the test"
)]

mod common;

use common::numbers::*;
use common::{at, text};
use weavon_resolve::graph::{
    AbstentionReason, Claim, ColumnAdditivity, DisplayRounding, Equation, FindingKind, GraphError,
    NumberGraph, Origin, OtherPeriods, Period, PeriodBasis, Quantity, RelationRefusalReason,
    RelationStatus, RoundingMode, ScaleSource, SignConvention, SourceKind, ToleranceRule, Withheld,
};
use weavon_resolve::{Evidence, FormulaText, NonEmpty, QuoteExcerpt, RuleId, Unit};

fn difference(from: &str, less: &str) -> Equation {
    Equation::Difference {
        from: id(from),
        less: ids(&[less]),
    }
}

fn status(graph: &mut NumberGraph, claim: Claim) -> RelationStatus {
    graph.check(claim, FLAG).unwrap().status()
}

fn abstentions(graph: &NumberGraph) -> Vec<AbstentionReason> {
    let reasons = graph.findings().iter().map(|finding| match &finding.kind {
        FindingKind::Abstained { reason, .. } => *reason,
        other => panic!("unexpected finding {other:?}"),
    });
    reasons.collect()
}

fn refused(reason: RelationRefusalReason) -> RelationStatus {
    RelationStatus::Refused(reason)
}

fn sentence(words: &str) -> Option<Evidence> {
    let at = at(&format!("{FILE}#p2/b3"), 0x0c);
    Some(Evidence {
        source_digest: at.revision().digest,
        at,
        rule: RuleId::new("truth.prose_claim").unwrap(),
        quote_excerpt: QuoteExcerpt::new(words).unwrap(),
        note: None,
    })
}

#[test]
fn a_false_difference_is_never_proven() {
    let mut graph = graph([
        quantity("rev", "2,468", 2468, "Revenue"),
        quantity("cost", "1,234", 1234, "Cost"),
        quantity("gp", "999,999", 999_999, "Gross profit"),
    ]);
    let false_claim = claim("r", difference("rev", "cost"), "gp");
    let error = graph.prove(false_claim.clone()).unwrap_err();
    assert!(matches!(error, GraphError::NotProven(..)), "{error}");
    assert!(graph.relations().is_empty());

    let declared = Claim {
        origin: Origin::UserDeclared,
        ..false_claim
    };
    let found = status(&mut graph, declared);
    let observed_residual = decimal(998_765, 0);
    assert_eq!(found, RelationStatus::Discrepancy { observed_residual });
    match &graph.findings()[0].kind {
        FindingKind::Discrepancy {
            expected, delta, ..
        } => {
            assert_eq!((*expected, *delta), (decimal(1234, 0), observed_residual));
        }
        other => panic!("unexpected finding {other:?}"),
    }
}

#[test]
fn dollars_and_percent_never_add() {
    let mut mixed = quantity("rate", "5", 5, "Rate");
    mixed.unit = Unit::Percent;
    let mut graph = graph([
        quantity("a", "95", 95, "A"),
        mixed,
        quantity("t", "100", 100, "Total"),
    ]);
    let sum = claim("r", Equation::Sum(ids(&["a", "rate"])), "t");
    let reason = RelationRefusalReason::IncompatibleUnits;
    assert_eq!(status(&mut graph, sum), refused(reason));
    assert!(graph.findings().is_empty());
}

#[test]
fn amounts_in_different_scales_never_add() {
    let mut thousands = quantity("b", "5", 5, "B");
    thousands.value = decimal(5, 3);
    thousands.display_rounding = display(0, 3);
    let mut graph = graph([
        quantity("a", "95", 95, "A"),
        thousands,
        quantity("t", "5,095", 5095, "Total"),
    ]);
    let sum = claim("r", Equation::Sum(ids(&["a", "b"])), "t");
    let reason = RelationRefusalReason::IncompatibleUnits;
    assert_eq!(status(&mut graph, sum), refused(reason));
}

#[test]
fn a_column_that_does_not_state_that_it_adds_up_is_refused() {
    use ColumnAdditivity::*;
    for class in [Ratio, PercentChange, Index, NonAdditive, Unknown] {
        for position in 0..3 {
            let mut quantities = [
                quantity("a", "40", 40, "A"),
                quantity("b", "60", 60, "B"),
                quantity("t", "100", 100, "Total"),
            ];
            quantities[position].column_additivity = class;
            let mut graph = graph(quantities);
            let sum = claim("r", Equation::Sum(ids(&["a", "b"])), "t");
            let reason = RelationRefusalReason::NonAdditiveColumn;
            assert_eq!(status(&mut graph, sum), refused(reason), "{class}");
        }
    }
    assert_eq!(ColumnAdditivity::default(), Unknown);
}

#[test]
fn percent_changes_in_a_total_row_are_not_an_error() {
    let column = || {
        [
            percent("private", "2.1", 21, "Total Private Construction"),
            percent("public", "0.4", 4, "Total Public Construction3"),
            percent("total", "1.7", 17, "Total Construction"),
        ]
    };
    let mut plain = graph(column());
    let sum = claim("r", Equation::Sum(ids(&["private", "public"])), "total");
    let reason = RelationRefusalReason::NonAdditiveColumn;
    assert_eq!(status(&mut plain, sum), refused(reason));
    assert!(plain.findings().is_empty());

    let terms = vec![
        (id("private"), decimal(7365, -4)),
        (id("public"), decimal(2635, -4)),
    ];
    let weighted = Equation::WeightedSum(NonEmpty::from_vec(terms).unwrap());
    let mut weights = graph(column());
    let claim = claim("w", weighted, "total");
    assert_eq!(status(&mut weights, claim), RelationStatus::Proven);
}

#[test]
fn a_row_that_is_not_a_total_is_never_an_error() {
    let row = |name, raw, tenths, label| Quantity {
        column_additivity: ColumnAdditivity::Additive,
        ..percent(name, raw, tenths, label)
    };
    let mut graph = graph([
        row("parent", "-0.7", -7, "Alcoholic beverages at home"),
        row("sibling", "-0.3", -3, "Distilled spirits at home"),
        row("whiskey", "-0.4", -4, "Whiskey at home"),
    ]);
    let sum = claim("r", Equation::Sum(ids(&["parent", "sibling"])), "whiskey");
    let reason = RelationRefusalReason::AmbiguousOperands;
    assert_eq!(status(&mut graph, sum), refused(reason));
    assert!(graph.findings().is_empty());
}

#[test]
fn a_wrong_total_is_an_error() {
    for label in [
        "Total",
        "Grand total",
        "Subtotal",
        "TOTAL COSTS2",
        "合计",
        "Total Public3",
    ] {
        let mut graph = graph([
            quantity("a", "4,000", 4000, "A"),
            quantity("b", "6,000", 6000, "B"),
            quantity("t", "10,500", 10_500, label),
        ]);
        let sum = claim("r", Equation::Sum(ids(&["a", "b"])), "t");
        let observed_residual = decimal(5, 2);
        let found = status(&mut graph, sum);
        assert_eq!(
            found,
            RelationStatus::Discrepancy { observed_residual },
            "{label}"
        );
        assert_eq!(graph.findings().len(), 1);
    }
}

#[test]
fn the_label_of_a_total_must_belong_to_the_direction_of_the_sum() {
    let mut other_column = quantity("b", "6,000", 6000, "B");
    other_column.label_path.col_path = vec![text("FY 2024")];
    let mut graph = graph([
        quantity("a", "4,000", 4000, "A"),
        other_column,
        quantity("t", "10,500", 10_500, "Total"),
    ]);
    let sum = claim("r", Equation::Sum(ids(&["a", "b"])), "t");
    let reason = RelationRefusalReason::AmbiguousOperands;
    assert_eq!(status(&mut graph, sum), refused(reason));
}

#[test]
fn a_sentence_that_states_a_change_is_checked() {
    let numbers = |tenths, raw: &str| {
        graph([
            quantity("old", "4,000", 4000, "Revenue 2024"),
            quantity("new", "4,200", 4200, "Revenue 2025"),
            percent("rise", raw, tenths, "prose"),
        ])
    };
    let growth = |stated_by| Claim {
        stated_by,
        ..claim(
            "r",
            Equation::GrowthRate {
                current: id("new"),
                base: id("old"),
            },
            "rise",
        )
    };
    let words = "Revenue rose from 4,000 to 4,200";
    let mut right = numbers(50, "5.0%");
    assert_eq!(
        status(&mut right, growth(sentence(words))),
        RelationStatus::Proven
    );

    let mut wrong = numbers(80, "8.0%");
    let observed_residual = decimal(3, 0);
    let found = status(&mut wrong, growth(sentence(words)));
    assert_eq!(found, RelationStatus::Discrepancy { observed_residual });
    let quotes = wrong.findings()[0].evidence.iter();
    assert!(
        quotes
            .map(|e| e.quote_excerpt.as_str())
            .any(|quote| quote == words)
    );

    let mut unstated = numbers(80, "8.0%");
    let reason = RelationRefusalReason::AmbiguousOperands;
    assert_eq!(status(&mut unstated, growth(None)), refused(reason));
}

#[test]
fn a_number_is_never_calculated_from_itself() {
    let same = || {
        [
            quantity("a", "7", 7, "A"),
            quantity("b", "7", 7, "B"),
            quantity("c", "7", 7, "C"),
        ]
    };
    let identity = |name: &str, from: &str, to: &str| Claim {
        origin: Origin::UserDeclared,
        ..claim(name, Equation::Identity(id(from)), to)
    };
    let mut graph = graph(same());
    let own = graph.check(identity("own", "a", "a"), FLAG).unwrap_err();
    assert_eq!(own, GraphError::OutputIsInput(id("a")));

    graph.prove(identity("ab", "a", "b")).unwrap();
    let two = graph.prove(identity("ba", "b", "a")).unwrap_err();
    assert!(matches!(two, GraphError::Cycle(_)));

    graph.prove(identity("bc", "b", "c")).unwrap();
    let three = graph.check(identity("ca", "c", "a"), FLAG).unwrap_err();
    assert!(matches!(three, GraphError::Cycle(_)));
    assert_eq!(graph.relations().len(), 2);
}

#[test]
fn a_long_chain_is_checked_with_no_deep_call_stack() {
    let name = |index: usize| format!("q{index}");
    let mut graph = graph((0..1500).map(|index| quantity(&name(index), "7", 7, &name(index))));
    for index in 1..1500 {
        let equation = Equation::Identity(id(&name(index - 1)));
        let link = Claim {
            origin: Origin::UserDeclared,
            ..claim(&format!("r{index}"), equation, &name(index))
        };
        graph.prove(link).unwrap();
    }
    let back = Claim {
        origin: Origin::UserDeclared,
        ..claim("back", Equation::Identity(id("q1499")), "q0")
    };
    assert!(matches!(graph.prove(back), Err(GraphError::Cycle(_))));
}

#[test]
fn a_match_that_random_numbers_also_give_is_refused() {
    let mut graph = graph([
        quantity("x", "14", 14, "Other"),
        quantity("y", "28", 28, "Rest"),
        quantity("t", "42", 42, "North"),
    ]);
    let sum = |rate| Claim {
        origin: Origin::Inferred {
            chance: chance(rate),
        },
        other_periods: OtherPeriods::new(2, 2).unwrap(),
        ..claim(&format!("r{rate}"), Equation::Sum(ids(&["x", "y"])), "t")
    };
    let reason = RelationRefusalReason::ChanceRateTooHigh;
    assert_eq!(status(&mut graph, sum(0.07)), refused(reason));
    assert_eq!(status(&mut graph, sum(0.0101)), refused(reason));
    assert_eq!(status(&mut graph, sum(0.01)), RelationStatus::Proven);
}

#[test]
fn a_difference_with_zero_proves_nothing() {
    let mut graph = graph([
        quantity("x", "512", 512, "Supply"),
        quantity("zero", "0", 0, "Losses"),
        quantity("y", "512", 512, "Demand"),
    ]);
    let found = status(&mut graph, claim("r", difference("x", "zero"), "y"));
    assert_eq!(found, refused(RelationRefusalReason::AmbiguousOperands));
}

#[test]
fn a_tolerance_cannot_hide_an_error() {
    let numbers = || {
        graph([
            quantity("a", "4,000", 4000, "A"),
            quantity("b", "6,000", 6000, "B"),
            quantity("t", "10,500", 10_500, "Total"),
        ])
    };
    for tolerance in [
        decimal(500, 0),
        decimal(-1, 0),
        decimal(16, -1),
        decimal(1, 30),
    ] {
        let sum = Claim {
            tolerance: ToleranceRule::Custom(tolerance),
            ..claim("r", Equation::Sum(ids(&["a", "b"])), "t")
        };
        let error = numbers().check(sum, FLAG).unwrap_err();
        assert!(
            matches!(error, GraphError::InvalidTolerance(_)),
            "{tolerance}"
        );
    }

    let mut finer = quantity("t", "10,500", 10_500, "Total");
    finer.display_rounding = display(0, 6);
    let error = graph([]).add_quantity(finer).unwrap_err();
    assert_eq!(error, GraphError::ValueFinerThanDisplay(id("t")));
}

#[test]
fn rounded_parts_can_miss_a_total_by_their_rounding() {
    let parts = |total: i128| {
        graph([
            quantity("a", "33", 33, "A"),
            quantity("b", "33", 33, "B"),
            quantity("c", "33", 33, "C"),
            quantity("t", &total.to_string(), total, "Total"),
        ])
    };
    let sum = |tolerance| Claim {
        tolerance,
        ..claim("r", Equation::Sum(ids(&["a", "b", "c"])), "t")
    };
    let mut rounded = parts(100);
    assert_eq!(
        status(&mut rounded, sum(ToleranceRule::DisplayRounding)),
        RelationStatus::Proven
    );
    assert_eq!(abstentions(&rounded), [AbstentionReason::Rounding]);

    let mut exact = parts(100);
    assert_eq!(
        status(&mut exact, sum(ToleranceRule::Exact)),
        RelationStatus::Candidate
    );
    assert_eq!(abstentions(&exact), [AbstentionReason::Rounding]);

    let mut wrong = parts(102);
    let observed_residual = decimal(3, 0);
    assert_eq!(
        status(&mut wrong, sum(ToleranceRule::DisplayRounding)),
        RelationStatus::Discrepancy { observed_residual }
    );
}

#[test]
fn a_cut_number_can_miss_by_its_whole_last_digit() {
    let check = |mode| {
        let mut table = quantity("table", "1,239", 1239, "Sales");
        table.value = decimal(1239, 6);
        table.display_rounding = display(0, 6);
        let mut prose = quantity("prose", "$1.23 billion", 0, "Sales in the text");
        prose.value = decimal(123, 7);
        prose.display_rounding = DisplayRounding::new(2, 9, ScaleSource::Cell, mode).unwrap();
        let mut graph = graph([table, prose]);
        let same = Claim {
            origin: Origin::UserDeclared,
            ..claim("r", Equation::Identity(id("table")), "prose")
        };
        status(&mut graph, same)
    };
    assert_eq!(check(RoundingMode::Truncate), RelationStatus::Candidate);
    let rounded = check(RoundingMode::HalfAwayFromZero);
    assert!(matches!(rounded, RelationStatus::Discrepancy { .. }));
}

#[test]
fn a_rounded_number_in_a_sentence_agrees_with_the_table() {
    let mut table = quantity("table", "1,234", 1234, "Gross profit");
    table.value = decimal(1234, 6);
    table.display_rounding = display(0, 6);
    let mut prose = quantity("prose", "$1.23 billion", 0, "Gross profit in the text");
    prose.value = decimal(123, 7);
    prose.display_rounding = display(2, 9);
    prose.source_kind = SourceKind::ProseInline;
    let mut graph = graph([table, prose]);
    let tie = claim("r", Equation::Identity(id("table")), "prose");
    let relation = graph.check(tie, FLAG).unwrap();
    assert_eq!(relation.status(), RelationStatus::Proven);
    assert_eq!(relation.tolerance().max_abs_error, decimal(55, 5));
    assert_eq!(abstentions(&graph), [AbstentionReason::Rounding]);
}

#[test]
fn percent_and_percentage_points_are_not_compared() {
    let mut points = percent("pp", "2.1", 21, "Change of the margin");
    points.unit = Unit::PercentagePoints;
    let mut graph = graph([percent("pct", "12.4", 124, "Margin"), points]);
    let found = status(&mut graph, claim("r", Equation::Identity(id("pct")), "pp"));
    assert_eq!(found, refused(RelationRefusalReason::IncompatibleUnits));
    assert_eq!(abstentions(&graph), [AbstentionReason::PercentVsPp]);
}

#[test]
fn a_difference_with_a_known_cause_is_not_an_error() {
    let year = |basis: PeriodBasis| {
        let period = Period::named(text("FY 2025"), Some(2025), None, None).unwrap();
        period.with_basis(basis)
    };
    let base = || quantity("a", "1,234", 1234, "Gross profit");
    let other = || quantity("b", "1,310", 1310, "Gross profit, note 4");
    let with_basis = |mut quantity: Quantity, basis| {
        quantity.period = year(basis);
        quantity
    };
    let mut non_gaap = other();
    non_gaap.qualifiers.insert(text("non-GAAP"));
    let mut next_year = other();
    next_year.period = Period::named(text("FY 2026"), Some(2026), None, None).unwrap();
    let mut same_label = base();
    same_label.id = id("twin");
    same_label.label_path.occurrence_index = Some(1);
    use PeriodBasis::*;
    for (quantities, reason) in [
        (
            vec![
                with_basis(base(), AsReported),
                with_basis(other(), Restated),
            ],
            AbstentionReason::RestatedPeriod,
        ),
        (vec![base(), next_year], AbstentionReason::RestatedPeriod),
        (vec![base(), non_gaap], AbstentionReason::AmbiguousQualifier),
        (
            vec![
                with_basis(base(), SeasonallyAdjusted),
                with_basis(other(), NotSeasonallyAdjusted),
            ],
            AbstentionReason::AmbiguousQualifier,
        ),
        (
            vec![base(), other(), same_label],
            AbstentionReason::AmbiguousQualifier,
        ),
    ] {
        let mut graph = graph(quantities);
        let same = Claim {
            origin: Origin::UserDeclared,
            ..claim("r", Equation::Identity(id("a")), "b")
        };
        assert_eq!(
            status(&mut graph, same),
            RelationStatus::Candidate,
            "{reason}"
        );
        assert_eq!(abstentions(&graph), [reason]);
    }
}

#[test]
fn an_unsigned_deduction_is_not_an_error() {
    let mut cost = quantity("cost", "1,234", 1234, "Less: cost of revenue");
    cost.sign_convention = SignConvention::UnsignedContra;
    let mut graph = graph([
        quantity("rev", "2,468", 2468, "Revenue"),
        cost,
        quantity("t", "1,234", 1234, "Total"),
    ]);
    let sum = claim("r", Equation::Sum(ids(&["rev", "cost"])), "t");
    let reason = RelationRefusalReason::AmbiguousOperands;
    assert_eq!(status(&mut graph, sum), refused(reason));
    assert!(graph.findings().is_empty());
}

#[test]
fn a_saved_formula_result_is_not_a_proof() {
    let formula = FormulaText::new("=SUM(B2:B3)").unwrap();
    let cell = |source_kind| {
        let mut output = quantity("out", "100", 100, "Result");
        output.source_kind = source_kind;
        output.formula_raw = Some(formula.clone());
        graph([quantity("in", "100", 100, "Input"), output])
    };
    let read = |expression: &str| Claim {
        origin: Origin::XlsxFormula,
        ..claim(
            "r",
            Equation::XlsxFormula {
                expression: FormulaText::new(expression).unwrap(),
                inputs: ids(&["in"]),
            },
            "out",
        )
    };
    let reason = refused(RelationRefusalReason::UnevaluatedFormula);
    let mut cached = cell(SourceKind::XlsxFormulaCached);
    assert_eq!(status(&mut cached, read("=SUM(B2:B3)")), reason);
    let mut evaluated = cell(SourceKind::XlsxFormulaEvaluated);
    assert_eq!(status(&mut evaluated, read("=SUM(B2:B3)")), reason);
    let mut different = cell(SourceKind::XlsxFormulaEvaluated);
    assert_eq!(status(&mut different, read("=SUM(B2:B9)")), reason);
}

#[test]
fn a_quotient_accepts_only_the_rounding_of_its_numbers() {
    let ratio = |bottom: i128, tenths: i128| {
        let mut graph = graph([
            quantity("top", "50", 50, "Part"),
            quantity("bottom", &bottom.to_string(), bottom, "Whole"),
            percent("share", "x", tenths, "Share"),
        ]);
        let equation = Equation::Ratio {
            numerator: id("top"),
            denominator: id("bottom"),
        };
        let share = Claim {
            origin: Origin::UserDeclared,
            ..claim("r", equation, "share")
        };
        status(&mut graph, share)
    };
    assert_eq!(ratio(200, 250), RelationStatus::Proven);
    assert_eq!(ratio(200, 253), RelationStatus::Proven);
    assert!(matches!(
        ratio(200, 260),
        RelationStatus::Discrepancy { .. }
    ));
    let reason = RelationRefusalReason::InsufficientPrecision;
    assert_eq!(ratio(0, 250), refused(reason));
}

#[test]
fn a_number_that_does_not_fit_is_refused() {
    let large = |name: &str, label: &str| quantity(name, "9", i128::MAX - 1, label);
    let mut graph = graph([large("a", "A"), large("b", "B"), large("t", "Total")]);
    let sum = claim("r", Equation::Sum(ids(&["a", "b"])), "t");
    let reason = RelationRefusalReason::InsufficientPrecision;
    assert_eq!(status(&mut graph, sum), refused(reason));
}

#[test]
fn a_relation_that_failed_in_a_different_period_is_a_candidate() {
    let mut graph = graph([
        quantity("a", "4,000", 4000, "A"),
        quantity("b", "6,000", 6000, "B"),
        quantity("t", "10,000", 10_000, "Total"),
    ]);
    let sum = |name: &str, held| Claim {
        other_periods: OtherPeriods::new(11, held).unwrap(),
        ..claim(name, Equation::Sum(ids(&["a", "b"])), "t")
    };
    assert_eq!(
        status(&mut graph, sum("ten", 10)),
        RelationStatus::Candidate
    );
    assert_eq!(status(&mut graph, sum("all", 11)), RelationStatus::Proven);
    assert_eq!(OtherPeriods::new(1, 2), None);
}

#[test]
fn a_solver_can_withhold_a_relation() {
    let mut graph = graph([
        quantity("a", "4,000", 4000, "A"),
        quantity("t", "4,000", 4000, "Total"),
    ]);
    let same = claim("r", Equation::Identity(id("a")), "t");
    let reason = RelationRefusalReason::FormulaBudgetExhausted;
    let relation = graph
        .withhold(same.clone(), Withheld::Refused(reason))
        .unwrap();
    assert_eq!(relation.status(), refused(reason));
    let again = graph.withhold(same, Withheld::Candidate).unwrap_err();
    assert!(matches!(again, GraphError::DuplicateRelation(_)));
}

#[test]
fn a_graph_takes_only_quantities_that_it_can_name() {
    let mut graph = graph([quantity("a", "1", 1, "A")]);
    let twice = graph.add_quantity(quantity("a", "2", 2, "B")).unwrap_err();
    assert_eq!(twice, GraphError::DuplicateQuantity(id("a")));
    let mut elsewhere = quantity("b", "2", 2, "B");
    elsewhere.selection = at("other.pdf#b1", 0x0d);
    let unknown = graph.add_quantity(elsewhere).unwrap_err();
    assert_eq!(unknown, GraphError::UnknownRevision(id("b")));
    let missing = graph
        .prove(claim("r", Equation::Identity(id("a")), "nowhere"))
        .unwrap_err();
    assert_eq!(missing, GraphError::UnknownQuantity(id("nowhere")));
}

#[test]
fn a_weighted_sum_checks_each_column_and_weight() {
    use ColumnAdditivity::*;
    for class in [PercentChange, Ratio, Index, NonAdditive, Unknown] {
        for (x, y) in [(10, 10), (3, 6), (0, 10), (-1, 11), (3, 7)] {
            for total in [10, 20, 90] {
                let mut parts = [
                    quantity("a", "10", 10, "A"),
                    quantity("b", "10", 10, "B"),
                    quantity("t", &total.to_string(), total, "Total"),
                ];
                for q in &mut parts {
                    q.column_additivity = class;
                }
                let mut g = graph(parts);
                let terms = NonEmpty::new((id("a"), decimal(x, -1))).and((id("b"), decimal(y, -1)));
                let mut sum = claim("r", Equation::WeightedSum(terms), "t");
                sum.origin = Origin::UserDeclared;
                let found = status(&mut g, sum);
                if (x, y) == (3, 7) && matches!(class, PercentChange | Ratio | Index) {
                    assert_eq!(found == RelationStatus::Proven, total == 10);
                } else {
                    assert_eq!(
                        found,
                        refused(RelationRefusalReason::NonAdditiveColumn),
                        "{class} {x} {y}"
                    );
                    assert!(g.findings().is_empty());
                }
            }
        }
    }
}

#[test]
fn custom_bounds_cannot_prove_even_an_exact_match() {
    let mut g = graph([quantity("a", "4", 4, "A"), quantity("b", "4", 4, "B")]);
    let mut same = claim("r", Equation::Identity(id("a")), "b");
    same.tolerance = ToleranceRule::Custom(decimal(1, -1));
    assert_eq!(status(&mut g, same), RelationStatus::Candidate);
}

fn quotient(growth: bool) -> Claim {
    let equation = if growth {
        Equation::GrowthRate {
            current: id("a"),
            base: id("b"),
        }
    } else {
        Equation::Ratio {
            numerator: id("a"),
            denominator: id("b"),
        }
    };
    Claim {
        origin: Origin::UserDeclared,
        ..claim("r", equation, "out")
    }
}

#[test]
fn ratios_and_growth_use_the_output_unit() {
    for growth in [false, true] {
        for (unit, value) in [(Unit::PercentagePoints, 50), (Unit::BasisPoints, 5000)] {
            let top = if growth { 3 } else { 1 };
            let mut output = quantity("out", &value.to_string(), value, "Result");
            output.unit = unit;
            let mut g = graph([
                quantity("a", &top.to_string(), top, "A"),
                quantity("b", "2", 2, "B"),
                output,
            ]);
            assert_eq!(status(&mut g, quotient(growth)), RelationStatus::Proven);
        }
    }
}

#[test]
fn a_closed_denominator_interval_must_exclude_zero() {
    for growth in [false, true] {
        for n in [-5, -4, 0, 4, 5] {
            let mut base = quantity("b", "0", 0, "B");
            base.source_kind = SourceKind::XlsxValue;
            base.value = decimal(n, -1);
            let mut output = quantity("out", "0", 0, "Result");
            output.unit = Unit::Dimensionless;
            let mut g = graph([quantity("a", "0", 0, "A"), base, output]);
            let mut c = quotient(growth);
            c.tolerance = ToleranceRule::Exact;
            assert_eq!(
                status(&mut g, c),
                refused(RelationRefusalReason::InsufficientPrecision)
            );
        }
    }
}

#[test]
fn residuals_are_exact_or_withheld() {
    for (divisor, expected) in [
        (
            3_000_000_000_000_000,
            refused(RelationRefusalReason::InsufficientPrecision),
        ),
        (
            2_000_000_000_000_000,
            RelationStatus::Discrepancy {
                observed_residual: decimal(5, -16),
            },
        ),
    ] {
        let mut top = quantity("a", "1.00", 1, "A");
        top.display_rounding = display(2, 0);
        let mut out = quantity("out", "1e-15", 0, "Result");
        out.unit = Unit::Dimensionless;
        out.value = decimal(1, -15);
        out.display_rounding = display(17, 0);
        let mut g = graph([top, quantity("b", &divisor.to_string(), divisor, "B"), out]);
        assert_eq!(status(&mut g, quotient(false)), expected);
        assert_eq!(
            g.findings().len(),
            usize::from(divisor == 2_000_000_000_000_000)
        );
    }
}

#[test]
fn ambiguous_operands_abstain_before_a_total_is_reported() {
    for duplicate in [false, true] {
        let mut a = quantity("a", "10", 10, "Other");
        let mut b = quantity("b", "20", 20, "Rest");
        let mut total = quantity("t", "80", 80, "Total");
        let reason = if duplicate {
            b.label_path = a.label_path.clone();
            a.label_path.occurrence_index = Some(0);
            b.label_path.occurrence_index = Some(1);
            AbstentionReason::AmbiguousQualifier
        } else {
            a.period = Period::named(text("2024"), Some(2024), None, None).unwrap();
            total.period = Period::UNSPECIFIED;
            AbstentionReason::RestatedPeriod
        };
        let mut g = graph([a, b, total]);
        let sum = claim("r", Equation::Sum(ids(&["a", "b"])), "t");
        assert_eq!(status(&mut g, sum), RelationStatus::Candidate);
        assert_eq!(abstentions(&g), [reason]);
    }
}

#[test]
fn inferred_proof_requires_independent_periods_and_a_rate() {
    for (rate, held, expected) in [(0.0, 0, false), (0.001, 0, false), (0.001, 1, true)] {
        let mut g = graph([
            quantity("a", "10", 10, "A"),
            quantity("b", "20", 20, "B"),
            quantity("t", "30", 30, "Total"),
        ]);
        let mut c = claim("r", Equation::Sum(ids(&["a", "b"])), "t");
        c.origin = Origin::Inferred {
            chance: chance(rate),
        };
        c.other_periods = OtherPeriods::new(held, held).unwrap();
        assert_eq!(status(&mut g, c) == RelationStatus::Proven, expected);
    }
}

fn workbook(expr: &str, result: i128, source: SourceKind) -> (NumberGraph, Claim) {
    let mut g = NumberGraph::new(None, NonEmpty::new(common::revision("book.xlsx", 1)));
    let expression = FormulaText::new(expr).unwrap();
    for (name, address, value) in [("a", "B2", 2), ("b", "B3", 3), ("out", "B4", result)] {
        let mut q = quantity(name, &value.to_string(), value, name);
        q.selection = at(&format!("book.xlsx#Data/{address}"), 1);
        q.source_kind = SourceKind::XlsxValue;
        if name == "out" {
            q.source_kind = source;
            q.formula_raw = Some(expression.clone());
        }
        g.add_quantity(q).unwrap();
    }
    let equation = Equation::XlsxFormula {
        expression,
        inputs: ids(&["a", "b"]),
    };
    (
        g,
        Claim {
            origin: Origin::XlsxFormula,
            tolerance: ToleranceRule::Exact,
            ..claim("r", equation, "out")
        },
    )
}

#[test]
fn explicit_formula_origin_and_cache_rules_apply_to_both_paths() {
    for withheld in [false, true] {
        let record = |g: &mut NumberGraph, c| {
            if withheld {
                g.withhold(c, Withheld::Candidate).map(|r| r.status())
            } else {
                g.check(c, FLAG).map(|r| r.status())
            }
        };
        let (mut g, mut c) = workbook("=B2+B3", 5, SourceKind::XlsxFormulaEvaluated);
        c.origin = Origin::Inferred {
            chance: chance(0.0),
        };
        assert!(record(&mut g, c).is_err());
        assert!(g.relations().is_empty());
        let (mut g, c) = workbook("=B2+B3", 5, SourceKind::XlsxFormulaCached);
        assert_eq!(
            record(&mut g, c).unwrap(),
            refused(RelationRefusalReason::UnevaluatedFormula)
        );
        assert!(!g.to_json().contains("chance_match_rate"));
        let (mut g, c) = workbook("=B2+B3", 5, SourceKind::XlsxFormulaEvaluated);
        assert_eq!(
            record(&mut g, c).unwrap(),
            if withheld {
                RelationStatus::Candidate
            } else {
                RelationStatus::Proven
            }
        );
        assert!(!g.to_json().contains("chance_match_rate"));
    }
}

#[test]
fn formula_proof_recomputes_the_expression() {
    for (expr, result) in [
        ("=B2+B3", 5),
        ("=-($b$2 - 2*B3) + .5 / 0.5", 5),
        ("=B2+B3*B2", 8),
    ] {
        let (mut g, c) = workbook(expr, result, SourceKind::XlsxFormulaEvaluated);
        assert_eq!(status(&mut g, c), RelationStatus::Proven);
    }
    let (mut g, c) = workbook("=B2+B3", 99, SourceKind::XlsxFormulaEvaluated);
    assert_eq!(
        status(&mut g, c),
        RelationStatus::Discrepancy {
            observed_residual: decimal(94, 0)
        }
    );
    for expr in [
        "=B2",
        "=B2+B4",
        "=B2+B3/0",
        "=SUM(B2:B3)",
        "=B2+B3)",
        "=B2 B3",
    ] {
        let (mut g, c) = workbook(expr, 5, SourceKind::XlsxFormulaEvaluated);
        assert_eq!(
            status(&mut g, c),
            refused(RelationRefusalReason::UnevaluatedFormula),
            "{expr}"
        );
    }
}

#[test]
fn workbook_arithmetic_must_match_the_cell_expression() {
    for (expression, expected) in [
        ("=B2+B3", RelationStatus::Proven),
        ("=B2*B3", refused(RelationRefusalReason::UnevaluatedFormula)),
    ] {
        let (mut graph, mut claim) = workbook(expression, 5, SourceKind::XlsxFormulaEvaluated);
        claim.equation = Equation::WeightedSum(
            NonEmpty::new((id("a"), decimal(1, 0))).and((id("b"), decimal(1, 0))),
        );
        let relation = graph.check(claim, FLAG).unwrap();
        assert_eq!(relation.status(), expected);
        assert_eq!(relation.holds(), expected == RelationStatus::Proven);
        assert_eq!(relation.claim().output, id("out"));
        let json = graph.to_json();
        assert!(json.contains(&format!(r#""formula_expr":"{expression}""#)));
        assert!(!json.contains("chance_match_rate"));
    }
}

#[test]
fn formula_limits_apply_before_proof() {
    for expression in [
        format!("={}B2+B3", "+".repeat(129)),
        format!("=B2+B3{}", " ".repeat(8192)),
    ] {
        let (mut graph, claim) = workbook(&expression, 5, SourceKind::XlsxFormulaEvaluated);
        assert_eq!(
            status(&mut graph, claim),
            refused(RelationRefusalReason::FormulaBudgetExhausted)
        );
    }
}

#[test]
fn the_product_bound_cannot_exceed_the_sum_of_half_ulps() {
    let mut g = graph([
        quantity("a", "4000", 4000, "A"),
        quantity("b", "5", 5, "B"),
        quantity("t", "20000", 20_000, "Total"),
    ]);
    let product = claim("p", Equation::Product(ids(&["a", "b"])), "t");
    let relation = g.prove(product).unwrap();
    assert_eq!(
        relation.tolerance().basis,
        weavon_resolve::graph::ToleranceBasis::SumOfHalfUlps
    );
    assert_eq!(relation.tolerance().max_abs_error, decimal(15, -1));
}

#[test]
fn discrepancy_requires_a_strictly_larger_absolute_residual() {
    for (total, expected) in [
        (28, RelationStatus::Proven),
        (32, RelationStatus::Proven),
        (
            27,
            RelationStatus::Discrepancy {
                observed_residual: decimal(-3, 0),
            },
        ),
        (
            33,
            RelationStatus::Discrepancy {
                observed_residual: decimal(3, 0),
            },
        ),
    ] {
        let mut g = graph([
            quantity("a", "10", 10, "A"),
            quantity("b", "12", 12, "B"),
            quantity("c", "8", 8, "C"),
            quantity("t", &total.to_string(), total, "Total"),
        ]);
        let relation = g
            .check(claim("r", Equation::Sum(ids(&["a", "b", "c"])), "t"), FLAG)
            .unwrap();
        assert_eq!(relation.tolerance().max_abs_error, decimal(2, 0));
        assert_eq!(relation.status(), expected);
    }
}
