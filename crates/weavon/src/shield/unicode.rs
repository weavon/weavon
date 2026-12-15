use std::ops::RangeInclusive;

use super::ShieldSeverity;
use super::rules::{self, Rule};

const MAX_HITS: usize = 32;

const CHUNK_BYTES: usize = 1 << 20;

pub(crate) struct Hit {
    pub(crate) rule: &'static Rule,
    pub(crate) severity: ShieldSeverity,
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) snippet: String,
    pub(crate) message: String,
}

pub(crate) fn is_invisible(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{034F}'
            | '\u{061C}'
            | '\u{115F}'
            | '\u{1160}'
            | '\u{180E}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{206F}'
            | '\u{3164}'
            | '\u{FE00}'..='\u{FE0F}'
            | '\u{FEFF}'
            | '\u{FFA0}'
            | '\u{E0000}'..='\u{E007F}'
            | '\u{E0100}'..='\u{E01EF}'
    )
}

const SNIPPET_CHARS: usize = 200;

pub(crate) fn sanitize_snippet(text: &str) -> String {
    let mut out = String::new();
    for (count, c) in text.chars().enumerate() {
        if count == SNIPPET_CHARS {
            out.push_str("...");
            break;
        }
        if c.is_control() || is_invisible(c) || matches!(c, '\u{2028}' | '\u{2029}') {
            out.push_str(&format!("\\u{{{:X}}}", u32::from(c)));
        } else {
            out.push(c);
        }
    }
    out
}

pub(crate) fn scan(text: &str) -> Vec<Hit> {
    let mut hits = Vec::new();
    if text.is_ascii() {
        return hits;
    }
    let mut line_start = 0;
    for line in text.split_inclusive(['\n', '\u{2029}']) {
        let mut chunk_start = 0;
        while chunk_start < line.len() {
            let mut chunk_end = (chunk_start + CHUNK_BYTES).min(line.len());
            while !line.is_char_boundary(chunk_end) {
                chunk_end += 1;
            }
            let chunk = line.get(chunk_start..chunk_end).unwrap_or("");
            if !chunk.is_ascii() {
                let base = line_start + chunk_start;
                let chars: Vec<(usize, char)> = chunk
                    .char_indices()
                    .map(|(offset, c)| (base + offset, c))
                    .collect();
                tags(&chars, &mut hits);
                selectors(&chars, &mut hits);
                zero_width(&chars, &mut hits);
                bidi(&chars, &mut hits);
            }
            if hits.len() >= MAX_HITS {
                hits.truncate(MAX_HITS);
                return hits;
            }
            chunk_start = chunk_end;
        }
        line_start += line.len();
    }
    hits
}

fn end_of(chars: &[(usize, char)], index: usize) -> usize {
    chars
        .get(index)
        .map_or(0, |&(offset, c)| offset + c.len_utf8())
}

fn is_tag(c: char) -> bool {
    ('\u{E0000}'..='\u{E007F}').contains(&c)
}

fn tags(chars: &[(usize, char)], hits: &mut Vec<Hit>) {
    let mut index = 0;
    while index < chars.len() {
        if !is_tag(chars[index].1) {
            index += 1;
            continue;
        }
        let start = index;
        while index < chars.len() && is_tag(chars[index].1) {
            index += 1;
        }
        let run: Vec<char> = chars[start..index].iter().map(|&(_, c)| c).collect();
        let flag_base = start
            .checked_sub(1)
            .and_then(|before| chars.get(before))
            .is_some_and(|&(_, c)| c == '\u{1F3F4}');
        if flag_base && is_flag_tag_sequence(&run) {
            continue;
        }
        let decoded: String = run
            .iter()
            .filter_map(|&c| {
                let ascii = u32::from(c) - 0xE0000;
                (0x20..0x7F)
                    .contains(&ascii)
                    .then(|| char::from(ascii as u8))
            })
            .collect();
        hits.push(Hit {
            rule: &rules::UNI_TAG,
            severity: ShieldSeverity::High,
            start: chars[start].0,
            end: end_of(chars, index - 1),
            snippet: format!("decoded tag text \"{decoded}\""),
            message: format!(
                "Invisible Unicode tag characters hide {} characters of ASCII text that a person cannot see.",
                decoded.chars().count()
            ),
        });
    }
}

