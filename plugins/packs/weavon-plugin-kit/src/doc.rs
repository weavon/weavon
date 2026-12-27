//! Pandoc JSON output, written one block at a time, and the inlines of
//! plain text.

mod cell;
mod text;
mod units;

use std::io::{self, Write};

use weavon_ast::json::{ToJson, to_json, write_escaped_str, write_json};
use weavon_ast::{
    self as ast, Attr, Block, Caption, ColSpec, Meta, PANDOC_API_VERSION, Pandoc, Row, Table,
    TableBody, TableHead,
};
use weavon_plugin_sdk::{Failure, proceed};

use crate::text::next_word;
use crate::work::{Kept, abandon, can_hold, check_fuel, for_each, push, release};
pub use cell::Cell;
use cell::{CELL_BYTES, Rest, SPACE, STR, add_words};
pub(crate) use text::find_space;
use text::split_part;
pub use text::{
    code, concat, copy, join, meta_text, parts, push_long_text, push_word, push_words, trim_end,
    words,
};
use units::Size;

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
        push(self, block)
    }
}

/// Adds the list of `blocks` to `json`, and releases them. A large list goes to `out` in
/// parts, after `json`.
///
/// # Errors
///
/// [`Failure::Output`] when the host refuses the write, and [`Failure::Limit`] when the
/// host does not have the fuel.
pub fn push_blocks(
    blocks: Vec<Block>,
    json: &mut Vec<u8>,
    out: &mut dyn Write,
) -> Result<(), Failure> {
    let blocks = Kept::new(blocks);
    let mut all = Size::default();
    for block in &*blocks {
        let size = units::of_block(block)?;
        all.units += size.units;
        all.depth = all.depth.max(size.depth);
    }
    check_fuel(all.units)?;
    if all.units < LARGE_UNITS {
        encode(&*blocks, json);
        release_all(blocks, all);
        return Ok(());
    }
    json.push(b'[');
    write_large(blocks, all, json, out)?;
    json.push(b']');
    Ok(())
}

/// Adds `block` to `json`, and releases it. A large block goes to `out` in parts, after
/// `json`.
///
/// # Errors
///
/// The errors of [`push_blocks`].
pub fn push_block(block: Block, json: &mut Vec<u8>, out: &mut dyn Write) -> Result<(), Failure> {
    let block = Kept::new(block);
    let size = units::of_block(&block)?;
    if size.units < LARGE_UNITS {
        encode(&*block, json);
        release_all(block, size);
        return Ok(());
    }
    let blocks = Kept::new(vec![Kept::into_inner(block)]);
    write_large(blocks, size, json, out)
}

/// Gives `json` and then `blocks`, which have the size `size`, to `out` in parts. This empties
/// `json`.
fn write_large(
    blocks: Kept<Vec<Block>>,
    size: Size,
    json: &mut Vec<u8>,
    out: &mut dyn Write,
) -> Result<(), Failure> {
    let mut document = Kept::new(Pandoc::default());
    let start = to_json(&document).len() - END.len();
    document.blocks = Kept::into_inner(blocks);
    write_part(&document, start, END.len(), json, out)?;
    release_all(document, size);
    Ok(())
}

/// Gives `json` and then `document` to `out` in parts, without the first `start` bytes and the
/// last `end` bytes of the document. This empties `json`.
fn write_part(
    document: &Pandoc,
    start: usize,
    end: usize,
    json: &mut Vec<u8>,
    out: &mut dyn Write,
) -> Result<(), Failure> {
    let mut part = Part {
        out,
        start,
        end,
        held: std::mem::take(json),
    };
    let result = write_json(document, &mut part);
    *json = part.held;
    json.clear();
    result.map_err(|_| Failure::Output)
}

/// Releases `value`, which has the size `size`. The release of one level can use two calls,
/// and the host has a limit of 256 calls. So the memory of a very deep value stays in use.
fn release_all<T>(value: Kept<T>, size: Size) {
    const MAX_DEPTH: usize = 64;
    if size.depth <= MAX_DEPTH {
        release(value, size.units);
    }
}

fn encode<T: ToJson + ?Sized>(value: &T, json: &mut Vec<u8>) {
    value.encode(json);
}

const FLUSH_BYTES: usize = 64 << 10;
/// The bytes of a long text that a step reads between two questions to the host.
const PART_BYTES: usize = 1 << 10;
/// The fuel of a block that is large. The encoder gives it to the host in parts.
const LARGE_UNITS: u64 = 1_000_000;

