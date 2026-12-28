//! Audit trails and privilege logs in JSON.
//!
//! A trail is a JSON object with the lists `events` and `privilege_log`, a JSON
//! array of objects, one object, or NDJSON, which has one JSON object on each
//! line. An object with the key `action` is an event, and an object with the
//! key `basis` is an entry of a privilege log.

mod page;
mod privilege;
mod trail;

use weavon_plugin_kit::json::{self, JsonKind, JsonValue};
use weavon_plugin_kit::text::lines;
use weavon_plugin_kit::work::{Kept, check_fuel, push, push_text};
use weavon_plugin_sdk::{Failure, fueled, proceed};

use crate::MAX_ROWS;
use crate::digest::{Algorithm, Budget};
use crate::finding::{Findings, Level};
use crate::names::{can_compare, table};

pub use self::privilege::Entry;
pub use self::trail::Event;
pub(crate) use page::write;

/// The largest number of values of one JSON text.
pub const MAX_VALUES: usize = 1 << 20;

/// The measured fuel to read and write one event.
const FUEL_PER_ENTRY: u64 = 36_000;

/// The digest that connects a line of an NDJSON trail to the line before it.
const CHAIN: Algorithm = Algorithm::Sha256;

/// The events and the privilege log of one file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Trail<'t> {
    /// The title, or an empty text.
    pub title: String,
    /// The events, in the order of the file.
    pub events: Vec<Event>,
    /// The entries of the privilege log, in the order of the file.
    pub privileges: Vec<Entry>,
    /// The lines of an NDJSON trail, and the value `prev` of each line. The
    /// list is empty for a trail in one JSON value.
    lines: Vec<(&'t str, String)>,
}

