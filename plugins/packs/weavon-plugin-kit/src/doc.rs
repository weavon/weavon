//! Pandoc JSON output, written one block at a time, and the inlines of
//! plain text.

use std::io::Write;

use weavon_ast::json::{ToJson, write_escaped_str};
use weavon_ast::{
    self as ast, API_VERSION, Attr, Block, Caption, ColSpec, Inline, Meta, MetaValue, Row, Table,
    TableBody, TableHead,
};
use weavon_plugin_sdk::Failure;

use crate::work::check_fuel;

/// A receiver of blocks, such as a list in memory or the output document.
pub trait Sink {
    /// Takes the next block.
    ///
    /// # Errors
    ///
    /// [`Failure::Output`] when the host refuses a write.
    fn push(&mut self, block: Block) -> Result<(), Failure>;
}

impl Sink for Vec<Block> {
    fn push(&mut self, block: Block) -> Result<(), Failure> {
        Vec::push(self, block);
        Ok(())
    }
}

fn encode<T: ToJson + ?Sized>(value: &T, json: &mut Vec<u8>) {
    value.encode(json);
}

const FLUSH_BYTES: usize = 64 << 10;
/// The JSON that the writer makes for a long text between two questions to the host.
const PART_BYTES: usize = 8 << 10;
/// The memory of a new cell above the length of its text. A usual cell fits, so it
/// does not copy its bytes to a larger memory.
const CELL_BYTES: usize = 96;

/// The inline between two other inlines, with the commas around it.
const SPACE: &str = r#",{"t":"Space"},"#;
const LINE_BREAK: &str = r#",{"t":"LineBreak"},"#;
const STR: &str = r#"{"t":"Str","c":"#;

/// The inlines of a table cell or of a definition, as Pandoc JSON. It uses less
/// fuel than a list of blocks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cell {
    json: String,
    /// The text after `json`. The writer makes its JSON in parts, because the JSON of
    /// a long text can need more memory and more fuel than the host has.
    rest: Option<Rest>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Rest {
    /// The words of texts. Each text has the inline before its first word.
    Words(Vec<(&'static str, String)>),
    /// The text of a code inline that `json` starts.
    Code(String),
}

/// The first word of `text`, and the text after it.
fn next_word(text: &str) -> Option<(&str, &str)> {
    let start = text.bytes().position(|byte| !is_space_byte(byte))?;
    let text = text.get(start..).unwrap_or_default();
    Some(text.split_at(find_space(text.as_bytes()).unwrap_or(text.len())))
}

/// Adds the words of `text` to `json`, with a space between two words and `mark` before
/// the first word when `has_inline` is set. It stops at a long `json` or a long word, and
/// gives the text that is left.
fn add_words<'t>(
    json: &mut String,
    mark: &mut &'static str,
    has_inline: &mut bool,
    mut text: &'t str,
) -> &'t str {
    while let Some((word, after)) = next_word(text) {
        if json.len().max(word.len()) > PART_BYTES {
            break;
        }
        if std::mem::replace(has_inline, true) {
            json.push_str(mark);
        }
        *mark = SPACE;
        json.push_str(STR);
        write_escaped_str(json, word);
        json.push('}');
        text = after;
    }
    text
}

impl Cell {
    /// The words of `text`.
    pub fn text(text: &str) -> Cell {
        Cell::lines([text])
    }

    /// The words of each line, with a line break between two lines. A line with
    /// no word is not in the cell.
    pub fn lines<'t>(lines: impl IntoIterator<Item = &'t str>) -> Cell {
        let mut cell = Cell::default();
        let json = &mut cell.json;
        let mut has_inline = false;
        for line in lines {
            if let Some(Rest::Words(rest)) = &mut cell.rest {
                rest.push((LINE_BREAK, line.to_owned()));
                continue;
            }
            if json.is_empty() && !line.is_empty() {
                json.reserve(line.len().min(PART_BYTES) + CELL_BYTES);
            }
            let mut mark = LINE_BREAK;
            let rest = add_words(json, &mut mark, &mut has_inline, line);
            if next_word(rest).is_some() {
                cell.rest = Some(Rest::Words(vec![(mark, rest.to_owned())]));
            }
        }
        cell
    }

    /// `text` as code.
    pub fn code(text: &str) -> Cell {
        let mut cell = Cell::default();
        if text.is_empty() {
            return cell;
        }
        let start = r#"{"t":"Code","c":[["",[],[]],"#;
        if text.len() > PART_BYTES {
            cell.json.push_str(start);
            cell.rest = Some(Rest::Code(text.to_owned()));
        } else {
            cell.json.reserve(text.len() + CELL_BYTES);
            cell.json.push_str(start);
            write_escaped_str(&mut cell.json, text);
            cell.json.push_str("]}");
        }
        cell
    }

    /// Tells whether the cell has no inline.
    pub fn is_empty(&self) -> bool {
        self.json.is_empty() && self.rest.is_none()
    }
}

