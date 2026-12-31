use std::ops::Range;

use weavon_archive::xml::{XmlBudget, XmlElement, XmlNode, XmlOptions};
use weavon_archive::zip::{Archive, ArchiveLimits};
use weavon_core::Context;
use weavon_core::locator::{Cell, ColNo, RowNo};

use crate::CrateResult as Result;
use crate::ns::{OFFICE, TABLE, TEXT};
use weavon_archive::gather::{Gather as _, Put as _, one};

type Cells = Vec<(Cell, String)>;

/// Returns the name of each sheet of an ODS file and its cells that show
/// text, in row order. A repeated cell or row gives one cell for each place.
///
/// # Errors
///
/// Returns an error for an invalid ODS file, and for XML, text or repeated
/// cells over the limits of `context`, or after its deadline.
pub fn sheet_cells(bytes: &[u8], context: &Context) -> weavon_core::Result<Vec<(String, Cells)>> {
    read_sheets(bytes, context).map_err(Into::into)
}

#[inline(never)]
fn read_sheets(bytes: &[u8], context: &Context) -> Result<Vec<(String, Cells)>> {
    let mode = context.compat_mode();
    let mut archive =
        Archive::open_in_mode(bytes, ArchiveLimits::from_limits(&context.limits), mode).map_err(
            |error| {
                error
                    .native_refusal("ODS", mode)
                    .unwrap_or_else(|| ods_error(&error))
            },
        )?;
    let content = archive
        .read("content.xml")
        .map_err(|error| ods_error(&error))?
        .ok_or_else(|| ods_error(&"The file has no content.xml"))?;
    let text = weavon_archive::xml::encoding::decode(&content)
        .map_err(|error| ods_error(&error.format_pandoc()))?;
    let budget = XmlBudget::for_document(context);
    let document = budget
        .parse(&text, XmlOptions::default())
        .map_err(|error| {
            error
                .native_refusal("ODS")
                .unwrap_or_else(|| ods_error(&error.format_pandoc()))
        })?;
    let spreadsheet = document
        .root
        .child(OFFICE, "body")
        .and_then(|body| body.child(OFFICE, "spreadsheet"))
        .ok_or_else(|| ods_error(&"The file has no spreadsheet"))?;
    let mut copies = CopiesLeft {
        cells: context.limits.max_table_cells,
        bytes: context
            .limits
            .max_input_size
            .min(budget.limits.max_dom_bytes as u64)
            .min((bytes.len() as u64).saturating_mul(256)),
    };
    let mut sheets = Vec::new();
    for table in spreadsheet.children_ns(TABLE, "table") {
        let name = table.attr(TABLE, "name").unwrap_or_default().to_owned();
        sheets.put((name, table_cells(table, &mut copies, context)?));
    }
    Ok(sheets)
}

#[cold]
#[inline(never)]
fn ods_error(message: &dyn std::fmt::Display) -> weavon_core::Error {
    crate::parse_err_fmt(format_args!("Failed to parse ODS: {message}"))
}

struct CopiesLeft {
    cells: usize,
    bytes: u64,
}

impl CopiesLeft {
    fn take(&mut self, count: usize, cells: usize, bytes: usize) -> Result<()> {
        let left = self
            .cells
            .checked_sub(count.saturating_mul(cells))
            .zip(self.bytes.checked_sub(count.saturating_mul(bytes) as u64));
        let Some((cells, bytes)) = left else {
            return Err(ods_error(&"The repeated cells exceed the cell limit").into());
        };
        (self.cells, self.bytes) = (cells, bytes);
        Ok(())
    }
}

#[inline(never)]
fn table_cells(table: &XmlElement, copies: &mut CopiesLeft, context: &Context) -> Result<Cells> {
    let mut cells = Cells::new();
    for (rows, row) in placed(table, &ROWS) {
        context.check_deadline()?;
        let texts = row_texts(row, copies)?;
        if texts.is_empty() {
            continue;
        }
        if rows.len() > 1 {
            let bytes = texts.iter().map(|(_, text)| text.len()).sum();
            copies.take(rows.len() - 1, texts.len(), bytes)?;
        }
        for row in rows.filter_map(RowNo::new) {
            context.check_deadline()?;
            let place = |(col, text): &(ColNo, String)| {
                let cell = Cell { col: *col, row };
                (cell, text.clone())
            };
            cells.put_all(texts.iter().map(place));
        }
    }
    Ok(cells)
}

