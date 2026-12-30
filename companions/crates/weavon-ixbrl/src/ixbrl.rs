//! Reads the numeric facts of Inline XBRL 1.1 documents.

use std::collections::{HashMap, HashSet};
use std::hash::Hash;

use crate::aspect::{Context, INSTANCE, Unit, read_context, read_unit};
use crate::decimal::Decimal;
use crate::document::{Document, Revision, check_names};
use crate::error::{Error, ErrorKind};
use crate::name::Name;
use crate::transform::{Format, Printed, read_plain};
use crate::xml::{Event, Reader, Tag};

const INLINE: [&str; 2] = [
    "http://www.xbrl.org/2013/inlineXBRL",
    "http://www.xbrl.org/2008/inlineXBRL",
];
const XHTML: &str = "http://www.w3.org/1999/xhtml";
const SCHEMA_INSTANCE: &str = "http://www.w3.org/2001/XMLSchema-instance";
const MAX_NUMBER_BYTES: usize = 256;
const MAX_SCALE: i32 = 60;

/// The numeric facts of one Inline XBRL document set.
#[derive(Debug, Clone)]
pub struct Filing {
    pub(crate) revisions: Vec<Revision>,
    pub(crate) contexts: Vec<Context>,
    pub(crate) units: Vec<Unit>,
    pub(crate) facts: Vec<Fact>,
    rejected: Vec<RejectedFact>,
}

/// One `ix:nonFraction` element with its concept, context and unit.
#[derive(Debug, Clone)]
pub struct Fact {
    /// The index of the document in [`Filing::revisions`].
    pub document: usize,
    /// The position among the `ix:nonFraction` elements of the document, from 1.
    pub ordinal: usize,
    /// The `id` attribute, when it is a valid name for one fact only.
    pub id: Option<String>,
    /// The reported concept.
    pub concept: Name,
    /// The target document. It is `None` for the default target document.
    pub target: Option<String>,
    /// The printed text, with each run of white space as one space.
    pub raw_text: String,
    /// The place of the fact in the document.
    pub place: Place,
    /// The number, or the reason why the fact has none.
    pub reading: Result<Number, Unreadable>,
    pub(crate) concept_id: usize,
    pub(crate) cell: Cell,
}

/// The place of a fact in a document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// A cell of a table.
    TableCell,
    /// Text outside a table.
    Text,
    /// The `ix:hidden` part, which a browser does not show.
    Hidden,
}

/// The aspects of a fact as indexes, with `None` for an aspect to ignore.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Cell {
    pub(crate) target: usize,
    pub(crate) entity: usize,
    pub(crate) period: Option<usize>,
    pub(crate) dimensions: Option<usize>,
    pub(crate) unit: Option<usize>,
    pub(crate) context: Option<usize>,
}

/// The exact number of a fact.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Number {
    /// The value with its scale and its sign.
    pub value: Decimal,
    /// How exact the filer says the value is.
    pub accuracy: Accuracy,
    /// The `scale` attribute: the printed number times `10^scale` is the value.
    pub scale: i32,
    /// The number of digits after the printed decimal mark.
    pub shown_decimals: u32,
    /// How the document shows the sign.
    pub sign: SignConvention,
}

/// How exact a value is, from the `decimals` or the `precision` attribute.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Accuracy {
    /// `decimals="INF"`: the value is exact.
    Exact,
    /// The value is rounded to this number of decimal places. `-6` means
    /// millions.
    Decimals(i32),
    /// The fact does not state its accuracy, or it states it in two ways.
    Unknown,
}

/// How a document shows the sign of a number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignConvention {
    /// A positive number, or a number after a minus sign.
    Explicit,
    /// A negative number after an opening parenthesis.
    AccountingParens,
    /// A negative number that is printed with no sign.
    UnsignedContra,
}

/// The reason why a fact has no number.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unreadable {
    /// The fact is `xsi:nil`.
    Nil,
    /// The format is not a number format of the Transformation Registry.
    Format(String),
    /// The text does not match the format.
    Text,
    /// An attribute has a value that Inline XBRL does not permit.
    Attribute(&'static str),
    /// The fact holds an element that is not one nested fact.
    Markup,
    /// Nested facts have different formats, scales or units.
    Nesting,
    /// The `continuedAt` chain has no end or no target.
    Continuation,
    /// The text is longer than 256 bytes.
    Length,
    /// The number needs more than 38 digits or an exponent outside -30 to 30.
    Range,
}