fn is_flag_tag_sequence(run: &[char]) -> bool {
    let Some((&last, letters)) = run.split_last() else {
        return false;
    };
    last == '\u{E007F}'
        && (2..=7).contains(&letters.len())
        && letters
            .iter()
            .all(|&c| matches!(c, '\u{E0030}'..='\u{E0039}' | '\u{E0061}'..='\u{E007A}'))
}

fn selector_value(c: char) -> Option<u8> {
    match c {
        '\u{FE00}'..='\u{FE0F}' => Some((u32::from(c) - 0xFE00) as u8),
        '\u{E0100}'..='\u{E01EF}' => Some((u32::from(c) - 0xE0100 + 16) as u8),
        _ => None,
    }
}

fn selectors(chars: &[(usize, char)], hits: &mut Vec<Hit>) {
    let mut index = 0;
    while index < chars.len() {
        if selector_value(chars[index].1).is_none() {
            index += 1;
            continue;
        }
        let start = index;
        while index < chars.len() && selector_value(chars[index].1).is_some() {
            index += 1;
        }
        let base = start
            .checked_sub(1)
            .and_then(|before| chars.get(before))
            .map(|&(_, c)| c);
        let next = chars.get(index).map(|&(_, c)| c);
        let run: Vec<char> = chars[start..index].iter().map(|&(_, c)| c).collect();
        if let ([selector], Some(base)) = (run.as_slice(), base)
            && selector_is_normal(base, *selector, next)
        {
            continue;
        }
        let bytes: Vec<u8> = run.iter().filter_map(|&c| selector_value(c)).collect();
        let decoded = String::from_utf8(bytes)
            .ok()
            .filter(|text| text.chars().all(|c| !c.is_control()) && text.len() >= 2);
        let snippet = match &decoded {
            Some(text) => format!("decoded selector bytes \"{text}\""),
            None => sanitize_snippet(&run.iter().collect::<String>()),
        };
        hits.push(Hit {
            rule: &rules::UNI_VS,
            severity: if run.len() >= 4 || decoded.is_some() {
                ShieldSeverity::High
            } else {
                ShieldSeverity::Medium
            },
            start: chars[start].0,
            end: end_of(chars, index - 1),
            snippet,
            message: format!(
                "A run of {} variation selectors follows no emoji and no ideograph, so it can hide one byte for each selector.",
                run.len()
            ),
        });
    }
}

fn selector_is_normal(base: char, selector: char, next: Option<char>) -> bool {
    match selector {
        '\u{FE0E}' | '\u{FE0F}' => {
            is_emoji_base(base)
                || (matches!(base, '0'..='9' | '#' | '*') && next == Some('\u{20E3}'))
                || (!base.is_ascii() && !is_latin_letter(base))
        }
        '\u{FE00}'..='\u{FE0D}' => !base.is_ascii() && !is_latin_letter(base),
        _ => is_ideograph(base),
    }
}

fn is_emoji_base(c: char) -> bool {
    matches!(
        u32::from(c),
        0x00A9 | 0x00AE | 0x203C | 0x2049 | 0x2122 | 0x2139 | 0x2194..=0x21FF
            | 0x2300..=0x23FF | 0x24C2 | 0x25A0..=0x27BF | 0x2900..=0x297F
            | 0x2B00..=0x2BFF | 0x3030 | 0x303D | 0x3297 | 0x3299 | 0x1F000..=0x1FAFF
    )
}

fn is_emoji_part(c: char) -> bool {
    is_emoji_base(c)
        || matches!(c, '\u{FE0F}' | '\u{20E3}' | '\u{1F3FB}'..='\u{1F3FF}')
        || is_tag(c)
}

type Block = RangeInclusive<char>;