/// An item of a nested list.
pub trait Item: Sized {
    /// The text of the item, and a text with emphasis after it. Each of them can be
    /// empty. The writer puts a space between two texts that are not empty.
    fn texts(&self) -> (Cell, Cell);
    /// The items in this item.
    fn children(&self) -> Vec<Self>;
}

/// The number of items that [`DocumentWriter`] writes in one step. To start the
/// encoder for each item uses too much fuel.
const GROUP: usize = 16;

/// The number of inlines that [`DocumentWriter`] writes in one step.
const INLINE_GROUP: usize = 1 << 10;

/// Tells whether the block has more items, rows, or inlines than one step writes.
fn is_large(block: &Block) -> bool {
    match block {
        Block::Para(inlines) | Block::Plain(inlines) => inlines.len() > INLINE_GROUP,
        Block::BulletList(items) => items.len() > GROUP,
        Block::OrderedList(list) => list.1.len() > GROUP,
        Block::Table(table) => {
            let rows = table.bodies.iter().map(|body| body.body.len());
            rows.sum::<usize>() > GROUP
        }
        _ => false,
    }
}

/// Writes a Pandoc JSON document. It gives the host each block when the block ends, and
/// the parts of a large block before the end.
pub struct DocumentWriter<'a> {
    out: &'a mut dyn Write,
    json: Vec<u8>,
    needs_comma: bool,
}

impl<'a> DocumentWriter<'a> {
    /// Writes the start of the document with its metadata.
    ///
    /// # Errors
    ///
    /// The errors of [`DocumentWriter::block`].
    pub fn start(out: &'a mut dyn Write, meta: &Meta) -> Result<Self, Failure> {
        Self::start_with(out, |doc| {
            encode(meta, &mut doc.json);
            Ok(())
        })
    }

