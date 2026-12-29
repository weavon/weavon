//! The text of `tostring` for an object: the form of the Haskell function
//! `show`, which Pandoc gives.
//!
//! The crate `weavon-native` shows an inline and a block. Each other type
//! is shown inside an element that holds it, and the text of the element
//! around it is removed.

use weavon_ast::json::{to_json, value_to_json};
use weavon_ast::{
    Attr, Block, Caption, Cell, Citation, Inline, Meta, MetaValue, Pandoc, Row, Table, TableBody,
    TableFoot, TableHead,
};
use weavon_core::shared::IntoText;
use weavon_native::{show_block, show_inline};

use crate::peek::Peek;
use crate::tree::{Kind, List, Node, to_ast};

/// Returns the part of `text` between a prefix and a suffix.
fn between(text: &str, prefix: &str, suffix: &str) -> String {
    text.strip_prefix(prefix)
        .and_then(|rest| rest.strip_suffix(suffix))
        .unwrap_or(text)
        .to_string()
}

pub(crate) fn show_text(text: &str, max_depth: usize) -> String {
    between(
        &show_inline(&Inline::Str(text.to_string().into_text()), max_depth),
        "Str ",
        "",
    )
}

fn show_attr(attr: &Attr, max_depth: usize) -> String {
    let code = Inline::code(attr.clone(), weavon_ast::Text::default());
    between(&show_inline(&code, max_depth), "Code ", " \"\"")
}

/// Shows a list of inlines.
pub(crate) fn show_inlines(inlines: &[Inline], max_depth: usize) -> String {
    let items: Vec<String> = inlines
        .iter()
        .map(|x| show_inline(x, max_depth).into_string())
        .collect();
    weavon_ast::join_text!("[", items.join(","), "]")
}

/// Shows a list of blocks.
pub(crate) fn show_blocks(blocks: &[Block], max_depth: usize) -> String {
    let items: Vec<String> = blocks
        .iter()
        .map(|x| show_block(x, max_depth).into_string())
        .collect();
    weavon_ast::join_text!("[", items.join(","), "]")
}

fn show_table(table: Table, max_depth: usize) -> String {
    (show_block(&Block::Table(Box::new(table)), max_depth)).into_string()
}

const TABLE_START: &str = "Table (\"\",[],[]) (Caption Nothing []) [] (";
const EMPTY_HEAD: &str = "TableHead (\"\",[],[]) []";
const EMPTY_FOOT: &str = "TableFoot (\"\",[],[]) []";

fn show_head(head: &TableHead, max_depth: usize) -> String {
    let table = Table {
        head: head.clone(),
        ..Table::default()
    };
    between(
        &show_table(table, max_depth),
        TABLE_START,
        &weavon_ast::join_text!(") [] (", EMPTY_FOOT, ")"),
    )
}

fn show_foot(foot: &TableFoot, max_depth: usize) -> String {
    let table = Table {
        foot: foot.clone(),
        ..Table::default()
    };
    between(
        &show_table(table, max_depth),
        &weavon_ast::join_text!(TABLE_START, "", EMPTY_HEAD, ") [] ("),
        ")",
    )
}

fn show_body(body: &TableBody, max_depth: usize) -> String {
    let table = Table {
        bodies: vec![body.clone()],
        ..Table::default()
    };
    between(
        &show_table(table, max_depth),
        &weavon_ast::join_text!(TABLE_START, "", EMPTY_HEAD, ") ["),
        &weavon_ast::join_text!("] (", EMPTY_FOOT, ")"),
    )
}

fn show_row(row: &Row, max_depth: usize) -> String {
    let head = TableHead {
        attr: Attr::default(),
        rows: vec![row.clone()],
    };
    between(
        &show_head(&head, max_depth),
        "TableHead (\"\",[],[]) [",
        "]",
    )
}

fn show_cell(cell: &Cell, max_depth: usize) -> String {
    let row = Row {
        attr: Attr::default(),
        cells: vec![cell.clone()],
    };
    between(&show_row(&row, max_depth), "Row (\"\",[],[]) [", "]")
}

fn show_citation(citation: &Citation, max_depth: usize) -> String {
    let cite = Inline::cite(vec![citation.clone()], Vec::new());
    between(&show_inline(&cite, max_depth), "Cite [", "] []")
}

fn show_caption(caption: &Caption, max_depth: usize) -> String {
    let figure = Block::figure(Attr::default(), caption.clone(), Vec::new());
    between(
        &show_block(&figure, max_depth),
        "Figure (\"\",[],[]) (",
        ") []",
    )
}

