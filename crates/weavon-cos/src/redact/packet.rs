use std::ops::Range;

use super::markup::{self, Bare};
use super::pattern::{self, Encoding, Pattern};
use super::plain;
use crate::error::{Result, skip_damage};
use crate::limits::CosLimits;
use crate::pdfx::{Property, Xmp, replaced};
use crate::sort::sorted_by;

/// The bytes that show if data is a packet.
const START: usize = 256;

fn holds(patterns: &[Pattern], text: &str) -> bool {
    let mut patterns = patterns.iter();
    patterns.any(|pattern| pattern::contains(pattern, text))
}

fn source_holds(patterns: &[Pattern], source: &str) -> bool {
    let mut patterns = patterns.iter();
    patterns.any(|pattern| pattern::in_text(pattern, source))
}

/// Returns the packet without the matches, or `None` when it has none. A
/// changed packet has no comment, because a comment can split a text.
pub(super) fn scrub(
    patterns: &[Pattern],
    data: &[u8],
    limits: &CosLimits,
) -> Result<Option<Vec<u8>>> {
    let encoding = Encoding::of_xml(data);
    let packet = encoding.decode(data);
    let Bare { text, removed } = markup::bare(&packet, &|markup| !source_holds(patterns, markup));
    let is_marked = removed.iter().any(|markup| source_holds(patterns, markup));
    let in_texts = |xmp: &Xmp| xmp.texts.iter().any(|text| holds(patterns, &text.value));
    let clean = match skip_damage(Xmp::parse(&text, limits))? {
        Some(xmp) if !is_marked && !in_texts(&xmp) => return Ok(None),
        Some(xmp) => match scrub_properties(patterns, &text, &xmp) {
            Some(clean) => skip_damage(Xmp::parse(&clean, limits))?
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

/// Returns each text of the packet, also of its comments and instructions.
pub(super) fn texts(data: &[u8], limits: &CosLimits) -> Result<Vec<String>> {
    let packet = Encoding::of_xml(data).decode(data);
    let Bare { text, removed } = markup::bare(&packet, &|_| true);
    let mut texts: Vec<String> = removed.into_iter().map(str::to_owned).collect();
    match skip_damage(Xmp::parse(&text, limits))? {
        Some(xmp) => texts.extend(xmp.texts.into_iter().map(|text| text.value)),
        None => texts.extend(plain::with_markup(&text)),
    }
    Ok(texts)
}

/// Returns the packet without comments and character data sections.
pub(crate) fn plain_packet(data: &[u8]) -> String {
    markup::bare(&Encoding::of_xml(data).decode(data), &|_| true).text
}

/// Returns `true` when the source or the shown text of the packet has `name`.
pub(crate) fn names_in_packet(data: &[u8], name: &str) -> bool {
    let packet = Encoding::of_xml(data).decode(data);
    packet.contains(name) || markup::shown(&packet).0.contains(name)
}

pub(super) fn is_packet(data: &[u8]) -> bool {
    let start = &data[..data.len().min(START)];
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
