#![cfg(test)]
//! Rules that hold for each document, tested on random ones.

#![allow(clippy::unwrap_used, reason = "a helper of a test can panic")]

mod common;

use std::ops::Range;

use common::{Random, document};
use weavon_office_pagination::{
    Block, Compat, Document, KeepRules, Line, LineKind, ListId, NoteSplit, Notes, Page, PageSetup,
    Paragraph, ParagraphSpacing, Row, Section, SectionStart, Space, StoryEnds, StyleId, Table,
    paginate,
};

const DOCUMENTS: u64 = 3_000;

impl Random {
    fn space(&mut self) -> Space {
        self.pick(&[
            Space::Points(0.0),
            Space::Points(0.0),
            Space::Points(6.0),
            Space::Points(12.5),
            Space::Auto,
        ])
    }

    fn notes(&mut self) -> Notes {
        if !self.one_in(12) {
            return Notes::default();
        }
        let split = NoteSplit {
            stays: 8.0,
            goes: 8.0,
            line: self.pick(&[0.0, 4.0]),
        };
        Notes {
            height: self.pick(&[4.0, 20.0, 60.0, 250.0]),
            split: self.one_in(2).then_some(split),
        }
    }

    fn paragraph(&mut self) -> Paragraph {
        let count = 1 + self.below(8);
        let mut lines: Vec<Line> = (0..count)
            .map(|_| Line {
                notes: self.notes(),
                height: self.pick(&[10.0, 10.0, 12.5, 40.0]),
                text: 10.0,
                kind: match self.below(30) {
                    0 => LineKind::TextThenBreak,
                    1 => LineKind::Break,
                    _ => LineKind::Text,
                },
            })
            .collect();
        if self.one_in(6) {
            lines.truncate(1);
            lines[0].kind = LineKind::Mark;
        }
        Paragraph {
            spacing: ParagraphSpacing {
                before: self.space(),
                after: self.space(),
                contextual: self.one_in(4),
                style: StyleId(self.pick(&[0, 1])),
                list: self.one_in(4).then_some(ListId(0)),
            },
            keep: KeepRules {
                next: self.one_in(3),
                lines: self.one_in(5),
                widow_control: !self.one_in(4),
                break_before: self.one_in(12),
            },
            lines,
        }
    }

    fn table(&mut self) -> Table {
        let count = 1 + self.below(6);
        let rows = (0..count).map(|_| Row {
            height: self.pick(&[10.0, 15.0, 45.0, 130.0]),
            notes: self.notes(),
            keep_next: self.one_in(3),
        });
        Table {
            rows: rows.collect(),
            header_rows: self.pick(&[0, 0, 1, 2]),
        }
    }

    fn section(&mut self) -> Section {
        let story = |random: &mut Self| StoryEnds {
            default: random.pick(&[0.0, 15.0]),
            first: random.one_in(4).then_some(20.0),
            even: random.one_in(4).then_some(5.0),
        };
        Section {
            start: self.pick(&[
                SectionStart::NextPage,
                SectionStart::Continuous,
                SectionStart::EvenPage,
                SectionStart::OddPage,
            ]),
            page: PageSetup {
                width: 100.0,
                height: self.pick(&[100.0, 100.0, 160.0]),
                top: self.pick(&[0.0, 10.0, -10.0]),
                bottom: self.pick(&[0.0, 10.0]),
                headers: story(self),
                footers: story(self),
            },
            first_number: self.one_in(4).then_some(1),
        }
    }

    fn document(&mut self) -> Document {
        let compat = Compat::new(self.pick(&[None, Some(14), Some(15)]), self.one_in(4));
        let blocks = (0..self.below(25)).map(|_| match self.below(10) {
            0 => Block::Section(self.section()),
            1 | 2 => Block::Table(self.table()),
            _ => Block::Paragraph(self.paragraph()),
        });
        let blocks = blocks.collect();
        Document {
            section: self.section(),
            note_separator: self.pick(&[0.0, 5.0]),
            ..document(compat, blocks)
        }
    }
}

