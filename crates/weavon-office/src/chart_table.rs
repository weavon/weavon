//! Reads the data of a DrawingML chart part as tables.
//!
//! A chart becomes a `Div` of the class `chart`. Its `type` attribute names
//! the kinds of the chart. Each table in it holds the series that share one
//! column of categories.

use weavon_archive::xml::XmlElement;
use weavon_ast::{Attr, Block, Caption, Cell, Inline, Row};
use weavon_core::shared::{ascii_words_to_inlines, text_from, text_owned};

use crate::CrateResult as Result;
use crate::gather::Gather as _;
use crate::package::{A, table};
use crate::xlsx::text_inlines;

pub(crate) const CHART: &str = "http://schemas.openxmlformats.org/drawingml/2006/chart";

/// The points of a chart cache by their index.
#[derive(Default)]
struct Points {
    text: Vec<(usize, String)>,
    count: usize,
}

impl Points {
    fn get(&self, index: usize) -> Option<&str> {
        self.text
            .binary_search_by_key(&index, |(k, _)| *k)
            .ok()
            .map(|pos| self.text[pos].1.as_str())
    }

    fn insert(&mut self, index: usize, value: String) {
        match self.text.binary_search_by_key(&index, |(k, _)| *k) {
            Ok(pos) => self.text[pos].1 = value,
            Err(pos) => self.text.insert(pos, (index, value)),
        }
    }
}

struct Series {
    name: String,
    labels: Vec<String>,
    values: Points,
}

/// Returns the chart as a block, or `None` when no series has a value.
/// `charge` counts the cells of the tables against the limit of the reader.
pub(crate) fn chart_block(
    root: &XmlElement,
    mut charge: impl FnMut(usize) -> Result<()>,
) -> Result<Option<Block>> {
    let ns = root.name.ns.as_deref().unwrap_or_default();
    let Some(chart) = root.child(ns, "chart") else {
        return Ok(None);
    };
    let mut kinds: Vec<&str> = Vec::new();
    let mut all: Vec<Series> = Vec::new();
    for group in chart
        .child(ns, "plotArea")
        .into_iter()
        .flat_map(XmlElement::elements)
    {
        let Some(kind) = group.name.local.strip_suffix("Chart") else {
            continue;
        };
        if !kinds.contains(&kind) {
            kinds.push(kind);
        }
        for series in group.children_ns(ns, "ser") {
            let categories = points(series, ns, "cat", "xVal");
            let values = points(series, ns, "val", "yVal");
            let rows = categories.count.max(values.count);
            charge(rows.saturating_add(1).saturating_mul(2))?;
            let label = |row| match categories.get(row) {
                Some(text) => text.to_owned(),
                None => weavon_data::u64_str(row as u64 + 1),
            };
            all.push(Series {
                name: series_name(series, ns)
                    .unwrap_or_else(|| weavon_data::prefix_u64("Series", all.len() as u64 + 1)),
                labels: (0..rows).map(label).collect(),
                values,
            });
        }
    }
    let has_value = |series: &Series| series.values.text.iter().any(|(_, text)| !text.is_empty());
    if !all.iter().any(has_value) {
        return Ok(None);
    }
    let caption = title(chart, ns);
    let tables = all
        .chunk_by(|a, b| a.labels == b.labels)
        .map(|series| series_table(series, &caption))
        .collect();
    let kind = (text_from("type"), text_owned(kinds.join(" ")));
    let attr = Attr::new("", vec![text_from("chart")], vec![kind]);
    Ok(Some(Block::div(attr, tables)))
}

fn series_table(series: &[Series], caption: &[Inline]) -> Block {
    let cell = |text: &str| Cell {
        content: vec![Block::Plain(text_inlines(text))],
        ..Cell::default()
    };
    let row = |first: &str, rest: &dyn Fn(&Series) -> Cell| Row {
        cells: std::iter::once(cell(first))
            .chain(series.iter().map(rest))
            .collect(),
        ..Row::default()
    };
    let labels = series.first().map_or(&[][..], |first| &first.labels);
    let head = row("", &|series| cell(&series.name));
    let body = labels.iter().enumerate().map(|(index, label)| {
        row(label, &|series| {
            cell(series.values.get(index).unwrap_or(""))
        })
    });
    let mut block = table(series.len() + 1, std::iter::once(head).chain(body));
    if !caption.is_empty()
        && let Block::Table(table) = &mut block
    {
        table.caption = Caption {
            short: None,
            long: vec![Block::Plain(caption.to_vec())],
        };
    }
    block
}

/// Returns the points of the first of two children: `cat` or `xVal`, and
/// `val` or `yVal`.
fn points(series: &XmlElement, ns: &str, name: &str, other: &str) -> Points {
    (series.child(ns, name).or_else(|| series.child(ns, other)))
        .map_or_else(Points::default, |data| cache(data, ns))
}

/// Reads the points of `strRef`, `numRef`, `multiLvlStrRef`, `strLit` or
/// `numLit`. Of several levels of labels, it reads the first.
fn cache(data: &XmlElement, ns: &str) -> Points {
    let mut found = Points::default();
    let Some(holder) = data
        .elements()
        .flat_map(|child| std::iter::once(child).chain(child.elements()))
        .find(|element| {
            element
                .child(ns, "ptCount")
                .or(element.child(ns, "pt"))
                .is_some()
        })
    else {
        return found;
    };
    let level = holder.child(ns, "lvl").unwrap_or(holder);
    for point in level.children_ns(ns, "pt") {
        if let (Some(index), Some(value)) = (number(point, "idx"), point.child(ns, "v")) {
            found.count = found.count.max(index.saturating_add(1));
            found.insert(index, value.text().to_string());
        }
    }
    let count = holder
        .child(ns, "ptCount")
        .and_then(|count| number(count, "val"));
    found.count = found.count.max(count.unwrap_or(0));
    found
}

fn number(element: &XmlElement, name: &str) -> Option<usize> {
    let value = weavon_data::parse_u32(element.attr_unqualified(name)?)?;
    usize::try_from(value).ok()
}

fn series_name(series: &XmlElement, ns: &str) -> Option<String> {
    let name = series.child(ns, "tx")?;
    match name.child(ns, "v") {
        Some(value) => Some(value.text().to_string()),
        None => joined(cache(name, ns)),
    }
}

fn joined(points: Points) -> Option<String> {
    let parts: Vec<String> = points.text.into_iter().map(|(_, v)| v).gather();
    (!parts.is_empty()).then(|| parts.join(" "))
}

fn title(chart: &XmlElement, ns: &str) -> Vec<Inline> {
    let Some(text) = chart
        .child(ns, "title")
        .and_then(|title| title.child(ns, "tx"))
    else {
        return Vec::new();
    };
    let text = match text.child(ns, "rich") {
        Some(body) => body
            .children_ns(A, "p")
            .map(paragraph_text)
            .gather()
            .join(" "),
        None => joined(cache(text, ns)).unwrap_or_default(),
    };
    ascii_words_to_inlines(&text)
}

/// Returns the text of a DrawingML paragraph, with a line feed for each break.
pub(crate) fn paragraph_text(para: &XmlElement) -> String {
    let mut text = String::new();
    for child in para
        .elements()
        .filter(|el| el.name.ns.as_deref() == Some(A))
    {
        weavon_ast::match_name! { child.name.local.as_str(),
            "r" | "fld" => {
                if let Some(run) = child.child(A, "t") {
                    text.push_str(&run.text());
                }
            },
            "br" => text.push('\n'),
            _ => {}
        }
    }
    text
}
