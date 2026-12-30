use crate::inventory::{LABELS, numbering};
use crate::{Result, charge};
use std::collections::BTreeSet;
use weavon_base::Fuel;

pub(crate) const EVERY: &str = "*";

const PLACES: [&str; 10] = [
    "annexes",
    "appendices",
    "clause",
    "item",
    "paragraph",
    "sec",
    "subclause",
    "subparagraph",
    "subsection",
    "§",
];

fn place(word: &str) -> bool {
    let word = word.trim_matches(|c: char| !c.is_alphanumeric());
    let one = word.strip_suffix('s').unwrap_or(word);
    [word, one]
        .iter()
        .any(|word| LABELS.contains(word) || PLACES.contains(word))
}

fn number(word: &str) -> Option<&str> {
    let end = match word.strip_prefix('(') {
        Some(rest) => rest.find(')')? + 2,
        None => {
            let part = |c: char| c.is_alphanumeric() || c == '.' || c == '-';
            word.find(|c| !part(c)).unwrap_or(word.len())
        }
    };
    let number = word[..end].trim_end_matches(['.', '-']);
    numbering(number.trim_matches(['(', ')'])).then_some(number)
}

fn between(first: &str, last: &str, found: &mut BTreeSet<String>, f: &mut Fuel) -> Result<()> {
    let bare = |s: &str| s.trim_matches(['(', ')']).to_owned();
    let same = first.starts_with('(') == last.starts_with('(');
    let wrap = |s: String| {
        if first.starts_with('(') {
            format!("({s})")
        } else {
            s
        }
    };
    let (from, to) = (bare(first), bare(last));
    match (from.parse::<u32>(), to.parse::<u32>()) {
        (Ok(a), Ok(b)) if same && a <= b && b - a <= 1000 => {
            charge(f, 1 + (b - a) as usize, 128, 64)?;
            found.extend((a..=b).map(|n| wrap(n.to_string())));
        }
        _ => match (from.as_bytes(), to.as_bytes()) {
            ([a], [b]) if same && a.is_ascii_lowercase() && a <= b && !b"ivx".contains(a) => {
                found.extend((*a..=*b).map(|c| wrap(char::from(c).to_string())));
            }
            _ => {
                found.insert(EVERY.into());
            }
        },
    }
    Ok(())
}

pub(crate) fn mentions(text: &str, f: &mut Fuel) -> Result<BTreeSet<String>> {
    charge(f, text.len(), 8, 8)?;
    let text = text
        .to_lowercase()
        .replace(['–', '—'], " to ")
        .replace(")-(", ") to (")
        .replace('§', " § ")
        .replace(['/', ',', ';'], " ");
    let mut found = BTreeSet::new();
    let mut listed = false;
    let mut last: Option<&str> = None;
    let mut range = false;
    for word in text.split_whitespace() {
        let word = word.trim_start_matches(|c: char| !c.is_alphanumeric() && c != '(' && c != '§');
        if word == "§" || place(word) {
            (listed, last, range) = (true, None, false);
            continue;
        }
        if !listed || matches!(word, "" | "and" | "or") {
            continue;
        }
        if matches!(word, "to" | "through" | "thru") {
            range = last.is_some();
            continue;
        }
        let Some(number) = number(word) else {
            listed = false;
            continue;
        };
        if let Some(first) = last.filter(|_| range) {
            between(first, number, &mut found, f)?;
        }
        if let Some((first, last)) = number.split_once('-') {
            between(first, last, &mut found, f)?;
        }
        found.insert(number.to_owned());
        (last, range) = (Some(number), false);
    }
    Ok(found)
}

pub(crate) fn label(line: &str, numbered: bool) -> Option<String> {
    let mut words = line.trim_start_matches(['#', ' ']).split_whitespace();
    let mut word = words.next()?.to_lowercase();
    if let Some(rest) = word.strip_prefix('§').filter(|rest| !rest.is_empty()) {
        word = rest.to_owned();
    } else if word == "§" || place(&word) {
        word = words.next()?.to_lowercase();
    } else if !numbered && !word.contains(['.', ')', ':']) {
        return None;
    }
    number(&word).map(str::to_owned)
}

pub(crate) fn wider(label: &str) -> impl Iterator<Item = &str> {
    let cuts = label.match_indices(['.', '-']).map(|(at, _)| &label[..at]);
    cuts.chain([label])
}

pub(crate) fn paragraphs(address: &str) -> impl Iterator<Item = &str> {
    address.match_indices('(').filter_map(|(at, _)| {
        let part = &address[at..];
        Some(&part[..part.find(')')? + 1])
    })
}