/// Checks random documents and shows the shortest one that fails.
fn each_document(check: impl Fn(&Document, &[Page]) -> Result<(), String>) {
    let mut failures = Vec::new();
    for seed in 0..DOCUMENTS {
        let document = Random(seed).document();
        let pages = paginate(&document).unwrap();
        if let Err(error) = check(&document, &pages) {
            failures.push((error, document, pages));
        }
    }
    let count = failures.len();
    let shortest = failures
        .iter()
        .min_by_key(|(_, document, _)| document.blocks.len());
    assert!(
        count == 0,
        "{count} documents fail, for example {shortest:#?}"
    );
}

fn ensure(holds: bool, error: impl Into<String>) -> Result<(), String> {
    if holds { Ok(()) } else { Err(error.into()) }
}

fn heights(block: &Block, lines: Range<usize>) -> Vec<Line> {
    match block {
        Block::Paragraph(paragraph) => paragraph.lines[lines].to_vec(),
        Block::Table(table) => table.rows[lines]
            .iter()
            .map(|row| Line {
                notes: row.notes,
                ..Line::new(row.height)
            })
            .collect(),
        Block::Section(_) => Vec::new(),
    }
}

/// An empty paragraph before a section needs no room.
fn ends_section(document: &Document, block: usize) -> bool {
    let after = document.blocks.get(block + 1);
    matches!(after, Some(Block::Section(_)))
        && matches!(&document.blocks[block], Block::Paragraph(Paragraph { lines, .. })
            if matches!(lines.as_slice(), [line]
                if line.kind == LineKind::Mark && line.notes == Notes::default()))
}

/// Only empty paragraphs are between this one and a section. When a page
/// break opened their page, the section starts at the top of that page.
fn only_marks_follow(document: &Document, block: usize) -> bool {
    let is_mark = |block: &&Block| {
        matches!(block, Block::Paragraph(paragraph)
            if matches!(paragraph.lines.as_slice(), [line] if line.kind == LineKind::Mark))
    };
    let mut blocks = document.blocks[block..].iter().skip_while(is_mark);
    is_mark(&&document.blocks[block]) && matches!(blocks.next(), Some(Block::Section(_)))
}

#[test]
fn each_line_is_on_one_page_in_the_order_of_the_document() {
    each_document(|document, pages| {
        let placed: Vec<(usize, usize)> = pages
            .iter()
            .flat_map(|page| &page.fragments)
            .flat_map(|part| part.lines.clone().map(|line| (part.block, line)))
            .collect();
        let expected: Vec<(usize, usize)> = document
            .blocks
            .iter()
            .enumerate()
            .flat_map(|(block, content)| {
                let count = match content {
                    Block::Paragraph(paragraph) => paragraph.lines.len(),
                    Block::Table(table) => table.rows.len(),
                    Block::Section(_) => 0,
                };
                (0..count).map(move |line| (block, line))
            })
            .collect();
        ensure(placed == expected, format!("{placed:?}"))
    });
}

#[test]
fn the_text_stays_in_the_body_above_the_footnotes() {
    each_document(|document, pages| {
        for page in pages {
            let bottom = page.body.bottom - page.note_area;
            let mut end = page.body.top;
            let mut only_marks = true;
            for part in &page.fragments {
                let mark = only_marks_follow(document, part.block);
                ensure(part.top >= end - 0.001, "the blocks overlap")?;
                let mut y = part.top;
                for line in heights(&document.blocks[part.block], part.lines.clone()) {
                    let fits = y + line.text <= bottom + 0.02;
                    let ends = ends_section(document, part.block);
                    let needs_no_room = only_marks || ends || line.kind == LineKind::Break;
                    ensure(
                        fits || needs_no_room,
                        format!("block {} is too low", part.block),
                    )?;
                    only_marks &= mark;
                    y += line.height;
                }
                if !mark {
                    end = y;
                }
            }
        }
        Ok(())
    });
}

#[test]
fn a_page_without_content_has_a_reason() {
    each_document(|document, pages| {
        for (at, page) in pages.iter().enumerate() {
            let last = at + 1 == pages.len();
            let empty = page.fragments.is_empty();
            let has_reason = page.blank || last || page.note_area > 0.0;
            ensure(!empty || has_reason, format!("page {at} is empty"))?;
            let mut blocks = page.fragments.iter().map(|part| part.block);
            let has_text = blocks.any(|block| !only_marks_follow(document, block));
            ensure(
                !page.blank || !has_text,
                format!("page {at} is blank and has text"),
            )?;
        }
        Ok(())
    });
}