/// A fact that has no place in the graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RejectedFact {
    /// The index of the document in [`Filing::revisions`].
    pub document: usize,
    /// The position among the `ix:nonFraction` elements of the document, from 1.
    pub ordinal: usize,
    /// The `name` attribute.
    pub name: Option<String>,
    /// The missing part.
    pub reason: Rejection,
}

/// The part that a rejected fact does not have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rejection {
    /// A concept name with a bound prefix.
    Concept,
    /// Exactly one valid `xbrli:context` for the `contextRef` attribute.
    Context,
    /// Exactly one valid `xbrli:unit` for the `unitRef` attribute.
    Unit,
    /// A place outside a tuple. Calculations do not cross tuples.
    Tuple,
}

impl Filing {
    /// Reads all documents of one Inline XBRL document set.
    ///
    /// The documents share their contexts, units and continuations.
    ///
    /// # Errors
    ///
    /// The list is empty, two documents have the same name, or one document is
    /// not readable XML. See [`ErrorKind`].
    pub fn read(documents: &[Document<'_>]) -> Result<Self, Error> {
        if documents.is_empty() {
            return Err(Error {
                document: String::new(),
                line: None,
                kind: ErrorKind::NoDocument,
            });
        }
        check_names(documents)?;
        let mut collected = Collected::default();
        for (index, document) in documents.iter().enumerate() {
            collected.read(index, document)?;
        }
        Ok(collected.resolve(documents.iter().map(Document::revision).collect()))
    }

    /// The name of the first document.
    pub(crate) fn name(&self) -> &str {
        self.revisions
            .first()
            .map_or("", |revision| revision.source_id.as_str())
    }

    /// The files, in the order of the input.
    #[must_use]
    pub fn revisions(&self) -> &[Revision] {
        &self.revisions
    }

    /// The facts, in the order of the documents.
    #[must_use]
    pub fn facts(&self) -> &[Fact] {
        &self.facts
    }

    /// The facts with no concept, no context or no unit.
    #[must_use]
    pub fn rejected(&self) -> &[RejectedFact] {
        &self.rejected
    }

    /// The entity, the period and the dimensions of a fact of this filing.
    #[must_use]
    pub fn context(&self, fact: &Fact) -> Option<&Context> {
        self.contexts.get(fact.cell.context?)
    }

    /// The unit of a fact of this filing.
    #[must_use]
    pub fn unit(&self, fact: &Fact) -> Option<&Unit> {
        self.units.get(fact.cell.unit?)
    }
}

impl Accuracy {
    fn read(decimals: Option<&str>, precision: Option<&str>, value: Decimal) -> Self {
        let read = |text: &str| text.parse::<i32>().ok();
        match (decimals, precision) {
            (Some("INF"), None) | (None, Some("INF")) => Accuracy::Exact,
            (Some(decimals), None) => read(decimals).map_or(Accuracy::Unknown, Accuracy::Decimals),
            (None, Some(precision)) => match read(precision) {
                Some(digits) if digits > 0 && !value.is_zero() => Accuracy::Decimals(
                    digits.saturating_sub(value.digit_count() + value.exponent()),
                ),
                _ => Accuracy::Unknown,
            },
            _ => Accuracy::Unknown,
        }
    }
}

struct RawFact {
    document: usize,
    ordinal: usize,
    id: Option<String>,
    name: Option<String>,
    concept: Option<Name>,
    context: Option<String>,
    unit: Option<String>,
    target: Option<String>,
    format: Option<(String, Option<Name>)>,
    scale: Option<i32>,
    sign: Option<SignConvention>,
    is_negative: bool,
    decimals: Option<String>,
    precision: Option<String>,
    is_nil: bool,
    is_in_tuple: bool,
    place: Place,
    continued_at: Option<String>,
    text: ShortText,
    has_child: bool,
    problem: Option<Unreadable>,
}

/// Text up to the length that a number can have.
#[derive(Debug, Clone, Default, PartialEq)]
struct ShortText {
    text: String,
    is_too_long: bool,
}

impl ShortText {
    fn push(&mut self, more: &str) {
        self.is_too_long |= self.text.len() + more.len() > MAX_NUMBER_BYTES;
        if !self.is_too_long {
            self.text.push_str(more);
        }
    }
}

struct Continuation {
    id: Option<String>,
    next: Option<String>,
    text: ShortText,
}

/// The role of an open element for the facts in it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Open {
    Other,
    Cell,
    Hidden,
    Tuple,
    Exclude,
    Fact,
    Continuation,
}