fn row_texts(row: &XmlElement, copies: &mut CopiesLeft) -> Result<Vec<(ColNo, String)>> {
    let mut texts = Vec::new();
    for (cols, cell) in placed(row, &CELLS) {
        let text = cell_text(cell);
        if !text.is_empty() && !cols.is_empty() {
            copies.take(cols.len() - 1, 1, text.len())?;
            texts.put_all(
                cols.filter_map(|col| ColNo::new(u16::try_from(col).ok()?))
                    .map(|col| (col, text.clone())),
            );
        }
    }
    Ok(texts)
}

pub(crate) struct Axis {
    groups: &'static [&'static str],
    items: &'static [&'static str],
    repeat: &'static str,
    last: u32,
}

pub(crate) const ROWS: Axis = Axis {
    groups: &["table-header-rows", "table-rows", "table-row-group"],
    items: &["table-row"],
    repeat: "number-rows-repeated",
    last: RowNo::MAX,
};

pub(crate) const COLUMNS: Axis = Axis {
    groups: &[
        "table-header-columns",
        "table-columns",
        "table-column-group",
    ],
    items: &["table-column"],
    repeat: "number-columns-repeated",
    last: ColNo::MAX as u32,
};

pub(crate) const CELLS: Axis = Axis {
    groups: &[],
    items: &["table-cell", "covered-table-cell"],
    repeat: "number-columns-repeated",
    last: ColNo::MAX as u32,
};

/// Returns the items of `parent` along `axis`, each with the places that it
/// takes. The first place is 1, and no place is after the last one of the axis.
pub(crate) fn placed<'a>(
    parent: &'a XmlElement,
    axis: &'static Axis,
) -> impl Iterator<Item = (Range<u32>, &'a XmlElement)> {
    let mut next = 1u32;
    let mut open = vec![parent.elements()];
    std::iter::from_fn(move || {
        while let Some(children) = open.last_mut() {
            let Some(element) = children.next() else {
                open.pop();
                continue;
            };
            if element.name.ns.as_deref() != Some(TABLE) {
                continue;
            }
            let name = element.name.local.as_str();
            if axis.groups.contains(&name) {
                open.put(element.elements());
            } else if axis.items.contains(&name) {
                let count = element
                    .attr(TABLE, axis.repeat)
                    .and_then(|count| weavon_data::parse_u32(count.trim()))
                    .unwrap_or(1)
                    .clamp(1, axis.last);
                let places = next..next.saturating_add(count).min(axis.last + 1);
                next = places.end;
                return Some((places, element));
            }
        }
        None
    })
}

/// A file can store a value with no text.
pub(crate) fn cell_text(cell: &XmlElement) -> String {
    let mut text = String::new();
    let mut open = one(cell.children.iter());
    while let Some(nodes) = open.last_mut() {
        match nodes.next() {
            None => {
                open.pop();
            }
            Some(XmlNode::Text(part)) => text.push_str(part),
            Some(XmlNode::Element(element)) if element.name.ns.as_deref() == Some(TEXT) => {
                if matches!(
                    element.name.local.as_str(),
                    "p" | "h" | "s" | "tab" | "line-break"
                ) {
                    text.push(' ');
                }
                open.put(element.children.iter());
            }
            Some(XmlNode::Element(_)) => {}
        }
    }
    let shown = one_line(&text);
    if !shown.is_empty() {
        return shown;
    }
    ["string-value", "date-value", "time-value", "value"]
        .iter()
        .find_map(|name| cell.attr(OFFICE, name))
        .map(one_line)
        .or_else(|| {
            cell.attr(OFFICE, "boolean-value")
                .map(str::to_ascii_uppercase)
        })
        .unwrap_or_default()
}

fn one_line(text: &str) -> String {
    text.split_whitespace().gather().join(" ")
}
