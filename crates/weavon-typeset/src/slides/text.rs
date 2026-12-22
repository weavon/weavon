//! Paragraphs of a text box, a cell or a header as positioned lines.

use weavon_font::{
    Direction, LineBreakStrictness, WordBreak, line_break_opportunities_with, paragraph_direction,
    reorder_bidi,
};
use weavon_scene::{
    Align as SourceAlign, Content, FieldKind, Indent, LineSpacing, LinkTarget, Paragraph, RunKind,
    Space, StoryId,
};

use super::stage::{Area, Look, Stage, points, signed_points};
use crate::PdfResult as Result;
use crate::layout::{Align, accepts_link, grapheme_clusters, is_rtl};
use crate::source::LineRule;
use crate::tags::Mark;

/// The distance between the default tab stops, in points.
const TAB: f64 = 72.0;
/// The narrowest line, in points.
const MIN_WIDTH: f64 = 4.0;

/// A piece of a paragraph.
#[derive(Clone, Debug)]
pub(crate) enum Piece {
    /// Text with one look. A tab character moves to the next tab stop.
    Text(String, Look),
    /// A line break.
    Break,
}

/// A paragraph with resolved sizes, in points.
#[derive(Clone, Debug)]
pub(crate) struct Para {
    pub(crate) pieces: Vec<Piece>,
    pub(crate) label: Option<(String, Look)>,
    pub(crate) align: Align,
    pub(crate) dir: Option<Direction>,
    pub(crate) before: f64,
    pub(crate) after: f64,
    pub(crate) start: f64,
    pub(crate) end: f64,
    pub(crate) first_line: f64,
    pub(crate) line: LineRule,
    /// The look that gives an empty line its height.
    pub(crate) strut: Look,
}

impl Para {
    pub(crate) fn new(align: Align, strut: Look) -> Self {
        Self {
            pieces: Vec::new(),
            label: None,
            align,
            dir: None,
            before: 0.0,
            after: 0.0,
            start: 0.0,
            end: 0.0,
            first_line: 0.0,
            line: LineRule::Multiple(1.0),
            strut,
        }
    }

    /// The text without its line breaks.
    fn text(&self) -> String {
        self.pieces
            .iter()
            .filter_map(|piece| match piece {
                Piece::Text(text, _) => Some(text.as_str()),
                Piece::Break => None,
            })
            .collect()
    }
}

/// Text of a line in logical order, with one look.
#[derive(Debug)]
struct Span {
    text: String,
    look: Look,
    /// The distance from the start of the line to a tab stop. `None` follows
    /// the span before it.
    tab: Option<f64>,
}

#[derive(Debug)]
struct Line {
    para: usize,
    spans: Vec<Span>,
    /// The distance from the top of the text to the baseline.
    baseline: f64,
    /// The start and the width of the space for the line.
    frame: (f64, f64),
    align: Align,
    dir: Direction,
    label: Option<(String, Look, f64)>,
}

/// Paragraphs that are wrapped to a width.
#[derive(Debug, Default)]
pub(crate) struct Laid {
    lines: Vec<Line>,
    pub(crate) height: f64,
    /// The width of the widest line.
    pub(crate) width: f64,
}

impl Laid {
    pub(crate) fn line_count(&self) -> usize {
        self.lines.len()
    }
}

/// Wraps `paras` to `width`. Without a wrap, each paragraph has one line for
/// each hard line break.
pub(crate) fn lay_out(stage: &mut Stage, paras: &[Para], width: f64, wrap: bool) -> Laid {
    let mut laid = Laid::default();
    for (index, para) in paras.iter().enumerate() {
        if index > 0 {
            laid.height += para.before;
        }
        lay_out_para(stage, &mut laid, para, index, width, wrap);
        if index + 1 < paras.len() {
            laid.height += para.after;
        }
    }
    laid
}

