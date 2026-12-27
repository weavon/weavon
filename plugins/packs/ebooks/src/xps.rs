use std::collections::BTreeMap;
use std::ops::Range;

use weavon_archive::xml::XmlElement;
use weavon_ast::{Attr, Block, Inline, Meta, MetaValue, Target};
use weavon_plugin_kit::doc::{DocumentWriter, concat, copy, meta_text, push_words, trim_end};
use weavon_plugin_kit::text::split;
use weavon_plugin_kit::work::{Kept, can_find_name, can_hold, check_fuel, push, sort_by};
use weavon_plugin_kit::zip::Archive;
use weavon_plugin_sdk::{Failure, Output, fueled, has_room, proceed};

use crate::meta::insert_values;
use crate::{MAX_GLYPH_RUNS, MAX_INLINES, MAX_PAGES, MAX_XML_BYTES, is_space, xml};

const NAMESPACES: [&str; 2] = [
    "http://schemas.microsoft.com/xps/2005/06",
    "http://schemas.openxps.org/oxps/v1.0",
];
const FIXED_REPRESENTATION: [&str; 2] = [
    "http://schemas.microsoft.com/xps/2005/06/fixedrepresentation",
    "http://schemas.openxps.org/oxps/v1.0/fixedrepresentation",
];
const DOCUMENT_STRUCTURE: [&str; 2] = [
    "http://schemas.microsoft.com/xps/2005/06/documentstructure",
    "http://schemas.openxps.org/oxps/v1.0/documentstructure",
];
const STORY_FRAGMENTS: [&str; 2] = [
    "http://schemas.microsoft.com/xps/2005/06/storyfragments",
    "http://schemas.openxps.org/oxps/v1.0/storyfragments",
];
const CORE_PROPERTIES: [&str; 2] = [
    "http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties",
    "http://schemas.openxps.org/oxps/v1.0/metadata/core-properties",
];
const CORE_FIELDS: [(&str, &str); 5] = [
    ("title", "title"),
    ("subject", "subject"),
    ("description", "description"),
    ("language", "lang"),
    ("created", "date"),
];
const PACKAGE_RELS: &str = "_rels/.rels";
const DEFAULT_ADVANCE_EMS: f64 = 0.5;
const INDICES_ADVANCE_PER_EM: f64 = 100.0;
const LINE_TOLERANCE_EMS: f64 = 0.5;
const WORD_GAP_EMS: f64 = 0.25;
const PARAGRAPH_GAP_EMS: f64 = 1.5;
const FONT_SIZE_CHANGE: f64 = 1.2;

/// Tells whether the package relationships of `archive` name a fixed
/// document sequence. Part names are only recommendations (ECMA-388 9.2).
pub(crate) fn is_package(archive: &mut Archive<'_>) -> Result<bool, Failure> {
    let Some(bytes) = read_optional_part(archive, PACKAGE_RELS)? else {
        return Ok(false);
    };
    match xml::parse(&bytes) {
        Ok(tree) => Ok(!targets(tree.root(), "", &FIXED_REPRESENTATION)?.is_empty()),
        Err(Failure::Malformed) => Ok(false),
        Err(failure) => Err(failure),
    }
}

