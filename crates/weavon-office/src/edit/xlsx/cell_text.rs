use std::ops::Range;

use weavon_archive::xml::Splice;
use weavon_ast::slicing::SliceExt as _;
use weavon_core::locator::Cell;

use super::book::{Book, SheetRef};
use super::sheet::{Area, Grid, Locks, Shown, cell_at, check_cell_text, item_text, needs_preserve};
use super::{CellChange, Written, table_headers};
use crate::edit::markup;
use crate::edit::session::Session;
use crate::edit::tree::{Tree, Vocab};
use crate::edit::types::{CellValue, EditResult};
use crate::gather::Gather as _;
use crate::texts::Quoted;

enum Item {
    Shared { index: usize },
    Inline { node: usize },
}

struct Found {
    cell: Cell,
    node: usize,
    item: Item,
    before: String,
    count: usize,
}

pub(super) struct TextChange<'a> {
    pub(super) find: &'a str,
    pub(super) replace: &'a str,
    pub(super) all: bool,
}

pub(super) fn apply(
    session: &mut Session<'_>,
    book: &Book,
    sheet: &SheetRef,
    area: Area,
    change: TextChange<'_>,
    prepare: impl FnOnce(&mut Session<'_>, &[(Cell, CellValue)]) -> EditResult<()>,
) -> EditResult<Written> {
    let TextChange { find, replace, all } = change;
    if find.is_empty() {
        return Err(edit_err!(InvalidValue, "The text to find is empty"));
    }
    check_cell_text(replace)?;
    let part = session.parts.xml(&sheet.path)?;
    let tree = &part.tree;
    let grid = Grid::read(tree)?;
    let strings_path = book.strings_path(&session.parts);
    let strings = book.strings(&mut session.parts)?;
    let found = find_cells(tree, &grid, area, &strings, find)?;
    match found.iter().map(|cell| cell.count).sum::<usize>() {
        0 => {
            return Err(edit_err!(
                NotFound,
                "The text {} does not occur",
                Quoted(find)
            ));
        }
        1 => {}
        _ if all => {}
        count => {
            let mut error = edit_err!(
                AmbiguousLocator,
                "The text {} occurs {} times, not once",
                Quoted(find),
                count
            );
            for cell in &found {
                error = error.with_secondary(
                    session.locate(Area::cell(cell.cell).part(&sheet.name))?,
                    say!("The cell has {} of the matches", cell.count),
                );
            }
            return Err(error);
        }
    }
    let locks = Locks::read(tree, &grid, table_headers(&mut session.parts, &sheet.path)?);
    let mut splices = Vec::new();
    // The new index of each changed shared string, or 0.
    let mut new_index = vec![0; strings.len()];
    let mut changed = Vec::new();
    let mut cells = Vec::with_capacity(found.len());
    let mut writes = Vec::with_capacity(found.len());
    for cell in &found {
        locks.check(cell.cell)?;
        let after = cell.before.replace(find, replace);
        check_cell_text(&after)?;
        match cell.item {
            Item::Inline { node } => splices.extend(cut(tree, node, find, replace)?),
            Item::Shared { index } => {
                let new = new_index.at_mut(index);
                if *new == 0 {
                    *new = strings.len() + changed.len();
                    changed.push(index);
                }
                let value = tree
                    .child(cell.node, Vocab::Spreadsheet, "v")
                    .and_then(|value| tree.inner(value))
                    .ok_or_else(|| edit_err!(Parse, "The cell {} has no value", cell.cell))?;
                splices.push(Splice {
                    range: value,
                    bytes: new.to_string().into_bytes(),
                });
            }
        }
        let locator = session.locate(Area::cell(cell.cell).part(&sheet.name))?;
        session.replaced(locator, &cell.before, &after);
        writes.push((cell.cell, CellValue::Text(after.clone())));
        cells.push(CellChange {
            cell: cell.cell,
            before: Shown::Text(cell.before.clone()),
            after: Shown::Text(after),
        });
    }
    drop(grid);
    prepare(session, &writes)?;
    if let Some(path) = strings_path.filter(|_| !changed.is_empty()) {
        add_strings(session, &path, &changed, find, replace)?;
    }
    session.parts.splice(&part, splices)?;
    Ok(Written {
        name: sheet.name.clone(),
        path: sheet.path.clone(),
        cells,
        formulas: false,
    })
}

fn find_cells(
    tree: &Tree,
    grid: &Grid,
    area: Area,
    strings: &[String],
    find: &str,
) -> EditResult<Vec<Found>> {
    let (from, to) = (area.from(), area.to());
    let mut found = Vec::new();
    for row in grid
        .rows
        .iter()
        .filter(|row| (from.row.get()..=to.row.get()).contains(&row.number))
    {
        for at in row
            .cells
            .iter()
            .filter(|at| (from.col.get()..=to.col.get()).contains(&at.col))
        {
            let node = at.node;
            if tree.child(node, Vocab::Spreadsheet, "f").is_some() {
                continue;
            }
            let (item, before) = match tree.attr(node, "t") {
                Some("inlineStr") => {
                    let Some(item) = tree.child(node, Vocab::Spreadsheet, "is") else {
                        continue;
                    };
                    (Item::Inline { node: item }, item_text(tree, item))
                }
                Some("s") => {
                    let index = tree
                        .child(node, Vocab::Spreadsheet, "v")
                        .and_then(|value| tree.el(value))
                        .and_then(|el| weavon_data::parse_usize(el.text().trim()));
                    let Some((index, text)) =
                        index.and_then(|index| Some((index, strings.get(index)?)))
                    else {
                        return Err(edit_err!(
                            Parse,
                            "The cell in row {} names a missing shared string",
                            row.number
                        ));
                    };
                    (Item::Shared { index }, text.clone())
                }
                _ => continue,
            };
            let count = before.matches(find).count();
            if count > 0 {
                found.push(Found {
                    cell: cell_at(at.col, row.number)
                        .ok_or_else(|| edit_err!(Parse, "A cell is off the sheet"))?,
                    node,
                    item,
                    before,
                    count,
                });
            }
        }
    }
    Ok(found)
}

fn add_strings(
    session: &mut Session<'_>,
    path: &str,
    changed: &[usize],
    find: &str,
    replace: &str,
) -> EditResult<()> {
    let part = session.parts.xml(path)?;
    let tree = &part.tree;
    let items: Vec<usize> = tree
        .children(0)
        .filter(|&item| tree.is(item, Vocab::Spreadsheet, "si"))
        .gather();
    let mut added = Vec::new();
    for &old in changed {
        let item = *items
            .get(old)
            .ok_or_else(|| edit_err!(Parse, "The shared string {} is missing", old))?;
        let edits = cut(tree, item, find, replace)?;
        added.extend(markup::apply_within(tree, tree.outer(item), edits)?);
    }
    let insert = match tree.child(0, Vocab::Spreadsheet, "extLst") {
        Some(ext) => {
            let at = tree.outer(ext).start;
            markup::insert(at, added)
        }
        None => markup::append_child(tree, 0, &added),
    };
    let mut edits = vec![insert];
    if tree.attr(0, "uniqueCount").is_some() {
        let unique = items.len() + changed.len();
        edits.push(markup::set_attr(
            tree,
            0,
            "uniqueCount",
            &unique.to_string(),
        ));
    }
    session.parts.splice(&part, edits)
}

fn cut(tree: &Tree, item: usize, find: &str, replace: &str) -> EditResult<Vec<Splice>> {
    if tree.child(item, Vocab::Spreadsheet, "rPh").is_some() {
        return Err(edit_err!(
            Unsupported,
            "The string has a phonetic reading guide, and a text replace does not rewrite it"
        ));
    }
    let mut pieces: Vec<(usize, Option<usize>, Range<usize>)> = Vec::new();
    let mut logical = String::new();
    for child in tree.children(item) {
        let (text, run) = if tree.is(child, Vocab::Spreadsheet, "t") {
            (Some(child), None)
        } else if tree.is(child, Vocab::Spreadsheet, "r") {
            (tree.child(child, Vocab::Spreadsheet, "t"), Some(child))
        } else {
            (None, None)
        };
        if let Some(text) = text {
            let start = logical.len();
            logical.push_str(&tree.el(text).map(|el| el.text()).unwrap_or_default());
            pieces.push((text, run, start..logical.len()));
        }
    }
    let matches: Vec<Range<usize>> = logical
        .match_indices(find)
        .map(|(start, found)| start..start + found.len())
        .gather();
    let slice = |range: Range<usize>| logical.get(range).unwrap_or_default();
    let mut splices = Vec::new();
    for (text, run, piece) in pieces {
        let mut cuts = matches
            .iter()
            .filter(|found| found.start < piece.end && found.end > piece.start)
            .peekable();
        if cuts.peek().is_none() {
            continue;
        }
        let mut new = String::new();
        let mut at = piece.start;
        for found in cuts {
            new.push_str(slice(at..found.start.max(piece.start)));
            if found.start >= piece.start {
                new.push_str(replace);
            }
            at = found.end.min(piece.end);
        }
        new.push_str(slice(at..piece.end));
        match (run, tree.inner(text)) {
            (Some(run), _) if new.is_empty() => splices.push(markup::remove(tree, run)),
            (_, Some(inner)) => {
                if needs_preserve(&new) {
                    splices.push(markup::set_attr(tree, text, "xml:space", "preserve"));
                }
                splices.push(Splice {
                    range: inner,
                    bytes: markup::text(&new).into_bytes(),
                });
            }
            (_, None) => {}
        }
    }
    Ok(splices)
}
