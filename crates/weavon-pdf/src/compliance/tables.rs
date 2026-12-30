use super::structure::{RoleMap, incomplete, walk_struct_tree};
use super::*;
use weavon_archive::gather::one;

pub(super) const MAX_STEPS: usize = 20_000_000;

/// Checks that the rows of each table span the same number of columns, and
/// that no cell spans rows after the last one.
pub(super) fn check_table_regularity(doc: &mut Document<'_>, catalog: &Dict) -> Verdict {
    const AUDIT: &str = "table regularity";
    let mut tables = 0usize;
    let mut issues: Vec<String> = Vec::new();
    let mut budget = MAX_STEPS;
    let walk = walk_struct_tree(
        doc,
        catalog,
        AUDIT,
        &mut |doc, root, role_map, tag, table| {
            if tag != "Table" {
                return;
            }
            tables += 1;
            if let Some(issue) = irregularity(doc, root, role_map, table, &mut budget) {
                list(
                    &mut issues,
                    weavon_ast::join_text!("table ", tables, " ", issue),
                );
            }
        },
    );
    if let Err(message) = walk {
        return (false, message);
    }
    if budget == 0 {
        return (false, incomplete(doc, AUDIT));
    }
    if issues.is_empty() {
        let message = say!(
            "The rows of each table span the same number of columns across {} table(s).",
            tables
        );
        return (true, message);
    }
    let message = say!(
        "Irregular table rows (ISO 14289-1, 7.2): {}.",
        shown(&issues, ", ")
    );
    (false, message)
}

/// The columns `start..end`, which a cell covers in `rows` more rows.
struct Span {
    start: u64,
    end: u64,
    rows: u64,
}

fn irregularity(
    doc: &mut Document<'_>,
    root: &Dict,
    role_map: &mut RoleMap,
    table: &Dict,
    budget: &mut usize,
) -> Option<String> {
    let mut rows = Vec::new();
    for (tag, dict) in children(doc, role_map, table, budget) {
        match tag {
            "TR" => rows.push(dict),
            "THead" | "TBody" | "TFoot" => {
                let group = children(doc, role_map, &dict, budget);
                rows.put_all(
                    group
                        .into_iter()
                        .filter(|(tag, _)| *tag == "TR")
                        .map(|(_, row)| row),
                );
            }
            _ => {}
        }
    }
    let mut columns = None;
    let mut above: Vec<Span> = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        let mut cells = Vec::new();
        for (tag, cell) in children(doc, role_map, row, budget) {
            if tag == "TH" || tag == "TD" {
                cells.put(spans(doc, root, &cell));
            }
        }
        *budget = budget.saturating_sub(above.len());
        if *budget == 0 {
            return None;
        }
        let empty = cells.is_empty();
        let Some((covered, below)) = place(&cells, above) else {
            return Some(say!("row {} has cells that intersect", index + 1));
        };
        let covered = if empty { 0 } else { covered };
        let expected = *columns.get_or_insert(covered);
        if covered != expected {
            return Some(say!(
                "row {} spans {} column(s) and not {}",
                index + 1,
                covered,
                expected
            ));
        }
        above = below;
    }
    let covered: u64 = above.iter().map(|span| span.end - span.start).sum();
    let level = above
        .windows(2)
        .all(|pair| matches!(pair, [a, b] if a.rows == b.rows));
    let regular = above.is_empty() || (level && Some(covered) == columns);
    (!regular).then(|| say!("has a cell that spans rows after the last row"))
}

/// Puts the cells of a row, given as (columns, rows), in the first columns
/// that the cells `above` leave free. Returns the number of covered columns
/// and the spans that reach the next row, or `None` when two cells intersect.
fn place(cells: &[(u64, u64)], above: Vec<Span>) -> Option<(u64, Vec<Span>)> {
    let mut covered = 0u64;
    let mut below = Vec::new();
    let mut add = |start: u64, end: u64, rows: u64| {
        covered = covered.saturating_add(end - start);
        if rows > 1 {
            let rows = rows - 1;
            below.put(Span { start, end, rows });
        }
    };
    let mut above = above.into_iter().peekable();
    let mut next = 0u64;
    for &(columns, rows) in cells {
        while let Some(span) = above.next_if(|span| span.start <= next) {
            add(span.start, span.end, span.rows);
            next = span.end;
        }
        let end = next.saturating_add(columns);
        if above.peek().is_some_and(|span| span.start < end) {
            return None;
        }
        add(next, end, rows);
        next = end;
    }
    for span in above {
        add(span.start, span.end, span.rows);
    }
    Some((covered, below))
}

/// The child elements of `parent` that have a standard type, with that type.
pub(super) fn children(
    doc: &mut Document<'_>,
    role_map: &mut RoleMap,
    parent: &Dict,
    budget: &mut usize,
) -> Vec<(&'static str, Rc<Dict>)> {
    let kids = match doc.lookup(parent, "K") {
        Ok(Object::Array(kids)) => kids.to_vec(),
        Ok(kid) => one(kid),
        Err(_) => Vec::new(),
    };
    let mut found = Vec::new();
    for kid in kids.iter().take(*budget) {
        *budget -= 1;
        if let Some(dict) = doc.value(kid).shared_dict()
            && let Object::Name(tag) = doc.entry(dict, "S")
            && let Some(role) = role_map.role(&tag)
        {
            found.put((role, Rc::clone(dict)));
        }
    }
    found
}

/// The number of columns and of rows that `cell` spans.
fn spans(doc: &mut Document<'_>, root: &Dict, cell: &Dict) -> (u64, u64) {
    let mut owners = Vec::new();
    push_attributes(doc, cell, "A", &mut owners);
    let classes = doc.entry(cell, "C");
    let map = doc.entry_dict(root, "ClassMap").unwrap_or_default();
    let classes = match &classes {
        Object::Array(classes) => classes,
        class => std::slice::from_ref(class),
    };
    for class in classes {
        if let Some(name) = class.as_name() {
            push_attributes(doc, &map, name, &mut owners);
        }
    }
    let mut span = |key: &str| {
        let value = owners.iter().find_map(|owner| {
            let Object::Int(value) = doc.entry(owner, key) else {
                return None;
            };
            Some(u64::try_from(value).unwrap_or(0))
        });
        value.unwrap_or(1)
    };
    (span("ColSpan"), span("RowSpan"))
}

/// Adds the attribute objects of the entry `key` whose owner is `/Table`.
fn push_attributes(doc: &mut Document<'_>, dict: &Dict, key: &str, out: &mut Vec<Rc<Dict>>) {
    let items = doc.entry(dict, key);
    let items = match &items {
        Object::Array(items) => items,
        item => std::slice::from_ref(item),
    };
    for item in items {
        if let Some(dict) = doc.value(item).shared_dict()
            && dict.get("O").and_then(Object::as_name) == Some("Table")
        {
            out.push(Rc::clone(dict));
        }
    }
}
