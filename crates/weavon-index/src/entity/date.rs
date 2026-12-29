use weavon_ast::slicing::SliceExt as _;

use super::{EntityKind, Found, Scan, digits_end, is_space, spaces_end};
use crate::error::Result;

const MONTHS: &str = "january/jan february/feb march/mar april/apr may june/jun july/jul \
    august/aug september/sept/sep october/oct november/nov december/dec";

pub(super) fn dates(scan: &Scan<'_>, found: &mut Found<'_>) -> Result<()> {
    if !scan.has_digit {
        return Ok(());
    }
    iso_dates(scan, found)?;
    for (names, month) in MONTHS.split(' ').zip(1..) {
        for name in names.split('/') {
            for start in scan.words(name) {
                if scan.text.at(start..).starts_with(char::is_uppercase) {
                    written_date(scan, start, start + name.len(), month, found)?;
                }
            }
        }
    }
    Ok(())
}

fn iso_dates(scan: &Scan<'_>, found: &mut Found<'_>) -> Result<()> {
    let bytes = scan.text.as_bytes();
    for (dash, _) in scan.text.match_indices('-') {
        let Some(start) = dash.checked_sub(4) else {
            continue;
        };
        let end = start + 10;
        let shape = bytes.get(start..end).is_some_and(|date| {
            date.iter().enumerate().all(|(index, &b)| {
                if index == 4 || index == 7 {
                    b == b'-'
                } else {
                    b.is_ascii_digit()
                }
            })
        });
        if !shape || !scan.boundary_before(start) || !scan.boundary_after(end) {
            continue;
        }
        let number = |range: std::ops::Range<usize>| weavon_data::parse_u32(&scan.text[range]);
        if let (Some(year), Some(month), Some(day)) = (
            number(start..start + 4),
            number(start + 5..start + 7),
            number(start + 8..end),
        ) && let Some(key) = date_key(year, month, day)
        {
            found.push(scan.entity(EntityKind::Date, key, start..end))?;
        }
    }
    Ok(())
}

fn written_date(
    scan: &Scan<'_>,
    start: usize,
    end: usize,
    month: u32,
    found: &mut Found<'_>,
) -> Result<()> {
    let text = scan.text;
    let end = if text.at(end..).starts_with('.') {
        end + 1
    } else {
        end
    };
    let day_after = spaces_end(text, end);
    if day_after > end
        && let Some((day, day_end)) = day_number(scan, day_after)
        && let Some((year, year_end)) = year_after(scan, day_end)
        && let Some(key) = date_key(year, month, day)
    {
        return found.push(scan.entity(EntityKind::Date, key, start..year_end));
    }
    if let Some((day, day_start)) = day_before(scan, start)
        && let Some((year, year_end)) = year_after(scan, end)
        && let Some(key) = date_key(year, month, day)
    {
        found.push(scan.entity(EntityKind::Date, key, day_start..year_end))?;
    }
    Ok(())
}

fn day_number(scan: &Scan<'_>, at: usize) -> Option<(u32, usize)> {
    let end = digits_end(scan.text, at);
    if end == at || end - at > 2 {
        return None;
    }
    let day = weavon_data::parse_u32(scan.text.at(at..end))?;
    let end = match scan.lower.at(end..).get(..2) {
        Some("st" | "nd" | "rd" | "th") => end + 2,
        _ => end,
    };
    scan.boundary_after(end).then_some((day, end))
}

fn day_before(scan: &Scan<'_>, month_start: usize) -> Option<(u32, usize)> {
    let head = scan.lower.at(..month_start).trim_end_matches(is_space);
    if head.len() == month_start {
        return None;
    }
    let head = match head.strip_suffix("day of") {
        Some(rest) if rest.ends_with(is_space) => rest.trim_end_matches(is_space),
        _ => head,
    };
    let start = head.trim_end_matches(char::is_alphabetic);
    let start = start.len() - start.bytes().rev().take_while(u8::is_ascii_digit).count();
    let (day, end) = day_number(scan, start)?;
    (end == head.len() && scan.boundary_before(start)).then_some((day, start))
}

fn year_after(scan: &Scan<'_>, at: usize) -> Option<(u32, usize)> {
    let text = scan.text;
    let at = if text.at(at..).starts_with(',') {
        at + 1
    } else {
        at
    };
    let year_start = spaces_end(text, at);
    let year_end = digits_end(text, year_start);
    if year_start == at || year_end - year_start != 4 || !scan.boundary_after(year_end) {
        return None;
    }
    Some((
        weavon_data::parse_u32(text.at(year_start..year_end))?,
        year_end,
    ))
}

fn date_key(year: u32, month: u32, day: u32) -> Option<String> {
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400)) => {
            29
        }
        2 => 28,
        _ => return None,
    };
    (year >= 1000 && (1..=days).contains(&day))
        .then(|| weavon_data::iso_date(i64::from(year), month as u8, day as u8))
}