    /// Writes the start of the document with the metadata `title`. A title with no
    /// word gives no metadata.
    ///
    /// # Errors
    ///
    /// The errors of [`DocumentWriter::block`].
    pub fn start_with_title(out: &'a mut dyn Write, title: &str) -> Result<Self, Failure> {
        let title = Cell::text(title);
        Self::start_with(out, |doc| {
            if title.is_empty() {
                doc.push("{}");
                return Ok(());
            }
            doc.inlines(r#"{"title":{"t":"MetaInlines","c":["#, &title, "]}}")
        })
    }

    fn start_with(
        out: &'a mut dyn Write,
        meta: impl FnOnce(&mut Self) -> Result<(), Failure>,
    ) -> Result<Self, Failure> {
        let [major, minor, patch, build] = API_VERSION;
        let start = format!("{{\"pandoc-api-version\":[{major},{minor},{patch},{build}],\"meta\":");
        let mut doc = DocumentWriter {
            out,
            json: start.into_bytes(),
            needs_comma: false,
        };
        meta(&mut doc)?;
        doc.push(r#","blocks":["#);
        doc.write()?;
        Ok(doc)
    }

    fn write(&mut self) -> Result<(), Failure> {
        check_fuel(0)?;
        let result = self.out.write_all(&self.json);
        self.json.clear();
        result.map_err(|_| Failure::Output)
    }

    /// Writes the next block.
    ///
    /// # Errors
    ///
    /// [`Failure::Output`] when the host refuses the write, and
    /// [`Failure::Limit`] when the host does not have the fuel for the next step.
    pub fn block(&mut self, block: &Block) -> Result<(), Failure> {
        self.separate();
        match block {
            Block::Div(div) if div.1.iter().any(is_large) => {
                self.push(r#"{"t":"Div","c":["#);
                self.encode(&div.0)?;
                self.push(",[");
                self.each(&div.1, |doc, block| {
                    doc.parts(block)?;
                    doc.flush_large()
                })?;
                self.push("]]}");
            }
            block => self.parts(block)?,
        }
        self.write()
    }

    /// Writes the parts of a long paragraph, list, or table one after the other. So
    /// the block does not end the fuel of the host in one step.
    fn parts(&mut self, block: &Block) -> Result<(), Failure> {
        if !is_large(block) {
            encode(block, &mut self.json);
            return Ok(());
        }
        match block {
            Block::Para(inlines) => {
                self.push(r#"{"t":"Para","c":"#);
                self.long_inlines(inlines)?;
                self.push("}");
            }
            Block::Plain(inlines) => {
                self.push(r#"{"t":"Plain","c":"#);
                self.long_inlines(inlines)?;
                self.push("}");
            }
            Block::BulletList(items) => {
                self.push(r#"{"t":"BulletList","c":"#);
                self.list(items, GROUP)?;
                self.push("}");
            }
            Block::OrderedList(list) => {
                self.push(r#"{"t":"OrderedList","c":["#);
                self.encode(&list.0)?;
                self.push(",");
                self.list(&list.1, GROUP)?;
                self.push("]}");
            }
            Block::Table(table) => {
                self.push(r#"{"t":"Table","c":["#);
                self.encode(&table.attr)?;
                self.push(",");
                self.encode(&table.caption)?;
                self.push(",");
                self.encode(&table.col_specs)?;
                self.push(",");
                self.encode(&table.head)?;
                self.push(",[");
                self.each(&table.bodies, |doc, body| {
                    doc.push("[");
                    doc.encode(&body.attr)?;
                    doc.push(&format!(",{},", body.row_head_columns));
                    doc.encode(&body.head)?;
                    doc.push(",");
                    doc.list(&body.body, GROUP)?;
                    doc.push("]");
                    Ok(())
                })?;
                self.push("],");
                self.encode(&table.foot)?;
                self.push("]}");
            }
            block => self.encode(block)?,
        }
        Ok(())
    }

    fn push(&mut self, json: &str) {
        self.json.extend_from_slice(json.as_bytes());
    }

    fn encode<T: ToJson + ?Sized>(&mut self, part: &T) -> Result<(), Failure> {
        encode(part, &mut self.json);
        self.flush_large()
    }

    fn flush_large(&mut self) -> Result<(), Failure> {
        if self.json.len() > FLUSH_BYTES {
            self.write()?;
        }
        check_fuel(0)
    }

    /// Writes `items` as a JSON list. The encoder writes each group of `size` items as
    /// a list, and a comma replaces the brackets between two groups.
    fn list<T>(&mut self, items: &[T], size: usize) -> Result<(), Failure>
    where
        [T]: ToJson,
    {
        let mut mark = b'[';
        for group in items.chunks(size) {
            let start = self.json.len();
            encode(group, &mut self.json);
            self.json.pop();
            self.json[start] = std::mem::replace(&mut mark, b',');
            self.flush_large()?;
        }
        self.push(if items.is_empty() { "[]" } else { "]" });
        Ok(())
    }

    fn each<T>(
        &mut self,
        parts: &[T],
        mut write: impl FnMut(&mut Self, &T) -> Result<(), Failure>,
    ) -> Result<(), Failure> {
        for (at, part) in parts.iter().enumerate() {
            if at > 0 {
                self.push(",");
            }
            write(self, part)?;
        }
        Ok(())
    }

    fn separate(&mut self) {
        if std::mem::replace(&mut self.needs_comma, true) {
            self.json.push(b',');
        }
    }

    fn cell(&mut self, cell: &Cell) -> Result<(), Failure> {
        self.push(&cell.json);
        match &cell.rest {
            None => Ok(()),
            Some(Rest::Code(text)) => {
                self.string(text)?;
                self.push("]}");
                Ok(())
            }
            Some(Rest::Words(texts)) => {
                let mut has_inline = !cell.json.is_empty();
                texts
                    .iter()
                    .try_for_each(|(mark, text)| self.words(mark, text, &mut has_inline))
            }
        }
    }

    fn words(
        &mut self,
        mut mark: &'static str,
        mut text: &str,
        has_inline: &mut bool,
    ) -> Result<(), Failure> {
        let mut json = String::with_capacity(PART_BYTES + CELL_BYTES);
        loop {
            text = add_words(&mut json, &mut mark, has_inline, text);
            self.push(&json);
            json.clear();
            self.flush_large()?;
            let Some((word, after)) = next_word(text) else {
                return Ok(());
            };
            if word.len() > PART_BYTES {
                if std::mem::replace(has_inline, true) {
                    self.push(mark);
                }
                mark = SPACE;
                self.push(STR);
                self.string(word)?;
                self.push("}");
                text = after;
            }
        }
    }

    /// Writes the inlines of a long paragraph in parts. The encoder uses much more
    /// fuel for a list of inlines than for a paragraph, so this writes the words.
    fn long_inlines(&mut self, inlines: &[Inline]) -> Result<(), Failure> {
        let mut json = String::new();
        let mut mark = "[";
        for group in inlines.chunks(INLINE_GROUP) {
            for inline in group {
                json.push_str(std::mem::replace(&mut mark, ","));
                match inline {
                    Inline::Str(word) => {
                        json.push_str(STR);
                        write_escaped_str(&mut json, word);
                        json.push('}');
                    }
                    Inline::Space => json.push_str(r#"{"t":"Space"}"#),
                    inline => {
                        self.push(&json);
                        json.clear();
                        encode(inline, &mut self.json);
                    }
                }
            }
            self.push(&json);
            json.clear();
            self.flush_large()?;
        }
        self.push("]");
        Ok(())
    }

    fn string(&mut self, mut text: &str) -> Result<(), Failure> {
        let mut json = String::new();
        // A later part continues the string, so it does not have the first quote.
        let mut start = 0;
        while text.len() > PART_BYTES {
            let is_end = |at: &usize| text.is_char_boundary(*at);
            let end = (0..=PART_BYTES).rev().find(is_end).unwrap_or_default();
            let (part, after) = text.split_at(end);
            write_escaped_str(&mut json, part);
            json.pop();
            self.push(json.get(start..).unwrap_or_default());
            self.flush_large()?;
            json.clear();
            start = 1;
            text = after;
        }
        write_escaped_str(&mut json, text);
        self.push(json.get(start..).unwrap_or_default());
        Ok(())
    }

    fn inlines(&mut self, start: &str, cell: &Cell, end: &str) -> Result<(), Failure> {
        self.push(start);
        self.cell(cell)?;
        self.push(end);
        Ok(())
    }

    fn row(&mut self, cells: &[Cell]) -> Result<(), Failure> {
        self.push(r#"[["",[],[]],["#);
        self.each(cells, |doc, cell| {
            if cell.is_empty() {
                doc.push(r#"[["",[],[]],{"t":"AlignDefault"},1,1,[]]"#);
                return Ok(());
            }
            let start = r#"[["",[],[]],{"t":"AlignDefault"},1,1,[{"t":"Plain","c":["#;
            doc.inlines(start, cell, "]}]]")
        })?;
        self.push("]]");
        Ok(())
    }

    /// Writes a paragraph with the words of `text`.
    ///
    /// # Errors
    ///
    /// The errors of [`DocumentWriter::block`].
    pub fn para(&mut self, text: &str) -> Result<(), Failure> {
        self.separate();
        self.inlines(r#"{"t":"Para","c":["#, &Cell::text(text), "]}")?;
        self.write()
    }

    /// Writes a heading with the words of `text`.
    ///
    /// # Errors
    ///
    /// The errors of [`DocumentWriter::block`].
    pub fn heading(&mut self, level: i64, text: &str) -> Result<(), Failure> {
        self.separate();
        let start = format!(r#"{{"t":"Header","c":[{level},["",[],[]],["#);
        self.inlines(&start, &Cell::text(text), "]]}")?;
        self.write()
    }

    /// Writes a nested list, one item after the other.
    ///
    /// # Errors
    ///
    /// The errors of [`DocumentWriter::block`].
    pub fn nested_list<T: Item>(&mut self, items: &[T]) -> Result<(), Failure> {
        self.separate();
        self.items(items)?;
        self.write()
    }

    fn items<T: Item>(&mut self, items: &[T]) -> Result<(), Failure> {
        self.push(r#"{"t":"BulletList","c":["#);
        self.each(items, |doc, item| {
            doc.flush_large()?;
            let (text, emphasis) = item.texts();
            doc.inlines(r#"[{"t":"Plain","c":["#, &text, "")?;
            if !text.is_empty() && !emphasis.is_empty() {
                doc.push(SPACE);
            }
            if !emphasis.is_empty() {
                doc.inlines(r#"{"t":"Emph","c":["#, &emphasis, "]}")?;
            }
            doc.push("]}");
            let children = item.children();
            if !children.is_empty() {
                doc.push(",");
                doc.items(&children)?;
            }
            doc.push("]");
            Ok(())
        })?;
        self.push("]}");
        Ok(())
    }

    /// Writes a table with the header row `head`, or no header row when `head` is
    /// empty. It gives the rows to the host in parts. Each row must have as many cells
    /// as `head`.
    ///
    /// # Errors
    ///
    /// The errors of [`DocumentWriter::block`].
    pub fn table(
        &mut self,
        head: &[Cell],
        rows: impl IntoIterator<Item = Vec<Cell>>,
    ) -> Result<(), Failure> {
        self.separate();
        let column = r#"[{"t":"AlignDefault"},{"t":"ColWidthDefault"}]"#;
        let columns = vec![column; head.len()].join(",");
        let start = format!(r#"{{"t":"Table","c":[["",[],[]],[null,[]],[{columns}],[["",[],[]],["#);
        self.json.extend_from_slice(start.as_bytes());
        if !head.is_empty() {
            self.row(head)?;
        }
        self.json.extend_from_slice(br#"]],[[["",[],[]],0,[],["#);
        for (at, row) in rows.into_iter().enumerate() {
            check_fuel(0)?;
            if at > 0 {
                self.json.push(b',');
            }
            self.row(&row)?;
            if self.json.len() > FLUSH_BYTES {
                self.write()?;
            }
        }
        self.push(r#"]]],[["",[],[]],[]]]}"#);
        self.write()
    }

    /// Writes a definition list with one definition for each term.
    ///
    /// # Errors
    ///
    /// The errors of [`DocumentWriter::block`].
    pub fn definitions<'t>(
        &mut self,
        entries: impl IntoIterator<Item = (&'t str, Cell)>,
    ) -> Result<(), Failure> {
        self.separate();
        self.push(r#"{"t":"DefinitionList","c":["#);
        for (at, (term, definition)) in entries.into_iter().enumerate() {
            check_fuel(0)?;
            if at > 0 {
                self.push(",");
            }
            self.push("[[");
            self.cell(&Cell::text(term))?;
            if definition.is_empty() {
                self.push("],[[]]]");
            } else {
                self.inlines(r#"],[[{"t":"Plain","c":["#, &definition, "]}]]]")?;
            }
        }
        self.push("]}");
        self.write()
    }

    /// Writes the end of the document.
    ///
    /// # Errors
    ///
    /// The errors of [`DocumentWriter::block`].
    pub fn finish(mut self) -> Result<(), Failure> {
        self.json.extend_from_slice(b"]}");
        self.write()
    }
}

impl Sink for DocumentWriter<'_> {
    fn push(&mut self, block: Block) -> Result<(), Failure> {
        self.block(&block)
    }
}

fn is_space_byte(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | 0x0C)
}

/// The position of the first white space in `text`. This reads a group of bytes in one
/// step, because the check of each byte uses much more fuel.
fn find_space(text: &[u8]) -> Option<usize> {
    const ONES: u64 = u64::MAX / 255;
    let (words, rest) = text.as_chunks();
    for (at, word) in words.iter().enumerate() {
        let bytes = u64::from_le_bytes(*word);
        // The lowest set bit marks the first control character or space. A higher bit
        // can be wrong.
        let low = bytes.wrapping_sub(ONES * 0x21) & !bytes & (ONES * 0x80);
        let first = low.trailing_zeros() as usize / 8;
        if let Some(found) = (first..8).find(|&at| is_space_byte(word[at])) {
            return Some(at * 8 + found);
        }
    }
    let found = rest.iter().position(|&byte| is_space_byte(byte))?;
    Some(text.len() - rest.len() + found)
}

/// Appends the words of `text` to `inlines`, with one `Space` for each run
/// of white space between words.
pub fn push_words(inlines: &mut Vec<Inline>, text: &str) {
    let mut rest = text;
    while !rest.is_empty() {
        let word_end = find_space(rest.as_bytes()).unwrap_or(rest.len());
        let (word, tail) = rest.split_at(word_end);
        if !word.is_empty() {
            match inlines.last_mut() {
                Some(Inline::Str(last)) => last.push_str(word),
                _ => inlines.push(Inline::Str(word.into())),
            }
        }
        let space_end = tail
            .bytes()
            .position(|byte| !is_space_byte(byte))
            .unwrap_or(tail.len());
        if space_end > 0 && !matches!(inlines.last(), None | Some(Inline::Space)) {
            inlines.push(Inline::Space);
        }
        rest = tail.get(space_end..).unwrap_or_default();
    }
}

/// The words of `text`, with no space at the end.
pub fn words(text: &str) -> Vec<Inline> {
    let mut inlines = Vec::new();
    push_words(&mut inlines, text);
    trim_end(&mut inlines);
    inlines
}

/// Removes the spaces and breaks at the end of `inlines`.
pub fn trim_end(inlines: &mut Vec<Inline>) {
    while matches!(
        inlines.last(),
        Some(Inline::Space | Inline::SoftBreak | Inline::LineBreak)
    ) {
        inlines.pop();
    }
}

/// The words of `text` as a metadata value, or `None` when `text` has no
/// word.
pub fn meta_text(text: &str) -> Option<MetaValue> {
    let inlines = words(text);
    (!inlines.is_empty()).then_some(MetaValue::MetaInlines(inlines))
}

/// A table with the header row `head`, or no header row when `head` is
/// empty. Short rows get empty cells, so each row has the same number of
/// cells.
pub fn table(head: Vec<Vec<Block>>, rows: Vec<Vec<Vec<Block>>>) -> Block {
    let columns = rows.iter().map(Vec::len).chain([head.len()]).max();
    let columns = columns.unwrap_or_default();
    let row = |cells: Vec<Vec<Block>>| {
        let mut cells: Vec<ast::Cell> = cells
            .into_iter()
            .map(|content| ast::Cell {
                content,
                ..ast::Cell::default()
            })
            .collect();
        cells.resize_with(columns, ast::Cell::default);
        Row {
            attr: Attr::default(),
            cells,
        }
    };
    let head_rows = if head.is_empty() {
        Vec::new()
    } else {
        vec![row(head)]
    };
    Block::Table(Box::new(Table {
        attr: Attr::default(),
        caption: Caption::default(),
        col_specs: vec![ColSpec::default(); columns],
        head: TableHead {
            attr: Attr::default(),
            rows: head_rows,
        },
        bodies: vec![TableBody {
            attr: Attr::default(),
            row_head_columns: 0,
            head: Vec::new(),
            body: rows.into_iter().map(row).collect(),
        }],
        ..Table::default()
    }))
}

/// One plain cell with the words of `text`.
pub fn text_cell(text: &str) -> Vec<Block> {
    let inlines = words(text);
    if inlines.is_empty() {
        Vec::new()
    } else {
        vec![Block::Plain(inlines)]
    }
}

#[cfg(test)]
mod tests {
    use weavon_ast::json::{from_json, to_json};
    use weavon_ast::{Attr, Block, Inline, ListAttributes, Meta, Pandoc};

    use super::{
        Cell, DocumentWriter, GROUP, INLINE_GROUP, Item, PART_BYTES, find_space, meta_text,
        push_words, table, text_cell, words,
    };

    #[test]
    fn first_white_space_is_at_each_position_of_a_text() {
        for space in [" ", "\t", "\n", "\r", "\u{C}"] {
            for other in ["a", "é", "\0", "\u{1F}", "!", "\u{80}"] {
                for len in 0..20 {
                    let word = other.repeat(len);
                    assert_eq!(find_space(word.as_bytes()), None);
                    let text = format!("{word}{space}b c");
                    assert_eq!(find_space(text.as_bytes()), Some(word.len()));
                }
            }
        }
    }

    #[test]
    fn white_space_becomes_one_space_between_words() {
        assert_eq!(
            words("  one \n\t two  "),
            [
                Inline::Str("one".into()),
                Inline::Space,
                Inline::Str("two".into())
            ]
        );
        let mut inlines = vec![Inline::Str("a".into())];
        push_words(&mut inlines, "b c");
        assert_eq!(inlines[0], Inline::Str("ab".into()));
    }

    const TEXTS: [&str; 6] = [
        "",
        " \t\r\n\u{C} ",
        "one",
        " two  words\u{C}\u{A0}é ",
        "a \"quote\", a back\\slash,\tand \u{1}",
        "\u{2028}<&>\u{7F}",
    ];

    fn written(write: impl FnOnce(&mut DocumentWriter<'_>)) -> String {
        let mut out = Vec::new();
        let mut doc = DocumentWriter::start(&mut out, &Meta::default()).unwrap();
        doc.block(&Block::HorizontalRule).unwrap();
        write(&mut doc);
        doc.finish().unwrap();
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn table_of_cells_has_the_bytes_of_a_table_of_blocks() {
        let code = |text: &str| match text {
            "" => Vec::new(),
            text => vec![Block::Plain(vec![Inline::code(
                Attr::default(),
                text.into(),
            )])],
        };
        for rows in [0, 1, 3] {
            let cells = |text| vec![Cell::text(text), Cell::code(text)];
            let blocks = |text| vec![text_cell(text), code(text)];
            let texts = || TEXTS.into_iter().take(rows * 2);
            let expected = table(blocks("A head"), texts().map(blocks).collect());
            let expected = written(|doc| doc.block(&expected).unwrap());
            let actual = written(|doc| doc.table(&cells("A head"), texts().map(cells)).unwrap());
            assert_eq!(actual, expected);
        }
    }

    #[test]
    fn block_in_parts_has_the_bytes_of_the_whole_block() {
        let paras = |text: &str| vec![Block::Para(words(text)), Block::HorizontalRule];
        let row = |text: &str| vec![paras(text), Vec::new()];
        for len in [0, 1, GROUP, GROUP + 1, 3 * GROUP] {
            let texts = || (0..len).map(|at| "a b ".repeat(at * at));
            let mut grid = table(row("A head"), texts().map(|text| row(&text)).collect());
            if let Block::Table(grid) = &mut grid {
                let body = &mut grid.bodies[0];
                body.row_head_columns = 1;
                body.head = grid.head.rows.clone();
                let mut second = body.clone();
                second.attr = Attr::new("b", vec!["c".into()], Vec::new());
                grid.bodies.push(second);
                grid.foot.rows = grid.head.rows.clone();
                grid.caption.long = paras("A caption");
            }
            let inlines = words(&"a b ".repeat(len * INLINE_GROUP / GROUP / 4));
            let long = [Block::Para(inlines.clone()), Block::Plain(inlines)];
            let items: Vec<_> = texts().map(|text| paras(&text)).collect();
            let list = Block::ordered_list(ListAttributes::default(), items.clone());
            let lists = vec![Block::BulletList(items), list, grid];
            let attr = Attr::new("id", Vec::new(), Vec::new());
            let division = Block::div(attr, [&lists[..], &paras("end")].concat());
            let nested = Block::div(Attr::default(), vec![division.clone()]);
            for block in lists.into_iter().chain(long).chain([division, nested]) {
                let blocks = vec![Block::HorizontalRule, block.clone()];
                let meta = Meta::default();
                let expected = to_json(&Pandoc { meta, blocks });
                assert_eq!(written(|doc| doc.block(&block).unwrap()), expected);
            }
        }
    }

    #[test]
    fn definitions_have_the_bytes_of_a_definition_list() {
        let block = |text| vec![Block::Plain(words(text))];
        let entries = [("A term", "one"), ("b", "two words")];
        let blocks = entries.map(|(term, text)| (words(term), vec![block(text)]));
        let expected = written(|doc| doc.block(&Block::DefinitionList(blocks.into())).unwrap());
        let cells = entries.map(|(term, text)| (term, Cell::text(text)));
        assert_eq!(written(|doc| doc.definitions(cells).unwrap()), expected);
    }

    #[test]
    fn lines_have_a_break_between_two_lines_with_words() {
        let line_break = r#"{"t":"Str","c":"a"},{"t":"LineBreak"},{"t":"Str","c":"b"}"#;
        assert_eq!(Cell::lines(["", "a ", " ", "b"]).json, line_break);
        assert!(Cell::lines(["", " "]).is_empty());
    }

    /// Texts that are longer than one part, with words and letters of each length.
    fn long_texts() -> [String; 5] {
        let word = "a\u{E9}\u{4E2D}\u{1F600}\"\\".repeat(PART_BYTES / 4);
        [
            "a  b\tc ".repeat(PART_BYTES),
            format!(" {word}  end"),
            format!("start {word}"),
            word.clone(),
            format!("{word} {word}\n"),
        ]
    }

    #[test]
    fn long_text_has_the_bytes_of_its_inlines() {
        for text in long_texts() {
            let mut meta = Meta::default();
            meta.0.insert("title".into(), meta_text(&text).unwrap());
            let code = Inline::code(Attr::default(), text.as_str().into());
            let mut lines = words("one");
            lines.push(Inline::LineBreak);
            lines.extend(words(text.trim()));
            lines.push(Inline::LineBreak);
            lines.extend(words("two words"));
            let cells = [words(&text), vec![code], lines].map(|cell| vec![Block::Plain(cell)]);
            let blocks = vec![
                Block::header(2, Attr::default(), words(&text)),
                Block::Para(words(&text)),
                table(cells.to_vec(), vec![cells.to_vec()]),
            ];
            let expected = to_json(&Pandoc { meta, blocks });
            let mut json = Vec::new();
            let mut doc = DocumentWriter::start_with_title(&mut json, &text).unwrap();
            doc.heading(2, &text).unwrap();
            doc.para(&text).unwrap();
            let row = || {
                vec![
                    Cell::text(&text),
                    Cell::code(&text),
                    Cell::lines(["one", &text, " ", "two words"]),
                ]
            };
            doc.table(&row(), [row()]).unwrap();
            doc.finish().unwrap();
            assert!(
                json == expected.as_bytes(),
                "a text of {} bytes",
                text.len()
            );
        }
    }

    #[test]
    fn nested_list_has_the_bytes_of_a_list_of_blocks() {
        #[derive(Clone)]
        struct Node(&'static str, &'static str, Vec<Node>);
        impl Item for Node {
            fn texts(&self) -> (Cell, Cell) {
                (Cell::text(self.0), Cell::text(self.1))
            }
            fn children(&self) -> Vec<Self> {
                self.2.clone()
            }
        }
        fn blocks(node: &Node) -> Vec<Block> {
            let mut text = words(node.0);
            let emphasis = words(node.1);
            if !text.is_empty() && !emphasis.is_empty() {
                text.push(Inline::Space);
            }
            if !emphasis.is_empty() {
                text.push(Inline::Emph(emphasis));
            }
            let mut item = vec![Block::Plain(text)];
            if !node.2.is_empty() {
                item.push(Block::BulletList(node.2.iter().map(blocks).collect()));
            }
            item
        }
        let leaves = vec![
            Node("a b", "some words", Vec::new()),
            Node("", "some words", Vec::new()),
            Node("a b", "", Vec::new()),
            Node("", "", Vec::new()),
        ];
        let nodes = [Node("a", "", leaves.clone()), Node("", "b", leaves)];
        let list = Block::BulletList(nodes.iter().map(blocks).collect());
        let expected = written(|doc| doc.block(&list).unwrap());
        let actual = written(|doc| doc.nested_list(&nodes).unwrap());
        assert_eq!(actual, expected);
        from_json(&actual).unwrap();
    }

    #[test]
    fn table_with_no_column_has_no_header_row() {
        let expected = written(|doc| doc.block(&table(Vec::new(), Vec::new())).unwrap());
        let actual = written(|doc| doc.table(&[], []).unwrap());
        assert_eq!(actual, expected);
        from_json(&actual).unwrap();
    }
}
