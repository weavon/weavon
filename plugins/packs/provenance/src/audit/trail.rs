use weavon_plugin_kit::doc::concat;
use weavon_plugin_kit::json::JsonValue;

use super::field;
use crate::finding::{Findings, Level};
use crate::names::{can_compare, table};

/// One operation on an object. Each field can be empty.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Event {
    /// The time, in the format of RFC 3339.
    pub time: String,
    /// The person or the program that did the operation.
    pub actor: String,
    /// The operation, for example `redact`.
    pub action: String,
    /// The object of the operation, for example a file.
    pub object: String,
    /// More information about the operation.
    pub detail: String,
    /// The state of the object before the operation, for example its digest.
    pub before: String,
    /// The state of the object after the operation.
    pub after: String,
}

impl Event {
    pub(super) fn read(item: &JsonValue<'_>) -> Event {
        Event {
            time: field(item, "time"),
            actor: field(item, "actor"),
            action: field(item, "action"),
            object: field(item, "object"),
            detail: field(item, "detail"),
            before: field(item, "before"),
            after: field(item, "after"),
        }
    }

    pub(super) fn fields(&self) -> Vec<(&str, &str)> {
        vec![
            ("time", &self.time),
            ("actor", &self.actor),
            ("action", &self.action),
            ("object", &self.object),
            ("detail", &self.detail),
            ("before", &self.before),
            ("after", &self.after),
        ]
    }
}

/// The part of a time in UTC that has the order of the time as text.
fn utc(time: &str) -> Option<&str> {
    const SECONDS: usize = "2026-12-22T08:30:00".len();
    let time = time.strip_suffix('Z')?;
    let bytes = time.as_bytes();
    let is_time = bytes.len() >= SECONDS && bytes.get(4) == Some(&b'-') && bytes[10] == b'T';
    is_time.then_some(time)
}

pub(super) fn check(events: &[Event], findings: &mut Findings) {
    let Some(mut states) = table::<&str>(events.len()) else {
        return;
    };
    let mut last_time: Option<&str> = None;
    let mut other_times = 0;
    for (index, event) in events.iter().enumerate() {
        if !can_compare(&[&event.time, &event.object, &event.before]) {
            break;
        }
        let item = || format!("Event {}", index + 1);
        for (name, value) in [
            ("time", &event.time),
            ("actor", &event.actor),
            ("action", &event.action),
        ] {
            if value.is_empty() {
                findings.warning(item(), format!("The event has no {name}."));
            }
        }
        match utc(&event.time) {
            Some(time) => {
                if last_time.is_some_and(|last| time < last) {
                    findings.error(item(), "The time is before the time of an earlier event.");
                }
                last_time = last_time.max(Some(time));
            }
            None if !event.time.is_empty() => other_times += 1,
            None => {}
        }
        if event.object.is_empty() {
            continue;
        }
        let state = states.get(event.object.as_str());
        if let Some(state) = state.filter(|_| !event.before.is_empty())
            && *state != event.before
        {
            let text = concat(&[
                "The state of ",
                &event.object,
                " before the event is not its state after the last event. A change is not in the trail.",
            ]);
            findings.error(item(), text);
        }
        if !event.after.is_empty() {
            states.insert(&event.object, &event.after);
        }
    }
    if other_times > 0 {
        let text =
            format!("The plugin checks the order of UTC times only. Other times: {other_times}.");
        findings.add(Level::NotChecked, "Event times", text);
    }
}
