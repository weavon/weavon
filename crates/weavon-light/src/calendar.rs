//! The iCalendar reader (RFC 5545).

use weavon_ast::{Attr, Inline, Pandoc};
use weavon_core::shared::{IdentifierSet, text_owned, words_to_inlines};
use weavon_core::{Context, Error, Result, Source, Sources};

use crate::cues::set_meta_if_absent;
use crate::lines::{Lines, Skipped, check_open};
use crate::records::{
    ContentLine, Field, Record, email_link, joined, lines_to_inlines, link, plain_words, unescape,
    unfolded,
};

#[derive(Clone, Copy)]
enum Kind {
    Text,
    List,
    Words,
    Percent,
    Code,
    Date,
    /// The end of the time. For a day without a time, the value is the day after.
    End,
    Duration,
    Person,
    Link,
}

const FIELD_NAMES: &str = "DTSTART\0Start\0\
DTEND\0End\0\
DUE\0Due\0\
DURATION\0Duration\0\
COMPLETED\0Completed\0\
RRULE\0Repeats\0\
RDATE\0Also on\0\
EXDATE\0Not on\0\
RECURRENCE-ID\0Replaces\0\
LOCATION\0Location\0\
ORGANIZER\0Organizer\0\
ATTENDEE\0Attendees\0\
STATUS\0Status\0\
PRIORITY\0Priority\0\
PERCENT-COMPLETE\0Complete\0\
CATEGORIES\0Categories\0\
RESOURCES\0Resources\0\
CONTACT\0Contact\0\
URL\0URL\0\
ATTACH\0Attachments\0\
COMMENT\0Comment";

const FIELD_KINDS: [Kind; 21] = [
    Kind::Date,
    Kind::End,
    Kind::Date,
    Kind::Duration,
    Kind::Date,
    Kind::Code,
    Kind::Date,
    Kind::Date,
    Kind::Date,
    Kind::Text,
    Kind::Person,
    Kind::Person,
    Kind::Words,
    Kind::Text,
    Kind::Percent,
    Kind::List,
    Kind::List,
    Kind::Text,
    Kind::Link,
    Kind::Link,
    Kind::Text,
];

pub(crate) fn read(sources: &Sources, context: &mut Context) -> Result<Pandoc> {
    let mut doc = Pandoc::default();
    let mut ids = IdentifierSet::new();
    for source in &sources.0 {
        read_source(source, context, &mut ids, &mut doc)?;
    }
    Ok(doc)
}

fn read_source(
    source: &Source,
    context: &mut Context,
    ids: &mut IdentifierSet,
    doc: &mut Pandoc,
) -> Result<()> {
    let mut lines = Lines::new(&source.text);
    let mut skipped = Skipped::new(&source.name);
    let mut is_calendar = source.text.trim().is_empty();
    let mut open: Vec<String> = Vec::new();
    let mut record: Option<(usize, Record)> = None;
    while let Some(line) = unfolded(&mut lines, context)? {
        if line.trim().is_empty() {
            continue;
        }
        let Some(line) = ContentLine::parse(&line) else {
            skipped.report(&line, lines.number, context);
            continue;
        };
        let component = line.value.trim();
        if line.name.eq_ignore_ascii_case("BEGIN") {
            check_open(open.len() + 1, context.limits.max_nesting_depth)?;
            open.push(component.to_ascii_uppercase());
            is_calendar |= line.is("BEGIN", "VCALENDAR");
            if record.is_none() {
                record = new_record(component).map(|record| (open.len(), record));
            }
        } else if line.name.eq_ignore_ascii_case("END") {
            let is_component = |name: &String| name.eq_ignore_ascii_case(component);
            let Some(depth) = open.iter().rposition(is_component) else {
                skipped.report("END", lines.number, context);
                continue;
            };
            open.truncate(depth);
            if let Some((_, done)) = record.take_if(|(at, _)| *at > depth) {
                finish(done, ids, doc);
            }
        } else if let Some((_, record)) = record.as_mut().filter(|(at, _)| *at == open.len()) {
            if line.name.eq_ignore_ascii_case("ATTACH") && has_embedded_data(&line) {
                skipped.report("ATTACH", lines.number, context);
            }
            property(&line, record);
        } else if open.len() == 1 {
            let is_any = |names: [&str; 2]| {
                names
                    .iter()
                    .any(|name| line.name.eq_ignore_ascii_case(name))
            };
            let key = if is_any(["NAME", "X-WR-CALNAME"]) {
                "title"
            } else if is_any(["DESCRIPTION", "X-WR-CALDESC"]) {
                "description"
            } else {
                continue;
            };
            set_meta_if_absent(&mut doc.meta, key, &unescape(line.value));
        }
    }
    if let Some((_, done)) = record {
        finish(done, ids, doc);
    }
    if !is_calendar {
        return Err(Error::Parse("The input has no VCALENDAR object.".into()));
    }
    Ok(())
}

