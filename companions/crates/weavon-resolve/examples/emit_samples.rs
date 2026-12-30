//! Writes sample documents for the schema validators.
//!
//! ```sh
//! cargo run --example emit_samples -- <directory>
//! ```

#[path = "../tests/common/mod.rs"]
mod common;

use std::error::Error;
use std::path::Path;

use common::numbers::*;
use common::*;
use weavon_resolve::binder::{Binder, Mode, WidgetKind};
use weavon_resolve::graph::{
    Claim, ColumnAdditivity, Equation, NumberGraph, Origin, OtherPeriods, Period, PeriodBasis,
    Quantity, RelationRefusalReason, SourceKind, ToleranceRule, Withheld,
};
use weavon_resolve::resolution::{
    AddressMove, CellNumber, CellValue, CheckboxValue, CommandKind, DiagnosticFix, EditChange,
    EditOp, Envelope, FillField, FillFieldValue, InsertPosition, Precondition, Receipt,
    RefusalReason, RefusedResolution, Resolution, SourceBlockFormat, TrackChanges,
    UniqueResolution, WriteMode,
};
use weavon_resolve::{
    AnchorHint, AnchorTarget, CellSelection, CoordOrigin, Evidence, FormulaText, HtmlId, NonEmpty,
    PageBox, QuoteExcerpt, RuleId, Selection, Sha256Digest, SingleCellRef, Unit,
};

fn main() -> Result<(), Box<dyn Error>> {
    let directory = std::env::args_os()
        .nth(1)
        .ok_or("usage: emit_samples <directory>")?;
    let directory = Path::new(&directory);
    std::fs::create_dir_all(directory)?;
    let resolutions: String = resolutions()?.concat();
    std::fs::write(directory.join("resolutions.jsonl"), resolutions)?;
    let graphs = [operations()?, census()?, truth()?].map(|graph| graph.to_json());
    std::fs::write(directory.join("number_graphs.jsonl"), graphs.concat())?;
    std::fs::write(directory.join("number_graph.json"), &graphs[0])?;
    Ok(())
}

fn resolutions() -> Result<Vec<String>, Box<dyn Error>> {
    let mut lines = Vec::new();
    let vault = vault();
    let binder = Binder::new(&vault, today(), Mode::Interactive);
    let fill = Envelope {
        command: Some(CommandKind::Fill),
        request_id: Some(text("sample")),
    };
    for (kind, label, subject) in [
        (WidgetKind::Text, "Current address", person(JANE)),
        (WidgetKind::Date, "Date of birth", person(JANE)),
        (WidgetKind::Choice, "State", person(JANE)),
        (WidgetKind::Text, "Alternate phone number", person(JANE)),
        (WidgetKind::Text, "Date of birth", named("John Doe")),
        (WidgetKind::Text, "Address in 2019", person(JANE)),
        (WidgetKind::Text, "Signature of taxpayer", person(JANE)),
        (
            WidgetKind::Checkbox,
            "I consent to the release",
            person(JANE),
        ),
        (WidgetKind::Signature, "Date of birth", person(JANE)),
    ] {
        let results = binder.resolve(&[field(kind, label)], &subject);
        lines.extend(results.iter().map(|result| result.to_json(&fill)));
    }
    for (command, op) in edits()? {
        lines.push(unique(op)?.to_json(&Envelope {
            command: Some(command),
            request_id: None,
        }));
    }
    lines.push(with_receipt()?.to_json(&Envelope::default()));
    for reason in RefusalReason::ALL {
        let mut refused = RefusedResolution::new(
            *reason,
            text("The edit is not safe"),
            Some(at("report.md#h3.2", 7)),
        );
        refused.related_selections = vec![at("report.md#p2", 7)];
        refused.fix = Some(DiagnosticFix::Argument {
            text: text("Name the part"),
            from: text("b1"),
            to: text("b2"),
        });
        lines.push(Resolution::Refused(Box::new(refused)).to_json(&Envelope::default()));
    }
    Ok(lines)
}

