use std::collections::BTreeSet;
use std::ops::Range;

use weavon_archive::ooxml::{Dialect, extract_run_text};

use super::super::index::{DocxParagraph, PackagePart};
use super::super::scan::{NodeKind, PartTree};
use super::tags::{Tag, TagKind, tokenize};
use super::{TemplateIssue, TemplateIssueKind};

/// The most sections that can hold one another.
const MAX_NESTING: usize = 64;

/// An outermost paragraph with tags. The paragraphs of its text boxes
/// belong to it.
#[derive(Debug)]
pub(super) struct Unit {
    /// The `w:p` element in the part.
    pub(super) range: Range<usize>,
    /// The position of the paragraph in the part.
    pub(super) block: usize,
    pub(super) text: String,
    pub(super) tags: Vec<Tag>,
    /// The section of each open and close tag, by the position of the tag.
    pub(super) sections: Vec<Option<usize>>,
    node: usize,
    /// The text is one tag and white space.
    lone: bool,
}

/// Where the tags of a section are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Shape {
    /// Both tags are in one unit.
    Inline,
    /// The tags are in rows of one table, and the section repeats the rows.
    Rows,
    /// Each tag is alone in a paragraph, and the section repeats the content
    /// between the two paragraphs.
    Paragraphs,
}

/// A paired `{{#name}}` or `{{^name}}` and `{{/name}}`.
#[derive(Debug)]
pub(super) struct Section {
    pub(super) name: String,
    pub(super) inverted: bool,
    pub(super) shape: Shape,
    /// The unit and the tag position of the open tag.
    pub(super) open: (usize, usize),
    /// The unit and the tag position of the close tag.
    pub(super) close: (usize, usize),
    /// The bytes that the section takes the place of.
    pub(super) extent: Range<usize>,
    /// The bytes that the section repeats.
    pub(super) body: Range<usize>,
}

/// A part of the content that a fill renders.
#[derive(Debug)]
pub(super) enum Item {
    /// A unit outside the tag paragraphs of a section.
    Unit(usize),
    /// A section in rows or paragraphs, with the items of its body.
    Section { section: usize, items: Vec<Item> },
}

/// The tags of one part.
#[derive(Debug, Default)]
pub(super) struct PartTemplate {
    pub(super) units: Vec<Unit>,
    pub(super) sections: Vec<Section>,
    /// The items of the part, in document order.
    pub(super) items: Vec<Item>,
}

impl PartTemplate {
    pub(super) fn is_empty(&self) -> bool {
        self.units.is_empty()
    }
}

/// An issue with its place in the part, so that issues sort in document
/// order.
pub(super) struct Found {
    pub(super) at: (usize, usize),
    pub(super) issue: TemplateIssue,
}

/// Reads the tags of `part`, and adds each key to `keys` and each issue to
/// `issues`. `paragraphs` are the paragraphs of the part in the index.
pub(super) fn read_part(
    part: &PackagePart,
    paragraphs: &[DocxParagraph],
    keys: &mut BTreeSet<String>,
    issues: &mut Vec<Found>,
) -> PartTemplate {
    let mut template = PartTemplate {
        units: read_units(part, paragraphs, keys, issues),
        ..PartTemplate::default()
    };
    let mut report = |unit: &Unit, offset: usize, kind: TemplateIssueKind| {
        if let Some(paragraph) = paragraphs.get(unit.block) {
            issues.push(Found {
                at: (unit.block, offset),
                issue: TemplateIssue {
                    locator: paragraph.locator.clone(),
                    kind,
                },
            });
        }
    };
    let pairs = pair(&template.units, &mut report);
    for (open, close) in pairs {
        let Some(open_unit) = template.units.get(open.0) else {
            continue;
        };
        let Some(tag) = open_unit.tags.get(open.1) else {
            continue;
        };
        let placed = place(&part.tree, &template.units, open, close);
        let Some((shape, extent, body)) = placed else {
            let name = tag.name.clone();
            report(
                open_unit,
                tag.text.start,
                TemplateIssueKind::Placement { name },
            );
            continue;
        };
        let section = template.sections.len();
        template.sections.push(Section {
            name: tag.name.clone(),
            inverted: tag.kind == (TagKind::Open { inverted: true }),
            shape,
            open,
            close,
            extent,
            body,
        });
        for (unit, at) in [open, close] {
            if let Some(slot) = template
                .units
                .get_mut(unit)
                .and_then(|unit| unit.sections.get_mut(at))
            {
                *slot = Some(section);
            }
        }
    }
    let (items, misplaced) = build_items(&template);
    template.items = items;
    for section in misplaced {
        if let Some(section) = template.sections.get(section)
            && let Some(unit) = template.units.get(section.open.0)
            && let Some(tag) = unit.tags.get(section.open.1)
        {
            let name = section.name.clone();
            report(unit, tag.text.start, TemplateIssueKind::Placement { name });
        }
    }
    template
}