fn lay_out_para(
    stage: &mut Stage,
    laid: &mut Laid,
    para: &Para,
    index: usize,
    width: f64,
    wrap: bool,
) {
    let dir = para.dir.unwrap_or_else(|| {
        let text = para.text();
        if text.chars().any(is_rtl) {
            paragraph_direction(&text)
        } else {
            Direction::Ltr
        }
    });
    let mut label = para.label.as_ref().map(|(text, look)| {
        let at = para.start + para.first_line.min(0.0);
        (text.clone(), *look, at)
    });
    // The text after a label starts at the indent of the other lines.
    let mut first_line = match &label {
        Some((text, look, at)) => {
            let end = at + advance(stage, text, look) + look.size * 0.25;
            (end - para.start).max(0.0)
        }
        None => para.first_line,
    };
    let mut hard_lines = para.pieces.split(|piece| matches!(piece, Piece::Break));
    let mut next = hard_lines.next();
    while let Some(pieces) = next {
        next = hard_lines.next();
        let mut filler = Filler {
            start: para.start,
            limit: (width - para.start - para.end).max(MIN_WIDTH),
            first: first_line,
            wrap,
            lines: Vec::new(),
            spans: Vec::new(),
            used: 0.0,
        };
        filler.fill(stage, pieces);
        let last = filler.lines.len().saturating_sub(1);
        let broken = next.is_some();
        for (at, (spans, used, first)) in filler.lines.into_iter().enumerate() {
            let (ascent, descent) = line_box(&spans, &para.strut);
            let single = ascent + descent;
            let height = match para.line {
                LineRule::Multiple(lines) => single * lines,
                LineRule::AtLeast(height) => single.max(height),
                LineRule::Exact(height) => height,
            };
            laid.height += height;
            laid.width = laid.width.max(para.start + first + used + para.end);
            laid.lines.push(Line {
                para: index,
                spans,
                baseline: laid.height - descent - (single - ascent - descent) / 2.0,
                frame: (
                    para.start + first,
                    (width - para.start - para.end - first).max(0.0),
                ),
                align: match para.align {
                    Align::Justify if !wrap || at == last && !broken => Align::Start,
                    align => align,
                },
                dir,
                label: label.take(),
            });
        }
        first_line = 0.0;
    }
}

/// The width of `text`, in points.
pub(crate) fn advance(stage: &mut Stage, text: &str, look: &Look) -> f64 {
    let glyphs = stage.fonts.measure(text, look.font) * look.size;
    if look.spacing == 0.0 {
        glyphs
    } else {
        (glyphs + look.spacing * text.chars().count() as f64).max(0.0)
    }
}

/// The height of a line above and below its baseline.
fn line_box(spans: &[Span], strut: &Look) -> (f64, f64) {
    let one = |look: &Look| {
        let (above, below) = look.line;
        (
            (above * look.size + look.rise).max(0.0),
            (below * look.size - look.rise).max(0.0),
        )
    };
    let visible = spans.iter().filter(|span| !span.text.is_empty());
    visible
        .map(|span| one(&span.look))
        .reduce(|a, b| (a.0.max(b.0), a.1.max(b.1)))
        .unwrap_or_else(|| one(strut))
}

/// The lines of one hard line: the spans, the width and the added indent.
type Filled = Vec<(Vec<Span>, f64, f64)>;

struct Filler {
    start: f64,
    limit: f64,
    /// The added indent of the first line.
    first: f64,
    wrap: bool,
    lines: Filled,
    spans: Vec<Span>,
    used: f64,
}

impl Filler {
    fn fill(&mut self, stage: &mut Stage, pieces: &[Piece]) {
        let mut text = String::new();
        let mut looks = Vec::new();
        for piece in pieces {
            if let Piece::Text(part, look) = piece {
                text.push_str(part);
                looks.push((text.len(), *look));
            }
        }
        let mut from = 0;
        let breaks: Vec<usize> = if self.wrap {
            line_break_opportunities_with(&text, LineBreakStrictness::Normal, WordBreak::Normal)
                .into_iter()
                .map(|at| at.offset)
                .collect()
        } else {
            vec![text.len()]
        };
        for to in breaks {
            if let Some(chunk) = text.get(from..to) {
                self.push(stage, chunk, from, &looks);
            }
            from = to;
        }
        self.end_line();
    }

    fn room(&self) -> f64 {
        self.limit - self.first - self.used
    }

    /// Adds the text up to the next line break opportunity.
    fn push(&mut self, stage: &mut Stage, chunk: &str, from: usize, looks: &[(usize, Look)]) {
        let parts = styled(chunk, from, looks);
        if self.wrap && !chunk.contains('\t') {
            let mut width = 0.0;
            let mut left = chunk.trim_end().len();
            for (part, look) in &parts {
                let part = part.get(..left.min(part.len())).unwrap_or(part);
                left -= part.len();
                width += advance(stage, part, look);
            }
            if width > self.room() + 0.01 {
                if !self.spans.is_empty() {
                    self.end_line();
                }
                if width > self.room() + 0.01 {
                    self.push_clusters(stage, &parts);
                    return;
                }
            }
        }
        for (part, look) in parts {
            let mut fields = part.split('\t');
            if let Some(field) = fields.next() {
                self.add(stage, field, look, None);
            }
            for field in fields {
                let at = self.start + self.first + self.used;
                let stop = ((at / TAB).floor() + 1.0) * TAB - self.start - self.first;
                self.used = stop;
                self.add(stage, field, look, Some(stop));
            }
        }
    }