fn unique(op: EditOp) -> Result<Resolution, Box<dyn Error>> {
    let evidence = Evidence {
        at: op.target().clone(),
        rule: RuleId::new("sample.label_path_exact")?,
        quote_excerpt: QuoteExcerpt::new("Revenue \u{201c}net\u{201d}\t$1,234")?,
        source_digest: op.target().revision().digest,
        note: None,
    };
    let unchanged = NonEmpty::new(Precondition::unchanged(op.target()));
    let unique = UniqueResolution::new(op, NonEmpty::new(evidence), unchanged)?;
    Ok(Resolution::Unique(Box::new(unique)))
}

fn anchored(locator: &str, target: AnchorTarget) -> Selection {
    let content_sha256 = Sha256Digest::from_bytes([0xcc; 32]);
    at(locator, 7)
        .with_anchor(AnchorHint {
            target,
            content_sha256,
        })
        .with_expected_digest(content_sha256)
}

fn cell(locator: &str, value: CellValue) -> Result<EditOp, Box<dyn Error>> {
    let cell: SingleCellRef = locator.parse()?;
    let source = revision(cell.locator().path(), 7);
    Ok(EditOp::SetCell {
        at: CellSelection::new(&cell, source)?,
        value,
        number_format: Some(text("#,##0")),
        quantity_id: Some(id("q_total")),
    })
}

fn edits() -> Result<Vec<(CommandKind, EditOp)>, Box<dyn Error>> {
    let mut edits = Vec::new();
    let page = PageBox::new(
        [72.0, 100.5, 320.0, 118.0],
        CoordOrigin::TopLeft,
        612.0,
        792.0,
    )?;
    edits.push((
        CommandKind::Current,
        EditOp::ReplaceText {
            at: at("a%23b.pdf#p1", 7),
            find: text("Certified Summary of Federal Service"),
            replace: "Certified Mail".into(),
            track_changes: None,
        },
    ));
    for value in [
        FillFieldValue::Text("12-3456789".into()),
        FillFieldValue::Checkbox(CheckboxValue::Checked),
        FillFieldValue::Radio("Yes".into()),
        FillFieldValue::Select("TX".into()),
        FillFieldValue::Date(text("2026-12-25")),
    ] {
        let at = at("w9.pdf#p1/b4", 7).with_page_box(page);
        let field = FillField::new(at, value, Some(text("Line 9")))?;
        edits.push((CommandKind::Fill, field.into()));
    }
    for value in [
        CellValue::Text("a\u{7f}b".into()),
        CellValue::Number(CellNumber::new(-0.1).ok_or("not finite")?),
        CellValue::Bool(false),
        CellValue::Formula(FormulaText::new("=SUM(C2:C11)")?),
        CellValue::Empty,
    ] {
        edits.push((
            CommandKind::Propagate,
            cell("model.xlsx#Q%23 1/C12", value)?,
        ));
    }
    edits.push((
        CommandKind::Current,
        EditOp::ReplaceText {
            at: at("rule.xml#h226.4", 7),
            find: text("within 15 days"),
            replace: String::new(),
            track_changes: Some(TrackChanges {
                author: text("Editor"),
                date: Some(text("2026-12-25T13:00:00Z")),
            }),
        },
    ));
    edits.push((
        CommandKind::Again,
        EditOp::SetNumber {
            at: at("report.md#b12", 7),
            quantity_id: id("q_rev"),
            old_raw_text: text("$1,234"),
            new_raw_text: text("$1,410"),
            value: decimal(1410, 6),
            unit: usd(),
        },
    ));
    let shape = AnchorTarget::PptxShape {
        slide_id: 256,
        shape_id: 7,
    };
    edits.push((
        CommandKind::Propagate,
        EditOp::InsertBlock {
            at: anchored("deck.pptx#p3/b2", shape),
            position: InsertPosition::After,
            content: text("Revenue rose 14%."),
            format: None,
        },
    ));
    for format in SourceBlockFormat::ALL {
        let paragraph = AnchorTarget::DocxParagraph { para_id: u32::MAX };
        edits.push((
            CommandKind::PullBack,
            EditOp::ReplaceBlock {
                at: anchored("msa.docx#b8", paragraph),
                content: "New paragraph.\n".into(),
                format: Some(*format),
            },
        ));
    }
    let element = AnchorTarget::HtmlId {
        document: Some(text("OPS/ch1.xhtml")),
        id: HtmlId::new("sec-4")?,
    };
    edits.push((
        CommandKind::Current,
        EditOp::DeleteBlock {
            at: anchored("book.epub#b5", element),
        },
    ));
    Ok(edits)
}

