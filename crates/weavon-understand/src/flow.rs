use std::ops::Range;

use crate::Result;
use weavon_ast::{Attr, Block, SortCold as _};
use weavon_core::Context;
use weavon_pages::{DocumentSummary, Rect};

use crate::equations::{has_prose, is_equation, is_formula_line};
use crate::figures::{CaptionKind, caption_kind, figure_block};
use crate::inlines::{Bold, Lexicon, paragraph_inlines};
use crate::layout::Element;
use crate::lists::{self, ItemDraft, Marker, MarkerKind, parse_marker};
use crate::runs::union_all;
use crate::segments::{TextLine, cluster_lines};
use crate::{BlockKind, TableReport};

const HEADING_LEVELS: [(f32, i64); 2] = [(1.5, 1), (1.25, 2)];
const SIZE_HEADING_LEVEL: i64 = 3;
const BOLD_HEADING_LEVELS: [(f32, i64); 2] = [(1.05, 3), (0.95, 4)];
const MAX_HEADING_LINES: usize = 3;
const MAX_HEADING_WORDS: usize = 20;
const MAX_BOLD_HEADING_WORDS: usize = 12;
const SIZE_STEP: f32 = 0.5;
const LINE_GAP_EM: f32 = 0.4;
const PARAGRAPH_GAP_EM: f32 = 0.35;
const CODE_GAP_EM: f32 = 2.5;
const INDENT_EM: f32 = 0.8;
const MARGIN_EM: f32 = 0.5;
const SHORT_LINE_EM: f32 = 2.0;
const MAX_LOOKAHEAD: usize = 64;
const MAX_BLANK_CODE_LINES: usize = 8;
const MAX_CODE_INDENT: usize = 200;

pub(crate) struct Draft {
    pub(crate) block: Block,
    pub(crate) kind: BlockKind,
    pub(crate) bbox: Rect,
    pub(crate) caption: Option<CaptionKind>,
    pub(crate) math_part: bool,
    pub(crate) table: Option<TableReport>,
}

impl Draft {
    pub(crate) fn new(block: Block, kind: BlockKind, bbox: Rect) -> Self {
        Self {
            block,
            kind,
            bbox,
            caption: None,
            math_part: false,
            table: None,
        }
    }

    pub(crate) fn map_boxes(&mut self, map: &dyn Fn(Rect) -> Result<Rect>) -> Result<()> {
        self.bbox = map(self.bbox)?;
        if let Some(table) = &mut self.table {
            for column in &mut table.columns {
                *column = map(*column)?;
            }
        }
        Ok(())
    }
}

pub(crate) struct PageFacts<'a> {
    pub(crate) body: f32,
    pub(crate) summary: Option<&'a DocumentSummary>,
    pub(crate) lexicon: &'a Lexicon,
    pub(crate) max_list_depth: usize,
    pub(crate) check_table_sums: bool,
    pub(crate) context: &'a Context,
}

impl PageFacts<'_> {
    fn heading_level(&self, size: f32, bold: bool, lines: usize, words: usize) -> Option<i64> {
        let ratio = size / self.body;
        let larger = match self
            .summary
            .filter(|summary| summary.dominant_body_font_size().is_some())
        {
            Some(summary) => summary.is_heading_candidate(size),
            None => ratio >= DocumentSummary::HEADING_SIZE_RATIO,
        };
        if larger {
            let level = HEADING_LEVELS
                .iter()
                .find(|(minimum, _)| ratio >= *minimum)
                .map_or(SIZE_HEADING_LEVEL, |&(_, level)| level);
            return Some(level);
        }
        if !(bold && lines == 1 && words <= MAX_BOLD_HEADING_WORDS) {
            return None;
        }
        BOLD_HEADING_LEVELS
            .iter()
            .find(|(minimum, _)| ratio >= *minimum)
            .map(|&(_, level)| level)
    }
}

pub(crate) fn blocks(flow: Vec<Element<'_>>, facts: &PageFacts<'_>) -> Result<Vec<Draft>> {
    let mut segments = Vec::new();
    let mut others = Vec::new();
    for element in flow {
        match element {
            Element::Text(segment) => segments.push(segment),
            other => others.push(other),
        }
    }
    let mut items = Vec::new();
    for line in cluster_lines(segments, |segment| segment.bbox) {
        if let Some(line) = TextLine::join(line)? {
            items.push(Element::Text(line));
        }
    }
    items.extend(others);
    items.sort_cold_by(|a, b| a.bbox().y0().total_cmp(&b.bbox().y0()));
    let mut drafts = Vec::new();
    let mut run = Vec::new();
    for item in items {
        let element = match item {
            Element::Text(line) => {
                run.push(line);
                continue;
            }
            element => element,
        };
        text_blocks(std::mem::take(&mut run), facts, &mut drafts)?;
        let bbox = element.bbox();
        if let Element::Image { image, .. } = element {
            drafts.push(Draft::new(figure_block(image), BlockKind::Figure, bbox));
        } else if let Element::Table(table) = element {
            let (block, report) = table.into_block(facts.lexicon, facts.check_table_sums)?;
            drafts.push(Draft {
                table: Some(report),
                ..Draft::new(block, BlockKind::Table, bbox)
            });
        }
    }
    text_blocks(run, facts, &mut drafts)?;
    Ok(drafts)
}

