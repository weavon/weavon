//! The boxes of a page: lines of text, paths, images and annotations.

use std::slice;

use super::fingerprint::Hash;
use super::{BoxKind, BoxSide};
use crate::geometry::{Point, Rect};
use crate::page::{
    Annotation, AnnotationKind, Color, GlyphRun, Page, PageImage, PageItem, PathOp, VectorPath,
    WritingDirection,
};
use crate::sort::{sort_by_keys, total_cmp_key};

/// The part of the lower line that two runs of one line share.
const SAME_LINE: f32 = 0.6;
/// The gap, in font sizes, that ends a line of text.
const COLUMN_GAP: f32 = 1.5;
/// The gap, in font sizes, that is a space between two words.
const SPACE_GAP: f32 = 0.15;
/// The words of a line that count for its pair.
const LINE_WORDS: usize = 128;

/// A box to compare. Two boxes with equal `content` show the same text,
/// shape, image or target.
pub(super) struct PageBox {
    pub(super) kind: BoxKind,
    pub(super) bbox: Rect,
    pub(super) text: Option<String>,
    pub(super) items: Vec<u32>,
    pub(super) content: u64,
    pub(super) style: u64,
    pub(super) one_style: bool,
    /// The [`LINE_WORDS`] smallest hashes of the words of the text, sorted.
    pub(super) words: Vec<u64>,
    /// One bit for each hash in `words`. Two boxes with no common bit have no
    /// common hash.
    pub(super) word_bits: u64,
}

impl PageBox {
    pub(super) fn side(&self) -> BoxSide {
        BoxSide {
            bbox: self.bbox,
            text: self.text.clone(),
            items: self.items.clone(),
        }
    }
}

pub(super) fn page_boxes(page: &Page) -> Vec<PageBox> {
    let mut out = Vec::new();
    let mut runs: Vec<(u32, &GlyphRun)> = Vec::new();
    for (index, item) in page.items.iter().enumerate() {
        let index = index as u32;
        if !item.is_ink() {
            continue;
        }
        match item {
            PageItem::GlyphRun(run) => runs.push((index, run)),
            PageItem::Path(path) => out.push(path_box(index, path)),
            PageItem::Image(image) => out.push(image_box(index, image)),
        }
    }
    text_lines(runs, &mut out);
    for (index, annotation) in page.annotations.iter().enumerate() {
        if !annotation.hidden {
            out.push(annotation_box(index as u32, annotation));
        }
    }
    out
}

/// `true` for a run whose text goes from left to right.
fn is_upright(run: &GlyphRun) -> bool {
    let [_, b, c, _, _, _] = run.transform.coefficients();
    let level = b.abs() < 1e-3 && c.abs() < 1e-3;
    level && run.direction == WritingDirection::HorizontalLtr
}

/// Joins the runs of each line, so that the way a file splits its text does
/// not count.
fn text_lines(mut runs: Vec<(u32, &GlyphRun)>, out: &mut Vec<PageBox>) {
    runs.retain(|(_, run)| !run.text.trim().is_empty());
    let (mut level, turned): (Vec<_>, Vec<_>) =
        runs.into_iter().partition(|(_, run)| is_upright(run));
    sort_by_keys(
        &mut level,
        &[&|(_, run)| total_cmp_key(run.bbox.center().y())],
    );
    let mut line: Vec<(u32, &GlyphRun)> = Vec::new();
    for next in level {
        let same_line = line.first().is_none_or(|(_, first)| {
            let (a, b) = (first.bbox, next.1.bbox);
            let common = a.y1().min(b.y1()) - a.y0().max(b.y0());
            common >= SAME_LINE * a.height().min(b.height())
        });
        if !same_line {
            finish_line(&mut line, out);
        }
        line.push(next);
    }
    finish_line(&mut line, out);
    for run in turned {
        out.extend(text_box(&[run]));
    }
}

/// Splits a line at each wide gap, for example between two columns.
fn finish_line(line: &mut Vec<(u32, &GlyphRun)>, out: &mut Vec<PageBox>) {
    sort_by_keys(line, &[&|(_, run)| total_cmp_key(run.bbox.x0())]);
    let near = |a: &(u32, &GlyphRun), b: &(u32, &GlyphRun)| {
        let size = a.1.font_size.max(b.1.font_size).max(1.0);
        b.1.bbox.x0() - a.1.bbox.x1() <= COLUMN_GAP * size
    };
    out.extend(line.chunk_by(near).filter_map(text_box));
    line.clear();
}

