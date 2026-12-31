use crate::*;
use r::{Decimal, NonEmpty, NonEmptyText, QuantityId, Selection, Unit, graph::*, resolution::*};
use weavon_resolve as r;

fn text(s: impl Into<String>) -> Result<NonEmptyText> {
    NonEmptyText::new(s).map_err(|_| Error::Invalid)
}
fn decimal(x: i128, s: &Site) -> Result<Decimal> {
    Decimal::new(x, s.scale.into()).ok_or(Error::Invalid)
}
fn unit(site: &Site) -> Result<Unit> {
    Ok(match site.unit_id.as_str() {
        "percent" | "%" => Unit::Percent,
        "ratio" | "pure" => Unit::Dimensionless,
        name => match r::CurrencyCode::new(name) {
            Ok(c) => Unit::Currency(c),
            Err(_) => Unit::Other { label: text(name)? },
        },
    })
}
fn revision(s: &Snapshot, file: &str) -> Result<r::Revision> {
    let a = s.revision(file)?;
    Ok(r::Revision {
        source_id: text(file)?,
        digest: r::Sha256Digest::from_bytes(a.digest.into_bytes()),
        analysis: r::AnalysisId {
            segmentation_version: text(a.segmentation_version)?,
            fingerprint: a
                .fingerprint
                .map(|d| r::Sha256Digest::from_bytes(d.into_bytes())),
        },
    })
}
fn selection(s: &Snapshot, site: &Site) -> Result<Selection> {
    Selection::new(
        crate::native::base_locator(&site.locator)?
            .parse()
            .map_err(|_| Error::Invalid)?,
        revision(s, site.file())?,
    )
    .map_err(|_| Error::Invalid)
}

pub(crate) fn number_graph(s: &Snapshot, inv: &Inventory, f: &mut Fuel) -> Result<String> {
    let nodes = &inv.nodes;
    f.step(nodes.len().saturating_mul(s.present().len() + 1024))?;
    f.reserve(nodes.len() * 8192 + s.present().len() * 2048)?;
    let revisions = s
        .present()
        .iter()
        .map(|file| revision(s, file))
        .collect::<Result<Vec<_>>>()?;
    let mut g = NumberGraph::new(
        Some(GridSource::Mixed),
        NonEmpty::from_vec(revisions).ok_or(Error::Invalid)?,
    );
    for (id, n) in nodes {
        let Value::Number(x) = n.value else { continue };
        let site = &n.site;
        let raw = inv.raw_text.get(id).ok_or(Error::MissingEvidence)?;
        let value = decimal(x, site)?;
        let source_kind = match site.kind {
            Kind::XlsxCell | Kind::WorkbookImport => SourceKind::XlsxValue,
            Kind::Formula(_) => SourceKind::XlsxFormulaEvaluated,
            Kind::PptxChartPoint { .. } => SourceKind::ChartLabel,
            _ => SourceKind::TableCell,
        };
        let formula_raw = if let Kind::Formula(raw) = &site.kind {
            Some(
                r::FormulaText::new(format!("={}", raw.trim_start_matches('=')))
                    .map_err(|_| Error::Invalid)?,
            )
        } else {
            None
        };
        g.add_quantity(Quantity {
            id: QuantityId::new(id).map_err(|_| Error::Invalid)?,
            selection: selection(s, site)?,
            raw_text: text(raw)?,
            value,
            unit: unit(site)?,
            column_additivity: if site.unit_id == "ratio" {
                ColumnAdditivity::Ratio
            } else {
                ColumnAdditivity::Unknown
            },
            display_rounding: DisplayRounding::new(
                (-site.scale).max(0) as u8,
                site.scale.max(0),
                ScaleSource::Cell,
                RoundingMode::Unknown,
            )
            .ok_or(Error::Invalid)?,
            sign_convention: if raw.trim().starts_with('(') {
                SignConvention::AccountingParens
            } else {
                SignConvention::ExplicitSign
            },
            label_path: LabelPath {
                sheet_or_table: text(site.file())?,
                row_path: vec![text(id)?],
                col_path: vec![],
                occurrence_index: None,
            },
            period: Period::UNSPECIFIED,
            source_kind,
            formula_raw,
            qualifiers: BTreeSet::new(),
        })
        .map_err(|_| Error::MissingEvidence)?;
    }
    Ok(g.to_json())
}

