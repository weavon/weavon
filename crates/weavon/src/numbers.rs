//! Exact quantities, table evidence and declared calculation checks.

mod resolve;
use weavon_ast::{Block, Pandoc, Table, json::JsonWriter, walk};
use weavon_core::{
    revision::Revision,
    shared::{stringify, stringify_blocks},
};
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

/// Inline XBRL filing checks run in the `press` companion (`ixbrl.check`).
pub fn filing(_name: &str, _bytes: &[u8], _link: Option<(&str, &[u8])>) -> Result<Report, String> {
    Err("Inline XBRL checks require the press pack (operation ixbrl.check).".to_owned())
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

fn collect_truth(
    blocks: &[Block],
    block_no: &mut u32,
    input: &mut truth::Document,
) -> Result<(), String> {
    for block in blocks {
        *block_no += 1;
        let place = truth::Place::block(1, *block_no).map_err(|e| e.to_string())?;
        match block {
            Block::Table(table) => {
                input.tables.push(observations(place, table));
                walk::query_blocks(&table.caption.long, |_| *block_no += 1);
                for row in rows(table) {
                    for cell in &row.cells {
                        walk::query_blocks(&cell.content, |_| *block_no += 1);
                    }
                }
            }
            Block::Plain(text) | Block::Para(text) => input.passages.push(truth::Passage {
                place,
                text: stringify(text).into_string(),
            }),
            Block::BlockQuote(inner) => collect_truth(inner, block_no, input)?,
            Block::Div(div) => collect_truth(&div.1, block_no, input)?,
            Block::BulletList(items) => {
                for item in items {
                    collect_truth(item, block_no, input)?;
                }
            }
            Block::OrderedList(list) => {
                for item in &list.1 {
                    collect_truth(item, block_no, input)?;
                }
            }
            Block::DefinitionList(items) => {
                for (_, defs) in items {
                    for def in defs {
                        collect_truth(def, block_no, input)?;
                    }
                }
            }
            Block::Figure(fig) => {
                collect_truth(&fig.1.long, block_no, input)?;
                collect_truth(&fig.2, block_no, input)?;
            }
            _ => {}
        }
    }
    Ok(())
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
    let mut block_no = 0u32;
    collect_truth(&doc.blocks, &mut block_no, &mut input)?;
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
    let mut questions = Vec::new();
    for finding in graph.discrepancies() {
        if let Ok(resolution) = resolve::question(&graph, finding, &pin) {
            questions.push(resolution.to_json(&Default::default()));
        }
    }
    Ok(Report {
        questions,
        json: graph.to_json(),
        status,
    })
}
