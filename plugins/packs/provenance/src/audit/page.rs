use std::collections::BTreeMap;
use std::mem::ManuallyDrop;

use weavon_plugin_kit::doc::Cell;
use weavon_plugin_kit::work::check_fuel;
use weavon_plugin_sdk::{Failure, Output};

use super::{Entry, Event, Trail};
use crate::digest::Budget;
use crate::page::Page;

/// The measured fuel to check one entry, without the digest of its line.
const UNITS_PER_CHECKED_ENTRY: u64 = 6_000;

pub(crate) fn write(text: &str, budget: &mut Budget, output: &mut Output) -> Result<(), Failure> {
    // The run ends after the trail, so it uses no fuel to release the trail.
    let trail = ManuallyDrop::new(Trail::parse(text)?);
    let title = match (trail.title.as_str(), trail.events.is_empty()) {
        ("", true) => "Privilege log",
        ("", false) => "Audit trail",
        (title, _) => title,
    };
    let mut page = Page::start(output, title)?;
    let number = |number: usize| match number {
        0 => Cell::default(),
        number => Cell::text(&number.to_string()),
    };
    let times = || trail.events.iter().map(|event| event.time.as_str());
    page.facts([
        ("Events", number(trail.events.len())),
        (
            "First event",
            Cell::text(times().next().unwrap_or_default()),
        ),
        (
            "Last event",
            Cell::text(times().next_back().unwrap_or_default()),
        ),
        ("Privilege log entries", number(trail.privileges.len())),
    ])?;
    let entries = trail.events.len() + trail.privileges.len();
    check_fuel(entries as u64 * UNITS_PER_CHECKED_ENTRY)?;
    page.findings(&trail.check(budget))?;
    if !trail.events.is_empty() {
        let actions = trail.events.iter().map(|event| event.action.as_str());
        write_totals("Actions", ["Action", "Events"], actions, &mut page)?;
        let actors = trail.events.iter().map(|event| event.actor.as_str());
        write_totals("Actors", ["Actor", "Events"], actors, &mut page)?;
        write_events(&trail.events, &mut page)?;
    }
    if !trail.privileges.is_empty() {
        let bases = trail.privileges.iter().map(|entry| entry.basis.as_str());
        write_totals("Privilege", ["Basis", "Documents"], bases, &mut page)?;
        write_entries(&trail.privileges, &mut page)?;
    }
    page.finish()
}

fn write_totals<'v>(
    title: &str,
    head: [&str; 2],
    values: impl Iterator<Item = &'v str>,
    page: &mut Page<'_>,
) -> Result<(), Failure> {
    let mut totals: BTreeMap<&str, usize> = BTreeMap::new();
    for value in values {
        *totals.entry(value).or_default() += 1;
    }
    page.heading(1, title)?;
    let rows = totals.iter().map(|(name, total)| {
        let name = if name.is_empty() { "(none)" } else { name };
        vec![Cell::text(name), Cell::text(&total.to_string())]
    });
    page.table(&head, rows)
}

fn write_events(events: &[Event], page: &mut Page<'_>) -> Result<(), Failure> {
    page.heading(1, "Events")?;
    let rows = events.iter().enumerate().map(|(index, event)| {
        vec![
            Cell::text(&(index + 1).to_string()),
            Cell::text(&event.time),
            Cell::text(&event.actor),
            Cell::text(&event.action),
            Cell::code(&event.object),
            Cell::text(&event.detail),
            Cell::code(&event.before),
            Cell::code(&event.after),
        ]
    });
    let head = [
        "Event", "Time", "Actor", "Action", "Object", "Detail", "Before", "After",
    ];
    page.table(&head, rows)
}

fn write_entries(entries: &[Entry], page: &mut Page<'_>) -> Result<(), Failure> {
    page.heading(1, "Privilege log")?;
    let rows = entries.iter().map(|entry| {
        vec![
            Cell::code(&entry.control_number),
            Cell::text(&entry.date),
            Cell::text(&entry.kind),
            Cell::text(&entry.author),
            Cell::text(&entry.recipients),
            Cell::text(&entry.basis),
            Cell::text(&entry.treatment),
            Cell::text(&entry.description),
        ]
    });
    let head = [
        "Document",
        "Date",
        "Type",
        "Author",
        "Recipients",
        "Basis",
        "Treatment",
        "Description",
    ];
    page.table(&head, rows)
}
