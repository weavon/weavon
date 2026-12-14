use std::collections::BTreeMap;
use std::ops::Range;

use weavon_archive::ooxml::{Dialect, ReplaceError, RunText, extract_run_text};
use weavon_archive::xml::{Splice, Splices, first_invalid_xml_char};
use weavon_archive::zip::ArchiveError;

use super::super::error::DocxEditError;
use super::super::index::{DocxParagraph, PackagePart};
use super::super::scan::{NodeKind, scan_part};
use super::tags::{Tag, TagKind};
use super::template::{Item, PartTemplate, Section, Shape, Unit};
use super::{DataProblem, MissingKeyPolicy, TemplateValue};

type Map = BTreeMap<String, TemplateValue>;

/// The characters of the sentinels that stand for tags while a unit
/// renders. They are private use characters, and a unit or a value with one
/// of them cannot render.
const SHARED_START: char = '\u{F0001}';
const SHARED_END: char = '\u{F0002}';
const OWN_START: char = '\u{F0003}';
const OWN_END: char = '\u{F0004}';
const SENTINELS: [char; 4] = [SHARED_START, SHARED_END, OWN_START, OWN_END];

/// The sentinel of each tag with the same text.
fn shared(at: usize) -> String {
    format!("{SHARED_START}{at}{SHARED_END}")
}

/// The sentinel of one tag of a unit.
fn own(at: usize) -> String {
    format!("{OWN_START}{at}{OWN_END}")
}

/// How many times a section renders its body.
enum Pass<'d> {
    Skip,
    Once,
    With(&'d Map),
    Each(&'d [Map]),
}

/// What the render of a unit does with one tag.
enum Action {
    /// Write the text in place of the tag.
    Value(String),
    /// Remove the tag.
    Remove,
    /// Remove the tag, the tag at this position, and the text between them.
    Span(usize),
    /// Nothing, because a [`Action::Span`] removes the tag.
    Drop,
}

/// Renders the items of `template` in `part` with `data`. Returns the new
/// part and, for each of its paragraphs, the position of its source
/// paragraph. A part larger than `limit` bytes is an error.
pub(super) fn render_part(
    part: &PackagePart,
    paragraphs: &[DocxParagraph],
    template: &PartTemplate,
    data: &Map,
    missing: MissingKeyPolicy,
    limit: u64,
) -> Result<(Vec<u8>, Vec<Option<usize>>), DocxEditError> {
    let mut renderer = Renderer {
        part,
        paragraphs,
        template,
        starts: part
            .tree
            .paragraphs()
            .map(|node| node.range.start)
            .collect(),
        missing,
        budget: limit,
        limit,
        out: Vec::new(),
        origins: Vec::new(),
    };
    let mut scope = vec![data];
    renderer.items(&template.items, 0..part.bytes.len(), &mut scope)?;
    repair(renderer.out, renderer.origins, &part.path)
}

struct Renderer<'t> {
    part: &'t PackagePart,
    paragraphs: &'t [DocxParagraph],
    template: &'t PartTemplate,
    /// The start of each paragraph of the part, in document order.
    starts: Vec<usize>,
    missing: MissingKeyPolicy,
    /// The bytes and the passes that the render can still make.
    budget: u64,
    limit: u64,
    out: Vec<u8>,
    origins: Vec<Option<usize>>,
}