/// Reads the units of `part` that have `{{`, with their tags.
fn read_units(
    part: &PackagePart,
    paragraphs: &[DocxParagraph],
    keys: &mut BTreeSet<String>,
    issues: &mut Vec<Found>,
) -> Vec<Unit> {
    let mut units = Vec::new();
    let mut block = 0;
    for (node, element) in part.tree.nodes.iter().enumerate() {
        if element.kind != NodeKind::Paragraph {
            continue;
        }
        let at = block;
        block += 1;
        let indexed = paragraphs.get(at);
        let outermost = part.tree.ancestor(node, NodeKind::Paragraph).is_none();
        if !outermost || !indexed.is_some_and(|paragraph| paragraph.text.contains("{{")) {
            continue;
        }
        let Ok(run_text) = extract_run_text(&part.bytes, element.range.clone(), Dialect::Word)
        else {
            continue;
        };
        let text = run_text.text().to_owned();
        let tokens = tokenize(&text, &segments(&run_text));
        for (offset, tag) in tokens.invalid {
            if let Some(paragraph) = indexed {
                issues.push(Found {
                    at: (at, offset),
                    issue: TemplateIssue {
                        locator: paragraph.locator.clone(),
                        kind: TemplateIssueKind::InvalidTag { tag },
                    },
                });
            }
        }
        if tokens.tags.is_empty() {
            continue;
        }
        keys.extend(tokens.tags.iter().map(|tag| tag.name.clone()));
        let lone = match tokens.tags.as_slice() {
            [tag] => text.get(tag.text.clone()) == Some(text.trim()),
            _ => false,
        };
        units.push(Unit {
            range: element.range.clone(),
            block: at,
            sections: vec![None; tokens.tags.len()],
            tags: tokens.tags,
            text,
            node,
            lone,
        });
    }
    units
}

/// Returns the text of each paragraph of a unit. The run text puts one
/// `\n` between two paragraphs, outside each piece.
fn segments(run_text: &weavon_archive::ooxml::RunText) -> Vec<Range<usize>> {
    let mut segments: Vec<Range<usize>> = Vec::new();
    for piece in run_text.pieces() {
        match segments.last_mut() {
            Some(last) if last.end == piece.text.start => last.end = piece.text.end,
            _ => segments.push(piece.text.clone()),
        }
    }
    segments
}

/// Pairs the section tags of the units in document order, and reports each
/// tag that has no pair.
fn pair(
    units: &[Unit],
    report: &mut impl FnMut(&Unit, usize, TemplateIssueKind),
) -> Vec<((usize, usize), (usize, usize))> {
    let mut pairs = Vec::new();
    let mut open: Vec<(usize, usize)> = Vec::new();
    for (u, unit) in units.iter().enumerate() {
        for (t, tag) in unit.tags.iter().enumerate() {
            match tag.kind {
                TagKind::Variable => {}
                TagKind::Open { .. } => open.push((u, t)),
                TagKind::Close => {
                    let top = open.pop();
                    let top_name = top
                        .and_then(|(u, t)| units.get(u)?.tags.get(t))
                        .map(|tag| tag.name.as_str());
                    match (top, top_name) {
                        (Some(top), Some(name)) if name == tag.name => pairs.push((top, (u, t))),
                        (Some(_), Some(name)) => {
                            let kind = TemplateIssueKind::Mismatched {
                                open: name.to_owned(),
                                close: tag.name.clone(),
                            };
                            report(unit, tag.text.start, kind);
                        }
                        _ => {
                            let name = tag.name.clone();
                            report(
                                unit,
                                tag.text.start,
                                TemplateIssueKind::UnexpectedClose { name },
                            );
                        }
                    }
                }
            }
        }
    }
    for (u, t) in open {
        if let Some(unit) = units.get(u)
            && let Some(tag) = unit.tags.get(t)
        {
            let name = tag.name.clone();
            report(unit, tag.text.start, TemplateIssueKind::Unclosed { name });
        }
    }
    pairs
}