fn new_record(component: &str) -> Option<Record> {
    let (class, fallback) = match component.to_ascii_uppercase().as_str() {
        "VEVENT" => ("event", "Event"),
        "VTODO" => ("todo", "Task"),
        "VJOURNAL" => ("journal", "Journal entry"),
        _ => return None,
    };
    Some(Record {
        class,
        fallback,
        ..Record::default()
    })
}

fn finish(mut record: Record, ids: &mut IdentifierSet, doc: &mut Pandoc) {
    drop_end_that_repeats_start(&mut record.fields);
    record.into_blocks(ids, &mut doc.blocks);
}

fn drop_end_that_repeats_start(fields: &mut Vec<Field>) {
    let value = |name: &str| fields.iter().find(|field| field.label == name);
    let is_same = match (value("Start"), value("End")) {
        (Some(start), Some(end)) => start.value == end.value,
        _ => false,
    };
    if is_same {
        fields.retain(|field| field.label != "End");
    }
}

fn property(line: &ContentLine<'_>, record: &mut Record) {
    if line.name.eq_ignore_ascii_case("SUMMARY") {
        record.name = unescape(line.value);
        return;
    }
    if line.name.eq_ignore_ascii_case("DESCRIPTION") {
        weavon_data::push2(&mut record.text, &unescape(line.value), "\n\n");
        return;
    }
    let mut parts = FIELD_NAMES.split('\0');
    for (order, &kind) in FIELD_KINDS.iter().enumerate() {
        let (Some(name), Some(label)) = (parts.next(), parts.next()) else {
            break;
        };
        if line.name.eq_ignore_ascii_case(name) {
            record.fields.push(Field {
                order,
                label: label.to_owned(),
                value: value(line, kind),
            });
            break;
        }
    }
}

fn value(line: &ContentLine<'_>, kind: Kind) -> Vec<Inline> {
    let text = match kind {
        Kind::Text => unescape(line.value),
        Kind::List => joined(line.value, ','),
        Kind::Words => plain_words(line.value),
        Kind::Percent => weavon_data::concat2(line.value.trim(), "%"),
        Kind::Code => {
            let rule = text_owned(line.value.trim().to_owned());
            return vec![Inline::code(Attr::default(), rule)];
        }
        Kind::Date | Kind::End => {
            let zone = line.parameter("TZID").unwrap_or_default();
            let is_end = matches!(kind, Kind::End);
            let mut out = String::new();
            for (index, item) in line.value.split(',').enumerate() {
                if index > 0 {
                    out.push_str(", ");
                }
                let trimmed = item.trim();
                match date(trimmed, &zone, is_end) {
                    Some(formatted) => out.push_str(&formatted),
                    None => out.push_str(trimmed),
                }
            }
            out
        }
        Kind::Duration => {
            duration(line.value.trim()).unwrap_or_else(|| line.value.trim().to_owned())
        }
        Kind::Link if has_embedded_data(line) => ["FILENAME", "X-FILENAME", "FMTTYPE"]
            .iter()
            .filter_map(|name| line.parameter(name))
            .find(|name| !name.trim().is_empty())
            .unwrap_or_else(|| "Embedded file".to_owned()),
        Kind::Link => return link(line.value),
        Kind::Person => return person(line),
    };
    lines_to_inlines(&text)
}

fn has_embedded_data(line: &ContentLine<'_>) -> bool {
    let is = |name: &str, value: &str| {
        line.parameter(name)
            .is_some_and(|text| text.eq_ignore_ascii_case(value))
    };
    let scheme = line.value.trim_start().get(..5).unwrap_or_default();
    is("ENCODING", "BASE64") || is("VALUE", "BINARY") || scheme.eq_ignore_ascii_case("data:")
}