/// The text of each `ix:continuation` and the `id` of the next one.
type Continuations = HashMap<String, Option<(ShortText, Option<String>)>>;

#[derive(Default)]
struct Collected {
    contexts: HashMap<String, Option<Context>>,
    units: HashMap<String, Option<Unit>>,
    continuations: Continuations,
    facts: Vec<RawFact>,
}

/// Stores the content for an `id`. It becomes `None` when it is not valid or
/// when two elements with this `id` differ.
fn define<T: PartialEq>(
    definitions: &mut HashMap<String, Option<T>>,
    id: String,
    value: Option<T>,
) {
    definitions
        .entry(id)
        .and_modify(|known| {
            if *known != value {
                *known = None;
            }
        })
        .or_insert(value);
}

impl Collected {
    fn read(&mut self, document: usize, source: &Document<'_>) -> Result<(), Error> {
        let mut reader = Reader::new(source)?;
        let mut open: Vec<Open> = Vec::new();
        let mut facts: Vec<RawFact> = Vec::new();
        let mut continuations: Vec<Continuation> = Vec::new();
        let mut ordinal = 0;
        let mut printed_before = None;
        loop {
            match reader.next()? {
                Event::Start(tag) if facts.is_empty() && tag.is(INSTANCE, "context") => {
                    let id = tag.id().map(str::to_owned);
                    let context = read_context(&reader.subtree(tag)?);
                    if let Some(id) = id {
                        define(&mut self.contexts, id, context);
                    }
                }
                Event::Start(tag) if facts.is_empty() && tag.is(INSTANCE, "unit") => {
                    let id = tag.id().map(str::to_owned);
                    let unit = read_unit(&reader.subtree(tag)?);
                    if let Some(id) = id {
                        define(&mut self.units, id, unit);
                    }
                }
                Event::Start(tag) => {
                    let role = role(&tag);
                    if role != Open::Fact
                        && open.last() == Some(&Open::Fact)
                        && let Some(fact) = facts.last_mut()
                    {
                        fact.problem = Some(Unreadable::Markup);
                    }
                    if role == Open::Fact {
                        ordinal += 1;
                        facts.push(RawFact::new(&tag, document, ordinal, &open, printed_before));
                    } else if role == Open::Continuation {
                        continuations.push(Continuation {
                            id: tag.id().map(str::to_owned),
                            next: tag.token("continuedAt").map(str::to_owned),
                            text: ShortText::default(),
                        });
                    }
                    open.push(role);
                }
                Event::Text(text) => {
                    let is_part_of_number = |c: &char| !c.is_whitespace() && !"$€£¥".contains(*c);
                    printed_before = text
                        .chars()
                        .rev()
                        .find(is_part_of_number)
                        .or(printed_before);
                    if open.contains(&Open::Exclude) {
                        continue;
                    }
                    if let Some(fact) = facts.last_mut() {
                        fact.push(&text);
                    }
                    for continuation in &mut continuations {
                        continuation.text.push(&text);
                    }
                }
                Event::End => match open.pop() {
                    Some(Open::Fact) => {
                        if let Some(mut fact) = facts.pop() {
                            if let Some(outer) = facts.last_mut() {
                                outer.enclose(&mut fact);
                            }
                            self.facts.push(fact);
                        }
                    }
                    Some(Open::Continuation) => {
                        if let Some(Continuation {
                            id: Some(id),
                            next,
                            text,
                        }) = continuations.pop()
                        {
                            self.continuations
                                .entry(id)
                                .and_modify(|entry| *entry = None)
                                .or_insert(Some((text, next)));
                        }
                    }
                    _ => {}
                },
                Event::Eof => return Ok(()),
            }
        }
    }

