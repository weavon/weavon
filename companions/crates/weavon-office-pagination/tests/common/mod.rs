//! Short documents for the tests. A page has ten lines of ten points.

#![allow(dead_code, reason = "each test file uses a part of these helpers")]
#![allow(clippy::unwrap_used, reason = "a helper of a test can panic")]

use weavon_office_pagination::{
    Block, Compat, Document, KeepRules, Line, LineKind, Page, PageSetup, Paragraph,
    ParagraphSpacing, Row, Section, SectionStart, Space, Table, paginate,
};

pub(crate) const LINE: f64 = 10.0;
pub(crate) const OLD: Compat = Compat::new(Some(14), false);
pub(crate) const NEW: Compat = Compat::new(Some(15), false);

pub(crate) fn section(start: SectionStart) -> Section {
    Section {
        start,
        page: PageSetup {
            width: 200.0,
            height: 100.0,
            ..PageSetup::default()
        },
        first_number: None,
    }
}

pub(crate) fn spacing(before: f64, after: f64) -> ParagraphSpacing {
    ParagraphSpacing {
        before: Space::Points(before),
        after: Space::Points(after),
        ..ParagraphSpacing::default()
    }
}

pub(crate) fn text(lines: usize) -> Paragraph {
    Paragraph {
        lines: vec![Line::new(LINE); lines],
        ..Paragraph::default()
    }
}

/// A paragraph with one line of each of these kinds.
pub(crate) fn kinds(kinds: &[LineKind]) -> Paragraph {
    let line = |kind: &LineKind| Line {
        kind: *kind,
        ..Line::new(LINE)
    };
    Paragraph {
        lines: kinds.iter().map(line).collect(),
        ..Paragraph::default()
    }
}

pub(crate) fn spaced(before: f64, after: f64, lines: usize) -> Paragraph {
    Paragraph {
        spacing: spacing(before, after),
        ..text(lines)
    }
}

pub(crate) fn with(mut paragraph: Paragraph, change: impl FnOnce(&mut KeepRules)) -> Paragraph {
    change(&mut paragraph.keep);
    paragraph
}

pub(crate) fn kept(lines: usize) -> Paragraph {
    with(text(lines), |keep| keep.next = true)
}

/// `count` paragraphs of one line.
pub(crate) fn filler(count: usize) -> Vec<Block> {
    vec![Block::Paragraph(text(1)); count]
}

pub(crate) fn rows(heights: &[f64]) -> Table {
    let row = |height: &f64| Row {
        height: *height,
        ..Row::default()
    };
    Table {
        rows: heights.iter().map(row).collect(),
        header_rows: 0,
    }
}

pub(crate) fn document(compat: Compat, blocks: Vec<Block>) -> Document {
    Document {
        compat,
        section: section(SectionStart::NextPage),
        note_separator: 0.0,
        blocks,
        max_pages: 1_000,
    }
}

pub(crate) fn pages(compat: Compat, blocks: Vec<Block>) -> Vec<Page> {
    paginate(&document(compat, blocks)).unwrap()
}

/// The fragments of each page as the block, the first line and the line after
/// the last one.
pub(crate) fn layout(pages: &[Page]) -> Vec<Vec<(usize, usize, usize)>> {
    let page = |page: &Page| {
        let fragments = page.fragments.iter();
        fragments
            .map(|part| (part.block, part.lines.start, part.lines.end))
            .collect()
    };
    pages.iter().map(page).collect()
}

/// The page and the top of the first line of a block.
pub(crate) fn place(pages: &[Page], block: usize) -> (usize, f64) {
    pages
        .iter()
        .enumerate()
        .find_map(|(index, page)| {
            let part = page.fragments.iter().find(|part| part.block == block)?;
            Some((index, part.top))
        })
        .unwrap()
}

/// The `SplitMix64` generator, so each run has the same documents.
pub(crate) struct Random(pub(crate) u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut value = self.0;
        value = (value ^ (value >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        value ^ (value >> 31)
    }

    pub(crate) fn below(&mut self, limit: u64) -> u64 {
        self.next() % limit
    }

    pub(crate) fn one_in(&mut self, count: u64) -> bool {
        self.below(count) == 0
    }

    pub(crate) fn pick<T: Copy>(&mut self, values: &[T]) -> T {
        values[usize::try_from(self.below(values.len() as u64)).unwrap()]
    }
}