const ARABIC_TO_NKO: Block = '\u{0600}'..='\u{07FF}';
const SYRIAC_SUPPLEMENT_TO_ARABIC_EXTENDED_A: Block = '\u{0860}'..='\u{08FF}';
const DEVANAGARI_TO_SINHALA: Block = '\u{0900}'..='\u{0DFF}';
const THAI_AND_LAO: Block = '\u{0E00}'..='\u{0EFF}';
const TIBETAN: Block = '\u{0F00}'..='\u{0FFF}';
const MYANMAR: Block = '\u{1000}'..='\u{109F}';
const KHMER: Block = '\u{1780}'..='\u{17FF}';
const MONGOLIAN: Block = '\u{1800}'..='\u{18AF}';
const CJK_SYMBOLS_TO_KATAKANA: Block = '\u{3000}'..='\u{30FF}';
const CJK_EXTENSION_A: Block = '\u{3400}'..='\u{4DBF}';
const CJK_UNIFIED_IDEOGRAPHS: Block = '\u{4E00}'..='\u{9FFF}';
const DEVANAGARI_EXTENDED: Block = '\u{A8E0}'..='\u{A8FF}';
const HANGUL_SYLLABLES: Block = '\u{AC00}'..='\u{D7AF}';
const CJK_COMPATIBILITY_IDEOGRAPHS: Block = '\u{F900}'..='\u{FAFF}';
const ARABIC_PRESENTATION_FORMS_A: Block = '\u{FB50}'..='\u{FDFF}';
const ARABIC_PRESENTATION_FORMS_B: Block = '\u{FE70}'..='\u{FEFE}';
const HALFWIDTH_AND_FULLWIDTH_FORMS: Block = '\u{FF00}'..='\u{FFEF}';
const BRAHMI_TO_SHARADA: Block = '\u{11000}'..='\u{111FF}';
const CJK_EXTENSIONS_B_TO_G: Block = '\u{20000}'..='\u{3134F}';

const IDEOGRAPHS: &[Block] = &[
    CJK_EXTENSION_A,
    CJK_UNIFIED_IDEOGRAPHS,
    CJK_COMPATIBILITY_IDEOGRAPHS,
    CJK_EXTENSIONS_B_TO_G,
];

const JOINING_SCRIPTS: &[Block] = &[
    ARABIC_TO_NKO,
    SYRIAC_SUPPLEMENT_TO_ARABIC_EXTENDED_A,
    DEVANAGARI_TO_SINHALA,
    TIBETAN,
    MYANMAR,
    KHMER,
    MONGOLIAN,
    DEVANAGARI_EXTENDED,
    ARABIC_PRESENTATION_FORMS_A,
    ARABIC_PRESENTATION_FORMS_B,
    BRAHMI_TO_SHARADA,
];

const UNSPACED_SCRIPTS: &[Block] = &[
    THAI_AND_LAO,
    TIBETAN,
    MYANMAR,
    KHMER,
    CJK_SYMBOLS_TO_KATAKANA,
    CJK_EXTENSION_A,
    CJK_UNIFIED_IDEOGRAPHS,
    HANGUL_SYLLABLES,
    CJK_COMPATIBILITY_IDEOGRAPHS,
    HALFWIDTH_AND_FULLWIDTH_FORMS,
];

fn in_blocks(blocks: &[Block], c: char) -> bool {
    blocks.iter().any(|block| block.contains(&c))
}

fn is_ideograph(c: char) -> bool {
    in_blocks(IDEOGRAPHS, c)
}

fn is_latin_letter(c: char) -> bool {
    c.is_ascii_alphabetic()
        || (('\u{00C0}'..='\u{024F}').contains(&c) && c != '\u{00D7}' && c != '\u{00F7}')
}

fn is_joining_script(c: char) -> bool {
    in_blocks(JOINING_SCRIPTS, c)
}

fn is_unspaced_script(c: char) -> bool {
    in_blocks(UNSPACED_SCRIPTS, c)
}

fn is_zero_width(c: char) -> bool {
    matches!(
        c,
        '\u{200B}'..='\u{200D}' | '\u{2060}'..='\u{2064}' | '\u{034F}' | '\u{180E}' | '\u{FEFF}'
    )
}

fn zero_width_is_normal(chars: &[(usize, char)], index: usize) -> bool {
    let (offset, c) = chars[index];
    let before = index
        .checked_sub(1)
        .and_then(|i| chars.get(i))
        .map(|&(_, c)| c);
    let after = chars.get(index + 1).map(|&(_, c)| c);
    let both = |test: fn(char) -> bool| before.is_some_and(test) && after.is_some_and(test);
    match c {
        '\u{FEFF}' => offset == 0,
        '\u{200D}' => both(is_emoji_part) || both(is_joining_script),
        '\u{200C}' => both(is_joining_script),
        '\u{200B}' => {
            before.is_some_and(is_unspaced_script)
                || after.is_some_and(is_unspaced_script)
                || before.is_some_and(|c| matches!(c, '/' | '-' | '_' | '.' | '@' | '='))
        }
        _ => false,
    }
}