struct Geometry {
    left: f32,
    right: f32,
    line_gap: f32,
}

impl Geometry {
    fn new(lines: &[TextLine<'_>]) -> Self {
        let mut starts: Vec<i64> = Vec::with_capacity(lines.len());
        let mut right = f32::NEG_INFINITY;
        for line in lines {
            starts.push(line.bbox.x0().round() as i64);
            right = right.max(line.bbox.x1());
        }
        starts.sort_cold();
        let mut left = starts.first().copied().unwrap_or(0);
        let mut best = 0;
        for chunk in starts.chunk_by(|a, b| a == b) {
            if chunk.len() > best {
                best = chunk.len();
                left = chunk[0];
            }
        }
        let mut gaps: Vec<f32> = Vec::with_capacity(lines.len());
        for pair in lines.windows(2) {
            gaps.push((pair[1].bbox.y0() - pair[0].bbox.y1()).max(0.0));
        }
        gaps.sort_cold_by(f32::total_cmp);
        Self {
            left: left as f32,
            right,
            line_gap: gaps.get(gaps.len() / 4).copied().unwrap_or(0.0),
        }
    }

    fn paragraph_gap(&self, size: f32) -> f32 {
        self.line_gap.min(LINE_GAP_EM * size) + PARAGRAPH_GAP_EM * size
    }
}

#[derive(Clone, Copy)]
enum GroupKind {
    Text,
    Code,
    Item {
        marker: Marker,
        marker_x: f32,
        text_x: f32,
    },
}

struct Group<'p> {
    kind: GroupKind,
    paragraphs: Vec<Vec<TextLine<'p>>>,
}

impl<'p> Group<'p> {
    fn new(kind: GroupKind, line: TextLine<'p>) -> Self {
        Self {
            kind,
            paragraphs: vec![vec![line]],
        }
    }

    fn push(&mut self, line: TextLine<'p>) {
        if let Some(paragraph) = self.paragraphs.last_mut() {
            paragraph.push(line);
        }
    }
}

struct Previous {
    bbox: Rect,
    size: f32,
    bold: bool,
    lead_in: bool,
}

fn text_blocks(
    lines: Vec<TextLine<'_>>,
    facts: &PageFacts<'_>,
    drafts: &mut Vec<Draft>,
) -> Result<()> {
    if lines.is_empty() {
        return Ok(());
    }
    let geometry = Geometry::new(&lines);
    let mut markers: Vec<Option<Marker>> = Vec::with_capacity(lines.len());
    let mut starts: Vec<f32> = Vec::with_capacity(lines.len());
    let mut lead_ins: Vec<bool> = Vec::with_capacity(lines.len());
    for line in &lines {
        let text = line.text();
        markers.push(parse_marker(&text));
        starts.push(line.bbox.x0());
        lead_ins.push(text.trim_end().ends_with(':'));
    }
    let mut groups: Vec<Group<'_>> = Vec::new();
    let mut previous: Option<Previous> = None;
    for (index, line) in lines.into_iter().enumerate() {
        facts.context.check_deadline()?;
        let size = line.size;
        let x0 = line.bbox.x0();
        let gap_break = previous
            .as_ref()
            .is_some_and(|before| line.bbox.y0() - before.bbox.y1() > geometry.paragraph_gap(size));
        let style_break = previous.as_ref().is_some_and(|before| {
            (before.size - size).abs() > SIZE_STEP || before.bold != line.style.bold
        });
        let short_before = previous.as_ref().is_none_or(|before| {
            before.lead_in || before.bbox.x1() < geometry.right - SHORT_LINE_EM * size
        });
        let indented = x0 - geometry.left >= INDENT_EM * size;
        let next = Previous {
            bbox: line.bbox,
            size,
            bold: line.style.bold,
            lead_in: lead_ins[index],
        };
        let last = groups.last_mut();
        if line.style.mono {
            match last {
                Some(group)
                    if matches!(group.kind, GroupKind::Code)
                        && previous.as_ref().is_some_and(|before| {
                            line.bbox.y0() - before.bbox.y1() <= CODE_GAP_EM * size
                        }) =>
                {
                    group.push(line);
                }
                _ => groups.push(Group::new(GroupKind::Code, line)),
            }
            previous = Some(next);
            continue;
        }
        let in_list = last
            .as_ref()
            .is_some_and(|group| matches!(group.kind, GroupKind::Item { .. }));
        let item = markers[index].filter(|marker| {
            let opens = marker.unambiguous
                || in_list
                || gap_break
                || style_break
                || short_before
                || indented;
            let decimal_or_bullet = match marker.kind {
                MarkerKind::Bullet => true,
                MarkerKind::Ordered { numbering, .. } => {
                    numbering.preferred.style == weavon_ast::ListNumberStyle::Decimal
                }
            };
            opens
                && (decimal_or_bullet
                    || continues_list(&groups, marker, x0, size)
                    || has_successor(&markers, &starts, index, size))
        });
        let last = groups.last_mut();
        if let Some(marker) = item {
            let text_x = line.x_at(marker.content_start);
            groups.push(Group::new(
                GroupKind::Item {
                    marker,
                    marker_x: x0,
                    text_x,
                },
                line,
            ));
        } else {
            match last {
                Some(group)
                    if !style_break
                        && continues_item(group, x0, size)
                        && !(gap_break
                            && is_formula_line(&line)
                            && !has_later_item(group, &markers, &starts, index, size)) =>
                {
                    if gap_break {
                        group.paragraphs.push(vec![line]);
                    } else {
                        group.push(line);
                    }
                }
                Some(group)
                    if matches!(group.kind, GroupKind::Text)
                        && !gap_break
                        && !style_break
                        && !(indented
                            && previous.as_ref().is_some_and(|before| {
                                before.bbox.x0() - geometry.left < MARGIN_EM * before.size
                            })) =>
                {
                    group.push(line);
                }
                _ => groups.push(Group::new(GroupKind::Text, line)),
            }
        }
        previous = Some(next);
    }
    emit(groups, facts, drafts)
}

