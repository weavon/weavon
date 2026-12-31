//! The aspects of a fact: the entity, the period, the dimensions and the unit.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use crate::name::Name;
use crate::xml::{Element, Node};

pub(crate) const INSTANCE: &str = "http://www.xbrl.org/2003/instance";
const DIMENSIONS: &str = "http://xbrl.org/2006/xbrldi";
const CURRENCIES: &str = "http://www.xbrl.org/2003/iso4217";

/// The entity, the period and the dimensions of a fact.
///
/// Two `xbrli:context` elements with the same content give equal contexts.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Context {
    /// The entity that reports the fact.
    pub entity: Entity,
    /// The date or the time span of the fact.
    pub period: Period,
    /// The dimensions that separate the fact from the total of the entity.
    pub dimensions: Dimensions,
}

/// The identifier of a reporting entity.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Entity {
    /// The scheme of the identifier, for example `http://www.sec.gov/CIK`.
    pub scheme: String,
    /// The identifier in the scheme.
    pub identifier: String,
}

/// The date or the time span of a fact.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Period {
    /// The end of one day.
    Instant(Date),
    /// All days from `start` to `end`.
    Duration {
        /// The first day.
        start: Date,
        /// The last day.
        end: Date,
    },
    /// No limit in time.
    Forever,
}

/// A day of the Gregorian calendar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Date {
    year: u16,
    month: u8,
    day: u8,
}

/// The dimension members of a context, and each other part of its segment and
/// its scenario.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Dimensions {
    /// The member of each dimension.
    pub members: BTreeMap<Name, Member>,
    /// The content of the segment and the scenario that is not a dimension.
    pub other: Vec<String>,
}

/// The member of a dimension.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Member {
    /// A member that the taxonomy names.
    Explicit(Name),
    /// A value that the filer wrote.
    Typed(String),
}

/// The unit of a fact.
///
/// A unit is a product of measures, or a product divided by a product.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Unit {
    /// The measures, in the order of their names.
    pub numerator: Vec<Name>,
    /// The measures below the line. It is empty for a unit with no division.
    pub denominator: Vec<Name>,
}

impl Date {
    /// Makes a date when the calendar has that day.
    #[must_use]
    pub fn new(year: u16, month: u8, day: u8) -> Option<Self> {
        let is_valid = (1..=9999).contains(&year)
            && (1..=12).contains(&month)
            && (1..=days_in(year, month)).contains(&day);
        is_valid.then_some(Date { year, month, day })
    }

    fn parse(text: &str) -> Option<Self> {
        let part = |range| {
            let digits: &str = text.get(range)?;
            digits
                .bytes()
                .all(|byte| byte.is_ascii_digit())
                .then(|| digits.parse::<u16>().ok())?
        };
        let has_dashes =
            text.len() == 10 && text.get(4..5) == Some("-") && text.get(7..8) == Some("-");
        if !has_dashes {
            return None;
        }
        Date::new(
            part(0..4)?,
            u8::try_from(part(5..7)?).ok()?,
            u8::try_from(part(8..10)?).ok()?,
        )
    }

    fn previous(self) -> Option<Self> {
        let Date { year, month, day } = self;
        match (month, day) {
            (1, 1) => Date::new(year - 1, 12, 31),
            (_, 1) => Date::new(year, month - 1, days_in(year, month - 1)),
            _ => Date::new(year, month, day - 1),
        }
    }
}

impl fmt::Display for Date {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

fn days_in(year: u16, month: u8) -> u8 {
    match month {
        2 if year.is_multiple_of(400) || (year.is_multiple_of(4) && !year.is_multiple_of(100)) => {
            29
        }
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

impl fmt::Display for Period {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Period::Instant(date) => write!(f, "{date}"),
            Period::Duration { start, end } => write!(f, "{start}/{end}"),
            Period::Forever => f.write_str("forever"),
        }
    }
}

impl fmt::Display for Member {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Member::Explicit(name) => write!(f, "{name}"),
            Member::Typed(value) => f.write_str(value),
        }
    }
}

impl Dimensions {
    /// One text for each part, for example
    /// `us-gaap:StatementBusinessSegmentsAxis=ex:CloudMember`.
    pub fn labels(&self) -> impl Iterator<Item = String> {
        let members = self
            .members
            .iter()
            .map(|(dimension, member)| format!("{dimension}={member}"));
        members.chain(self.other.iter().cloned())
    }
}

impl Unit {
    /// The three-letter code when the unit is one currency.
    #[must_use]
    pub fn currency(&self) -> Option<&str> {
        self.single(CURRENCIES)
            .filter(|code| code.len() == 3 && code.bytes().all(|byte| byte.is_ascii_uppercase()))
    }

    /// Returns true when the unit is a number of shares.
    #[must_use]
    pub fn is_shares(&self) -> bool {
        self.single(INSTANCE) == Some("shares")
    }

    /// Returns true when the unit is a number with no measure.
    #[must_use]
    pub fn is_pure(&self) -> bool {
        self.single(INSTANCE) == Some("pure")
    }

    fn single(&self, namespace: &str) -> Option<&str> {
        match (self.numerator.as_slice(), self.denominator.as_slice()) {
            ([measure], []) if measure.namespace() == namespace => Some(measure.local()),
            _ => None,
        }
    }
}

/// Writes the unit with its measures, for example `iso4217:USD/xbrli:shares`.
impl fmt::Display for Unit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write_product(f, &self.numerator)?;
        if !self.denominator.is_empty() {
            f.write_str("/")?;
            write_product(f, &self.denominator)?;
        }
        Ok(())
    }
}

