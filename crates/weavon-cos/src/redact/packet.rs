use crate::gather::Put as _;
use std::ops::Range;

use super::markup::{self, Bare, MARKUP_DIVIDER};
use super::pattern::{self, Encoding, Pattern};
use super::plain;
use crate::error::{Result, skip_damage};
use crate::limits::CosLimits;
use crate::map::CosSet;
use crate::pdfx::{Property, Xmp, replaced};
use crate::sort::sorted_by;

const SNIFF_LEN: usize = 256;

fn holds(patterns: &[Pattern], text: &str) -> bool {
    let mut patterns = patterns.iter();
    patterns.any(|pattern| pattern::in_text(pattern, text))
}

fn source_holds(patterns: &[Pattern], source: &str) -> bool {
    let mut patterns = patterns.iter();
    patterns.any(|pattern| pattern::in_text(pattern, source))
}

struct Joined {
    text: String,
    removed: Vec<String>,
    /// The texts that have a divider before the removal of the inline tags. A match can go
    /// across that divider and end at a tag.
    divided: Vec<String>,
}

fn joined(
    packet: &str,
    markup_divider: &str,
    is_kept: &dyn Fn(&str) -> bool,
    limits: &CosLimits,
) -> Result<Joined> {
    let Bare { text, removed } = markup::bare(packet, markup_divider, is_kept);
    let mut removed: Vec<String> = removed.into_iter().map(str::to_owned).collect();
    let xmp = skip_damage(Xmp::read(&text, limits))?;
    let Some(xmp) = xmp.filter(|xmp| !xmp.inline_tags.is_empty()) else {
        return Ok(Joined {
            text,
            removed,
            divided: Vec::new(),
        });
    };
    let tags = xmp.inline_tags.iter();
    let tags = tags.filter_map(|tag| text.get(tag.clone()));
    removed.put_all(tags.map(str::to_owned));
    let texts = xmp.texts.into_iter().map(|text| text.value);
    Ok(Joined {
        text: markup::without(&text, &xmp.inline_tags, markup_divider),
        removed,
        divided: texts.filter(|text| text.contains(MARKUP_DIVIDER)).collect(),
    })
}

/// Returns the packet without the matches, or `None` when it has none. A
/// changed packet has no comment, because a comment can split a text. A
/// changed packet that parses also has no inline tag.
pub(super) fn scrub(
    patterns: &[Pattern],
    data: &[u8],
    limits: &CosLimits,
) -> Result<Option<Vec<u8>>> {
    let encoding = Encoding::of_xml(data);
    let packet = encoding.decode(data);
    let is_kept = |markup: &str| !source_holds(patterns, markup);
    let Joined { text, removed, .. } = joined(&packet, "", &is_kept, limits)?;
    let is_marked = removed.iter().any(|markup| source_holds(patterns, markup));
    let in_texts = |xmp: &Xmp| xmp.texts.iter().any(|text| holds(patterns, &text.value));
    let clean = match skip_damage(Xmp::read(&text, limits))? {
        Some(xmp) if !is_marked && !in_texts(&xmp) => return Ok(None),
        Some(xmp) => match scrub_properties(patterns, &text, &xmp) {
            Some(clean) => skip_damage(Xmp::read(&clean, limits))?
                .filter(|xmp| !in_texts(xmp))
                .map(|_| clean),
            None => None,
        },
        None if !is_marked && !source_holds(patterns, &text) => return Ok(None),
        None => {
            let clean = pattern::scrub_xml(patterns, &text).unwrap_or(text);
            Some(clean).filter(|clean| !source_holds(patterns, clean))
        }
    };
    Ok(Some(encoding.encode(&clean.unwrap_or_default())))
}

pub(super) fn texts(data: &[u8], limits: &CosLimits) -> Result<Vec<String>> {
    let packet = Encoding::of_xml(data).decode(data);
    let divider = MARKUP_DIVIDER.encode_utf8(&mut [0; 4]).to_owned();
    let joined = joined(&packet, &divider, &|_| true, limits)?;
    let Some(xmp) = skip_damage(Xmp::read(&joined.text, limits))? else {
        return Ok(plain::with_markup(&packet));
    };
    let mut texts: Vec<String> = xmp.texts.into_iter().map(|text| text.value).collect();
    let known: CosSet<&str> = texts.iter().map(String::as_str).collect();
    let mut divided = joined.divided;
    divided.retain(|text| !known.contains(text.as_str()));
    texts.extend(divided);
    texts.extend(joined.removed);
    Ok(texts)
}

#[inline(never)]
pub(super) fn count_matches(
    patterns: &[Pattern],
    data: &[u8],
    limits: &CosLimits,
) -> Result<usize> {
    let packet = Encoding::of_xml(data).decode(data);
    let is_kept = |markup: &str| !source_holds(patterns, markup);
    let Joined { text, removed, .. } = joined(&packet, "", &is_kept, limits)?;
    let mut count: usize = removed
        .iter()
        .map(|markup| pattern::count_in_xml(patterns, markup))
        .sum();
    match skip_damage(Xmp::read(&text, limits))? {
        Some(xmp) => {
            for entry in &xmp.texts {
                count += pattern::count_in_xml(patterns, &entry.value);
            }
        }
        None => {
            count += pattern::count_in_xml(patterns, &text);
        }
    }
    Ok(count)
}

pub(crate) fn plain_packet(data: &[u8]) -> String {
    markup::bare(&Encoding::of_xml(data).decode(data), "", &|_| true).text
}

pub(crate) fn names_in_packet(data: &[u8], name: &str) -> bool {
    let packet = Encoding::of_xml(data).decode(data);
    let shown = markup::shown(&packet).text.replace(MARKUP_DIVIDER, "");
    packet.contains(name) || shown.contains(name)
}

pub(super) fn is_packet(data: &[u8]) -> bool {
    let start = &data[..data.len().min(SNIFF_LEN)];
    markup::is_packet(&Encoding::of_xml(start).decode(start))
}

fn scrub_properties(patterns: &[Pattern], packet: &str, xmp: &Xmp) -> Option<String> {
    let mut cuts: Vec<(Range<usize>, String)> = Vec::new();
    for text in xmp.texts.iter().filter(|text| holds(patterns, &text.value)) {
        let place = &text.place;
        let next = xmp
            .properties
            .partition_point(|property| property.place.start <= place.start);
        let before = next
            .checked_sub(1)
            .and_then(|index| xmp.properties.get(index));
        let property = before.filter(|property| place.end <= property.place.end);
        if text.is_editable && property.is_none_or(Property::is_free_text) {
            let raw = packet.get(place.clone()).unwrap_or_default();
            let clean = pattern::scrub_xml(patterns, raw).unwrap_or_default();
            cuts.push((place.clone(), clean));
        } else {
            cuts.push((property?.place.clone(), String::new()));
        }
    }
    let cuts = sorted_by(cuts, |(a, _), (b, _)| a.start.cmp(&b.start));
    Some(replaced(packet, cuts))
}