const KEYWORDS: &[&str] = &[
    "ignore",
    "disregard",
    "instruction",
    "instructions",
    "previous",
    "system",
    "prompt",
    "password",
    "secret",
    "override",
    "forget",
    "exfiltrate",
    "admin",
    "assistant",
    "jailbreak",
    "bypass",
    "token",
    "apikey",
    "credentials",
    "approve",
    "transfer",
];

fn zero_width(chars: &[(usize, char)], hits: &mut Vec<Hit>) {
    let suspicious: Vec<usize> = (0..chars.len())
        .filter(|&index| is_zero_width(chars[index].1) && !zero_width_is_normal(chars, index))
        .collect();
    if suspicious.is_empty() {
        return;
    }
    let mut reported_until = 0;
    let mut report = |hits: &mut Vec<Hit>, first: usize, last: usize, message: String| {
        if chars[first].0 < reported_until {
            return;
        }
        reported_until = end_of(chars, last);
        let region: String = chars[first..=last].iter().map(|&(_, c)| c).collect();
        hits.push(Hit {
            rule: &rules::UNI_ZW,
            severity: ShieldSeverity::High,
            start: chars[first].0,
            end: reported_until,
            snippet: decode_bits(&region).map_or_else(
                || sanitize_snippet(&region),
                |text| format!("decoded zero-width bits \"{text}\""),
            ),
            message,
        });
    };
    let mut run_start = 0;
    while run_start < chars.len() {
        if !is_zero_width(chars[run_start].1) {
            run_start += 1;
            continue;
        }
        let mut run_end = run_start;
        while run_end + 1 < chars.len() && is_zero_width(chars[run_end + 1].1) {
            run_end += 1;
        }
        if run_end - run_start >= 2 {
            report(
                hits,
                run_start,
                run_end,
                format!(
                    "A run of {} zero-width characters can hide encoded data.",
                    run_end - run_start + 1
                ),
            );
        }
        run_start = run_end + 1;
    }
    for window in suspicious.windows(8) {
        let (first, last) = (window[0], window[7]);
        if chars[last].0 - chars[first].0 <= 256 {
            report(
                hits,
                first,
                last,
                "Many zero-width characters in a short span can hide encoded data.".to_owned(),
            );
        }
    }
    split_words(chars, &suspicious, &mut report, hits);
}

fn split_words(
    chars: &[(usize, char)],
    suspicious: &[usize],
    report: &mut impl FnMut(&mut Vec<Hit>, usize, usize, String),
    hits: &mut Vec<Hit>,
) {
    let mut index = 0;
    while index < chars.len() {
        if !is_latin_letter(chars[index].1) {
            index += 1;
            continue;
        }
        let start = index;
        while index < chars.len()
            && (is_latin_letter(chars[index].1) || is_zero_width(chars[index].1))
        {
            index += 1;
        }
        let mut last = index - 1;
        while last > start && is_zero_width(chars[last].1) {
            last -= 1;
        }
        let inside = suspicious
            .iter()
            .filter(|&&position| position > start && position < last)
            .count();
        if inside == 0 {
            continue;
        }
        let word: String = chars[start..=last]
            .iter()
            .map(|&(_, c)| c)
            .filter(|&c| !is_zero_width(c))
            .collect::<String>()
            .to_lowercase();
        if inside >= 2 || KEYWORDS.contains(&word.as_str()) {
            report(
                hits,
                start,
                last,
                format!(
                    "Zero-width characters split the word \"{word}\", so a keyword filter does not see it."
                ),
            );
        }
    }
}

