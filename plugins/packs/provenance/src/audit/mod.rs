//! Audit trails and privilege logs in JSON.
//!
//! A trail is a JSON object with the lists `events` and `privilege_log`, a JSON
//! array of objects, one object, or NDJSON, which has one JSON object on each
//! line. An object with the key `action` is an event, and an object with the
//! key `basis` is an entry of a privilege log.

mod page;
mod privilege;
mod trail;

use std::collections::HashSet;
use std::mem::ManuallyDrop;

use weavon_ast::json::{JsonKind, JsonTape, JsonValue};
use weavon_plugin_kit::work::check_fuel;
use weavon_plugin_sdk::Failure;

use crate::MAX_ROWS;
use crate::digest::{Algorithm, Budget};
use crate::finding::{Findings, Level};

pub use self::privilege::Entry;
pub use self::trail::Event;
pub(crate) use page::write;

/// The largest number of JSON values of one file.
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
        /// The measured fuel to parse one byte of JSON.
        const UNITS_PER_BYTE: u64 = 64;
        // After a failure the run ends, so it uses no fuel to release the entries.
        let mut trail = ManuallyDrop::new(Trail::default());
        let lines = || text.lines().filter(|line| !line.trim().is_empty());
        if lines().nth(1).is_none() || !lines().next().is_some_and(is_object) {
            trail.read(&parse(text, MAX_VALUES)?.root())?;
            return Ok(ManuallyDrop::into_inner(trail));
        }
        let mut values_left = MAX_VALUES;
        for line in lines() {
            check_fuel(line.len() as u64 * UNITS_PER_BYTE)?;
            let tape = parse(line, values_left)?;
            values_left = values_left.saturating_sub(tape.value_count());
            trail.add(&tape.root())?;
            trail.lines.push((line, field(&tape.root(), "prev")));
        }
        Ok(ManuallyDrop::into_inner(trail))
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
            self.events.push(Event::read(item));
        } else if item.lookup("basis").is_some() {
            self.privileges.push(Entry::read(item));
        } else {
            return Err(Failure::UnknownFormat);
        }
        Ok(())
    }

    /// Checks the chain of the lines, the order and the states of the events,
    /// and the entries of the privilege log.
    pub fn check(&self, budget: &mut Budget) -> Findings {
        let mut findings = Findings::default();
        budget.reserve((self.events.len() + self.privileges.len()) as u64 * FUEL_PER_ENTRY);
        self.check_chain(budget, &mut findings);
        trail::check(&self.events, &mut findings);
        let mut numbers = HashSet::new();
        for entry in &self.privileges {
            entry.check(&mut findings);
            if !entry.control_number.is_empty() && !numbers.insert(&entry.control_number) {
                let text = "Two entries of the privilege log have the same control number.";
                findings.error(&entry.control_number, text);
            }
        }
        findings
    }

    fn check_chain(&self, budget: &mut Budget, findings: &mut Findings) {
        if self.lines.iter().all(|(_, digest)| digest.is_empty()) {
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
            if CHAIN.digest(before.as_bytes()).to_string() == digest.to_ascii_lowercase() {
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

fn parse(text: &str, max_values: usize) -> Result<JsonTape<'_>, Failure> {
    JsonTape::parse_with_max_values(text.as_bytes(), max_values).map_err(|error| {
        if error.is_too_deep() || error.is_too_many_values() {
            Failure::Limit
        } else {
            Failure::Malformed
        }
    })
}

/// The text of the field `name`, or an empty text. A list gives its values
/// with commas, and an object gives its names and values with commas.
fn field(item: &JsonValue<'_>, name: &str) -> String {
    let mut text = String::new();
    if let Some(value) = item.lookup(name) {
        flatten(&value, &mut text);
    }
    text
}

fn flatten(value: &JsonValue<'_>, out: &mut String) {
    match value.kind() {
        JsonKind::String(text) | JsonKind::Number(text) => out.push_str(text),
        JsonKind::Bool(value) => out.push_str(if value { "true" } else { "false" }),
        JsonKind::Null => {}
        JsonKind::Array => {
            for (index, item) in value.items().enumerate() {
                out.push_str(if index == 0 { "" } else { ", " });
                flatten(&item, out);
            }
        }
        JsonKind::Object => {
            for (index, (name, item)) in value.entries().enumerate() {
                out.push_str(if index == 0 { "" } else { ", " });
                out.push_str(name);
                out.push_str(" = ");
                flatten(&item, out);
            }
        }
    }
}
