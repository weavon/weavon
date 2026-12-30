use crate::{Fuel, Result, charge, metered, tables::*};

pub const UNICODE_VERSION: &str = "16.0.0";

fn lookup<T: Copy>(table: &[(u32, T)], c: u32) -> Option<T> {
    table
        .binary_search_by_key(&c, |x| x.0)
        .ok()
        .map(|i| table[i].1)
}

fn compose(first: u32, c: u32) -> Option<u32> {
    match (first, c) {
        (0x1100..=0x1112, 0x1161..=0x1175) => {
            Some(0xac00 + ((first - 0x1100) * 21 + (c - 0x1161)) * 28)
        }
        (0xac00..=0xd7a3, 0x11a8..=0x11c2) if (first - 0xac00).is_multiple_of(28) => {
            Some(first + (c - 0x11a7))
        }
        pair => PAIRS
            .binary_search_by_key(&pair, |x| x.0)
            .ok()
            .map(|i| PAIRS[i].1),
    }
}

fn scalar(c: u32) -> Result<char> {
    char::from_u32(c).ok_or(crate::Error::InvalidSource)
}

pub(crate) fn nfc(text: &str, f: &mut Fuel) -> Result<String> {
    charge(f, text.len(), 128, 160)?;
    let mut marks = Vec::new();
    for c in text.chars().map(u32::from) {
        if (0xac00..=0xd7a3).contains(&c) {
            let n = c - 0xac00;
            marks.push((0x1100 + n / 588, 0));
            marks.push((0x1161 + n / 28 % 21, 0));
            if !n.is_multiple_of(28) {
                marks.push((0x11a7 + n % 28, 0));
            }
        } else {
            for &part in lookup(PARTS, c).unwrap_or(std::slice::from_ref(&c)) {
                let class = lookup(CLASSES, part).unwrap_or(0);
                let mut pos = marks.len();
                while class != 0 && pos > 0 && marks[pos - 1].1 > class {
                    f.step(1)?;
                    pos -= 1;
                }
                marks.insert(pos, (part, class));
            }
        }
    }
    let mut out = Vec::new();
    let mut starter = None;
    let mut prev = 0;
    for (c, class) in marks {
        if let Some(i) = starter
            && (prev == 0 || prev < class)
            && let Some(new) = compose(out[i], c)
        {
            out[i] = new;
            continue;
        }
        if class == 0 {
            starter = Some(out.len());
        }
        prev = class;
        out.push(c);
    }
    out.into_iter().map(scalar).collect()
}

pub fn term_key(text: &str, f: &mut Fuel) -> Result<String> {
    metered(f, |f| {
        let mut folded = String::new();
        for c in nfc(text, f)?.trim().chars().map(u32::from) {
            for &value in lookup(FOLD, c).unwrap_or(std::slice::from_ref(&c)) {
                folded.push(scalar(value)?);
            }
        }
        Ok(folded)
    })
}
