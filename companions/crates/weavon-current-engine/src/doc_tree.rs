//! The tree of sections, paragraphs and attachments of a legal text.

use std::collections::BTreeMap;
use std::fmt;
use std::ops::Range;

use crate::address::{Address, Reference, Step};
use crate::builder;
use crate::hidden::Hidden;
use crate::label::{InvalidName, Numbering, ParagraphLabel, SectionNumber};
use crate::levels::Place;
use crate::scan::{self, Line};
use crate::sha256::Digest;

/// The name of a source, for example its path. It is the first half of each
/// locator, so it has no `#` and no control character.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SourceId(String);

impl SourceId {
    /// Checks and returns the name.
    ///
    /// # Errors
    ///
    /// The name is empty, or has a `#` or an ASCII control character.
    pub fn new(name: &str) -> Result<Self, InvalidName> {
        if name.is_empty() || name.contains(|c: char| c == '#' || c.is_ascii_control()) {
            return Err(InvalidName::expected(
                "a source name with no `#` and no control character",
            ));
        }
        Ok(SourceId(name.to_owned()))
    }

    /// Returns the name.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SourceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A cause that makes the address or the extent of a part uncertain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Doubt {
    /// A label such as `(i)` fits as a letter and as a numeral.
    Level,
    /// The section numbers around the part do not increase, so one of them
    /// can be a list item or a line of a table of contents.
    Order,
    /// The label is a reserved range such as `(b)-(d) [Reserved]`.
    ReservedRange,
    /// The text has no mark that shows where the part ends.
    End,
}

impl fmt::Display for Doubt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Doubt::Level => "its label fits more than one level of the numbering",
            Doubt::Order => "the section numbers around it do not increase",
            Doubt::ReservedRange => "its label is a range of reserved paragraphs",
            Doubt::End => "the text does not show where it ends",
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Tail {
    pub(crate) range: Range<usize>,
    pub(crate) is_note: bool,
}

/// One part of a document: a section, a paragraph, an attachment or the
/// document itself.
#[derive(Debug, Clone)]
pub struct Node {
    pub(crate) address: Address,
    pub(crate) title: Option<String>,
    pub(crate) index: usize,
    pub(crate) parent: usize,
    pub(crate) subtree_end: usize,
    pub(crate) span: Range<usize>,
    pub(crate) own_end: usize,
    pub(crate) label_span: Range<usize>,
    pub(crate) heading: Option<Range<usize>>,
    pub(crate) place: Option<Place>,
    pub(crate) address_doubt: Option<Doubt>,
    pub(crate) uncertain_end: Option<Range<usize>>,
    pub(crate) tail: Option<Tail>,
    pub(crate) inline_label: Option<ParagraphLabel>,
}

impl Node {
    /// Returns the canonical address.
    pub const fn address(&self) -> &Address {
        &self.address
    }

    /// Returns the heading of a section, an attachment or an article.
    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    /// Returns the bytes of the part with everything inside it.
    pub fn span(&self) -> Range<usize> {
        self.span.clone()
    }

    /// Returns the bytes of the part before its first child. An amendment
    /// calls this text the introductory text.
    pub fn own_span(&self) -> Range<usize> {
        self.span.start..self.own_end
    }

    /// Returns the block number of the part, as its locator prints it. The
    /// document is block 1, and each part is a block that holds its children.
    pub const fn block(&self) -> usize {
        self.index + 1
    }

    /// Returns why the part has no certain address or end, if so.
    pub fn doubt(&self) -> Option<Doubt> {
        self.address_doubt
            .or_else(|| self.uncertain_end.is_some().then_some(Doubt::End))
    }
}

pub(crate) type KnownLevels = BTreeMap<usize, (usize, Numbering)>;

/// A legal text with the tree of its parts.
///
/// Each line of the text is one paragraph.
#[derive(Debug, Clone)]
pub struct Document {
    source: SourceId,
    digest: Digest,
    text: String,
    nodes: Vec<Node>,
    hidden: Vec<Hidden>,
    /// The numbers of the lines that are perhaps a section, with their offsets.
    unclear: Vec<(SectionNumber, usize)>,
    separator: String,
}