fn text_box(runs: &[(u32, &GlyphRun)]) -> Option<PageBox> {
    let (_, first) = runs.first()?;
    let mut text = String::new();
    let mut bbox = first.bbox;
    let mut end = first.bbox.x0();
    let mut style = Hash::new();
    let mut last_style = None;
    let mut styles = 0;
    for (_, run) in runs {
        let gap = run.bbox.x0() - end;
        let is_spaced = text.ends_with(char::is_whitespace) || run.text.starts_with(' ');
        if !text.is_empty() && !is_spaced && gap > SPACE_GAP * run.font_size {
            text.push(' ');
        }
        let own = run_style(run);
        if last_style != Some(own) {
            let letters = text.chars().filter(|c| !c.is_whitespace()).count();
            style = style.number(letters as u64).number(own);
            last_style = Some(own);
            styles += 1;
        }
        text.push_str(&run.text);
        end = end.max(run.bbox.x1());
        bbox = bbox.union(run.bbox).unwrap_or(bbox);
    }
    let words: Vec<&str> = text.split_whitespace().collect();
    let text = words.join(" ");
    let mut hashes: Vec<u64> = words
        .iter()
        .map(|word| Hash::new().bytes(word.as_bytes()).finish())
        .collect();
    crate::sort::sort_u64(&mut hashes);
    hashes.truncate(LINE_WORDS);
    Some(PageBox {
        kind: BoxKind::Text,
        bbox,
        content: Hash::new().number(1).bytes(text.as_bytes()).finish(),
        style: style.finish(),
        one_style: styles == 1,
        text: Some(text),
        items: runs.iter().map(|(index, _)| *index).collect(),
        word_bits: hashes.iter().fold(0, |bits, hash| bits | 1 << (hash % 64)),
        words: hashes,
    })
}

fn run_style(run: &GlyphRun) -> u64 {
    // A subset font has a random prefix, as in `ABCDEF+Serif`.
    let name = match run.font.split_once('+') {
        Some((prefix, name)) if prefix.len() == 6 => name,
        _ => run.font.as_str(),
    };
    let hash = Hash::new().bytes(name.as_bytes()).length(run.font_size);
    let hash = color(hash, run.color).length(run.opacity);
    hash.number(run.render_mode.to_pdf().into()).finish()
}

fn color(hash: Hash, color: Color) -> Hash {
    match color {
        Color::Transparent => hash.number(0),
        Color::Gray { level } => hash.bytes(&[level]),
        Color::Rgba { r, g, b, a } => hash.bytes(&[r, g, b, a]),
        Color::Cmyk { c, m, y, k } => hash.bytes(&[c, m, y, k, 0]),
    }
}

fn path_box(index: u32, path: &VectorPath) -> PageBox {
    let (x, y) = (path.bbox.x0(), path.bbox.y0());
    let (width, height) = (path.bbox.width(), path.bbox.height());
    // The shape is the points in parts of the box, so that a wider rule is
    // the same shape with a new size.
    let part = |value: f32, start: f32, size: f32| {
        if size > 0.5 {
            ((value - start) / size * 50.0).round() as i64 as u64
        } else {
            0
        }
    };
    let mut content = Hash::new().number(2);
    for op in &path.ops {
        let cubic;
        let (kind, points): (u64, &[Point]) = match op {
            PathOp::MoveTo { to } => (1, slice::from_ref(to)),
            PathOp::LineTo { to } => (2, slice::from_ref(to)),
            &PathOp::CubicTo { c1, c2, to } => {
                cubic = [c1, c2, to];
                (3, &cubic)
            }
            PathOp::Close => (4, &[]),
        };
        content = content.number(kind);
        for point in points {
            content = content.number(part(point.x(), x, width));
            content = content.number(part(point.y(), y, height));
        }
    }
    let mut style = Hash::new();
    if let Some(fill) = &path.fill {
        style = color(style.number(1), fill.color).length(fill.opacity);
        style = style.number(fill.rule as u64);
    }
    if let Some(stroke) = &path.stroke {
        style = color(style.number(2), stroke.color).length(stroke.opacity);
        style = style.length(stroke.width);
        style = stroke
            .dash
            .iter()
            .fold(style, |style, &dash| style.length(dash));
    }
    PageBox {
        kind: BoxKind::Path,
        bbox: path.bbox,
        text: None,
        items: vec![index],
        content: content.finish(),
        style: style.finish(),
        one_style: true,
        words: Vec::new(),
        word_bits: 0,
    }
}

fn image_box(index: u32, image: &PageImage) -> PageBox {
    let content = Hash::new().number(3).bytes(image.key.as_bytes());
    let content = content
        .number(image.width.into())
        .number(image.height.into());
    PageBox {
        kind: BoxKind::Image,
        bbox: image.bbox,
        text: None,
        items: vec![index],
        content: content.finish(),
        style: 0,
        one_style: true,
        words: Vec::new(),
        word_bits: 0,
    }
}

fn annotation_box(index: u32, annotation: &Annotation) -> PageBox {
    let kind = match &annotation.kind {
        AnnotationKind::Link => "link",
        AnnotationKind::Widget => "widget",
        AnnotationKind::TextNote => "note",
        AnnotationKind::Highlight => "highlight",
        AnnotationKind::Redaction => "redaction",
        AnnotationKind::Other { subtype } => subtype,
    };
    let texts = [
        &annotation.field_name,
        &annotation.field_value,
        &annotation.contents,
        &annotation.uri,
    ];
    let mut content = Hash::new().number(4).bytes(kind.as_bytes());
    for text in texts {
        content = content.bytes(text.as_deref().unwrap_or("").as_bytes());
    }
    let page = annotation.dest_page.map_or(0, |page| page.get());
    content = content.number(page.into());
    let [_, value, note, uri] = texts;
    let target = || (page > 0).then(|| format!("page {page}"));
    let shown = value
        .clone()
        .or_else(|| note.clone())
        .or_else(|| uri.clone());
    PageBox {
        kind: BoxKind::Annotation,
        bbox: annotation.bbox,
        text: shown.or_else(target),
        items: vec![index],
        content: content.finish(),
        style: 0,
        one_style: true,
        words: Vec::new(),
        word_bits: 0,
    }
}