    /// Adds a word that is wider than a line, one character at a time.
    fn push_clusters(&mut self, stage: &mut Stage, parts: &[(&str, Look)]) {
        for (part, look) in parts {
            for cluster in grapheme_clusters(part) {
                let width = advance(stage, cluster, look);
                if width > self.room() + 0.01 && !self.spans.is_empty() && cluster != " " {
                    self.end_line();
                }
                self.add(stage, cluster, *look, None);
            }
        }
    }

    fn add(&mut self, stage: &mut Stage, text: &str, look: Look, tab: Option<f64>) {
        if text.is_empty() && tab.is_none() {
            return;
        }
        self.used += advance(stage, text, &look);
        match self.spans.last_mut() {
            Some(span) if tab.is_none() && span.look == look => span.text.push_str(text),
            _ => self.spans.push(Span {
                text: text.to_owned(),
                look,
                tab,
            }),
        }
    }

    fn end_line(&mut self) {
        let mut spans = std::mem::take(&mut self.spans);
        // The space at a line break takes no room.
        while self.wrap
            && let Some(span) = spans.last_mut()
        {
            let kept = span.text.trim_end_matches(' ').len();
            span.text.truncate(kept);
            if !span.text.is_empty() || span.tab.is_some() {
                break;
            }
            spans.pop();
        }
        self.lines.push((spans, self.used, self.first));
        (self.used, self.first) = (0.0, 0.0);
    }
}

/// Splits a part of a text at the changes of its look. `looks` has the end of
/// each look in the text.
fn styled<'t>(chunk: &'t str, from: usize, looks: &[(usize, Look)]) -> Vec<(&'t str, Look)> {
    let mut out = Vec::new();
    let mut at = 0;
    let first = looks.partition_point(|(end, _)| *end <= from);
    for &(end, look) in looks.get(first..).unwrap_or_default() {
        let to = (end - from).min(chunk.len());
        if let Some(part) = chunk.get(at..to).filter(|part| !part.is_empty()) {
            out.push((part, look));
        }
        at = to;
        if at >= chunk.len() {
            break;
        }
    }
    out
}

/// What the structure tree gets for each paragraph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tagging {
    /// The text belongs to the innermost open element.
    Inside,
    /// Each paragraph with text gets an element of this type.
    Each(&'static str),
}

/// Draws the lines in `area`. The lines start at its top edge.
pub(crate) fn draw(stage: &mut Stage, laid: &Laid, area: Area, tagging: Tagging) {
    let mut open = None;
    for line in &laid.lines {
        if let Tagging::Each(tag) = tagging
            && open != Some(line.para)
            && !line.spans.is_empty()
        {
            if open.is_some() {
                stage.tags.end();
            }
            stage.tags.begin(tag);
            open = Some(line.para);
        }
        draw_line(stage, line, area);
    }
    if open.is_some() {
        stage.tags.end();
    }
}