impl Document {
    /// Reads the tree of `text`.
    pub fn new(source: SourceId, text: String) -> Self {
        Self::with_known(source, text, &KnownLevels::new())
    }

    pub(crate) fn with_known(source: SourceId, text: String, known: &KnownLevels) -> Self {
        let lines = scan::segments(&text);
        let (nodes, hidden) = builder::nodes(&text, &lines, known);
        let (lines, segments) = lines;
        let unclear = segments
            .iter()
            .filter(|segment| !segment.signed)
            .flat_map(|segment| &lines[segment.lines.clone()])
            .filter_map(|line| Some((scan::perhaps_section(line, &text)?, line.span.start)));
        Document {
            unclear: unclear.collect(),
            digest: Digest::of(text.as_bytes()),
            separator: separator(&text, &lines),
            source,
            text,
            nodes,
            hidden,
        }
    }

    /// Returns the name of the source.
    pub const fn source(&self) -> &SourceId {
        &self.source
    }

    /// Returns the digest of the text.
    pub const fn digest(&self) -> Digest {
        self.digest
    }

    /// Returns the complete text.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Returns the parts in the order of the text. The first is the document.
    pub fn nodes(&self) -> &[Node] {
        &self.nodes
    }

    /// Returns the text of a part with everything inside it.
    /// Returns an empty string if the block number, address or byte range differs.
    pub fn text_of(&self, node: &Node) -> &str {
        self.nodes
            .get(node.index)
            .filter(|part| part.span == node.span && part.address == node.address)
            .map_or("", |part| &self.text[part.span()])
    }

    /// Returns each part that `reference` can mean.
    pub fn find(&self, reference: &Reference) -> Vec<&Node> {
        self.nodes
            .iter()
            .filter(|node| reference.matches(&node.address, node.title()))
            .collect()
    }

    pub(crate) fn unclear_sections(&self, number: &SectionNumber) -> impl Iterator<Item = &Node> {
        let lines = self
            .unclear
            .iter()
            .filter(move |(other, _)| other == number);
        let step = Step::Section(number.clone());
        let hidden = self.hidden.iter().filter(move |hidden| hidden.step == step);
        lines
            .map(|(_, at)| *at)
            .chain(hidden.map(|hidden| hidden.at))
            .map(|at| self.innermost(&(at..at)))
    }

    pub(crate) fn holder_of(&self, parent: &Node, label: &ParagraphLabel) -> Option<&Node> {
        let step = Step::Paragraph(label.clone());
        let before = self.hidden.iter().filter(|hidden| hidden.step == step);
        before
            .map(|hidden| &self.nodes[hidden.after])
            .find(|before| before.parent == parent.index)
    }

    pub(crate) fn hidden_at(&self, at: usize) -> Option<(Vec<Step>, Option<Place>)> {
        let hidden = self.hidden.iter().find(|hidden| hidden.at == at)?;
        let before = &self.nodes[hidden.after];
        let address = before.address.with_last_step(hidden.step.clone());
        Some((address.steps().to_vec(), before.place))
    }

    pub(crate) fn separator(&self) -> &str {
        &self.separator
    }

    pub(crate) fn children(&self, index: usize) -> impl Iterator<Item = &Node> {
        let end = self.nodes[index].subtree_end;
        let mut at = index + 1;
        std::iter::from_fn(move || {
            let child = self.nodes[..end].get(at)?;
            at = child.subtree_end;
            Some(child)
        })
    }

    pub(crate) fn innermost(&self, span: &Range<usize>) -> &Node {
        let after = self
            .nodes
            .partition_point(|node| node.span.start <= span.start);
        let mut index = after.saturating_sub(1);
        while index != 0 && self.nodes[index].span.end < span.end {
            index = self.nodes[index].parent;
        }
        &self.nodes[index]
    }
}

fn separator(text: &str, lines: &[Line]) -> String {
    let gap = match lines {
        [first, second, ..] => &text[first.span.end..second.span.start],
        _ => "\n",
    };
    let line_end = if gap.contains('\r') { "\r\n" } else { "\n" };
    line_end.repeat(gap.matches('\n').count().clamp(1, 2))
}