fn resolve(base: &str, target: &str) -> Option<String> {
    const UNITS_PER_BYTE: u64 = 300;
    /// Each part of a name has its own memory.
    const MEMORY_PER_BYTE: usize = 32;
    let bytes = base.len() + target.len();
    if !proceed(bytes as u64 * UNITS_PER_BYTE) || !can_hold(bytes * MEMORY_PER_BYTE) {
        return None;
    }
    let target = target.split(['#', '?']).next().unwrap_or_default().trim();
    if target.is_empty() || target.contains("://") {
        return None;
    }
    let mut parts: Vec<String> = Vec::new();
    if !target.starts_with('/') {
        parts.extend(base.split('/').map(str::to_owned));
        parts.pop();
    }
    for part in target.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(percent_decode(part)),
        }
    }
    parts.retain(|part| !part.is_empty());
    (!parts.is_empty()).then(|| parts.join("/"))
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while let Some(&byte) = bytes.get(index) {
        let hex = bytes
            .get(index + 1..index + 3)
            .filter(|_| byte == b'%')
            .and_then(|pair| std::str::from_utf8(pair).ok())
            .and_then(|pair| u8::from_str_radix(pair, 16).ok());
        match hex {
            Some(value) => {
                out.push(value);
                index += 3;
            }
            None => {
                out.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_owned())
}

/// Reads the part `name` from one entry or from its interleaved pieces
/// (ECMA-388 17.1.3).
fn read_optional_part(archive: &mut Archive<'_>, name: &str) -> Result<Option<Vec<u8>>, Failure> {
    if let Some(index) = archive.find(name) {
        return archive.read(index, MAX_XML_BYTES).map(Some);
    }
    let mut bytes = Vec::new();
    for number in 0.. {
        let start = concat(&[name, "/[", &number.to_string()]);
        let piece = archive.find(&concat(&[&start, "].piece"]));
        let last = archive.find(&concat(&[&start, "].last.piece"]));
        let index = match piece.or(last) {
            Some(index) => index,
            None if number == 0 => return Ok(None),
            None => return Err(Failure::Malformed),
        };
        let left = MAX_XML_BYTES - bytes.len() as u64;
        let piece = archive.read(index, left)?;
        if !has_room(bytes.try_reserve(piece.len())) {
            return Err(Failure::Limit);
        }
        bytes.extend_from_slice(&piece);
        if last.is_some() {
            break;
        }
    }
    Ok(Some(bytes))
}

fn read_part(archive: &mut Archive<'_>, name: &str) -> Result<Vec<u8>, Failure> {
    read_optional_part(archive, name)?.ok_or(Failure::Malformed)
}

fn relationships(
    archive: &mut Archive<'_>,
    part: &str,
    types: &[&str],
) -> Result<Kept<Vec<String>>, Failure> {
    let rels = match part.rsplit_once('/') {
        Some((folder, file)) => concat(&[folder, "/_rels/", file, ".rels"]),
        None if part.is_empty() => PACKAGE_RELS.to_owned(),
        None => concat(&["_rels/", part, ".rels"]),
    };
    let Some(bytes) = read_optional_part(archive, &rels)? else {
        return Ok(Kept::default());
    };
    targets(xml::parse(&bytes)?.root(), part, types)
}

fn targets(root: &XmlElement, part: &str, types: &[&str]) -> Result<Kept<Vec<String>>, Failure> {
    let mut targets = Kept::new(Vec::new());
    for relationship in xml::children(root, "Relationship") {
        let kind = xml::attr(relationship, "Type").unwrap_or_default();
        let external = xml::attr(relationship, "TargetMode") == Some("External");
        if types.contains(&kind) && !external {
            let target = xml::attr(relationship, "Target").unwrap_or_default();
            push(
                &mut targets,
                resolve(part, target).ok_or(Failure::Malformed)?,
            )?;
        }
    }
    Ok(targets)
}

fn read_xml(archive: &mut Archive<'_>, part: &str, local: &str) -> Result<xml::Document, Failure> {
    let tree = xml::parse(&read_part(archive, part)?)?;
    if xml::is(tree.root(), &NAMESPACES, local) {
        Ok(tree)
    } else {
        Err(Failure::Malformed)
    }
}

fn sources(
    archive: &mut Archive<'_>,
    part: &str,
    root: &str,
    local: &str,
) -> Result<Kept<Vec<String>>, Failure> {
    let tree = read_xml(archive, part, root)?;
    let mut sources = Kept::new(Vec::new());
    for child in xml::children(tree.root(), local) {
        let source = xml::attr(child, "Source").unwrap_or_default();
        push(
            &mut sources,
            resolve(part, source).ok_or(Failure::Malformed)?,
        )?;
    }
    Ok(sources)
}

fn core_properties(archive: &mut Archive<'_>) -> Result<Kept<Meta>, Failure> {
    let mut meta = Kept::new(Meta::default());
    let parts = relationships(archive, "", &CORE_PROPERTIES)?;
    let Some(part) = parts.first() else {
        return Ok(meta);
    };
    let tree = xml::parse(&read_part(archive, part)?)?;
    let root = tree.root();
    for (local, key) in CORE_FIELDS {
        let text = xml::child(root, local).map(xml::text).unwrap_or_default();
        match key {
            "lang" | "date" if !text.is_empty() => {
                meta.insert(key, MetaValue::MetaString(text.into()));
            }
            _ => {
                if let Some(value) = meta_text(&text) {
                    meta.insert(key, value);
                }
            }
        }
    }
    let mut creators = Kept::new(Vec::new());
    for creator in xml::children(root, "creator") {
        for creator in split(&xml::all_text(creator), ";").filter_map(meta_text) {
            push(&mut creators, creator)?;
        }
    }
    insert_values(&mut meta, "author", Kept::into_inner(creators));
    Ok(meta)
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Matrix([f64; 6]);

impl Matrix {
    const IDENTITY: Matrix = Matrix([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);

    fn parse(text: &str) -> Result<Matrix, Failure> {
        let mut values = [0.0; 6];
        let mut numbers = text
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|part| !part.is_empty());
        for value in &mut values {
            *value = number(numbers.next())?;
        }
        if numbers.next().is_some() {
            return Err(Failure::Malformed);
        }
        Ok(Matrix(values))
    }

    fn then(self, outer: Matrix) -> Matrix {
        let [a11, a12, a21, a22, adx, ady] = self.0;
        let [b11, b12, b21, b22, bdx, bdy] = outer.0;
        Matrix([
            a11 * b11 + a12 * b21,
            a11 * b12 + a12 * b22,
            a21 * b11 + a22 * b21,
            a21 * b12 + a22 * b22,
            adx * b11 + ady * b21 + bdx,
            adx * b12 + ady * b22 + bdy,
        ])
    }

    fn apply(self, x: f64, y: f64) -> (f64, f64) {
        let [m11, m12, m21, m22, dx, dy] = self.0;
        (x * m11 + y * m21 + dx, x * m12 + y * m22 + dy)
    }

    fn x_scale(self) -> f64 {
        self.0[0].hypot(self.0[1])
    }

    fn y_scale(self) -> f64 {
        self.0[2].hypot(self.0[3])
    }
}

fn number(text: Option<&str>) -> Result<f64, Failure> {
    text.and_then(|text| text.trim().parse::<f64>().ok())
        .filter(|value| value.is_finite())
        .ok_or(Failure::Malformed)
}

fn is_resource_reference(value: &str) -> bool {
    value.trim_start().starts_with('{')
}

fn unescape_unicode_string(text: &str) -> &str {
    text.strip_prefix("{}").unwrap_or(text)
}

fn render_transform(element: &XmlElement) -> Result<Matrix, Failure> {
    if let Some(text) = xml::attr(element, "RenderTransform") {
        return if is_resource_reference(text) {
            Ok(Matrix::IDENTITY)
        } else {
            Matrix::parse(text)
        };
    }
    let property = concat(&[&element.name.local, ".RenderTransform"]);
    let matrix = xml::child(element, &property)
        .and_then(|property| xml::child(property, "MatrixTransform"))
        .and_then(|transform| xml::attr(transform, "Matrix"));
    matrix.map_or(Ok(Matrix::IDENTITY), Matrix::parse)
}

#[derive(Debug)]
struct Run {
    x: f64,
    y: f64,
    em: f64,
    width: f64,
    text: String,
    link: Option<String>,
}

type Names = BTreeMap<String, Range<usize>>;

fn advance(indices: &str, chars: usize) -> f64 {
    let mut given = 0.0;
    let mut glyphs = 0;
    for entry in split(indices, ";") {
        glyphs += 1;
        let entry = entry.rsplit_once(')').map_or(entry, |(_, rest)| rest);
        let advance = entry.split(',').nth(1).map(str::trim).unwrap_or_default();
        match advance.parse::<f64>() {
            Ok(value) if value.is_finite() => given += value / INDICES_ADVANCE_PER_EM,
            _ => given += DEFAULT_ADVANCE_EMS,
        }
    }
    let rest = chars.saturating_sub(glyphs) as f64;
    given + rest * DEFAULT_ADVANCE_EMS
}

fn glyph_run(element: &XmlElement, transform: Matrix) -> Result<Option<Run>, Failure> {
    let text = xml::attr(element, "UnicodeString").unwrap_or_default();
    let text = unescape_unicode_string(text);
    if text.trim_matches(is_space).is_empty() {
        return Ok(None);
    }
    let transform = render_transform(element)?.then(transform);
    let origin_x = number(xml::attr(element, "OriginX"))?;
    let origin_y = number(xml::attr(element, "OriginY"))?;
    let size = number(xml::attr(element, "FontRenderingEmSize"))?;
    let (x, y) = transform.apply(origin_x, origin_y);
    let chars = text.chars().count();
    let advance = match xml::attr(element, "Indices") {
        Some(indices) if !indices.trim().is_empty() => advance(indices, chars),
        _ => chars as f64 * DEFAULT_ADVANCE_EMS,
    };
    Ok(Some(Run {
        x,
        y,
        em: size.abs() * transform.y_scale(),
        width: advance * size.abs() * transform.x_scale(),
        text: copy(text),
        link: xml::attr(element, "FixedPage.NavigateUri").map(copy),
    }))
}

/// The parts of a page that have a text, and the runs of each part that has a name.
#[derive(Default)]
struct Page {
    runs: Kept<Vec<Run>>,
    names: Kept<Names>,
}

/// An element that the page reads, with the rest of its children.
struct Level<'e, Children> {
    children: Children,
    transform: Matrix,
    name: Option<&'e str>,
    /// The number of runs before this element.
    start: usize,
}

impl Page {
    /// Reads `page` with a list of the open elements, because a call for each canvas in a
    /// canvas needs too much of the stack.
    fn read(&mut self, page: &XmlElement) -> Result<(), Failure> {
        let mut levels = vec![Level {
            children: xml::elements(page),
            transform: Matrix::IDENTITY,
            name: None,
            start: 0,
        }];
        while let Some(level) = levels.last_mut() {
            let transform = level.transform;
            let Some(child) = level.children.next() else {
                if let Some(level) = levels.pop() {
                    self.add_name(level.name, level.start);
                }
                continue;
            };
            check_values(child)?;
            let start = self.runs.len();
            match child.name.local.as_str() {
                "Glyphs" => {
                    if let Some(run) = glyph_run(child, transform)? {
                        if start == MAX_GLYPH_RUNS {
                            return Err(Failure::Limit);
                        }
                        push(&mut self.runs, run)?;
                    }
                    self.add_name(xml::attr(child, "Name"), start);
                }
                "Canvas" => levels.push(Level {
                    children: xml::elements(child),
                    transform: render_transform(child)?.then(transform),
                    name: xml::attr(child, "Name"),
                    start,
                }),
                "AlternateContent" => {
                    let branch = xml::child(child, "Fallback");
                    let branch = branch.or_else(|| xml::child(child, "Choice"));
                    levels.extend(branch.map(|branch| Level {
                        children: xml::elements(branch),
                        transform,
                        name: None,
                        start,
                    }));
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Gives the runs from `start` the name `name`.
    fn add_name(&mut self, name: Option<&str>, start: usize) {
        if let Some(name) = name
            && can_find_name(name.len())
        {
            let runs = start..self.runs.len();
            self.names.entry(copy(name)).or_insert(runs);
        }
    }
}

/// Asks the host for the fuel to read the attributes of `element`.
fn check_values(element: &XmlElement) -> Result<(), Failure> {
    const UNITS_PER_VALUE: u64 = 100;
    const UNITS_PER_BYTE: u64 = 200;
    check_fuel(element.attrs.len() as u64 * UNITS_PER_VALUE)?;
    let bytes: usize = element.attrs.iter().map(|(_, value)| value.len()).sum();
    check_fuel(bytes as u64 * UNITS_PER_BYTE)
}

/// A line of a page. Its runs are a part of the runs in the order of the lines.
struct Line {
    y: f64,
    em: f64,
    runs: Range<usize>,
}

fn line_groups(runs: &[&Run]) -> Result<Vec<Line>, Failure> {
    let mut lines: Vec<Line> = Vec::new();
    for (at, run) in fueled(runs).enumerate() {
        match lines.last_mut() {
            Some(line) if (run.y - line.y).abs() <= LINE_TOLERANCE_EMS * line.em.max(run.em) => {
                line.em = line.em.max(run.em);
                line.runs.end = at + 1;
            }
            _ => push(
                &mut lines,
                Line {
                    y: run.y,
                    em: run.em,
                    runs: at..at + 1,
                },
            )?,
        }
    }
    Ok(lines)
}

/// Puts `runs` in the order of the lines of a page.
fn lines(runs: &mut [&Run]) -> Result<Vec<Line>, Failure> {
    const UNITS_PER_COMPARE: u64 = 40;
    sort_by(runs, UNITS_PER_COMPARE, |a, b| {
        a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x))
    });
    let lines = line_groups(runs)?;
    for line in fueled(&lines) {
        let runs = runs.get_mut(line.runs.clone()).unwrap_or_default();
        sort_by(runs, UNITS_PER_COMPARE, |a, b| a.x.total_cmp(&b.x));
    }
    Ok(lines)
}

fn line_inlines(runs: &[&Run], inlines: &mut Vec<Inline>) {
    const UNITS_PER_BYTE: u64 = 20;
    let mut end: Option<f64> = None;
    for run in runs {
        if !proceed(run.text.len() as u64 * UNITS_PER_BYTE) {
            return;
        }
        if end.is_some_and(|end| run.x - end > WORD_GAP_EMS * run.em)
            && !matches!(inlines.last(), None | Some(Inline::Space))
        {
            // A failure stops the run, so no caller has to know it.
            let _ = push(inlines, Inline::Space);
        }
        match &run.link {
            Some(url) => {
                let mut words = Vec::new();
                push_words(&mut words, run.text.trim_matches(is_space));
                let target = Target::new(copy(url), "");
                let _ = push(inlines, Inline::link(Attr::default(), words, target));
            }
            None => push_words(inlines, &run.text),
        }
        end = Some(run.x + run.width);
    }
}

fn is_new_paragraph(previous: &Line, line: &Line) -> bool {
    let em = previous.em.max(line.em);
    let ratio = previous.em.max(line.em) / previous.em.min(line.em).max(f64::MIN_POSITIVE);
    line.y - previous.y > PARAGRAPH_GAP_EMS * em || ratio > FONT_SIZE_CHANGE
}

fn push_paragraphs(
    runs: &[&Run],
    lines: &[Line],
    is_new_paragraph: fn(&Line, &Line) -> bool,
    blocks: &mut Vec<Block>,
) -> Result<(), Failure> {
    let mut inlines = Kept::new(Vec::new());
    let mut previous: Option<&Line> = None;
    for line in fueled(lines) {
        if let Some(previous) = previous {
            trim_end(&mut inlines);
            if is_new_paragraph(previous, line) {
                push(blocks, Block::Para(std::mem::take(&mut *inlines)))?;
            } else {
                push(&mut inlines, Inline::SoftBreak)?;
            }
        }
        previous = Some(line);
        let runs = runs.get(line.runs.clone()).unwrap_or_default();
        line_inlines(runs, &mut inlines);
        if inlines.len() > MAX_INLINES {
            return Err(Failure::Limit);
        }
    }
    trim_end(&mut inlines);
    if !inlines.is_empty() {
        push(blocks, Block::Para(Kept::into_inner(inlines)))?;
    }
    Ok(())
}

fn page_blocks(element: &XmlElement, story: &[Vec<String>]) -> Result<Vec<Block>, Failure> {
    const UNITS_PER_RUN: u64 = 60;
    let mut page = Page::default();
    page.read(element)?;
    let Page { runs, names } = &mut page;
    check_fuel(runs.len() as u64 * UNITS_PER_RUN)?;
    let mut rest: Vec<Option<&Run>> = runs.iter().map(Some).collect();
    let mut blocks = Kept::new(Vec::new());
    for paragraph in fueled(story) {
        let mut ordered = Vec::new();
        let paragraph = paragraph.iter();
        let found = paragraph.take_while(|name| can_find_name(name.len()));
        for runs in found.filter_map(|name| names.remove(name)) {
            for run in fueled(rest.get_mut(runs).unwrap_or_default()) {
                if let Some(run) = run.take() {
                    push(&mut ordered, run)?;
                }
            }
        }
        let lines = line_groups(&ordered)?;
        push_paragraphs(&ordered, &lines, |_, _| false, &mut blocks)?;
    }
    let mut rest: Vec<&Run> = rest.into_iter().flatten().collect();
    let lines = lines(&mut rest)?;
    push_paragraphs(&rest, &lines, is_new_paragraph, &mut blocks)?;
    Ok(Kept::into_inner(blocks))
}

fn story_paragraphs(
    element: &XmlElement,
    in_paragraph: bool,
    paragraphs: &mut Vec<Vec<String>>,
) -> Result<(), Failure> {
    for child in xml::elements(element) {
        match child.name.local.as_str() {
            "NamedElement" => {
                let Some(name) = xml::attr(child, "NameReference") else {
                    continue;
                };
                match paragraphs.last_mut() {
                    Some(names) if in_paragraph => push(names, copy(name))?,
                    _ => push(paragraphs, vec![copy(name)])?,
                }
            }
            "Paragraph" if !in_paragraph => {
                push(paragraphs, Vec::new())?;
                story_paragraphs(child, true, paragraphs)?;
            }
            _ => story_paragraphs(child, in_paragraph, paragraphs)?,
        }
    }
    Ok(())
}

/// Reads the reading order of `page` from its StoryFragments parts
/// (ECMA-388 9.1.12).
fn story(archive: &mut Archive<'_>, page: &str) -> Result<Kept<Vec<Vec<String>>>, Failure> {
    let mut paragraphs = Kept::new(Vec::new());
    for part in relationships(archive, page, &STORY_FRAGMENTS)?.iter() {
        let tree = xml::parse(&read_part(archive, part)?)?;
        if !xml::is(tree.root(), &DOCUMENT_STRUCTURE, "StoryFragments") {
            return Err(Failure::Malformed);
        }
        story_paragraphs(tree.root(), false, &mut paragraphs)?;
    }
    Ok(paragraphs)
}

pub(crate) fn write(mut archive: Archive<'_>, output: &mut Output) -> Result<(), Failure> {
    let sequences = relationships(&mut archive, "", &FIXED_REPRESENTATION)?;
    let sequence = sequences.first().ok_or(Failure::Malformed)?;
    let meta = core_properties(&mut archive)?;
    let mut doc = DocumentWriter::start(output, meta)?;
    let mut number = 0;
    for document in sources(
        &mut archive,
        sequence,
        "FixedDocumentSequence",
        "DocumentReference",
    )?
    .iter()
    {
        let structured = !relationships(&mut archive, document, &DOCUMENT_STRUCTURE)?.is_empty();
        for page in sources(&mut archive, document, "FixedDocument", "PageContent")?.iter() {
            number += 1;
            if number > MAX_PAGES {
                return Err(Failure::Limit);
            }
            let tree = read_xml(&mut archive, page, "FixedPage")?;
            let story = if structured {
                story(&mut archive, page)?
            } else {
                Kept::default()
            };
            let attr = Attr::new(format!("page-{number}"), vec!["page".into()], Vec::new());
            doc.block(Block::div(attr, page_blocks(tree.root(), &story)?))?;
        }
    }
    doc.finish()
}