impl<'t> Trail<'t> {
    /// Reads a JSON or an NDJSON trail.
    ///
    /// # Errors
    ///
    /// [`Failure::UnknownFormat`] for JSON with an object that is not an event
    /// and not an entry of a privilege log, [`Failure::Malformed`] for text
    /// that is not JSON, and [`Failure::Limit`] for data that is too
    /// deep or that passes [`MAX_VALUES`] or [`MAX_ROWS`].
    pub fn parse(text: &'t str) -> Result<Trail<'t>, Failure> {
        /// The measured fuel to find the text of a line two times.
        const UNITS_PER_BYTE: u64 = 80;
        // After a failure the run ends, so it uses no fuel to release the entries.
        let mut trail = Kept::new(Trail::default());
        let has_text =
            |line: &&str| proceed(line.len() as u64 * UNITS_PER_BYTE) && !line.trim().is_empty();
        let lines = || lines(text).filter(has_text);
        if lines().nth(1).is_none() || !lines().next().is_some_and(is_object) {
            json::read(text.as_bytes(), MAX_VALUES, |root| trail.read(&root))?;
            return Ok(Kept::into_inner(trail));
        }
        for line in lines() {
            json::read(line.as_bytes(), MAX_VALUES, |root| {
                trail.add(&root)?;
                push(&mut trail.lines, (line, field(&root, "prev")))
            })?;
        }
        Ok(Kept::into_inner(trail))
    }

    fn read(&mut self, root: &JsonValue<'_>) -> Result<(), Failure> {
        if root.kind() == JsonKind::Array {
            return self.add_all(root);
        }
        let lists = ["events", "privilege_log"].map(|name| root.lookup(name));
        if lists.iter().all(Option::is_none) {
            return self.add(root);
        }
        self.title = field(root, "title");
        lists
            .iter()
            .flatten()
            .try_for_each(|list| self.add_all(list))
    }

    fn add_all(&mut self, list: &JsonValue<'_>) -> Result<(), Failure> {
        list.items().try_for_each(|item| self.add(&item))
    }

    fn add(&mut self, item: &JsonValue<'_>) -> Result<(), Failure> {
        if self.events.len() + self.privileges.len() == MAX_ROWS {
            return Err(Failure::Limit);
        }
        check_fuel(0)?;
        if item.lookup("action").is_some() {
            push(&mut self.events, Event::read(item))
        } else if item.lookup("basis").is_some() {
            push(&mut self.privileges, Entry::read(item))
        } else {
            Err(Failure::UnknownFormat)
        }
    }

    /// Checks the chain of the lines, the order and the states of the events,
    /// and the entries of the privilege log.
    pub fn check(&self, budget: &mut Budget) -> Findings {
        let mut findings = Findings::default();
        budget.reserve((self.events.len() + self.privileges.len()) as u64 * FUEL_PER_ENTRY);
        self.check_chain(budget, &mut findings);
        trail::check(&self.events, &mut findings);
        let Some(mut numbers) = table(self.privileges.len()) else {
            return findings;
        };
        for entry in &self.privileges {
            let Entry {
                control_number,
                date,
                author,
                basis,
                description,
                ..
            } = entry;
            if !can_compare(&[control_number, date, author, basis, description]) {
                break;
            }
            entry.check(&mut findings);
            if !control_number.is_empty() && numbers.insert(control_number, ()).is_some() {
                let text = "Two entries of the privilege log have the same control number.";
                findings.error(&entry.control_number, text);
            }
        }
        findings
    }

    fn check_chain(&self, budget: &mut Budget, findings: &mut Findings) {
        if fueled(&self.lines).all(|(_, digest)| digest.is_empty()) {
            return;
        }
        if self
            .lines
            .first()
            .is_some_and(|(_, digest)| !digest.is_empty())
        {
            let text = "The first line names a line before it. The start of the trail is missing.";
            findings.error("Line 1", text);
        }
        for (index, pair) in self.lines.windows(2).enumerate() {
            let [(before, _), (_, digest)] = pair else {
                continue;
            };
            let item = format!("Line {}", index + 2);
            if !budget.take(CHAIN, before.len() as u64) {
                let text = "The trail is above the limit of one run. The plugin did not check the chain from this line.";
                findings.add(Level::NotChecked, item, text);
                return;
            }
            let expected = CHAIN.digest(before.as_bytes()).to_string();
            if digest.eq_ignore_ascii_case(&expected) {
                findings.add(Level::Passed, item, "The digest matches the line before.");
            } else {
                findings.error(item, "The digest does not match the line before.");
            }
        }
    }
}

/// Writes the events and then the privilege log as NDJSON with a chain. From
/// the second line, the value `prev` is the SHA-256 digest of the line before,
/// without its line end.
pub fn to_ndjson(events: &[Event], privileges: &[Entry]) -> String {
    let events = events.iter().map(Event::fields);
    let mut out = String::new();
    let mut digest = String::new();
    for fields in events.chain(privileges.iter().map(Entry::fields)) {
        let start = out.len();
        let fields = fields.into_iter().chain([("prev", digest.as_str())]);
        write_object(fields, &mut out);
        let line = out.get(start..).unwrap_or_default();
        digest = CHAIN.digest(line.as_bytes()).to_string();
        out.push('\n');
    }
    out
}

/// Writes the fields that have a value. The keys `action` and `basis` show the
/// type of the object, so they are always there.
fn write_object<'f>(fields: impl Iterator<Item = (&'f str, &'f str)>, out: &mut String) {
    let mut mark = '{';
    for (name, value) in fields {
        if value.is_empty() && !matches!(name, "action" | "basis") {
            continue;
        }
        out.push(mark);
        weavon_ast::json::write_escaped_str(out, name);
        out.push(':');
        weavon_ast::json::write_escaped_str(out, value);
        mark = ',';
    }
    out.push('}');
}

fn is_object(line: &str) -> bool {
    let line = line.trim();
    line.starts_with('{') && line.ends_with('}')
}

/// The text of the field `name`, or an empty text. A list gives its values
/// with commas, and an object gives its names and values with commas. Without the memory
/// for the text, this ends the run as [`push_text`] does.
fn field(item: &JsonValue<'_>, name: &str) -> String {
    let mut text = String::new();
    let value = item.lookup(name);
    let result = value.map_or(Ok(()), |value| flatten(&value, &mut text));
    result.map_or_else(|_| String::new(), |()| text)
}

fn flatten(value: &JsonValue<'_>, out: &mut String) -> Result<(), Failure> {
    match value.kind() {
        JsonKind::String(text) | JsonKind::Number(text) => push_text(out, text)?,
        JsonKind::Bool(value) => push_text(out, if value { "true" } else { "false" })?,
        JsonKind::Null => {}
        JsonKind::Array => {
            for (index, item) in value.items().enumerate() {
                push_text(out, if index == 0 { "" } else { ", " })?;
                flatten(&item, out)?;
            }
        }
        JsonKind::Object => {
            for (index, (name, item)) in value.entries().enumerate() {
                push_text(out, if index == 0 { "" } else { ", " })?;
                push_text(out, name)?;
                push_text(out, " = ")?;
                flatten(&item, out)?;
            }
        }
    }
    Ok(())
}