fn continues_item(group: &Group<'_>, x0: f32, size: f32) -> bool {
    match group.kind {
        GroupKind::Item { text_x, .. } => x0 >= text_x - MARGIN_EM * size,
        _ => false,
    }
}

fn has_later_item(
    group: &Group<'_>,
    markers: &[Option<Marker>],
    starts: &[f32],
    index: usize,
    size: f32,
) -> bool {
    let GroupKind::Item {
        marker_x, text_x, ..
    } = group.kind
    else {
        return false;
    };
    for next in lines_after(index, markers.len()) {
        if markers[next].is_some() {
            return starts[next] >= marker_x - MARGIN_EM * size;
        }
        if starts[next] < text_x - MARGIN_EM * size {
            return false;
        }
    }
    false
}

/// The lines after the line `index` that a decision about it can use.
fn lines_after(index: usize, lines: usize) -> Range<usize> {
    index + 1..lines.min(index + 1 + MAX_LOOKAHEAD)
}

fn continues_list(groups: &[Group<'_>], marker: &Marker, x0: f32, size: f32) -> bool {
    for group in groups.iter().rev().take(MAX_LOOKAHEAD) {
        let GroupKind::Item {
            marker: open,
            marker_x,
            ..
        } = group.kind
        else {
            return false;
        };
        if (marker_x - x0).abs() <= MARGIN_EM * size {
            return open.precedes(marker);
        }
    }
    false
}

fn has_successor(markers: &[Option<Marker>], starts: &[f32], index: usize, size: f32) -> bool {
    let (Some(Some(marker)), Some(&x0)) = (markers.get(index), starts.get(index)) else {
        return false;
    };
    for next in lines_after(index, markers.len()) {
        let start = starts[next];
        if start < x0 - MARGIN_EM * size {
            return false;
        }
        if let Some(next) = &markers[next]
            && (start - x0).abs() <= MARGIN_EM * size
        {
            return marker.precedes(next);
        }
    }
    false
}

pub(crate) fn line_text(lines: &[TextLine<'_>]) -> String {
    let mut text = String::new();
    for (index, line) in lines.iter().enumerate() {
        if index > 0 {
            text.push(' ');
        }
        text.push_str(&line.text());
    }
    text
}

fn emit(groups: Vec<Group<'_>>, facts: &PageFacts<'_>, drafts: &mut Vec<Draft>) -> Result<()> {
    let mut items = Vec::new();
    for group in groups {
        let GroupKind::Item {
            marker, marker_x, ..
        } = group.kind
        else {
            flush_items(&mut items, drafts, facts)?;
            if let Some(draft) = group_draft(group, facts)? {
                drafts.push(draft);
            }
            continue;
        };
        let mut boxes = group.paragraphs.iter().flatten().map(|line| line.bbox);
        let Some(bbox) = union_all(&mut boxes)? else {
            continue;
        };
        let mut paragraphs = group.paragraphs;
        if let Some(first) = paragraphs.first_mut().and_then(|lines| lines.first_mut()) {
            *first = first.after(marker.content_start);
        }
        let single = paragraphs.len() == 1;
        let mut blocks = Vec::with_capacity(paragraphs.len());
        for lines in &paragraphs {
            let inlines = paragraph_inlines(lines, facts.lexicon, Bold::Keep);
            blocks.push(if single {
                Block::Plain(inlines)
            } else {
                Block::Para(inlines)
            });
        }
        items.push(ItemDraft {
            marker,
            marker_x,
            blocks,
            bbox,
        });
    }
    flush_items(&mut items, drafts, facts)
}

fn flush_items(
    items: &mut Vec<ItemDraft>,
    drafts: &mut Vec<Draft>,
    facts: &PageFacts<'_>,
) -> Result<()> {
    if items.is_empty() {
        return Ok(());
    }
    for list in lists::nest(std::mem::take(items), facts.body, facts.max_list_depth)? {
        let kind = if list.ordered {
            BlockKind::OrderedList
        } else {
            BlockKind::BulletList
        };
        drafts.push(Draft::new(list.block, kind, list.bbox));
    }
    Ok(())
}

fn group_draft(group: Group<'_>, facts: &PageFacts<'_>) -> Result<Option<Draft>> {
    let mut lines = Vec::new();
    for mut paragraph in group.paragraphs {
        lines.append(&mut paragraph);
    }
    let Some(bbox) = union_all(&mut lines.iter().map(|line| line.bbox))? else {
        return Ok(None);
    };
    if matches!(group.kind, GroupKind::Code) {
        return Ok(Some(Draft::new(
            Block::code_block(Attr::default(), code_text(&lines).into()),
            BlockKind::CodeBlock,
            bbox,
        )));
    }
    if is_equation(&lines) {
        return Ok(Some(Draft::new(
            Block::Para(paragraph_inlines(&lines, facts.lexicon, Bold::Keep)),
            BlockKind::Equation,
            bbox,
        )));
    }
    let text = line_text(&lines);
    let caption = caption_kind(&text);
    let words = text.split_whitespace().count();
    let sentence = text.trim_end().ends_with(['.', ',', ';']);
    let level = (caption.is_none()
        && !sentence
        && lines.len() <= MAX_HEADING_LINES
        && words <= MAX_HEADING_WORDS)
        .then(|| {
            let bold = lines.iter().all(|line| line.style.bold);
            facts.heading_level(lines[0].size, bold, lines.len(), words)
        })
        .flatten();
    let draft = match level {
        Some(level) => Draft::new(
            Block::header(
                level,
                Attr::default(),
                paragraph_inlines(&lines, facts.lexicon, Bold::Drop),
            ),
            BlockKind::Heading { level: level as u8 },
            bbox,
        ),
        None => Draft {
            caption,
            math_part: !lines.iter().any(has_prose),
            ..Draft::new(
                Block::Para(paragraph_inlines(&lines, facts.lexicon, Bold::Keep)),
                BlockKind::Paragraph,
                bbox,
            )
        },
    };
    Ok(Some(draft))
}

fn code_text(lines: &[TextLine<'_>]) -> String {
    let mut widths: Vec<f32> = Vec::new();
    let mut left = f32::INFINITY;
    for line in lines {
        left = left.min(line.bbox.x0());
        for run in &line.runs {
            let count = run.text.chars().count();
            let width = run.bbox.width() / count as f32;
            if count > 0 && width > 0.0 {
                widths.push(width);
            }
        }
    }
    widths.sort_cold_by(f32::total_cmp);
    let Some(&advance) = widths.get(widths.len() / 2) else {
        return line_text(lines);
    };
    let mut pitch: Option<f32> = None;
    for pair in lines.windows(2) {
        let distance = pair[1].bbox.y0() - pair[0].bbox.y0();
        if distance > 0.0 {
            pitch = Some(pitch.map_or(distance, |pitch| pitch.min(distance)));
        }
    }
    let steps = |distance: f32, unit: f32, limit: usize| {
        ((distance / unit).round().max(0.0) as usize).min(limit)
    };
    let mut text = String::new();
    for (index, line) in lines.iter().enumerate() {
        if index > 0 {
            let distance = line.bbox.y0() - lines[index - 1].bbox.y0();
            let blank = pitch.map_or(0, |pitch| {
                steps(distance, pitch, MAX_BLANK_CODE_LINES + 1).saturating_sub(1)
            });
            text.push_str(&"\n".repeat(blank + 1));
        }
        text.push_str(&" ".repeat(steps(line.bbox.x0() - left, advance, MAX_CODE_INDENT)));
        for (position, run) in line.runs.iter().enumerate() {
            if position > 0 {
                let gap = run.bbox.x0() - line.runs[position - 1].bbox.x1();
                text.push_str(&" ".repeat(steps(gap, advance, MAX_CODE_INDENT)));
            }
            text.push_str(run.text);
        }
    }
    text
}