    fn resolve(mut self, revisions: Vec<Revision>) -> Filing {
        self.facts.sort_by_key(|fact| (fact.document, fact.ordinal));
        let mut contexts = Interner::default();
        let mut units = Interner::default();
        let mut entities = Interner::default();
        let mut periods = Interner::default();
        let mut dimensions = Interner::default();
        let mut targets = Interner::default();
        let mut concepts = Interner::default();
        let cells: HashMap<&str, Cell> = self
            .contexts
            .iter()
            .filter_map(|(id, context)| {
                let context = context.as_ref()?;
                let cell = Cell {
                    target: 0,
                    entity: entities.id(&context.entity),
                    period: Some(periods.id(&context.period)),
                    dimensions: Some(dimensions.id(&context.dimensions)),
                    unit: None,
                    context: Some(contexts.id(context)),
                };
                Some((id.as_str(), cell))
            })
            .collect();
        let unit_ids: HashMap<&str, usize> = self
            .units
            .iter()
            .filter_map(|(id, unit)| Some((id.as_str(), units.id(unit.as_ref()?))))
            .collect();

        let mut id_counts: HashMap<(usize, &str), usize> = HashMap::new();
        for raw in &self.facts {
            if let Some(id) = &raw.id {
                *id_counts.entry((raw.document, id)).or_default() += 1;
            }
        }
        let is_usable_id = |document: usize, id: &str| {
            id_counts.get(&(document, id)) == Some(&1)
                && !id.is_empty()
                && !id.contains(char::is_whitespace)
        };

        let mut facts = Vec::new();
        let mut rejected = Vec::new();
        for raw in &self.facts {
            let cell = raw.context.as_deref().and_then(|id| cells.get(id));
            let unit = raw.unit.as_deref().and_then(|id| unit_ids.get(id));
            let (concept, cell, unit) = match (&raw.concept, cell, unit) {
                (Some(concept), Some(cell), Some(unit)) if !raw.is_in_tuple => {
                    (concept, cell, unit)
                }
                (concept, cell, unit) => {
                    rejected.push(RejectedFact {
                        document: raw.document,
                        ordinal: raw.ordinal,
                        name: raw.name.clone(),
                        reason: match (concept, cell, unit) {
                            (None, _, _) => Rejection::Concept,
                            (_, None, _) => Rejection::Context,
                            (_, _, None) => Rejection::Unit,
                            _ => Rejection::Tuple,
                        },
                    });
                    continue;
                }
            };
            let (raw_text, reading) = raw.read(&self.continuations);
            facts.push(Fact {
                document: raw.document,
                ordinal: raw.ordinal,
                id: raw.id.clone().filter(|id| is_usable_id(raw.document, id)),
                concept: concept.clone(),
                target: raw.target.clone(),
                raw_text,
                place: raw.place,
                reading,
                concept_id: concepts.id(concept),
                cell: Cell {
                    target: targets.id(&raw.target),
                    unit: Some(*unit),
                    ..*cell
                },
            });
        }
        Filing {
            revisions,
            contexts: contexts.items,
            units: units.items,
            facts,
            rejected,
        }
    }
}

fn role(tag: &Tag<'_>) -> Open {
    if tag.is_in(XHTML) {
        return match tag.local {
            "td" | "th" => Open::Cell,
            _ => Open::Other,
        };
    }
    if !INLINE.iter().any(|namespace| tag.is_in(namespace)) {
        return Open::Other;
    }
    match tag.local {
        "nonFraction" => Open::Fact,
        "continuation" => Open::Continuation,
        "exclude" => Open::Exclude,
        "hidden" => Open::Hidden,
        "tuple" => Open::Tuple,
        _ => Open::Other,
    }
}

impl RawFact {
    fn new(
        tag: &Tag<'_>,
        document: usize,
        ordinal: usize,
        open: &[Open],
        printed_before: Option<char>,
    ) -> Self {
        let owned = |name| tag.token(name).map(str::to_owned);
        let place = if open.contains(&Open::Hidden) {
            Place::Hidden
        } else if open.contains(&Open::Cell) {
            Place::TableCell
        } else {
            Place::Text
        };
        let nil = tag.attribute_in(SCHEMA_INSTANCE, "nil").map(str::trim);
        RawFact {
            document,
            ordinal,
            id: owned("id"),
            name: owned("name"),
            concept: tag.token("name").and_then(|name| tag.scope.name(name)),
            context: owned("contextRef"),
            unit: owned("unitRef"),
            target: owned("target"),
            format: tag
                .attribute("format")
                .map(|format| (format.to_owned(), tag.scope.name(format))),
            scale: match tag.token("scale") {
                None => Some(0),
                Some(scale) => scale.parse().ok(),
            },
            sign: match (tag.token("sign"), printed_before) {
                (None, _) => Some(SignConvention::Explicit),
                (Some("-"), Some('(')) => Some(SignConvention::AccountingParens),
                (Some("-"), Some('-' | '\u{2212}' | '\u{2013}')) => Some(SignConvention::Explicit),
                (Some("-"), _) => Some(SignConvention::UnsignedContra),
                (Some(_), _) => None,
            },
            is_negative: tag.token("sign").is_some(),
            decimals: owned("decimals"),
            precision: owned("precision"),
            is_nil: matches!(nil, Some("true" | "1")),
            is_in_tuple: open.contains(&Open::Tuple) || tag.attribute("tupleRef").is_some(),
            place,
            continued_at: owned("continuedAt"),
            text: ShortText::default(),
            has_child: false,
            problem: match nil {
                None | Some("true" | "1" | "false" | "0") => None,
                _ => Some(Unreadable::Attribute("xsi:nil")),
            },
        }
    }