impl<'t> Renderer<'t> {
    fn items<'d>(
        &mut self,
        items: &'t [Item],
        range: Range<usize>,
        scope: &mut Vec<&'d Map>,
    ) -> Result<(), DocxEditError> {
        let mut at = range.start;
        for item in items {
            match item {
                Item::Unit(unit) => {
                    let source = self.unit_range(*unit)?;
                    self.copy(at..source.start)?;
                    self.unit(*unit, scope)?;
                    at = source.end;
                }
                Item::Section { section, items } => {
                    let section = self.section_at(*section)?;
                    self.copy(at..section.extent.start)?;
                    match self.pass(scope, section, false)? {
                        Pass::Skip => {}
                        Pass::Once => self.body(items, section, scope, None)?,
                        Pass::With(map) => self.body(items, section, scope, Some(map))?,
                        Pass::Each(list) => {
                            for map in list {
                                self.body(items, section, scope, Some(map))?;
                            }
                        }
                    }
                    at = section.extent.end;
                }
            }
        }
        self.copy(at..range.end)
    }

    fn body<'d>(
        &mut self,
        items: &'t [Item],
        section: &Section,
        scope: &mut Vec<&'d Map>,
        map: Option<&'d Map>,
    ) -> Result<(), DocxEditError> {
        self.charge(0)?;
        scope.extend(map);
        let rendered = self.items(items, section.body.clone(), scope);
        if map.is_some() {
            scope.pop();
        }
        rendered
    }

    /// Writes the bytes of `range` of the part.
    fn copy(&mut self, range: Range<usize>) -> Result<(), DocxEditError> {
        let bytes = self.part.bytes.get(range.clone()).ok_or_else(|| {
            DocxEditError::verify(Some(&self.part.path), "a copied range is not in the part")
        })?;
        self.charge(bytes.len())?;
        self.out.extend_from_slice(bytes);
        self.add_origins(range);
        Ok(())
    }

    /// Records the paragraphs that start in `range` of the part.
    fn add_origins(&mut self, range: Range<usize>) {
        let first = self.starts.partition_point(|&start| start < range.start);
        let end = self.starts.partition_point(|&start| start < range.end);
        self.origins.extend((first..end).map(Some));
    }

    fn charge(&mut self, bytes: usize) -> Result<(), DocxEditError> {
        let cost = u64::try_from(bytes).unwrap_or(u64::MAX).saturating_add(1);
        self.budget = self
            .budget
            .checked_sub(cost)
            .ok_or_else(|| ArchiveError::EntryTooLarge {
                name: self.part.path.as_str().into(),
                limit: self.limit,
            })?;
        Ok(())
    }

    fn unit(&mut self, at: usize, scope: &mut Vec<&Map>) -> Result<(), DocxEditError> {
        let unit = self.unit_at(at)?;
        let fragment = self.part.bytes.get(unit.range.clone()).unwrap_or_default();
        let holds_sentinel =
            std::str::from_utf8(fragment).map_or(true, |text| text.contains(SENTINELS));
        if holds_sentinel {
            let key = unit.tags.first().map_or("", |tag| tag.name.as_str());
            return Err(self.data_error(unit, key, DataProblem::InvalidText));
        }
        let actions = self.actions(unit, scope)?;
        let filled = fill_unit(fragment.to_vec(), unit, &actions)
            .map_err(|detail| DocxEditError::verify(Some(&self.part.path), detail))?;
        self.charge(filled.len())?;
        self.out.extend_from_slice(&filled);
        self.add_origins(unit.range.clone());
        Ok(())
    }

    /// Returns what the render of `unit` does with each of its tags. Each
    /// value comes from the scope at its tag, so a variable in an inline
    /// section with a map reads the map first.
    fn actions(&self, unit: &Unit, scope: &mut Vec<&Map>) -> Result<Vec<Action>, DocxEditError> {
        let depth = scope.len();
        let mut actions = Vec::with_capacity(unit.tags.len());
        let mut pushed: Vec<bool> = Vec::new();
        let mut skip_to: Option<usize> = None;
        for (at, tag) in unit.tags.iter().enumerate() {
            if let Some(close) = skip_to {
                actions.push(Action::Drop);
                if at >= close {
                    skip_to = None;
                }
                continue;
            }
            let inline = unit
                .sections
                .get(at)
                .copied()
                .flatten()
                .and_then(|section| self.template.sections.get(section))
                .filter(|section| section.shape == Shape::Inline);
            let action = match (tag.kind, inline) {
                (TagKind::Variable, _) => Action::Value(self.variable(scope, unit, tag)?),
                (TagKind::Open { .. }, Some(section)) => match self.pass(scope, section, true)? {
                    Pass::Skip => {
                        skip_to = Some(section.close.1);
                        Action::Span(section.close.1)
                    }
                    Pass::Once => {
                        pushed.push(false);
                        Action::Remove
                    }
                    Pass::With(map) => {
                        scope.push(map);
                        pushed.push(true);
                        Action::Remove
                    }
                    Pass::Each(_) => {
                        return Err(self.data_error(unit, &tag.name, DataProblem::InlineList));
                    }
                },
                (TagKind::Close, Some(_)) => {
                    if pushed.pop() == Some(true) {
                        scope.pop();
                    }
                    Action::Remove
                }
                (TagKind::Open { .. } | TagKind::Close, None) => Action::Remove,
            };
            actions.push(action);
        }
        scope.truncate(depth);
        Ok(actions)
    }

    fn pass<'d>(
        &self,
        scope: &[&'d Map],
        section: &Section,
        inline: bool,
    ) -> Result<Pass<'d>, DocxEditError> {
        let value = lookup(scope, &section.name);
        if value.is_none() && self.missing == MissingKeyPolicy::Error {
            let unit = self.unit_at(section.open.0)?;
            return Err(self.data_error(unit, &section.name, DataProblem::Missing));
        }
        let truthy = value.is_some_and(|value| match value {
            TemplateValue::Bool(value) => *value,
            TemplateValue::Text(text) => !text.is_empty(),
            TemplateValue::List(list) => !list.is_empty(),
            TemplateValue::Map(_) => true,
            TemplateValue::Null => false,
        });
        if section.inverted || !truthy {
            return Ok(if section.inverted != truthy {
                Pass::Once
            } else {
                Pass::Skip
            });
        }
        match value {
            Some(TemplateValue::Map(map)) => Ok(Pass::With(map)),
            Some(TemplateValue::List(_)) if inline => {
                let unit = self.unit_at(section.open.0)?;
                Err(self.data_error(unit, &section.name, DataProblem::InlineList))
            }
            Some(TemplateValue::List(list)) => Ok(Pass::Each(list)),
            _ => Ok(Pass::Once),
        }
    }

    fn variable(&self, scope: &[&Map], unit: &Unit, tag: &Tag) -> Result<String, DocxEditError> {
        let text = match lookup(scope, &tag.name) {
            Some(TemplateValue::Text(text)) => text.replace("\r\n", "\n").replace('\r', "\n"),
            Some(TemplateValue::Bool(value)) => value.to_string(),
            Some(TemplateValue::Null) => String::new(),
            Some(TemplateValue::List(_) | TemplateValue::Map(_)) => {
                return Err(self.data_error(unit, &tag.name, DataProblem::NotText));
            }
            None => match self.missing {
                MissingKeyPolicy::Error => {
                    return Err(self.data_error(unit, &tag.name, DataProblem::Missing));
                }
                MissingKeyPolicy::Keep => unit
                    .text
                    .get(tag.text.clone())
                    .unwrap_or_default()
                    .to_owned(),
                MissingKeyPolicy::Empty => String::new(),
            },
        };
        if first_invalid_xml_char(&text).is_some() || text.contains(SENTINELS) {
            return Err(self.data_error(unit, &tag.name, DataProblem::InvalidText));
        }
        Ok(text)
    }

    fn data_error(&self, unit: &Unit, key: &str, problem: DataProblem) -> DocxEditError {
        match self.paragraphs.get(unit.block) {
            Some(paragraph) => DocxEditError::TemplateData {
                key: key.to_owned(),
                locator: paragraph.locator.clone(),
                problem,
            },
            None => DocxEditError::verify(Some(&self.part.path), "a tag is in no paragraph"),
        }
    }

    fn unit_at(&self, at: usize) -> Result<&'t Unit, DocxEditError> {
        self.template
            .units
            .get(at)
            .ok_or_else(|| DocxEditError::verify(Some(&self.part.path), "a unit is missing"))
    }

    fn unit_range(&self, at: usize) -> Result<Range<usize>, DocxEditError> {
        self.unit_at(at).map(|unit| unit.range.clone())
    }

    fn section_at(&self, at: usize) -> Result<&'t Section, DocxEditError> {
        self.template
            .sections
            .get(at)
            .ok_or_else(|| DocxEditError::verify(Some(&self.part.path), "a section is missing"))
    }
}