/// An item of a nested list.
pub trait Item: Sized {
    /// The text of the item, and a text with emphasis after it. Each of them can be
    /// empty. The writer puts a space between two texts that are not empty.
    fn texts(&self) -> (Cell, Cell);
    /// The items in this item.
    fn children(&self) -> Vec<Self>;
}

/// Gives a part of the JSON of a document to `out`, without its start and its end.
struct Part<'a> {
    out: &'a mut dyn Write,
    /// The number of bytes of the start that are not here yet.
    start: usize,
    /// The number of bytes of the end.
    end: usize,
    /// The bytes that can be the end of the document.
    held: Vec<u8>,
}

/// The end of a Pandoc JSON document, after its last block.
const END: &str = "]}";
/// The JSON between the metadata and the first block.
const BLOCKS: &str = r#","blocks":["#;

impl Write for Part<'_> {
    fn write(&mut self, json: &[u8]) -> io::Result<usize> {
        let (start, part) = json.split_at(self.start.min(json.len()));
        self.start -= start.len();
        self.held.extend_from_slice(part);
        let len = self.held.len().saturating_sub(self.end);
        self.out
            .write_all(self.held.get(..len).unwrap_or_default())?;
        self.held.drain(..len);
        Ok(json.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Writes a Pandoc JSON document. It gives the host each block when the block ends, and
/// the parts of a large block before the end.
pub struct DocumentWriter<'a> {
    out: &'a mut dyn Write,
    json: Vec<u8>,
    needs_comma: bool,
    /// The JSON at the end of each block that is open.
    ends: Vec<&'static str>,
}

/// The metadata with its keys in alphabetical order, so that the output does
/// not depend on the order in which a reader finds the fields.
pub fn sorted_meta(meta: &Meta) -> Meta {
    let mut meta = meta.clone();
    meta.0.sort_keys();
    meta
}

impl<'a> DocumentWriter<'a> {
    /// Writes the start of the document with its metadata.
    ///
    /// # Errors
    ///
    /// The errors of [`DocumentWriter::block`].
    pub fn start(out: &'a mut dyn Write, mut meta: Kept<Meta>) -> Result<Self, Failure> {
        let size = units::of_meta(&meta)?;
        meta.0.sort_keys();
        Self::start_with(out, |doc| {
            if size.units < LARGE_UNITS {
                encode(&*meta, &mut doc.json);
                release_all(meta, size);
                return Ok(());
            }
            let start = doc.json.len();
            doc.write()?;
            let mut document = Kept::new(Pandoc::default());
            document.meta = Kept::into_inner(meta);
            let end = BLOCKS.len() + END.len();
            write_part(&document, start, end, &mut doc.json, doc.out)?;
            release_all(document, size);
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
        let mut json = b"{\"pandoc-api-version\":".to_vec();
        encode(PANDOC_API_VERSION, &mut json);
        json.extend_from_slice(b",\"meta\":");
        let mut doc = DocumentWriter {
            out,
            json,
            needs_comma: false,
            ends: Vec::new(),
        };
        meta(&mut doc)?;
        doc.push(BLOCKS);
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
    pub fn block(&mut self, block: Block) -> Result<(), Failure> {
        self.separate();
        push_block(block, &mut self.json, self.out)?;
        self.write()
    }

    /// Writes each of `blocks`.
    ///
    /// # Errors
    ///
    /// The errors of [`DocumentWriter::block`].
    pub fn blocks(&mut self, blocks: impl IntoIterator<Item = Block>) -> Result<(), Failure> {
        for_each(blocks, |block| self.block(block))
    }

    /// Writes the start of a block quote. The next blocks are in it, until
    /// [`DocumentWriter::close`].
    ///
    /// # Errors
    ///
    /// The errors of [`DocumentWriter::block`].
    pub fn open_quote(&mut self) -> Result<(), Failure> {
        self.separate();
        self.push(r#"{"t":"BlockQuote","c":["#);
        self.open("]}")
    }

    /// Writes the start of a division with `attr`, which is short. The next blocks are in
    /// it, until [`DocumentWriter::close`].
    ///
    /// # Errors
    ///
    /// The errors of [`DocumentWriter::block`].
    pub fn open_div(&mut self, attr: &Attr) -> Result<(), Failure> {
        self.separate();
        self.push(r#"{"t":"Div","c":["#);
        encode(attr, &mut self.json);
        self.push(",[");
        self.open("]]}")
    }

    fn open(&mut self, end: &'static str) -> Result<(), Failure> {
        self.needs_comma = false;
        self.ends.push(end);
        self.write()
    }

    /// Writes the end of the last block that is open, if there is one.
    ///
    /// # Errors
    ///
    /// The errors of [`DocumentWriter::block`].
    pub fn close(&mut self) -> Result<(), Failure> {
        let Some(end) = self.ends.pop() else {
            return Ok(());
        };
        self.push(end);
        self.needs_comma = true;
        self.write()
    }

    fn push(&mut self, json: &str) {
        self.json.extend_from_slice(json.as_bytes());
    }

    fn flush_large(&mut self) -> Result<(), Failure> {
        if self.json.len() > FLUSH_BYTES {
            self.write()?;
        }
        check_fuel(0)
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
            if self.json.len() > FLUSH_BYTES {
                self.write()?;
            }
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
                let mut texts = texts.iter();
                texts.try_for_each(|(mark, text)| self.words(mark, text, &mut has_inline))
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

    fn string(&mut self, mut text: &str) -> Result<(), Failure> {
        let mut json = String::new();
        self.push("\"");
        while !text.is_empty() {
            let (part, after) = split_part(text);
            json.clear();
            write_escaped_str(&mut json, part);
            let without_quotes = json.get(1..json.len() - 1);
            self.push(without_quotes.unwrap_or_default());
            self.flush_large()?;
            text = after;
        }
        self.push("\"");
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
        for_each(rows.into_iter().enumerate(), |(at, row)| {
            self.flush_large()?;
            if at > 0 {
                self.json.push(b',');
            }
            self.row(&row)
        })?;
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
        for_each(
            entries.into_iter().enumerate(),
            |(at, (term, definition))| {
                self.flush_large()?;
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
                Ok(())
            },
        )?;
        self.push("]}");
        self.write()
    }

    /// Writes the end of each block that is open, and the end of the document.
    ///
    /// # Errors
    ///
    /// The errors of [`DocumentWriter::block`].
    pub fn finish(mut self) -> Result<(), Failure> {
        while !self.ends.is_empty() {
            self.close()?;
        }
        self.push(END);
        self.write()
    }
}

impl Sink for DocumentWriter<'_> {
    fn push(&mut self, block: Block) -> Result<(), Failure> {
        self.block(block)
    }
}

/// A table with the header row `head`, or no header row when `head` is
/// empty. Short rows get empty cells, so each row has the same number of
/// cells. Without the fuel or the memory for the cells, this ends the run as [`proceed`]
/// does.
pub fn table(head: Vec<Vec<Block>>, rows: Vec<Vec<Vec<Block>>>) -> Block {
    const UNITS_PER_ROW: u64 = 600;
    const UNITS_PER_CELL: u64 = 100;
    let columns = rows.iter().map(Vec::len).chain([head.len()]).max();
    let columns = columns.unwrap_or_default();
    let row_count = rows.len() + 1;
    let cells = columns.saturating_mul(row_count);
    let row_bytes = row_count * size_of::<Row>();
    let has_memory = can_hold(cells.saturating_mul(size_of::<ast::Cell>()) + row_bytes);
    let units = row_count as u64 * UNITS_PER_ROW + cells as u64 * UNITS_PER_CELL;
    if !has_memory || !proceed(units) {
        abandon((head, rows));
        return Block::HorizontalRule;
    }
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
        Cell, DocumentWriter, Item, Kept, PART_BYTES, meta_text, push_blocks, table, text_cell,
        words,
    };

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
        let mut doc = DocumentWriter::start(&mut out, Kept::default()).unwrap();
        doc.block(Block::HorizontalRule).unwrap();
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
            let expected = written(|doc| doc.block(expected).unwrap());
            let actual = written(|doc| doc.table(&cells("A head"), texts().map(cells)).unwrap());
            assert_eq!(actual, expected);
        }
    }

    #[test]
    fn metadata_keys_are_sorted_in_small_and_streamed_documents() {
        for len in [1, 200_000] {
            let title = meta_text(&"x".repeat(len)).unwrap();
            let author = meta_text("A").unwrap();
            let mut meta = Meta::default();
            meta.insert("title", title.clone());
            meta.insert("author", author.clone());
            let mut expected = Pandoc::default();
            expected.meta.insert("author", author);
            expected.meta.insert("title", title);
            let mut json = Vec::new();
            DocumentWriter::start(&mut json, Kept::new(meta))
                .unwrap()
                .finish()
                .unwrap();
            assert!(json == to_json(&expected).as_bytes(), "title length {len}");
        }
    }

    #[test]
    fn block_of_each_size_has_the_bytes_of_the_document() {
        let paras = |text: &str| vec![Block::Para(words(text)), Block::HorizontalRule];
        let row = |text: &str| vec![paras(text), Vec::new()];
        for len in [0, 1, 40] {
            let texts = || (0..len).map(|at| "a \"b ".repeat(at * at));
            let mut grid = table(row("A head"), texts().map(|text| row(&text)).collect());
            if let Block::Table(grid) = &mut grid {
                let mut second = grid.bodies[0].clone();
                second.attr = Attr::new("b", vec!["c".into()], Vec::new());
                grid.bodies.push(second);
                grid.caption.long = paras("A caption");
            }
            let text = "a \u{E9}\\ ".repeat(len * PART_BYTES);
            let mut inlines = words(&text);
            inlines.push(Inline::Str(text.into()));
            let bold = Block::Para(vec![Inline::Strong(vec![Inline::Emph(inlines.clone())])]);
            let items: Vec<_> = texts().map(|text| paras(&text)).collect();
            let list = Block::ordered_list(ListAttributes::default(), items.clone());
            let all = vec![
                Block::Para(inlines),
                bold,
                Block::BulletList(items),
                list,
                grid,
            ];
            let division = Block::div(Attr::new("id", Vec::new(), Vec::new()), all.clone());
            for block in all.into_iter().chain([division]) {
                let mut part = Vec::new();
                let mut json = b"a part before ".to_vec();
                push_blocks(vec![block.clone()], &mut json, &mut part).unwrap();
                part.append(&mut json);
                let blocks = vec![Block::HorizontalRule, block.clone(), Block::HorizontalRule];
                let meta = Meta::default();
                let expected = to_json(&Pandoc { meta, blocks });
                let part = String::from_utf8(part).unwrap();
                let part = part.strip_prefix("a part before [").unwrap();
                let part = part.strip_suffix(']').unwrap();
                assert!(expected.contains(&format!(",{part},")), "a list of blocks");
                let actual = written(|doc| {
                    doc.blocks(vec![block, Block::HorizontalRule]).unwrap();
                });
                assert!(actual == expected, "a block of {} bytes", expected.len());
            }
        }
    }

    #[test]
    fn open_blocks_have_the_bytes_of_their_blocks() {
        let para = || Block::Para(words("a word"));
        let attr = Attr::new("id", vec!["class".into()], Vec::new());
        let empty = Block::div(Attr::default(), Vec::new());
        let division = Block::div(
            attr.clone(),
            vec![empty, para(), Block::BlockQuote(vec![para()])],
        );
        let expected = written(|doc| doc.blocks([division, para()]).unwrap());
        let actual = written(|doc| {
            doc.open_div(&attr).unwrap();
            doc.open_div(&Attr::default()).unwrap();
            doc.close().unwrap();
            doc.block(para()).unwrap();
            doc.open_quote().unwrap();
            doc.block(para()).unwrap();
            doc.close().unwrap();
            doc.close().unwrap();
            doc.close().unwrap();
            doc.block(para()).unwrap();
        });
        assert_eq!(actual, expected);
        let unclosed = written(|doc| {
            doc.open_quote().unwrap();
            doc.block(para()).unwrap();
        });
        let closed = written(|doc| doc.block(Block::BlockQuote(vec![para()])).unwrap());
        assert_eq!(unclosed, closed);
    }

    #[test]
    fn definitions_have_the_bytes_of_a_definition_list() {
        let block = |text| vec![Block::Plain(words(text))];
        let entries = [("A term", "one"), ("b", "two words")];
        let blocks = entries.map(|(term, text)| (words(term), vec![block(text)]));
        let expected = written(|doc| doc.block(Block::DefinitionList(blocks.into())).unwrap());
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
        let expected = written(|doc| doc.block(list).unwrap());
        let actual = written(|doc| doc.nested_list(&nodes).unwrap());
        assert_eq!(actual, expected);
        from_json(&actual).unwrap();
    }

    #[test]
    fn table_with_no_column_has_no_header_row() {
        let expected = written(|doc| doc.block(table(Vec::new(), Vec::new())).unwrap());
        let actual = written(|doc| doc.table(&[], []).unwrap());
        assert_eq!(actual, expected);
        from_json(&actual).unwrap();
    }
}