fn draw_line(stage: &mut Stage, line: &Line, area: Area) {
    let y = area.y + line.baseline;
    let rtl = line.dir == Direction::Rtl;
    let (start, room) = line.frame;
    let left = if rtl {
        area.right() - start - room
    } else {
        area.x + start
    };
    let widths: Vec<f64> = line
        .spans
        .iter()
        .map(|span| advance(stage, &span.text, &span.look))
        .collect();
    let used = line
        .spans
        .iter()
        .zip(&widths)
        .fold(0.0, |at, (span, width)| span.tab.unwrap_or(at) + width);
    let free = room - used;
    let spaces: usize = line
        .spans
        .iter()
        .map(|span| span.text.matches(' ').count())
        .sum();
    let (shift, stretch) = match line.align {
        Align::Center => (free / 2.0, 0.0),
        Align::End if !rtl => (free, 0.0),
        Align::Start if rtl => (free, 0.0),
        Align::Right => (free, 0.0),
        Align::Justify if free > 0.0 && spaces > 0 => (0.0, free / spaces as f64),
        Align::Justify if rtl => (free, 0.0),
        _ => (0.0, 0.0),
    };
    if let Some((text, look, at)) = &line.label {
        let width = advance(stage, text, look);
        let x = if rtl {
            area.right() - at - width
        } else {
            area.x + at
        };
        stage.mark(Mark::Content);
        stage.text(text, look, (x, y), width, line.dir);
    }
    let mut at = left + shift;
    for (index, text, dir) in visual(line) {
        let Some(span) = line.spans.get(index) else {
            continue;
        };
        if let Some(tab) = span.tab.filter(|_| !rtl) {
            at = left + tab;
        }
        if stretch > 0.0 {
            for word in text.split_inclusive(' ') {
                let width = advance(stage, word, &span.look);
                draw_text(stage, word, &span.look, (at, y), width, dir);
                at += width + if word.ends_with(' ') { stretch } else { 0.0 };
            }
        } else {
            let width = advance(stage, text, &span.look);
            draw_text(stage, text, &span.look, (at, y), width, dir);
            at += width;
        }
    }
}

fn draw_text(
    stage: &mut Stage,
    text: &str,
    look: &Look,
    (x, y): (f64, f64),
    width: f64,
    dir: Direction,
) {
    if text.is_empty() {
        return;
    }
    let link = look.link.filter(|_| stage.takes_links());
    let Some(link) = link else {
        stage.mark(Mark::Content);
        stage.text(text, look, (x, y), width, dir);
        return;
    };
    let elem = stage.tags.create("Link", stage.tags.top());
    stage.mark(Mark::Elem(elem));
    stage.text(text, look, (x, y), width, dir);
    let area = Area::new(x, y - look.size, width, look.size * 1.25);
    stage.link(elem, link, text, area);
}

/// The parts of a line in visual order: the span, the text and the direction.
fn visual(line: &Line) -> Vec<(usize, &str, Direction)> {
    let rtl =
        line.dir == Direction::Rtl || line.spans.iter().any(|span| span.text.chars().any(is_rtl));
    let logical = line.spans.iter().enumerate();
    if !rtl {
        return logical
            .map(|(index, span)| (index, span.text.as_str(), Direction::Ltr))
            .collect();
    }
    let text: String = line.spans.iter().map(|span| span.text.as_str()).collect();
    let mut out = Vec::new();
    for run in reorder_bidi(&text, Some(line.dir)) {
        let mut parts = Vec::new();
        let mut start = 0;
        for (index, span) in line.spans.iter().enumerate() {
            let from = run.range.start.max(start) - start;
            let to = run.range.end.saturating_sub(start).min(span.text.len());
            if let Some(part) = span.text.get(from..to).filter(|part| !part.is_empty()) {
                parts.push((index, part, run.direction));
            }
            start += span.text.len();
        }
        if run.direction == Direction::Rtl {
            parts.reverse();
        }
        out.extend(parts);
    }
    out
}

/// The changes that a text box makes to the sizes of its text.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Fit {
    pub(crate) font: f64,
    pub(crate) line: f64,
}

impl Fit {
    pub(crate) const NONE: Self = Self {
        font: 1.0,
        line: 1.0,
    };
}

/// The paragraphs of a story without its tables.
pub(crate) fn story_paras(stage: &mut Stage, story: StoryId, fit: Fit) -> Result<Vec<Para>> {
    let scene = stage.scene;
    let mut paras = Vec::new();
    for item in scene.story(story).items() {
        if let Content::Para { para } = item {
            paras.push(source_para(stage, scene.para(*para), fit)?);
        }
    }
    Ok(paras)
}