/// Returns the value of the dotted key `name`. The first segment comes
/// from the innermost map of the scope that has it.
fn lookup<'d>(scope: &[&'d Map], name: &str) -> Option<&'d TemplateValue> {
    let mut segments = name.split('.');
    let first = segments.next()?;
    let mut value = scope.iter().rev().find_map(|map| map.get(first))?;
    for segment in segments {
        match value {
            TemplateValue::Map(map) => value = map.get(segment)?,
            _ => return None,
        }
    }
    Some(value)
}

/// Fills the tags of the `w:p` element `fragment` of `unit`.
///
/// Each tag first becomes a sentinel of its own, so that each later step
/// matches exactly one place and never matches the text of a value.
fn fill_unit(fragment: Vec<u8>, unit: &Unit, actions: &[Action]) -> Result<Vec<u8>, String> {
    let tag_text = |tag: &Tag| unit.text.get(tag.text.clone()).unwrap_or_default();
    let mut texts: Vec<&str> = Vec::new();
    for tag in &unit.tags {
        if !texts.contains(&tag_text(tag)) {
            texts.push(tag_text(tag));
        }
    }
    let mut fragment = fragment;
    for (at, text) in texts.iter().enumerate() {
        fragment = replace(fragment, text, &shared(at), true)?;
    }
    for (at, text) in texts.iter().enumerate() {
        let owners = unit.tags.iter().enumerate();
        let owners = owners.filter(|(_, tag)| tag_text(tag) == *text);
        fragment = renumber(&fragment, &shared(at), owners.map(|(tag, _)| own(tag)))?;
    }
    for (at, action) in actions.iter().enumerate() {
        if let Action::Span(close) = action {
            let run_text = extract(&fragment)?;
            let (open, close) = (own(at), own(*close));
            let text = run_text.text();
            let start = text.find(&open);
            let end = text.find(&close).map(|end| end + close.len());
            let old = start
                .zip(end)
                .and_then(|(start, end)| text.get(start..end))
                .ok_or("the tags of a section are not in the paragraph")?
                .to_owned();
            fragment = apply(&run_text, fragment, &old, "", false)?;
        }
    }
    for (at, action) in actions.iter().enumerate() {
        let new = match action {
            Action::Value(value) => value.as_str(),
            Action::Remove => "",
            Action::Span(_) | Action::Drop => continue,
        };
        fragment = replace(fragment, &own(at), new, false)?;
    }
    let actual = extract(&fragment)?;
    if actual.text() != expected_text(unit, actions) {
        return Err("the filled paragraph does not have the text of the fill".to_owned());
    }
    Ok(fragment)
}

