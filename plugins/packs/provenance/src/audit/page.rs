use std::collections::BTreeMap;

use weavon_plugin_kit::doc::{text_cell, words};
use weavon_plugin_sdk::{Failure, Output};

use super::{Entry, Event, Trail};
use crate::digest::Budget;
use crate::page::{Page, code_cell};

pub(crate) fn write(text: &str, output: &mut Output) -> Result<(), Failure> {
    let trail = Trail::parse(text)?;
    let title = match (trail.title.as_str(), trail.events.is_empty()) {
        ("", true) => "Privilege log",
        ("", false) => "Audit trail",
        (title, _) => title,
    };
    let mut page = Page::start(output, title)?;
    let number = |number: usize| match number {
        0 => Vec::new(),
        number => words(&number.to_string()),
    };
    let times = || trail.events.iter().map(|event| event.time.as_str());
    page.facts([
        ("Events", number(trail.events.len())),
        ("First event", words(times().next().unwrap_or_default())),
        ("Last event", words(times().next_back().unwrap_or_default())),
        ("Privilege log entries", number(trail.privileges.len())),
    ])?;
    page.findings(&trail.check(&mut Budget::plugin()))?;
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
        vec![text_cell(name), text_cell(&total.to_string())]
    });
    page.table(&head, rows.collect())
}

fn write_events(events: &[Event], page: &mut Page<'_>) -> Result<(), Failure> {
    page.heading(1, "Events")?;
    let rows = events.iter().enumerate().map(|(index, event)| {
        vec![
            text_cell(&(index + 1).to_string()),
            text_cell(&event.time),
            text_cell(&event.actor),
            text_cell(&event.action),
            code_cell(&event.object),
            text_cell(&event.detail),
            code_cell(&event.before),
            code_cell(&event.after),
        ]
    });
    let head = [
        "Event", "Time", "Actor", "Action", "Object", "Detail", "Before", "After",
    ];
    page.table(&head, rows.collect())
}

fn write_entries(entries: &[Entry], page: &mut Page<'_>) -> Result<(), Failure> {
    page.heading(1, "Privilege log")?;
    let rows = entries.iter().map(|entry| {
        vec![
            code_cell(&entry.control_number),
            text_cell(&entry.date),
            text_cell(&entry.kind),
            text_cell(&entry.author),
            text_cell(&entry.recipients),
            text_cell(&entry.basis),
            text_cell(&entry.treatment),
            text_cell(&entry.description),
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
    page.table(&head, rows.collect())
}