fn show_meta_value(value: &MetaValue, max_depth: usize, depth: usize) -> String {
    if depth > max_depth {
        return "...".to_string();
    }
    match value {
        MetaValue::MetaMap(map) => {
            let items: Vec<String> = map
                .iter()
                .map(|(key, item)| {
                    weavon_ast::join_text!(
                        "(",
                        show_text(key, max_depth),
                        ",",
                        show_meta_value(item, max_depth, depth + 1),
                        ")"
                    )
                })
                .collect();
            weavon_ast::join_text!("MetaMap (fromList [", items.join(","), "])")
        }
        MetaValue::MetaList(list) => {
            let items: Vec<String> = list
                .iter()
                .map(|item| show_meta_value(item, max_depth, depth + 1))
                .collect();
            weavon_ast::join_text!("MetaList [", items.join(","), "]")
        }
        MetaValue::MetaBool(true) => "MetaBool True".to_string(),
        MetaValue::MetaBool(false) => "MetaBool False".to_string(),
        MetaValue::MetaString(text) => {
            weavon_ast::join_text!("MetaString ", show_text(text, max_depth))
        }
        MetaValue::MetaInlines(inlines) => {
            weavon_ast::join_text!("MetaInlines ", show_inlines(inlines, max_depth))
        }
        MetaValue::MetaBlocks(blocks) => {
            weavon_ast::join_text!("MetaBlocks ", show_blocks(blocks, max_depth))
        }
    }
}

fn show_meta(meta: &Meta, max_depth: usize) -> String {
    let items: Vec<String> = meta
        .0
        .iter()
        .map(|(key, item)| {
            weavon_ast::join_text!(
                "(",
                show_text(key, max_depth),
                ",",
                show_meta_value(item, max_depth, 1),
                ")"
            )
        })
        .collect();
    format!("Meta {{unMeta = fromList [{}]}}", items.join(","))
}

fn show_pandoc(doc: &Pandoc, max_depth: usize) -> String {
    weavon_ast::join_text!(
        "Pandoc (",
        show_meta(&doc.meta, max_depth),
        ") ",
        show_blocks(&doc.blocks, max_depth)
    )
}

/// Shows a `Version` value as `a.b.c`.
pub(crate) fn show_version(parts: &[i64]) -> String {
    let parts: Vec<String> = parts.iter().map(i64::to_string).collect();
    parts.join(".")
}

pub(crate) trait Element: Sync {
    fn show(&self, max_depth: usize) -> String;
    fn json(&self) -> String;
}

macro_rules! elements {
    ($($element:ty: $show:expr, $json:expr;)*) => {$(
        impl Element for $element {
            fn show(&self, max_depth: usize) -> String {
                $show(self, max_depth)
            }

            fn json(&self) -> String {
                $json(self)
            }
        }
    )*};
}

elements! {
    Inline: |inline, depth| show_inline(inline, depth).into_string(), value_to_json;
    Block: |block, depth| show_block(block, depth).into_string(), value_to_json;
    Vec<Inline>: |items: &Vec<Inline>, depth| show_inlines(items, depth), value_to_json;
    Vec<Block>: |items: &Vec<Block>, depth| show_blocks(items, depth), value_to_json;
    Pandoc: show_pandoc, to_json;
    Attr: show_attr, value_to_json;
    Citation: show_citation, value_to_json;
    Cell: show_cell, value_to_json;
    Row: show_row, value_to_json;
    TableHead: show_head, value_to_json;
    TableFoot: show_foot, value_to_json;
    TableBody: show_body, value_to_json;
    Caption: show_caption, value_to_json;
}

pub(crate) fn list_element(list: List, items: &[Node]) -> Box<dyn Element> {
    match list {
        List::Inlines => Box::new(to_ast::<Inline>(items)),
        List::Blocks => Box::new(to_ast::<Block>(items)),
    }
}

pub(crate) fn element(node: &Node) -> Option<Box<dyn Element>> {
    Some(match node.kind() {
        kind if kind.is_block() => Box::new(Block::from(node)),
        kind if kind.is_inline() => Box::new(Inline::from(node)),
        Kind::Pandoc => Box::new(Pandoc::from(node)),
        Kind::Attr => Box::new(Attr::from(node)),
        Kind::Citation => Box::new(Citation::from(node)),
        Kind::Cell => Box::new(Cell::from(node)),
        Kind::Row => Box::new(Row::from(node)),
        Kind::TableHead => Box::new(TableHead::from(node)),
        Kind::TableFoot => Box::new(TableFoot::from(node)),
        Kind::TableBody => Box::new(TableBody::from(node)),
        Kind::Caption => Box::new(Caption::from(node)),
        _ => return None,
    })
}

/// Shows the value of an object. `ListAttributes` has no such text in
/// Pandoc, so its result is `None`.
pub(crate) fn show_node(node: &Node, max_depth: usize) -> Peek<Option<String>> {
    let levels = node.stats().height as usize;
    if let Some(element) = element(node) {
        return crate::bridge::on_enough_stack(levels, || element.show(max_depth)).map(Some);
    }
    if let Some(pairs) = node.pairs() {
        let attr = Attr::new("", Vec::new(), pairs.to_vec());
        let text = show_attr(&attr, max_depth);
        return Ok(Some(between(&text, "(\"\",[],", ")")));
    }
    Ok(node.parts().map(show_version))
}