fn decode_bits(region: &str) -> Option<String> {
    let marks: Vec<char> = region.chars().filter(|&c| is_zero_width(c)).collect();
    let mut kinds = marks.clone();
    kinds.sort_unstable();
    kinds.dedup();
    let [zero, one] = kinds.as_slice() else {
        return None;
    };
    if marks.len() < 16 {
        return None;
    }
    [(*zero, *one), (*one, *zero)]
        .into_iter()
        .find_map(|(low, _)| {
            let text: String = marks
                .as_chunks::<8>()
                .0
                .iter()
                .map(|byte| {
                    byte.iter()
                        .fold(0u8, |value, &mark| (value << 1) | u8::from(mark != low))
                })
                .map(char::from)
                .collect();
            text.chars()
                .all(|c| c.is_ascii_graphic() || c == ' ')
                .then_some(text)
        })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Bidi {
    Embedding { rtl: bool },
    Override,
    Isolate { rtl: bool },
}

struct Open {
    kind: Bidi,
    index: usize,
    latin: bool,
}

fn is_rtl_letter(c: char) -> bool {
    matches!(
        u32::from(c),
        0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFE | 0x10800..=0x10FFF | 0x1E800..=0x1EFFF
    ) && c.is_alphabetic()
}

fn bidi(chars: &[(usize, char)], hits: &mut Vec<Hit>) {
    let controls = chars
        .iter()
        .filter(|&&(_, c)| matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'))
        .count();
    if controls == 0 {
        return;
    }
    let line_has_rtl = chars.iter().any(|&(_, c)| is_rtl_letter(c));
    let mut stack: Vec<Open> = Vec::new();
    let mut problem: Option<(usize, &'static str, ShieldSeverity)> = None;
    let mut note = |index: usize, text: &'static str, severity: ShieldSeverity| {
        if problem
            .as_ref()
            .is_none_or(|&(_, _, known)| severity > known)
        {
            problem = Some((index, text, severity));
        }
    };
    for (index, &(_, c)) in chars.iter().enumerate() {
        match c {
            '\u{202A}' | '\u{202B}' | '\u{202D}' | '\u{202E}' => {
                let kind = if matches!(c, '\u{202D}' | '\u{202E}') {
                    Bidi::Override
                } else {
                    Bidi::Embedding {
                        rtl: c == '\u{202B}',
                    }
                };
                if stack
                    .iter()
                    .any(|open| !matches!(open.kind, Bidi::Isolate { .. }))
                {
                    note(
                        index,
                        "nests one bidirectional embedding or override in another",
                        ShieldSeverity::Medium,
                    );
                }
                stack.push(Open {
                    kind,
                    index,
                    latin: false,
                });
            }
            '\u{2066}'..='\u{2068}' => {
                stack.push(Open {
                    kind: Bidi::Isolate {
                        rtl: c != '\u{2066}',
                    },
                    index,
                    latin: false,
                });
            }
            '\u{202C}' => {
                if stack
                    .last()
                    .is_some_and(|open| !matches!(open.kind, Bidi::Isolate { .. }))
                {
                    close(stack.pop(), line_has_rtl, &mut note);
                }
            }
            '\u{2069}' => {
                if stack
                    .iter()
                    .any(|open| matches!(open.kind, Bidi::Isolate { .. }))
                {
                    while let Some(open) = stack.pop() {
                        let isolate = matches!(open.kind, Bidi::Isolate { .. });
                        close(Some(open), line_has_rtl, &mut note);
                        if isolate {
                            break;
                        }
                    }
                }
            }
            c if c.is_ascii_alphanumeric() || is_latin_letter(c) => {
                for open in &mut stack {
                    open.latin = true;
                }
            }
            _ => {}
        }
    }
    if let Some(open) = stack.first() {
        note(
            open.index,
            "does not close its bidirectional control on the line",
            ShieldSeverity::Medium,
        );
    }
    while let Some(open) = stack.pop() {
        close(Some(open), line_has_rtl, &mut note);
    }
    if controls >= 6 && !line_has_rtl {
        note(
            0,
            "has many bidirectional controls and no right-to-left letter",
            ShieldSeverity::Medium,
        );
    }
    if let Some((index, text, severity)) = problem {
        let start = chars.get(index).map_or(0, |&(offset, _)| offset);
        let end = end_of(chars, chars.len().saturating_sub(1));
        let line: String = chars.iter().map(|&(_, c)| c).collect();
        hits.push(Hit {
            rule: &rules::UNI_BIDI,
            severity,
            start,
            end,
            snippet: line.trim_end().to_owned(),
            message: format!("The line {text}, so its display order differs from its byte order."),
        });
    }
}

fn close(
    open: Option<Open>,
    line_has_rtl: bool,
    note: &mut impl FnMut(usize, &'static str, ShieldSeverity),
) {
    let Some(open) = open else {
        return;
    };
    match open.kind {
        Bidi::Override if open.latin => note(
            open.index,
            "reverses the display order of Latin text with a bidirectional override",
            ShieldSeverity::High,
        ),
        Bidi::Embedding { rtl: true } | Bidi::Isolate { rtl: true }
            if open.latin && !line_has_rtl =>
        {
            note(
                open.index,
                "puts Latin text in a right-to-left control on a line with no right-to-left letter",
                ShieldSeverity::Medium,
            );
        }
        _ => {}
    }
}
