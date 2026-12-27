use std::collections::BTreeSet;

use weavon_ast::{Attr, Block, Inline, Meta, MetaValue, Target};
use weavon_plugin_kit::doc::{self, DocumentWriter, push_words, words};
pub(crate) use weavon_plugin_kit::doc::{code, concat, copy};
use weavon_plugin_kit::text::{can_look_up, skip_chars};
use weavon_plugin_kit::work::{
    Kept, abandon, append, can_find_name, check_fuel, for_each, push, release,
};
use weavon_plugin_sdk::{Failure, Output, fueled, has_room};

use crate::markdown::{Markdown, append_sentences};
use crate::{MAX_ITEMS, MAX_TEXT_BYTES, Rows};

pub(crate) type Cell = Vec<Block>;

pub(crate) struct Page<'a> {
    doc: DocumentWriter<'a>,
    markdown: Markdown,
    items_left: usize,
    text_left: usize,
    ids: Kept<BTreeSet<String>>,
}

pub(crate) fn meta(fields: &[(&str, &str)]) -> Kept<Meta> {
    let mut meta = Kept::new(Meta::default());
    for (name, value) in fields {
        if !skip_chars(value, char::is_whitespace).is_empty() {
            meta.insert(*name, MetaValue::MetaInlines(words(value)));
        }
    }
    meta
}

pub(crate) fn cell(inlines: Vec<Inline>) -> Cell {
    if inlines.is_empty() {
        Vec::new()
    } else {
        vec![Block::Plain(inlines)]
    }
}

pub(crate) fn code_cell(text: &str) -> Cell {
    if text.is_empty() {
        Vec::new()
    } else {
        cell(vec![code(text)])
    }
}

pub(crate) fn text_cell(text: &str) -> Cell {
    cell(words(text))
}

pub(crate) fn flag_cell(flag: bool) -> Cell {
    text_cell(if flag { "yes" } else { "" })
}

pub(crate) fn join(items: impl IntoIterator<Item = Vec<Inline>>, separator: &str) -> Vec<Inline> {
    let mut joined = Vec::new();
    for (index, item) in fueled(items).enumerate() {
        if index > 0 {
            push_words(&mut joined, separator);
        }
        extend(&mut joined, item);
    }
    joined
}

/// Adds `more` to `inlines`.
pub(crate) fn extend(inlines: &mut Vec<Inline>, more: Vec<Inline>) {
    // A failure stops the run, so no caller has to know it.
    let _ = append(inlines, more);
}

pub(crate) fn push_fact(inlines: &mut Vec<Inline>, name: &str, value: &str) {
    const INLINES: usize = 4;
    if !has_room(inlines.try_reserve(INLINES)) {
        return;
    }
    if !inlines.is_empty() {
        inlines.push(Inline::Space);
    }
    push_words(inlines, name);
    if !value.is_empty() {
        inlines.extend([Inline::Space, code(value)]);
    }
    push_words(inlines, ".");
}

pub(crate) fn extend_facts(facts: &mut Vec<Inline>, more: Vec<Inline>) {
    if !facts.is_empty() && !more.is_empty() {
        // `extend` fails after a failure here.
        let _ = push(facts, Inline::Space);
    }
    extend(facts, more);
}

pub(crate) fn anchor(kind: &str, name: &str) -> String {
    let mut id = String::new();
    let len = kind.len() + name.len() + 1;
    if !can_look_up(name) || !has_room(id.try_reserve_exact(len)) {
        return id;
    }
    id.push_str(kind);
    id.push('-');
    id.extend(name.chars().map(|c| {
        if c.is_alphanumeric() || matches!(c, '-' | '_' | '.') {
            c
        } else {
            '-'
        }
    }));
    id
}

pub(crate) fn link(name: &str, id: &str) -> Inline {
    let target = Target::new(concat(&["#", id]), "");
    Inline::link(Attr::default(), vec![code(name)], target)
}

pub(crate) fn web_link(label: &str, address: &str) -> Vec<Inline> {
    if address.is_empty() {
        return words(label);
    }
    let label = if label.is_empty() { address } else { label };
    let target = Target::new(copy(address), "");
    vec![Inline::link(Attr::default(), words(label), target)]
}

fn lower_headings(blocks: &mut [Block], level: i64) {
    for block in blocks {
        match block {
            Block::Header(header) => header.0 = (header.0 + level).min(6),
            Block::BlockQuote(inner) => lower_headings(inner, level),
            _ => {}
        }
    }
}

impl<'a> Page<'a> {
    pub(crate) fn start(output: &'a mut Output, meta: Kept<Meta>) -> Result<Self, Failure> {
        Ok(Page {
            doc: DocumentWriter::start(output, meta)?,
            markdown: Markdown::default(),
            items_left: MAX_ITEMS,
            text_left: MAX_TEXT_BYTES,
            ids: Kept::default(),
        })
    }