    fn push(&mut self, text: &str) {
        if self.has_child && !text.trim().is_empty() {
            self.problem = Some(Unreadable::Nesting);
        }
        self.text.push(text);
    }

    /// Takes the value of a fact that this fact encloses.
    fn enclose(&mut self, inner: &mut RawFact) {
        let format = |fact: &RawFact| fact.format.as_ref().map(|(_, name)| name.clone());
        let agrees = format(self) == format(inner)
            && self.scale == inner.scale
            && self.unit == inner.unit
            && !inner.is_nil;
        if !agrees {
            inner.problem = Some(Unreadable::Nesting);
        }
        if !agrees
            || inner.problem.is_some()
            || self.has_child
            || self.text.is_too_long
            || !self.text.text.trim().is_empty()
            || (self.continued_at.is_some() && inner.continued_at.is_some())
        {
            self.problem = Some(Unreadable::Nesting);
        }
        self.has_child = true;
        self.text = inner.text.clone();
        self.continued_at = self
            .continued_at
            .take()
            .or_else(|| inner.continued_at.clone());
    }

    /// Gives the printed text and the number.
    fn read(&self, continuations: &Continuations) -> (String, Result<Number, Unreadable>) {
        let text = self.full_text(continuations);
        let printed = text.as_deref().unwrap_or(&self.text.text);
        let printed = printed
            .split_ascii_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let reading = match (&self.problem, text) {
            _ if self.is_nil => Err(Unreadable::Nil),
            (Some(problem), _) => Err(problem.clone()),
            (None, Err(problem)) => Err(problem),
            (None, Ok(_)) => self.number(&printed),
        };
        (printed, reading)
    }

    fn full_text(&self, continuations: &Continuations) -> Result<String, Unreadable> {
        let mut text = self.text.clone();
        let mut next = self.continued_at.as_ref();
        let mut seen = HashSet::new();
        loop {
            let Some(id) = next else {
                return if text.is_too_long {
                    Err(Unreadable::Length)
                } else {
                    Ok(text.text)
                };
            };
            if id.is_empty() || !seen.insert(id) {
                return Err(Unreadable::Continuation);
            }
            let Some(Some((more, after))) = continuations.get(id) else {
                return Err(Unreadable::Continuation);
            };
            text.push(&more.text);
            text.is_too_long |= more.is_too_long;
            if text.is_too_long {
                return Err(Unreadable::Length);
            }
            next = after.as_ref();
        }
    }

    fn number(&self, text: &str) -> Result<Number, Unreadable> {
        let scale = self
            .scale
            .filter(|scale| (-MAX_SCALE..=MAX_SCALE).contains(scale))
            .ok_or(Unreadable::Attribute("scale"))?;
        let sign = self.sign.ok_or(Unreadable::Attribute("sign"))?;
        let printed = match &self.format {
            None => read_plain(text),
            Some((format, name)) => name
                .as_ref()
                .and_then(Format::of)
                .ok_or_else(|| Unreadable::Format(format.clone()))?
                .read(text),
        };
        let Printed {
            magnitude,
            shown_decimals,
        } = printed.ok_or(Unreadable::Text)?;
        let magnitude = magnitude.scaled(scale).ok_or(Unreadable::Range)?;
        let value = if self.is_negative {
            magnitude.negated()
        } else {
            magnitude
        };
        Ok(Number {
            value,
            accuracy: Accuracy::read(self.decimals.as_deref(), self.precision.as_deref(), value),
            scale,
            shown_decimals,
            sign,
        })
    }
}

/// Gives equal values the same index.
struct Interner<T> {
    ids: HashMap<T, usize>,
    items: Vec<T>,
}

impl<T> Default for Interner<T> {
    fn default() -> Self {
        Interner {
            ids: HashMap::new(),
            items: Vec::new(),
        }
    }
}

impl<T: Clone + Eq + Hash> Interner<T> {
    fn id(&mut self, item: &T) -> usize {
        if let Some(id) = self.ids.get(item) {
            return *id;
        }
        let id = self.items.len();
        self.ids.insert(item.clone(), id);
        self.items.push(item.clone());
        id
    }
}