fn with_receipt() -> Result<Resolution, Box<dyn Error>> {
    let op = EditOp::DeleteBlock {
        at: at("msa.docx#b8", 7),
    };
    let Resolution::Unique(unique) = unique(op)? else {
        return Err("a unique resolution".into());
    };
    let digest = |byte| Sha256Digest::from_bytes([byte; 32]);
    let receipt = Receipt {
        base: revision("msa.docx", 7),
        result: revision("msa.docx", 8),
        write: Some(WriteMode::Copy),
        changes: vec![
            EditChange::Replaced {
                address: "msa.docx#b1".parse()?,
                before: digest(1),
                after: digest(2),
            },
            EditChange::Inserted {
                address: "msa.docx#b2".parse()?,
                after: digest(3),
            },
            EditChange::Removed {
                address: "msa.docx#b8".parse()?,
                before: digest(4),
            },
        ],
        moves: vec![AddressMove {
            old: "msa.docx#b9".parse()?,
            new: "msa.docx#b8".parse()?,
        }],
    };
    Ok(Resolution::Unique(Box::new(unique.with_receipt(receipt)?)))
}

fn operations() -> Result<NumberGraph, Box<dyn Error>> {
    let million = |name, raw, significand, row| Quantity {
        value: decimal(significand, 6),
        display_rounding: display(0, 6),
        ..quantity(name, raw, 0, row)
    };
    let mut prose = quantity("q_gp_prose", "$1.23 billion", 0, "Gross profit in the text");
    prose.value = decimal(123, 7);
    prose.display_rounding = display(2, 9);
    prose.source_kind = SourceKind::ProseInline;
    let mut graph = graph([
        million("q_rev", "2,468", 2468, "Revenue"),
        million("q_cost", "(1,234)", -1234, "Cost of revenue"),
        million("q_gp", "1,234", 1234, "Gross profit"),
        prose,
    ]);
    graph.prove(Claim {
        other_periods: OtherPeriods::new(2, 2).ok_or("periods")?,
        ..claim("rel_sum", Equation::Sum(ids(&["q_rev", "q_cost"])), "q_gp")
    })?;
    graph.prove(claim(
        "rel_tie",
        Equation::Identity(id("q_gp")),
        "q_gp_prose",
    ))?;
    Ok(graph)
}

fn census() -> Result<NumberGraph, Box<dyn Error>> {
    let mut graph = graph([
        percent("q_priv", "2.1", 21, "Total Private Construction"),
        percent("q_pub", "0.4", 4, "Total Public Construction"),
        percent("q_tot", "1.7", 17, "Total Construction"),
    ]);
    let sum = claim("rel_sum", Equation::Sum(ids(&["q_priv", "q_pub"])), "q_tot");
    graph.check(sum, FLAG)?;
    let terms =
        NonEmpty::new((id("q_priv"), decimal(7365, -4))).and((id("q_pub"), decimal(2635, -4)));
    graph.prove(claim("rel_weighted", Equation::WeightedSum(terms), "q_tot"))?;
    Ok(graph)
}