/// Returns the shape, the extent, and the body of a section, or `None` when
/// its tags are not in one of the places of a [`Shape`].
fn place(
    tree: &PartTree,
    units: &[Unit],
    open: (usize, usize),
    close: (usize, usize),
) -> Option<(Shape, Range<usize>, Range<usize>)> {
    let (first, last) = (units.get(open.0)?, units.get(close.0)?);
    if open.0 == close.0 {
        let same_segment = first.tags.get(open.1)?.segment == first.tags.get(close.1)?.segment;
        return same_segment.then(|| (Shape::Inline, first.range.clone(), first.range.clone()));
    }
    let row = |unit: &Unit| tree.ancestor(unit.node, NodeKind::Row);
    let cell = |unit: &Unit| tree.ancestor(unit.node, NodeKind::Cell);
    let rows = row(first).zip(row(last)).filter(|&(a, b)| {
        let table = |row| tree.ancestor(row, NodeKind::Table);
        table(a).is_some() && table(a) == table(b)
    });
    if let Some((a, b)) = rows
        && !(cell(first) == cell(last) && first.lone && last.lone)
    {
        let (a, b) = (tree.nodes.get(a)?, tree.nodes.get(b)?);
        let extent = a.range.start..b.range.end;
        return (a.holder == b.holder).then(|| (Shape::Rows, extent.clone(), extent));
    }
    let (a, b) = (tree.nodes.get(first.node)?, tree.nodes.get(last.node)?);
    (first.lone && last.lone && a.holder == b.holder).then_some((
        Shape::Paragraphs,
        first.range.start..last.range.end,
        first.range.end..last.range.start,
    ))
}

/// One section or unit, ready to nest by its bytes.
struct Entry {
    range: Range<usize>,
    section: Option<usize>,
    unit: usize,
}

struct Frame {
    section: Option<usize>,
    extent_end: usize,
    body: Range<usize>,
    items: Vec<Item>,
}

/// Nests the sections in rows or paragraphs by their bytes, and puts each
/// unit in the innermost section that holds it. Returns the items and each
/// section that overlaps another section or nests too deep.
fn build_items(template: &PartTemplate) -> (Vec<Item>, Vec<usize>) {
    let tag_paragraphs: BTreeSet<usize> = template
        .sections
        .iter()
        .filter(|section| section.shape == Shape::Paragraphs)
        .flat_map(|section| [section.open.0, section.close.0])
        .collect();
    let mut entries: Vec<Entry> = template
        .sections
        .iter()
        .enumerate()
        .filter(|(_, section)| section.shape != Shape::Inline)
        .map(|(at, section)| Entry {
            range: section.extent.clone(),
            section: Some(at),
            unit: 0,
        })
        .chain(
            template
                .units
                .iter()
                .enumerate()
                .filter(|(at, _)| !tag_paragraphs.contains(at))
                .map(|(at, unit)| Entry {
                    range: unit.range.clone(),
                    section: None,
                    unit: at,
                }),
        )
        .collect();
    entries.sort_by_key(|entry| {
        (
            entry.range.start,
            std::cmp::Reverse(entry.range.end),
            entry.section.is_none(),
            entry.section,
        )
    });
    let mut misplaced = Vec::new();
    let mut stack = vec![Frame {
        section: None,
        extent_end: usize::MAX,
        body: 0..usize::MAX,
        items: Vec::new(),
    }];
    for entry in entries {
        while stack.len() > 1
            && stack
                .last()
                .is_some_and(|top| entry.range.start >= top.extent_end)
        {
            close_frame(&mut stack);
        }
        let deep = stack.len() > MAX_NESTING;
        let Some(top) = stack.last_mut() else {
            break;
        };
        let inside = top.body.start <= entry.range.start && entry.range.end <= top.body.end;
        match entry.section {
            Some(section) if !inside || deep => misplaced.push(section),
            Some(section) => {
                let body = template
                    .sections
                    .get(section)
                    .map_or(0..0, |section| section.body.clone());
                stack.push(Frame {
                    section: Some(section),
                    extent_end: entry.range.end,
                    body,
                    items: Vec::new(),
                });
            }
            None if inside => top.items.push(Item::Unit(entry.unit)),
            None => {}
        }
    }
    while stack.len() > 1 {
        close_frame(&mut stack);
    }
    let items = stack.pop().map(|root| root.items).unwrap_or_default();
    (items, misplaced)
}

fn close_frame(stack: &mut Vec<Frame>) {
    if let Some(frame) = stack.pop()
        && let (Some(section), Some(parent)) = (frame.section, stack.last_mut())
    {
        parent.items.push(Item::Section {
            section,
            items: frame.items,
        });
    }
}
