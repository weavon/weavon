#![cfg(test)]
//! A second, simpler model of the page rules for paragraphs, and a comparison
//! with it on random documents.
//!
//! The model looks at a document as one list of lines. It says between which
//! lines a page can end, and ends each page at the last such place that has
//! room. It covers chains that fit on a page.

#![allow(clippy::unwrap_used, reason = "a helper of a test can panic")]

mod common;

use common::{Random, document};
use weavon_office_pagination::{
    Block, Compat, KeepRules, Line, Paragraph, ParagraphSpacing, Space, paginate,
};

const PAGE: f64 = 100.0;

struct Model<'a> {
    mode_15: bool,
    paragraphs: &'a [Paragraph],
    /// The paragraph and the line in it.
    lines: Vec<(usize, usize)>,
}

fn points(space: Space) -> f64 {
    match space {
        Space::Points(points) => points,
        Space::Auto => 14.0,
    }
}

impl Model<'_> {
    fn new(paragraphs: &[Paragraph], mode_15: bool) -> Model<'_> {
        let lines = paragraphs
            .iter()
            .enumerate()
            .flat_map(|(at, paragraph)| (0..paragraph.lines.len()).map(move |line| (at, line)))
            .collect();
        Model {
            mode_15,
            paragraphs,
            lines,
        }
    }

    fn breaks_before(&self, line: usize) -> bool {
        let (paragraph, at) = self.lines[line];
        line > 0 && at == 0 && self.paragraphs[paragraph].keep.break_before
    }

    /// Tells whether the page that starts at the line `start` can end before
    /// the line `line`. The line `full` is the first one without room. A
    /// paragraph that is kept with the next one splits when its own lines have
    /// no room. In mode 15 it also splits when the next one has no room.
    fn can_end_before(&self, line: usize, (start, full): (usize, usize)) -> bool {
        let Some(&(paragraph, below)) = self.lines.get(line) else {
            return true;
        };
        if below == 0 {
            return self.breaks_before(line) || !self.paragraphs[paragraph - 1].keep.next;
        }
        let Paragraph { keep, lines, .. } = &self.paragraphs[paragraph];
        let least = if keep.widow_control { 2 } else { 1 };
        let here = below.min(line - start);

        let stays_with_next = keep.next && self.lines[full].0 != paragraph && !self.mode_15;
        !stays_with_next && !keep.lines && here >= least && lines.len() - below >= least
    }

    /// The space above the line when it is the first one of its page.
    fn top(&self, line: usize) -> f64 {
        let (paragraph, at) = self.lines[line];
        let before = points(self.paragraphs[paragraph].spacing.before);
        if at > 0 {
            0.0
        } else if line == 0 {
            before
        } else if self.breaks_before(line) && !self.mode_15 {
            (before - points(self.paragraphs[paragraph - 1].spacing.after)).max(0.0)
        } else {
            0.0
        }
    }

    /// The first line of each page, or `None` when a page has no place to end.
    fn pages(&self) -> Option<Vec<usize>> {
        let mut starts = vec![0];
        let mut start = 0;
        loop {
            let mut y = self.top(start);
            let mut end = start;
            loop {
                let (paragraph, at) = self.lines[end];
                let Paragraph { spacing, lines, .. } = &self.paragraphs[paragraph];
                if end > start && at == 0 {
                    let above = points(self.paragraphs[paragraph - 1].spacing.after);
                    y += above.max(points(spacing.before));
                }
                if y + lines[at].text > PAGE {
                    break;
                }
                y += lines[at].height;
                end += 1;
                if end == self.lines.len() || self.breaks_before(end) {
                    break;
                }
            }
            if end == self.lines.len() {
                return Some(starts);
            }
            let end = (start + 1..=end)
                .rev()
                .find(|line| self.can_end_before(*line, (start, end)))?;
            starts.push(end);
            start = end;
        }
    }
}

fn paragraph(random: &mut Random) -> Paragraph {
    let line = |random: &mut Random| Line {
        height: random.pick(&[10.0, 10.0, 12.5, 20.0]),
        ..Line::new(10.0)
    };
    let count = 1 + random.below(8);
    Paragraph {
        spacing: ParagraphSpacing {
            before: Space::Points(random.pick(&[0.0, 6.0, 12.5])),
            after: Space::Points(random.pick(&[0.0, 6.0, 12.5])),
            ..ParagraphSpacing::default()
        },
        keep: KeepRules {
            next: random.one_in(4),
            lines: random.one_in(5),
            widow_control: !random.one_in(4),
            break_before: random.one_in(12),
        },
        lines: (0..count).map(|_| line(random)).collect(),
    }
}

fn compare(mode: u32) {
    let mut compared = 0;
    let mut pages = 0;
    for seed in 0..5_000 {
        let mut random = Random(seed);
        let count = 1 + random.below(30);
        let paragraphs: Vec<Paragraph> = (0..count).map(|_| paragraph(&mut random)).collect();
        let model = Model::new(&paragraphs, mode == 15);
        let Some(expected) = model.pages() else {
            continue;
        };
        let blocks = paragraphs.iter().cloned().map(Block::Paragraph).collect();
        let made = paginate(&document(Compat::new(Some(mode), false), blocks)).unwrap();
        let starts: Vec<(usize, usize)> = made
            .iter()
            .map(|page| (page.fragments[0].block, page.fragments[0].lines.start))
            .collect();
        let expected: Vec<(usize, usize)> = expected.iter().map(|at| model.lines[*at]).collect();
        assert_eq!(starts, expected, "document {seed}");
        compared += 1;
        pages += made.len();
    }
    let enough = compared > 1_500 && pages > 10_000;
    assert!(enough, "{compared} documents with {pages} pages");
}

#[test]
fn the_pages_agree_with_the_simple_model_below_mode_15() {
    compare(14);
}

#[test]
fn the_pages_agree_with_the_simple_model_in_mode_15() {
    compare(15);
}
