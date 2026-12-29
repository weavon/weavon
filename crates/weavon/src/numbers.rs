//! Exact quantities, table evidence and declared calculation checks.

mod resolve;
use weavon_ast::{Block, Pandoc, Table, json::JsonWriter, walk};
use weavon_core::{
    revision::Revision,
    shared::{stringify, stringify_blocks},
};
use weavon_ixbrl as ix;
use weavon_resolve::{Decimal, QuoteExcerpt};
use weavon_truth_checker as truth;

/// A number graph and its predicate exit status.
pub struct Report {
    /// RFC 2 JSON with the source revisions and the evidence for each finding.
    pub json: String,
    /// Mutually exclusive possible corrections. The caller must ask before editing.
    pub questions: Vec<String>,
    /// Zero for a complete check, one for discrepancies, two for incomplete checks.
    pub status: i32,
}

/// Recognizes the Inline XBRL namespace without following external links.
pub fn is_filing(bytes: &[u8]) -> bool {
    std::str::from_utf8(bytes)
        .is_ok_and(|s| s.contains("/inlineXBRL") || s.contains(":nonFraction"))
}

fn exact(units: i128, exponent: i32, quote: &str) -> bool {
    Decimal::new(units, exponent).is_some() && QuoteExcerpt::first_of(quote).is_some()
}

/// Reads only the supplied filing and optional calculation linkbase.
pub fn filing(name: &str, bytes: &[u8], link: Option<(&str, &[u8])>) -> Result<Report, String> {
    fn read(name: &str, bytes: &[u8], link: Option<(&str, &[u8])>) -> Result<Report, ix::Error> {
        let input = ix::Document::new(name, bytes)?;
        let filing = ix::Filing::read(&[input])?;
        let mut declarations = vec![input];
        if let Some((path, bytes)) = link {
            declarations.push(ix::Document::new(path, bytes)?);
        }
        let calculations = ix::Calculations::read(&declarations)?;
        let graph = ix::NumberGraph::check(&filing, &calculations)?;
        let incomplete = !filing.rejected().is_empty()
            || !graph.unbound().is_empty()
            || filing.facts().iter().any(|fact| {
                !fact
                    .reading
                    .as_ref()
                    .is_ok_and(|n| exact(n.value.units(), n.value.exponent(), &fact.raw_text))
            });
        let status = graph
            .findings()
            .iter()
            .fold(if incomplete { 2 } else { 0 }, |status, f| {
                status.max(match f {
                    ix::TruthFinding::Discrepancy { .. } => 1,
                    ix::TruthFinding::Abstained { .. } => 2,
                })
            });
        Ok(Report {
            json: graph.to_json(),
            questions: Vec::new(),
            status,
        })
    }
    read(name, bytes, link).map_err(|e| e.to_string())
}

fn rows(table: &Table) -> impl Iterator<Item = &weavon_ast::Row> {
    table
        .head
        .rows
        .iter()
        .chain(
            table
                .bodies
                .iter()
                .flat_map(|b| b.head.iter().chain(&b.body)),
        )
        .chain(&table.foot.rows)
}

fn observations(place: truth::Place, table: &Table) -> truth::Table {
    let width = table.col_specs.len();
    let grid: Vec<_> = rows(table)
        .map(|row| {
            let mut line = Vec::new();
            for cell in &row.cells {
                line.push(stringify_blocks(&cell.content).into_string());
                let missing =
                    (cell.col_span.max(1) as usize - 1).min(width.saturating_sub(line.len()));
                line.resize(line.len() + missing, String::new());
            }
            line
        })
        .collect();
    truth::Table::from_grid(
        place,
        &stringify_blocks(&table.caption.long),
        table.head.rows.len(),
        &grid,
    )
}

/// Writes the cell text, original span and one-based coordinates of each observation.
pub fn cells(doc: &Pandoc, source: &str, json: &mut JsonWriter) {
    json.array(|w| {
        let mut block = 0;
        walk::query_blocks(&doc.blocks, |b| {
            block += 1;
            let Block::Table(table) = b else {
                return;
            };
            let units = truth::Place::block(1, block)
                .and_then(|place| observations(place, table).cell_units())
                .unwrap_or_default();
            for (r, row) in rows(table).enumerate() {
                let mut col = 1;
                for cell in &row.cells {
                    w.item(|w| {
                        w.object(|w| {
                            w.field_str("locator", &format!("{source}#b{block}"));
                            w.field_usize("row", r + 1);
                            w.field_usize("column", col);
                            w.field_i64("col_span", cell.col_span);
                            w.field_i64("row_span", cell.row_span);
                            if let Some(unit) = r
                                .checked_sub(table.head.rows.len())
                                .and_then(|r| units.get(&(r, col - 1)))
                            {
                                w.field_raw("unit", unit);
                            } else {
                                w.field_null("unit");
                            }
                            w.field_str("quote", &stringify_blocks(&cell.content));
                        });
                    });
                    col += cell.col_span.max(1) as usize;
                }
            }
        });
    });
}

/// Checks the same graph that the extraction command returns.
pub fn check(doc: &Pandoc, revision: &Revision) -> Result<Report, String> {
    let source = truth::Revision::new(
        &revision.source_id,
        &revision.digest.to_string(),
        &revision.analysis.segmentation_version,
    )
    .map_err(|e| e.to_string())?;
    let mut input = truth::Document {
        revision: source,
        tables: Vec::new(),
        passages: Vec::new(),
    };
    for (i, block) in doc.blocks.iter().enumerate() {
        let place = truth::Place::block(1, (i + 1) as u32).map_err(|e| e.to_string())?;
        match block {
            Block::Table(table) => {
                input.tables.push(observations(place, table));
            }
            Block::Plain(text) | Block::Para(text) => input.passages.push(truth::Passage {
                place,
                text: stringify(text).into_string(),
            }),
            _ => {}
        }
    }
    let graph = truth::check(&input).map_err(|e| e.to_string())?;
    let status = if graph
        .quantities()
        .iter()
        .any(|q| !exact(q.value.units(), q.value.exponent(), &q.raw_text))
    {
        2
    } else if graph.discrepancies().next().is_some() {
        1
    } else {
        0
    };
    let pin = resolve::revision(
        &revision.source_id,
        weavon_resolve::Sha256Digest::from_bytes(*revision.digest.as_bytes()),
        &revision.analysis.segmentation_version,
    )?;
    let questions = graph
        .discrepancies()
        .filter_map(|finding| resolve::question(&graph, finding, &pin).ok())
        .map(|r| r.to_json(&Default::default()))
        .collect();
    Ok(Report {
        questions,
        json: graph.to_json(),
        status,
    })
}
