//! The texts of an ICC profile (ISO 15076-1, clauses 7.3 and 10).

use std::ops::Range;

use super::image::Reader;
use super::pattern::Encoding;
use crate::pdfx::IccHeader;

const ID: Range<usize> = 84..100;
const TAG_TABLE: usize = 128;
const TAG_LEN: usize = 12;
/// Each tag can name the same data, so the count limits the work.
const MAX_TAGS: usize = 100;
/// The type and the reserved bytes of the data of a tag.
const TYPE_LEN: usize = 8;
const NAME_LEN: usize = 12;
const NAMES: &[u8] = b"mluc";

/// Empties each text of a profile and keeps its colors and its length.
pub(super) fn without_texts(profile: &[u8]) -> Option<Vec<u8>> {
    let mut clean = profile.to_vec();
    // The value 0 means that nobody computed the identifier.
    clean.get_mut(ID)?.fill(0);
    for tag in tags(profile)? {
        let (kind, value) = clean.get_mut(tag)?.split_at_mut_checked(TYPE_LEN)?;
        match kind.get(..4)? {
            b"text" | b"desc" => value.fill(0),
            NAMES => {
                value.fill(0);
                value
                    .get_mut(4..8)?
                    .copy_from_slice(&[0, 0, 0, NAME_LEN as u8]);
            }
            _ => {}
        }
    }
    Some(clean)
}

/// Returns each UTF-16 name of a profile, and the profile without these names. No byte divides
/// a name from the next one.
pub(super) fn split_names(profile: &[u8]) -> Option<(Vec<String>, Vec<u8>)> {
    IccHeader::parse(profile)?;
    let mut places = Vec::new();
    for tag in apart(tags(profile)?) {
        let data = profile.get(tag.clone())?;
        if !data.starts_with(NAMES) {
            continue;
        }
        let mut table = Reader { data, at: TYPE_LEN };
        let count = table.number(4)?;
        if table.number(4)? != NAME_LEN {
            continue;
        }
        for _ in 0..count {
            // The language and the country come before the place of the name.
            table.take(4)?;
            let len = table.number(4)?;
            let start = tag.start.checked_add(table.number(4)?)?;
            places.push(start..start.checked_add(len)?);
        }
    }
    let mut names = Vec::new();
    let mut rest = profile.to_vec();
    for place in apart(places) {
        let bytes = rest.get_mut(place)?;
        let name = Encoding::Utf16Be.decode(bytes);
        let name = name.trim_end_matches('\0');
        // Each other name can be a text of another encoding.
        if name.chars().all(super::plain::is_text_of_run) {
            names.push(name.to_owned());
            bytes.fill(0);
        }
    }
    Some((names, rest))
}

fn tags(profile: &[u8]) -> Option<Vec<Range<usize>>> {
    let mut table = Reader {
        data: profile,
        at: TAG_TABLE,
    };
    let count = table.number(4)?;
    if count > MAX_TAGS {
        return None;
    }
    let tag = |_| {
        let mut tag = Reader {
            data: table.take(TAG_LEN)?,
            at: 4,
        };
        let start = tag.number(4)?;
        Some(start..start.checked_add(tag.number(4)?)?)
    };
    (0..count).map(tag).collect()
}

/// Removes each place that starts in another one, so no byte is read two times.
fn apart(mut places: Vec<Range<usize>>) -> Vec<Range<usize>> {
    places.sort_by_key(|place| place.start);
    let mut end = 0;
    places.retain(|place| {
        let is_apart = place.start >= end;
        if is_apart {
            end = place.end;
        }
        is_apart
    });
    places
}