/// Reads a paragraph of the scene.
pub(crate) fn source_para(stage: &mut Stage, source: &Paragraph, fit: Fit) -> Result<Para> {
    let scene = stage.scene;
    let format = scene.para_format(source.format);
    let strut = stage.look(scene.run_format(source.mark), fit.font)?;
    let align = match format.align {
        SourceAlign::Center => Align::Center,
        SourceAlign::End => Align::End,
        SourceAlign::Both | SourceAlign::Distribute => Align::Justify,
        _ => Align::Start,
    };
    let mut para = Para::new(align, strut);
    para.dir = (format.direction == weavon_scene::Direction::Rtl).then_some(Direction::Rtl);
    let mut fields: Vec<Field> = Vec::new();
    let mut link = None;
    for run in &source.runs {
        let hidden = fields.iter().any(|field| !field.shows_result);
        let format = scene.run_format(run.format);
        let text = match &run.kind {
            RunKind::Text { text } if !hidden && !format.hidden => {
                if format.caps || format.small_caps {
                    text.as_str().to_uppercase()
                } else {
                    text.as_str().to_owned()
                }
            }
            RunKind::Tab | RunKind::PositionalTab { .. } if !hidden => "\t".to_owned(),
            RunKind::Break { .. } if !hidden => {
                para.pieces.push(Piece::Break);
                continue;
            }
            RunKind::FieldBegin { instruction, kind } => {
                let value = (!hidden).then(|| field_value(stage, instruction, *kind));
                let value = value.flatten();
                fields.push(Field {
                    shows_result: false,
                    computed: value.is_some(),
                });
                value.unwrap_or_default()
            }
            RunKind::FieldSeparate => {
                if let Some(field) = fields.last_mut() {
                    field.shows_result = !field.computed;
                }
                continue;
            }
            RunKind::FieldEnd => {
                fields.pop();
                continue;
            }
            RunKind::HyperlinkStart {
                target: LinkTarget::External { url },
            } if accepts_link(url) => {
                link = Some(stage.links.len());
                stage.links.push(url.to_string());
                continue;
            }
            RunKind::HyperlinkEnd => {
                link = None;
                continue;
            }
            _ => continue,
        };
        if !text.is_empty() {
            let mut look = stage.look(format, fit.font)?;
            look.link = link;
            para.pieces.push(Piece::Text(text, look));
        }
    }
    let size = para
        .pieces
        .iter()
        .find_map(|piece| match piece {
            Piece::Text(_, look) => Some(look.size),
            Piece::Break => None,
        })
        .unwrap_or(strut.size);
    para.before = space(format.space_before, size) * fit.line;
    para.after = space(format.space_after, size) * fit.line;
    para.start = indent(format.start, size).max(0.0);
    para.end = indent(format.end, size).max(0.0);
    para.first_line = indent(format.first_line, size).max(-para.start);
    para.line = match format.line {
        LineSpacing::Auto { lines } => {
            LineRule::Multiple(f64::from(lines.get()) / 240.0 * fit.line)
        }
        LineSpacing::AtLeast { length } => LineRule::AtLeast(points(length)),
        LineSpacing::Exact { length } => LineRule::Exact(points(length.get()) * fit.font),
        _ => LineRule::Multiple(1.0),
    };
    if let Some(label) = source.list.as_ref().filter(|mark| !mark.text.is_empty()) {
        let mut look = match para.pieces.first() {
            Some(Piece::Text(_, look)) => *look,
            _ => strut,
        };
        (look.underline, look.strike, look.link) = (false, false, None);
        para.label = Some((label.text.to_string(), look));
    }
    Ok(para)
}

struct Field {
    shows_result: bool,
    computed: bool,
}

/// The value of a field that the layout knows better than the file.
fn field_value(stage: &mut Stage, instruction: &str, kind: FieldKind) -> Option<String> {
    match kind {
        FieldKind::Page => return Some(stage.page_number.to_string()),
        FieldKind::NumPages | FieldKind::SectionPages => {
            return Some(stage.page_count.to_string());
        }
        _ => {}
    }
    let name = instruction.split_whitespace().next()?;
    let date = name.eq_ignore_ascii_case("DATE");
    if !date && !name.eq_ignore_ascii_case("TIME") {
        return None;
    }
    let seconds = weavon_core::shared::archive_timestamp(stage.context);
    let (year, month, day) = weavon_core::shared::civil_date(seconds.div_euclid(86_400));
    let minutes = seconds.rem_euclid(86_400) / 60;
    Some(if date {
        format!("{year:04}-{month:02}-{day:02}")
    } else {
        format!("{:02}:{:02}", minutes / 60, minutes % 60)
    })
}

fn space(space: Space, size: f64) -> f64 {
    match space {
        Space::Abs { length } => points(length),
        Space::Lines { lines } => f64::from(lines.get()) / 100.0 * size * 1.2,
        _ => 0.0,
    }
}

fn indent(indent: Indent, size: f64) -> f64 {
    match indent {
        Indent::Abs { length } => signed_points(length),
        Indent::Chars { chars } => f64::from(chars.get()) / 100.0 * size,
        _ => 0.0,
    }
}