fn person(line: &ContentLine<'_>) -> Vec<Inline> {
    let name = line.parameter("CN").unwrap_or_default();
    let mut out = email_link(line.value, &name);
    let role = match line.parameter("ROLE") {
        Some(role) if role.eq_ignore_ascii_case("CHAIR") => "chair",
        Some(role) if role.eq_ignore_ascii_case("OPT-PARTICIPANT") => "optional",
        Some(role) if role.eq_ignore_ascii_case("NON-PARTICIPANT") => "for information",
        _ => "",
    };
    let answer = plain_words(&line.parameter("PARTSTAT").unwrap_or_default());
    for note in [role, answer.as_str()] {
        if !note.is_empty() {
            out.push(Inline::Str(",".into()));
            out.push(Inline::Space);
            out.extend(words_to_inlines(note));
        }
    }
    out
}

fn date(value: &str, zone: &str, is_end: bool) -> Option<String> {
    let (day, time) = match value.split_once(['T', 't']) {
        Some((day, time)) => (day, Some(time)),
        None => (value, None),
    };
    let [year, month, day] = numbers(day, [4, 2, 2])?;
    if !(1..=12).contains(&month) || !(1..=month_days(year, month)).contains(&day) {
        return None;
    }
    let Some(time) = time else {
        let (year, month, day) = if is_end {
            day_before(year, month, day)
        } else {
            (year, month, day)
        };
        return Some(iso_day(year, month, day));
    };
    let (time, zone) = match time.strip_suffix(['Z', 'z']) {
        Some(time) => (time, "UTC"),
        None => (time, zone),
    };
    let [hour, minute, second] = numbers(time, [2, 2, 2])?;
    if hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    let mut out = iso_day(year, month, day);
    out.push(' ');
    weavon_data::push_u64_padded(&mut out, hour, 2);
    out.push(':');
    weavon_data::push_u64_padded(&mut out, minute, 2);
    if second > 0 {
        out.push(':');
        weavon_data::push_u64_padded(&mut out, second, 2);
    }
    if !zone.is_empty() {
        weavon_data::push2(&mut out, " ", zone);
    }
    Some(out)
}

fn numbers(text: &str, lengths: [usize; 3]) -> Option<[u64; 3]> {
    if text.len() != lengths.iter().sum::<usize>() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut rest = text;
    let mut out = [0; 3];
    for (number, length) in out.iter_mut().zip(lengths) {
        let (digits, after) = rest.split_at_checked(length)?;
        *number = weavon_data::parse_u64(digits)?;
        rest = after;
    }
    Some(out)
}

fn iso_day(year: u64, month: u64, day: u64) -> String {
    let mut out = String::new();
    weavon_data::push_u64_padded(&mut out, year, 4);
    for part in [month, day] {
        out.push('-');
        weavon_data::push_u64_padded(&mut out, part, 2);
    }
    out
}

fn month_days(year: u64, month: u64) -> u64 {
    let is_leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    match month {
        2 if is_leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

fn day_before(year: u64, month: u64, day: u64) -> (u64, u64, u64) {
    match (month, day) {
        (1, 1) => (year.saturating_sub(1), 12, 31),
        (_, 1) => (year, month - 1, month_days(year, month - 1)),
        _ => (year, month, day - 1),
    }
}

fn duration(value: &str) -> Option<String> {
    let mut rest = value.strip_prefix('+').unwrap_or(value).strip_prefix('P')?;
    let mut is_time = false;
    let mut out = String::new();
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix('T').filter(|_| !is_time) {
            is_time = true;
            rest = after;
            continue;
        }
        let (digits, after) = rest.split_at(rest.find(|c: char| !c.is_ascii_digit())?);
        let number = weavon_data::parse_u64(digits)?;
        let mut chars = after.chars();
        let unit = match (chars.next()?, is_time) {
            ('W', false) => " week",
            ('D', false) => " day",
            ('H', true) => " hour",
            ('M', true) => " minute",
            ('S', true) => " second",
            _ => return None,
        };
        rest = chars.as_str();
        if number > 0 {
            if !out.is_empty() {
                out.push(' ');
            }
            weavon_data::push_wrap_u64(&mut out, "", number, unit);
            if number > 1 {
                out.push('s');
            }
        }
    }
    (!out.is_empty()).then_some(out)
}