/// Returns the text that `unit` has after the render of `actions`.
fn expected_text(unit: &Unit, actions: &[Action]) -> String {
    let text = unit.text.as_str();
    let mut out = String::new();
    let mut at = 0;
    for (tag, action) in unit.tags.iter().zip(actions) {
        let (new, end) = match action {
            Action::Drop => continue,
            Action::Value(value) => (value.as_str(), tag.text.end),
            Action::Remove => ("", tag.text.end),
            Action::Span(close) => {
                let end = unit
                    .tags
                    .get(*close)
                    .map_or(tag.text.end, |close| close.text.end);
                ("", end)
            }
        };
        out.push_str(text.get(at..tag.text.start).unwrap_or_default());
        out.push_str(new);
        at = end;
    }
    out.push_str(text.get(at..).unwrap_or_default());
    out
}

fn extract(fragment: &[u8]) -> Result<RunText, String> {
    extract_run_text(fragment, 0..fragment.len(), Dialect::Word).map_err(|error| error.to_string())
}

/// Replaces `old` with `new` in the run text of `fragment`. A text that
/// does not occur changes nothing.
fn replace(fragment: Vec<u8>, old: &str, new: &str, all: bool) -> Result<Vec<u8>, String> {
    let run_text = extract(&fragment)?;
    apply(&run_text, fragment, old, new, all)
}

fn apply(
    run_text: &RunText,
    fragment: Vec<u8>,
    old: &str,
    new: &str,
    all: bool,
) -> Result<Vec<u8>, String> {
    match run_text.plan_replace(&fragment, old, new, all) {
        Ok(plan) => plan
            .splices
            .apply(&fragment)
            .map_err(|error| error.to_string()),
        Err(ReplaceError::NoMatch) => Ok(fragment),
        Err(error) => Err(error.to_string()),
    }
}

