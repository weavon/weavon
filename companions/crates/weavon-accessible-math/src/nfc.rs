//! Unicode Normalization Form C with the data of Unicode 18.0.0 (UAX #15).

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::OnceLock;

const DATA: &str = include_str!("nfc/unicode18.txt");

const S_BASE: u32 = 0xAC00;
const L_BASE: u32 = 0x1100;
const V_BASE: u32 = 0x1161;
const T_BASE: u32 = 0x11A7;
const L_COUNT: u32 = 19;
const V_COUNT: u32 = 21;
const T_COUNT: u32 = 28;
const S_COUNT: u32 = L_COUNT * V_COUNT * T_COUNT;

struct Tables {
    classes: Vec<(u32, u32, u32)>,
    decompositions: HashMap<u32, (u32, Option<u32>)>,
    compositions: HashMap<(u32, u32), u32>,
}

fn tables() -> &'static Tables {
    static TABLES: OnceLock<Tables> = OnceLock::new();
    TABLES.get_or_init(|| {
        let (classes, mappings) = DATA.split_once("\n\n").unwrap_or_default();
        let mut tables = Tables {
            classes: Vec::new(),
            decompositions: HashMap::new(),
            compositions: HashMap::new(),
        };
        for item in items(classes) {
            if let [first, last, class] = *numbers(item) {
                tables.classes.push((first, last, class));
            }
        }
        for item in items(mappings) {
            let pair = item.trim_end_matches('!');
            match *numbers(pair) {
                [code, single] => {
                    tables.decompositions.insert(code, (single, None));
                }
                [code, first, second] => {
                    tables.decompositions.insert(code, (first, Some(second)));
                    if pair.len() == item.len() {
                        tables.compositions.insert((first, second), code);
                    }
                }
                _ => {}
            }
        }
        tables
    })
}

fn items(section: &str) -> impl Iterator<Item = &str> {
    section.lines().flat_map(|line| line.split(','))
}

fn numbers(item: &str) -> Vec<u32> {
    item.split(' ')
        .filter_map(|digits| u32::from_str_radix(digits, 16).ok())
        .collect()
}

impl Tables {
    fn class(&self, code: u32) -> u32 {
        let index = self.classes.partition_point(|(_, last, _)| *last < code);
        match self.classes.get(index) {
            Some((first, _, class)) if *first <= code => *class,
            _ => 0,
        }
    }

    fn decompose(&self, code: u32, out: &mut Vec<(u32, u32)>) {
        let syllable = code.wrapping_sub(S_BASE);
        if syllable < S_COUNT {
            out.push((L_BASE + syllable / (V_COUNT * T_COUNT), 0));
            out.push((V_BASE + syllable % (V_COUNT * T_COUNT) / T_COUNT, 0));
            if !syllable.is_multiple_of(T_COUNT) {
                out.push((T_BASE + syllable % T_COUNT, 0));
            }
        } else if let Some((first, second)) = self.decompositions.get(&code) {
            self.decompose(*first, out);
            if let Some(second) = second {
                self.decompose(*second, out);
            }
        } else {
            out.push((code, self.class(code)));
        }
    }

    fn compose(&self, first: u32, second: u32) -> Option<u32> {
        let (lead, vowel) = (first.wrapping_sub(L_BASE), second.wrapping_sub(V_BASE));
        if lead < L_COUNT && vowel < V_COUNT {
            return Some(S_BASE + (lead * V_COUNT + vowel) * T_COUNT);
        }
        let (syllable, tail) = (first.wrapping_sub(S_BASE), second.wrapping_sub(T_BASE));
        if syllable < S_COUNT && syllable % T_COUNT == 0 && (1..T_COUNT).contains(&tail) {
            return Some(first + tail);
        }
        self.compositions.get(&(first, second)).copied()
    }
}

pub(crate) fn nfc(text: &str) -> Cow<'_, str> {
    if text.chars().all(|ch| ch < '\u{300}') {
        return Cow::Borrowed(text);
    }
    let tables = tables();
    let mut codes = Vec::with_capacity(text.len());
    for ch in text.chars() {
        tables.decompose(ch.into(), &mut codes);
    }
    for run in codes.chunk_by_mut(|_, next| next.1 != 0) {
        let marks = run.iter().position(|(_, class)| *class != 0);
        if let Some(marks) = marks.and_then(|start| run.get_mut(start..)) {
            marks.sort_by_key(|(_, class)| *class);
        }
    }

    let mut out: Vec<u32> = Vec::with_capacity(codes.len());
    let mut starter: Option<usize> = None;
    let mut last_class = 0;
    for (code, class) in codes {
        let blocked = last_class != 0 && last_class >= class;
        let composed = match starter.and_then(|index| Some((index, *out.get(index)?))) {
            Some((index, base)) if !blocked => {
                tables.compose(base, code).map(|composed| (index, composed))
            }
            _ => None,
        };
        if let Some((index, composed)) = composed
            && let Some(slot) = out.get_mut(index)
        {
            *slot = composed;
            continue;
        }
        if class == 0 {
            starter = Some(out.len());
        }
        last_class = class;
        out.push(code);
    }
    Cow::Owned(out.into_iter().filter_map(char::from_u32).collect())
}
