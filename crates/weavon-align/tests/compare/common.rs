use weavon_ast::{Alignment, Attr, Block, Caption, Cell, ColSpec, ColWidth, Inline, Pandoc};
use weavon_ast::{Row, Table, TableBody, TableHead};

pub(crate) fn words(text: &str) -> Vec<Inline> {
    let mut out = Vec::new();
    for word in text.split(' ') {
        if !out.is_empty() {
            out.push(Inline::Space);
        }
        if !word.is_empty() {
            out.push(Inline::Str(word.into()));
        }
    }
    out
}

pub(crate) fn p(text: &str) -> Block {
    Block::Para(words(text))
}

pub(crate) fn h(level: i64, text: &str) -> Block {
    Block::header(level, Attr::default(), words(text))
}

pub(crate) fn bullets(items: &[&str]) -> Block {
    Block::BulletList(items.iter().map(|item| vec![p(item)]).collect())
}

pub(crate) fn doc(blocks: Vec<Block>) -> Pandoc {
    Pandoc {
        meta: Default::default(),
        blocks,
    }
}

pub(crate) fn cell(text: &str) -> Cell {
    let (text, formula) = text.split_once(" ==").unwrap_or((text, ""));
    let mut cell = Cell::default();
    if !text.is_empty() {
        cell.content = vec![Block::Plain(words(text))];
    }
    if !formula.is_empty() {
        cell.attr = Attr::new("", vec![], vec![("formula".into(), formula.into())]);
    }
    cell
}

/// A table from rows with `|` between the cells. The first row is the head.
/// `10 ==A1+B1` is a cell with the value `10` and the formula `A1+B1`.
pub(crate) fn table(rows: &[&str]) -> Block {
    let mut rows = rows.iter().map(|row| Row {
        attr: Attr::default(),
        cells: row.split('|').map(|text| cell(text.trim())).collect(),
    });
    let head: Vec<Row> = rows.next().into_iter().collect();
    let columns = head.first().map_or(0, |row| row.cells.len());
    Block::Table(Box::new(Table {
        attr: Attr::default(),
        caption: Caption::default(),
        col_specs: vec![
            ColSpec {
                align: Alignment::AlignDefault,
                width: ColWidth::ColWidthDefault,
            };
            columns
        ]
        .into(),
        head: TableHead {
            attr: Attr::default(),
            rows: head,
        },
        bodies: vec![TableBody {
            body: rows.collect(),
            ..TableBody::default()
        }],
        foot: Default::default(),
    }))
}

/// A generator with a fixed sequence for each seed.
pub(crate) struct Rng(u64);

impl Rng {
    pub(crate) fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub(crate) fn below(&mut self, bound: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 20) % bound as u64) as usize
    }

    pub(crate) fn pick<'a, T: ?Sized>(&mut self, items: &[&'a T]) -> &'a T {
        items[self.below(items.len())]
    }
}