/// Replaces each occurrence of the sentinel `from` in `fragment` with the
/// next item of `to`. The sentinel is character data of a text element, so
/// a byte replacement keeps the XML. The count of occurrences must be the
/// count of `to`.
fn renumber(
    fragment: &[u8],
    from: &str,
    mut to: impl Iterator<Item = String>,
) -> Result<Vec<u8>, String> {
    let from = from.as_bytes();
    let mismatch = || "the paragraph does not have one sentinel for each tag".to_owned();
    if from.is_empty() {
        return Err(mismatch());
    }
    let mut out = Vec::with_capacity(fragment.len());
    let mut rest = fragment;
    while let Some(at) = rest.windows(from.len()).position(|window| window == from) {
        let next = to.next().ok_or_else(mismatch)?;
        out.extend_from_slice(rest.get(..at).unwrap_or_default());
        out.extend_from_slice(next.as_bytes());
        rest = rest.get(at + from.len()..).unwrap_or_default();
    }
    if to.next().is_some() {
        return Err(mismatch());
    }
    out.extend_from_slice(rest);
    Ok(out)
}

/// Makes the rendered part valid for Word. A table with no row goes away,
/// and a cell whose last block is not a paragraph gets an empty paragraph.
/// Each new paragraph has no origin.
fn repair(
    bytes: Vec<u8>,
    origins: Vec<Option<usize>>,
    path: &str,
) -> Result<(Vec<u8>, Vec<Option<usize>>), DocxEditError> {
    let rescan = |bytes: &[u8]| {
        scan_part(bytes).map_err(|error| {
            DocxEditError::verify(
                Some(path),
                format!("byte {} of the filled part: {}", error.offset, error.detail),
            )
        })
    };
    let fail = |error: weavon_archive::xml::SpliceError| {
        DocxEditError::verify(Some(path), error.to_string())
    };
    let tree = rescan(&bytes)?;
    let mut has_row = vec![false; tree.nodes.len()];
    for node in &tree.nodes {
        if let (NodeKind::Row, Some(slot)) =
            (node.kind, node.parent.and_then(|p| has_row.get_mut(p)))
        {
            *slot = true;
        }
    }
    let mut splices = Splices::new(bytes.len());
    let mut removed_to = 0;
    for (node, _) in tree
        .nodes
        .iter()
        .zip(&has_row)
        .filter(|(node, has_row)| node.kind == NodeKind::Table && !**has_row)
    {
        if node.range.start >= removed_to {
            splices
                .push(Splice {
                    range: node.range.clone(),
                    bytes: Vec::new(),
                })
                .map_err(fail)?;
            removed_to = node.range.end;
        }
    }
    let (bytes, tree) = if splices.is_empty() {
        (bytes, tree)
    } else {
        let bytes = splices.apply(&bytes).map_err(fail)?;
        let tree = rescan(&bytes)?;
        (bytes, tree)
    };
    let mut last_block: Vec<Option<NodeKind>> = vec![None; tree.nodes.len()];
    for node in &tree.nodes {
        if matches!(node.kind, NodeKind::Paragraph | NodeKind::Table)
            && let Some(slot) = node.parent.and_then(|parent| last_block.get_mut(parent))
        {
            *slot = Some(node.kind);
        }
    }
    let starts: Vec<usize> = tree.paragraphs().map(|node| node.range.start).collect();
    let mut splices = Splices::new(bytes.len());
    let mut origins = origins;
    let mut added = 0;
    for (node, last) in tree.nodes.iter().zip(&last_block) {
        let has_end_tag = node.content.end < node.range.end;
        if node.kind != NodeKind::Cell || *last == Some(NodeKind::Paragraph) || !has_end_tag {
            continue;
        }
        let name = bytes.get(node.name.clone()).unwrap_or_default();
        let prefix = name
            .iter()
            .position(|&byte| byte == b':')
            .and_then(|colon| name.get(..=colon))
            .unwrap_or_default();
        let at = node.content.end;
        let paragraph = [b"<".as_slice(), prefix, b"p/>"].concat();
        splices
            .push(Splice {
                range: at..at,
                bytes: paragraph,
            })
            .map_err(fail)?;
        let position = starts.partition_point(|&start| start < at) + added;
        if position > origins.len() {
            return Err(DocxEditError::verify(
                Some(path),
                "a new paragraph has no place",
            ));
        }
        origins.insert(position, None);
        added += 1;
    }
    let bytes = if splices.is_empty() {
        bytes
    } else {
        splices.apply(&bytes).map_err(fail)?
    };
    Ok((bytes, origins))
}