fn truth() -> Result<NumberGraph, Box<dyn Error>> {
    let mut restated = quantity("restated", "1,240", 1240, "Net income, restated");
    restated.period = Period::interval(
        date("2025-01-01"),
        date("2025-12-31"),
        Some(text("FY 2025")),
    )
    .ok_or("period")?
    .with_basis(PeriodBasis::Restated);
    let mut points = percent("pp", "2.1", 21, "Change of the margin");
    points.unit = Unit::PercentagePoints;
    points.period = Period::instant(date("2025-12-31"), None);
    let mut non_gaap = quantity("non_gaap", "1,310", 1310, "Net income, adjusted");
    non_gaap.qualifiers.insert(text("non-GAAP"));
    non_gaap.label_path.occurrence_index = Some(0);
    let cell = |name, raw, value, row, address| Quantity {
        selection: at(&format!("model.xlsx#Data/{address}"), 0x0c),
        source_kind: SourceKind::XlsxValue,
        ..quantity(name, raw, value, row)
    };
    let mut result = cell("result", "10,000", 10_000, "Result", "B4");
    result.source_kind = SourceKind::XlsxFormulaEvaluated;
    result.formula_raw = Some(FormulaText::new("=B2+B3")?);
    let mut units = quantity("units", "5", 5, "Units");
    units.unit = Unit::Count {
        label: text("sites"),
    };
    units.period = Period::UNSPECIFIED;
    let mut index = quantity("index", "101", 101, "Index");
    index.unit = Unit::Index {
        base: Some(text("2017=100")),
    };
    index.column_additivity = ColumnAdditivity::Index;
    let mut graph = NumberGraph::new(
        Some(weavon_resolve::graph::GridSource::Mixed),
        NonEmpty::new(revision(FILE, 0x0c)).and(revision("model.xlsx", 0x0c)),
    );
    for item in [
        cell("a", "4,000", 4000, "A", "B2"),
        cell("b", "6,000", 6000, "B", "B3"),
        quantity("total", "10,500", 10_500, "Total"),
        quantity("net", "1,234", 1234, "Net income"),
        restated,
        non_gaap,
        percent("share", "66.7", 667, "Share"),
        percent("growth", "50.0", 500, "Growth"),
        points,
        result,
        units,
        index,
        quantity("cost", "20,000", 20_000, "Cost"),
    ] {
        graph.add_quantity(item)?;
    }
    let declared = |name, equation, output| Claim {
        origin: Origin::UserDeclared,
        ..claim(name, equation, output)
    };
    let less = ids(&["a"]);
    let from = id("b");
    let (a, b) = (id("a"), id("b"));
    for claim in [
        claim("discrepancy", Equation::Sum(ids(&["a", "b"])), "total"),
        declared("restated_period", Equation::Identity(id("net")), "restated"),
        declared("qualifier", Equation::Identity(id("net")), "non_gaap"),
        declared("points", Equation::Identity(id("share")), "pp"),
        declared(
            "ratio",
            Equation::Ratio {
                numerator: a,
                denominator: b,
            },
            "share",
        ),
        declared(
            "growth",
            Equation::GrowthRate {
                current: id("b"),
                base: id("a"),
            },
            "growth",
        ),
        declared("product", Equation::Product(ids(&["a", "units"])), "cost"),
        declared("difference", Equation::Difference { from, less }, "net"),
        Claim {
            origin: Origin::XlsxFormula,
            tolerance: ToleranceRule::Exact,
            ..claim(
                "formula",
                Equation::XlsxFormula {
                    expression: FormulaText::new("=B2+B3")?,
                    inputs: ids(&["a", "b"]),
                },
                "result",
            )
        },
        Claim {
            origin: Origin::Inferred {
                chance: chance(0.07),
            },
            ..claim("chance", Equation::Sum(ids(&["a", "b"])), "result")
        },
    ] {
        graph.check(claim, FLAG)?;
    }
    let open = claim("open", Equation::Identity(id("a")), "cost");
    graph.withhold(open, Withheld::Candidate)?;
    let budget = claim("budget", Equation::Identity(id("a")), "index");
    let reason = RelationRefusalReason::FormulaBudgetExhausted;
    graph.withhold(budget, Withheld::Refused(reason))?;
    Ok(graph)
}
