//! The removal of a text from XMP metadata.

use std::collections::BTreeMap;

use super::pattern::{self, Encoding, Pattern};
use crate::error::{Result, skip_damage};
use crate::limits::CosLimits;
use crate::pdfx::{Property, Xmp, replaced};

fn holds(patterns: &[Pattern], text: &str) -> bool {
    let mut patterns = patterns.iter();
    patterns.any(|pattern| pattern::contains(pattern, text))
}

/// Removes each match from the XMP packet `data`, or returns `None` when no
/// value, name or comment of the packet holds a match. The packet stays valid.
/// A property that is a free text loses the characters of the match, and
/// another property goes as a whole. The packet becomes empty when a namespace
/// holds a match. In data that is not XMP, each match goes.
pub(super) fn scrub(
    patterns: &[Pattern],
    data: &[u8],
    limits: &CosLimits,
) -> Result<Option<Vec<u8>>> {
    let encoding = Encoding::of_xml(data);
    let text = encoding.decode(data);
    let clean = match skip_damage(Xmp::parse(&text, limits))? {
        Some(xmp) => match scrub_properties(patterns, &text, &xmp) {
            Some(clean) if clean.len() == text.len() => return Ok(None),
            Some(clean) => skip_damage(Xmp::parse(&clean, limits))?
                .filter(|xmp| !xmp.texts.iter().any(|text| holds(patterns, &text.value)))
                .map(|_| clean),
            None => None,
        },
        None => pattern::scrub_xml(patterns, &text).filter(|clean| !holds(patterns, clean)),
    };
    Ok(Some(encoding.encode(&clean.unwrap_or_default())))
}

/// Returns `None` when a namespace outside the properties holds a match.
fn scrub_properties(patterns: &[Pattern], packet: &str, xmp: &Xmp) -> Option<String> {
    let mut cuts: BTreeMap<usize, (usize, String)> = BTreeMap::new();
    for text in xmp.texts.iter().filter(|text| holds(patterns, &text.value)) {
        let place = &text.place;
        let next = xmp
            .properties
            .partition_point(|property| property.place.start <= place.start);
        let before = next
            .checked_sub(1)
            .and_then(|index| xmp.properties.get(index));
        let property = before.filter(|property| place.end <= property.place.end);
        if text.is_value && property.is_none_or(Property::is_free_text) {
            let raw = packet.get(place.clone()).unwrap_or_default();
            let clean = pattern::scrub_xml(patterns, raw).unwrap_or_default();
            cuts.entry(place.start).or_insert((place.end, clean));
        } else {
            let place = &property?.place;
            cuts.insert(place.start, (place.end, String::new()));
        }
    }
    let cuts = cuts
        .into_iter()
        .map(|(start, (end, new))| (start..end, new));
    Some(replaced(packet, cuts))
}
