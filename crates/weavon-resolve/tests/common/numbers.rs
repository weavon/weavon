use std::collections::BTreeSet;

use super::{at, revision, text};
use weavon_resolve::graph::{
    Claim, ColumnAdditivity, DiscrepancyCode, DisplayRounding, Equation, Flag, GridSource,
    LabelPath, NumberGraph, Origin, OtherPeriods, Period, Quantity, RoundingMode, ScaleSource,
    Severity, SignConvention, SourceKind, ToleranceRule,
};
use weavon_resolve::{CurrencyCode, Decimal, NonEmpty, Probability, QuantityId, RelationId, Unit};

pub const FILE: &str = "table.pdf";
pub const FLAG: Flag = Flag {
    severity: Severity::Error,
    code: DiscrepancyCode::TruthDiscrepancy,
};

pub fn usd() -> Unit {
    Unit::Currency(CurrencyCode::new("USD").unwrap())
}

pub fn id(name: &str) -> QuantityId {
    QuantityId::new(name).unwrap()
}

pub fn ids(names: &[&str]) -> NonEmpty<QuantityId> {
    NonEmpty::from_vec(names.iter().map(|name| id(name)).collect()).unwrap()
}

pub fn decimal(significand: i128, scale: i32) -> Decimal {
    Decimal::new(significand, scale).unwrap()
}

pub fn display(decimals: u8, header_scale: i8) -> DisplayRounding {
    let mode = RoundingMode::HalfAwayFromZero;
    DisplayRounding::new(decimals, header_scale, ScaleSource::TableHeader, mode).unwrap()
}

pub fn quantity(name: &str, raw: &str, significand: i128, row: &str) -> Quantity {
    Quantity {
        id: id(name),
        selection: at(&format!("{FILE}#p1/b1"), 0x0c),
        raw_text: text(raw),
        value: decimal(significand, 0),
        unit: usd(),
        column_additivity: ColumnAdditivity::Additive,
        display_rounding: display(0, 0),
        sign_convention: SignConvention::ExplicitSign,
        label_path: LabelPath {
            sheet_or_table: text("Table 1"),
            row_path: vec![text(row)],
            col_path: vec![text("FY 2025")],
            occurrence_index: None,
        },
        period: Period::named(text("FY 2025"), Some(2025), None, None).unwrap(),
        source_kind: SourceKind::TableCell,
        formula_raw: None,
        qualifiers: BTreeSet::new(),
    }
}

pub fn percent(name: &str, raw: &str, tenths: i128, row: &str) -> Quantity {
    Quantity {
        value: decimal(tenths, -1),
        unit: Unit::Percent,
        column_additivity: ColumnAdditivity::PercentChange,
        display_rounding: display(1, 0),
        ..quantity(name, raw, 0, row)
    }
}

pub fn graph(quantities: impl IntoIterator<Item = Quantity>) -> NumberGraph {
    let revisions = NonEmpty::new(revision(FILE, 0x0c));
    let mut graph = NumberGraph::new(Some(GridSource::PdftotextLayout), revisions);
    for quantity in quantities {
        graph.add_quantity(quantity).unwrap();
    }
    graph
}

pub fn chance(rate: f64) -> Probability {
    Probability::new(rate).unwrap()
}

pub fn claim(name: &str, equation: Equation, output: &str) -> Claim {
    Claim {
        id: RelationId::new(name).unwrap(),
        equation,
        output: id(output),
        origin: Origin::SumCheck {
            chance: chance(0.0004),
        },
        tolerance: ToleranceRule::DisplayRounding,
        other_periods: OtherPeriods::NONE,
        stated_by: None,
    }
}