    pub(crate) fn finish(self) -> Result<(), Failure> {
        self.doc.finish()
    }

    pub(crate) fn take_item(&mut self) -> Result<(), Failure> {
        self.items_left = self.items_left.checked_sub(1).ok_or(Failure::Limit)?;
        Ok(())
    }

    fn take_text(&mut self, text: &str) -> Result<(), Failure> {
        let left = self.text_left.checked_sub(text.len());
        self.text_left = left.ok_or(Failure::Limit)?;
        Ok(())
    }

    pub(crate) fn push(&mut self, block: Block) -> Result<(), Failure> {
        let block = Kept::new(block);
        self.take_item()?;
        self.doc.block(Kept::into_inner(block))
    }

    pub(crate) fn heading(
        &mut self,
        level: i64,
        id: &str,
        text: Vec<Inline>,
    ) -> Result<(), Failure> {
        if !can_find_name(id.len()) {
            abandon(text);
            return Err(Failure::Limit);
        }
        let is_new = !id.is_empty() && self.ids.insert(copy(id));
        let id = if is_new { copy(id) } else { String::new() };
        let attr = Attr::new(id, Vec::new(), Vec::new());
        self.push(Block::header(level, attr, text))
    }

    pub(crate) fn section(&mut self, level: i64, text: &str) -> Result<(), Failure> {
        self.heading(level, "", words(text))
    }

    pub(crate) fn para(&mut self, inlines: Vec<Inline>) -> Result<(), Failure> {
        if inlines.is_empty() {
            return Ok(());
        }
        self.push(Block::Para(inlines))
    }

    pub(crate) fn code_block(&mut self, language: &str, text: &str) -> Result<(), Failure> {
        self.take_text(text)?;
        let attr = Attr::new("", vec![language.into()], Vec::new());
        self.push(Block::code_block(attr, copy(text).into()))
    }

    pub(crate) fn describe(&mut self, text: &str, level: i64) -> Result<(), Failure> {
        self.take_text(text)?;
        let mut blocks = self.markdown.blocks(text)?;
        lower_headings(&mut blocks, level);
        for_each(blocks, |block| self.push(block))
    }

    pub(crate) fn description(&mut self, text: &str, facts: Vec<Inline>) -> Result<Cell, Failure> {
        let facts = Kept::new(facts);
        check_fuel(0)?;
        self.take_text(text)?;
        let mut blocks = self.markdown.blocks(text)?;
        for block in &mut blocks {
            if let Block::Header(header) = block {
                *block = Block::Para(vec![Inline::Strong(std::mem::take(&mut header.2))]);
            }
        }
        append_sentences(&mut blocks, Kept::into_inner(facts));
        if let [Block::Para(inlines)] = blocks.as_mut_slice() {
            blocks = vec![Block::Plain(std::mem::take(inlines))];
        }
        Ok(blocks)
    }

    pub(crate) fn inline_description(&mut self, text: &str) -> Result<Vec<Inline>, Failure> {
        const UNITS_PER_RELEASED_BYTE: u64 = 150;
        let mut blocks = Kept::new(self.description(text, Vec::new())?);
        let inlines = match blocks.as_mut_slice() {
            [Block::Plain(inlines)] => std::mem::take(inlines),
            _ => words(text),
        };
        release(blocks, text.len() as u64 * UNITS_PER_RELEASED_BYTE);
        Ok(inlines)
    }

    pub(crate) fn facts(&mut self, facts: Vec<(&str, Vec<Inline>)>) -> Result<(), Failure> {
        let entries: Vec<_> = facts
            .into_iter()
            .filter(|(_, value)| !value.is_empty())
            .map(|(name, value)| (words(name), vec![vec![Block::Plain(value)]]))
            .collect();
        if entries.is_empty() {
            return Ok(());
        }
        self.push(Block::DefinitionList(entries))
    }

    pub(crate) fn table<const N: usize>(
        &mut self,
        head: [&str; N],
        rows: Rows<N>,
    ) -> Result<(), Failure> {
        if rows.is_empty() {
            return Ok(());
        }
        let mut is_used = [false; N];
        for row in fueled(rows.iter()) {
            self.take_item()?;
            for (used, cell) in is_used.iter_mut().zip(row) {
                *used |= !cell.is_empty();
            }
        }
        if let Some(first) = is_used.first_mut() {
            *first = true;
        }
        let keep = |cells: [Cell; N]| -> Vec<Cell> {
            let cells = cells.into_iter().zip(is_used);
            cells
                .filter_map(|(cell, used)| used.then_some(cell))
                .collect()
        };
        let head = keep(head.map(text_cell));
        let mut rows = Kept::new(Kept::into_inner(rows).into_iter());
        let rows = fueled(rows.by_ref()).map(keep).collect();
        self.doc.block(doc::table(head, rows))
    }
}