fn write_product(f: &mut fmt::Formatter<'_>, measures: &[Name]) -> fmt::Result {
    for (index, measure) in measures.iter().enumerate() {
        if index > 0 {
            f.write_str("*")?;
        }
        match measure.namespace() {
            CURRENCIES => write!(f, "iso4217:{}", measure.local())?,
            INSTANCE => write!(f, "xbrli:{}", measure.local())?,
            namespace => write!(f, "{{{namespace}}}{}", measure.local())?,
        }
    }
    Ok(())
}

/// Reads an `xbrli:context` element.
pub(crate) fn read_context(element: &Element) -> Option<Context> {
    let mut identifiers = Vec::new();
    let mut periods = Vec::new();
    let mut containers = Vec::new();
    for child in element.children() {
        if child.is(INSTANCE, "entity") {
            for part in child.children() {
                if part.is(INSTANCE, "identifier") {
                    identifiers.push(part);
                } else {
                    containers.push(part);
                }
            }
        } else if child.is(INSTANCE, "period") {
            periods.push(child);
        } else {
            containers.push(child);
        }
    }
    let ([identifier], [period]) = (identifiers.as_slice(), periods.as_slice()) else {
        return None;
    };
    let mut dimensions = Dimensions::default();
    for container in containers {
        if !container.is(INSTANCE, "segment") && !container.is(INSTANCE, "scenario") {
            return None;
        }
        for part in container.children() {
            read_dimension(part, &mut dimensions)?;
        }
    }
    dimensions.other.sort();
    Some(Context {
        entity: Entity {
            scheme: identifier.attribute("scheme")?.to_owned(),
            identifier: identifier.text(),
        },
        period: read_period(period)?,
        dimensions,
    })
}

fn read_dimension(part: &Element, dimensions: &mut Dimensions) -> Option<()> {
    let member = if part.is(DIMENSIONS, "explicitMember") {
        Member::Explicit(part.scope.name(&part.text())?)
    } else if part.is(DIMENSIONS, "typedMember") {
        let mut value = String::new();
        for child in part.children() {
            write_canonical(child, &mut value);
        }
        Member::Typed(value)
    } else {
        let mut content = String::new();
        write_canonical(part, &mut content);
        dimensions.other.push(content);
        return Some(());
    };
    let dimension = part.scope.name(part.attribute("dimension")?)?;
    let is_new = dimensions.members.insert(dimension, member).is_none();
    is_new.then_some(())
}

fn read_period(element: &Element) -> Option<Period> {
    let parts: Vec<&Element> = element.children().collect();
    match parts.as_slice() {
        [instant] if instant.is(INSTANCE, "instant") => {
            Some(Period::Instant(read_last_day(&instant.text())?))
        }
        [forever] if forever.is(INSTANCE, "forever") => Some(Period::Forever),
        [start, end] if start.is(INSTANCE, "startDate") && end.is(INSTANCE, "endDate") => {
            let start = start.text();
            let start = Date::parse(start.strip_suffix("T00:00:00").unwrap_or(&start))?;
            let end = read_last_day(&end.text())?;
            (start <= end).then_some(Period::Duration { start, end })
        }
        _ => None,
    }
}

/// Reads the last day of a period. A date means the end of that day, and
/// midnight at the start of a day means the end of the day before.
fn read_last_day(text: &str) -> Option<Date> {
    match text.strip_suffix("T00:00:00") {
        Some(day) => Date::parse(day)?.previous(),
        None => Date::parse(text),
    }
}

/// Reads an `xbrli:unit` element.
pub(crate) fn read_unit(element: &Element) -> Option<Unit> {
    let parts: Vec<&Element> = element.children().collect();
    match parts.as_slice() {
        [divide] if divide.is(INSTANCE, "divide") => {
            let sides: Vec<&Element> = divide.children().collect();
            match sides.as_slice() {
                [above, below]
                    if above.is(INSTANCE, "unitNumerator")
                        && below.is(INSTANCE, "unitDenominator") =>
                {
                    Some(Unit {
                        numerator: read_measures(above.children())?,
                        denominator: read_measures(below.children())?,
                    })
                }
                _ => None,
            }
        }
        parts => Some(Unit {
            numerator: read_measures(parts.iter().copied())?,
            denominator: Vec::new(),
        }),
    }
}

fn read_measures<'a>(elements: impl Iterator<Item = &'a Element>) -> Option<Vec<Name>> {
    let mut measures = elements
        .map(|element| {
            element
                .is(INSTANCE, "measure")
                .then(|| element.scope.name(&element.text()))?
        })
        .collect::<Option<Vec<Name>>>()?;
    measures.sort();
    (!measures.is_empty()).then_some(measures)
}

/// Writes an element so that equal content gives equal text.
fn write_canonical(element: &Element, out: &mut String) {
    let expanded = |namespace: &Option<Arc<str>>, local: &str| match namespace {
        Some(namespace) => format!("{{{namespace}}}{local}"),
        None => local.to_owned(),
    };
    let name = expanded(&element.namespace, &element.local);
    let mut attributes: Vec<String> = element
        .attributes
        .iter()
        .map(|(namespace, local, value)| format!(" {}={value:?}", expanded(namespace, local)))
        .collect();
    attributes.sort();
    out.push_str(&format!("<{name}{}>", attributes.concat()));
    for node in &element.nodes {
        match node {
            Node::Element(child) => write_canonical(child, out),
            Node::Text(text) => out.push_str(text.trim()),
        }
    }
    out.push_str(&format!("</{name}>"));
}