pub(crate) fn resolutions(
    s: &Snapshot,
    eval: &Evaluation,
    raw: &BTreeMap<String, String>,
    f: &mut Fuel,
) -> Result<Vec<UniqueResolution>> {
    let mut result = Vec::new();
    for (id, old) in &eval.before {
        let new = &eval.after[id].value;
        if &old.value == new {
            continue;
        }
        let site = &old.site;
        let at = selection(s, site)?;
        let quantity_id = QuantityId::new(id).map_err(|_| Error::Invalid)?;
        let (op, quote) = match (&site.kind, &old.value, new) {
            (Kind::XlsxCell | Kind::WorkbookImport, Value::Number(_), Value::Number(b)) => {
                let cell = site.locator.parse().map_err(|_| Error::Invalid)?;
                let value = decimal(*b, site)?
                    .to_string()
                    .parse()
                    .map_err(|_| Error::Unrepresentable)?;
                (
                    EditOp::SetCell {
                        at: r::CellSelection::new(&cell, at.revision().clone())
                            .map_err(|_| Error::Invalid)?,
                        value: CellValue::Number(
                            CellNumber::new(value).ok_or(Error::Unrepresentable)?,
                        ),
                        number_format: None,
                        quantity_id: Some(quantity_id),
                    },
                    raw.get(id).ok_or(Error::MissingEvidence)?.clone(),
                )
            }
            (Kind::DocxTableCell | Kind::TexMacroOrValue, Value::Number(_), Value::Number(b)) => {
                let old = raw.get(id).ok_or(Error::MissingEvidence)?.clone();
                let value = decimal(*b, site)?;
                (
                    EditOp::SetNumber {
                        at: at.clone(),
                        quantity_id,
                        old_raw_text: text(&old)?,
                        new_raw_text: text(number::replacement(&eval.after[id], Some(&old))?)?,
                        value,
                        unit: unit(site)?,
                    },
                    old,
                )
            }
            (_, Value::Claim { text: a, .. }, Value::Claim { text: b, .. })
            | (_, Value::Citation { text: a, .. }, Value::Citation { text: b, .. })
                if a != b =>
            {
                (
                    EditOp::ReplaceText {
                        at: at.clone(),
                        find: text(a)?,
                        replace: b.clone(),
                        track_changes: None,
                    },
                    a.clone(),
                )
            }
            _ => continue,
        };
        f.step(quote.len() + 128)?;
        let evidence = r::Evidence {
            at: at.clone(),
            rule: r::RuleId::new("living.atomic").map_err(|_| Error::Invalid)?,
            quote_excerpt: r::QuoteExcerpt::first_of(&quote).ok_or(Error::Invalid)?,
            source_digest: at.revision().digest,
            note: None,
        };
        let resolution = UniqueResolution::new(
            op,
            NonEmpty::new(evidence),
            NonEmpty::new(Precondition::unchanged(&at)),
        )
        .map_err(|_| Error::MissingEvidence)?;
        resolution
            .verify(std::slice::from_ref(at.revision()))
            .map_err(|_| Error::Reanalyze)?;
        result.push(resolution)
    }
    Ok(result)
}

pub(crate) fn printed_table(
    rev: Revision<'_>,
    id: &str,
    site: &Site,
    raw: &str,
    x: i128,
    f: &mut Fuel,
) -> Result<()> {
    use weavon_truth_checker::{Document, Place, Revision as TableRevision, Table, check};
    f.reserve(32_768 + raw.len() * 64)?;
    f.step(raw.len() * 32 + 1024)?;
    let revision = TableRevision::new(
        rev.source_id,
        &rev.digest.to_string(),
        rev.segmentation_version,
    )
    .map_err(|_| Error::Invalid)?;
    let place = Place::block(1, crate::native::block_and_run(site)?.0 as u32 + 1)
        .map_err(|_| Error::Invalid)?;
    let table = Table::from_grid(
        place,
        &site.unit_id,
        0,
        &[vec![id.to_owned(), raw.to_owned()]],
    );
    let graph = check(&Document {
        revision,
        tables: vec![table],
        passages: vec![],
    })
    .map_err(|_| Error::Reanalyze)?;
    let [quantity] = graph.quantities() else {
        return Err(Error::Reanalyze);
    };
    let power = i16::try_from(quantity.value.exponent())
        .map_err(|_| Error::Invalid)?
        .checked_sub(number::printed_scale(raw, site).into())
        .ok_or(Error::Invalid)?;
    if !graph.findings().is_empty()
        || quantity.raw_text != raw
        || ratio(quantity.value.units(), 1, power)? != x
    {
        return Err(Error::Reanalyze);
    }
    Ok(())
}