#[test]
fn the_footnotes_keep_their_height() {
    each_document(|document, pages| {
        let written: f64 = document
            .blocks
            .iter()
            .flat_map(|block| {
                heights(
                    block,
                    0..match block {
                        Block::Paragraph(paragraph) => paragraph.lines.len(),
                        Block::Table(table) => table.rows.len(),
                        Block::Section(_) => 0,
                    },
                )
            })
            .filter(|line| line.kind != LineKind::Break)
            .map(|line| line.notes.height)
            .sum();
        let with_notes = pages.iter().filter(|page| page.note_area > 0.0);
        let placed: f64 = with_notes
            .map(|page| page.note_area - document.note_separator)
            .sum();
        ensure(
            (written - placed).abs() < 0.001,
            format!("{written} and {placed}"),
        )
    });
}

#[test]
fn widow_control_never_leaves_one_line() {
    each_document(|document, pages| {
        for (at, page) in pages.iter().enumerate().skip(1) {
            let (Some(first), Some(last)) =
                (page.fragments.first(), pages[at - 1].fragments.last())
            else {
                continue;
            };
            let Block::Paragraph(paragraph) = &document.blocks[first.block] else {
                continue;
            };
            let split = last.block == first.block && paragraph.keep.widow_control;
            let breaks =
                |line: &Line| matches!(line.kind, LineKind::TextThenBreak | LineKind::Break);
            if !split || paragraph.lines.iter().any(breaks) {
                continue;
            }
            let alone = pages[at - 1].fragments.len() == 1;
            ensure(
                last.lines.len() >= 2 || alone,
                "one line at the foot of a page",
            )?;
            let rest = paragraph.lines.len() - first.lines.start;
            ensure(rest >= 2 || alone, "one line at the top of a page")?;
        }
        Ok(())
    });
}

#[test]
fn a_document_gives_the_same_pages_each_time() {
    each_document(|document, pages| ensure(paginate(document).unwrap() == pages, "other pages"));
}

#[test]
fn strange_sizes_end() {
    const SIZES: [f64; 9] = [
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::MAX,
        f64::MIN_POSITIVE,
        -0.0,
        -50.0,
        10.0,
        1e300,
    ];
    for seed in 0..DOCUMENTS {
        let mut random = Random(seed);
        let mut document = random.document();
        document.max_pages = 200;
        document.note_separator = random.pick(&SIZES);
        document.section.page.height = random.pick(&SIZES);
        document.section.page.top = random.pick(&SIZES);
        document.section.page.footers.default = random.pick(&SIZES);
        for block in &mut document.blocks {
            match block {
                Block::Paragraph(paragraph) => {
                    paragraph.spacing.before = Space::Points(random.pick(&SIZES));
                    for line in &mut paragraph.lines {
                        line.height = random.pick(&SIZES);
                        line.text = random.pick(&SIZES);
                        line.notes.height = random.pick(&SIZES);
                        if let Some(split) = &mut line.notes.split {
                            split.stays = random.pick(&SIZES);
                            split.goes = random.pick(&SIZES);
                            split.line = random.pick(&SIZES);
                        }
                    }
                }
                Block::Table(table) => {
                    for row in &mut table.rows {
                        row.height = random.pick(&SIZES);
                    }
                }
                Block::Section(section) => section.page.height = random.pick(&SIZES),
            }
        }
        if let Ok(pages) = paginate(&document) {
            assert!(pages.len() <= 200);
            for page in pages {
                assert!(page.body.top >= 0.0 && page.body.top <= page.body.bottom);
                assert!(page.body.bottom.is_finite());
                assert!(page.note_area.is_finite() && page.note_area >= 0.0);
                assert!(
                    page.fragments
                        .iter()
                        .all(|part| part.top.is_finite() && part.top >= page.body.top)
                );
            }
        }
    }
}
