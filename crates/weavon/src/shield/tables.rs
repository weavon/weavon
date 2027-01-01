mod format;

use std::str::Split;
use std::sync::OnceLock;

use super::intent::Kind;
use format::{PATTERN_END, STEP_END};

const RULES: usize = 0;
const COLORS: usize = 1;
const PATTERNS: usize = 2;

static BLOB: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/shield.lzma"));

#[inline(never)]
fn section(index: usize) -> &'static str {
    static TEXT: OnceLock<String> = OnceLock::new();
    TEXT.get_or_init(|| {
        weavon_data::lzma_decompress_prefix(BLOB, usize::MAX)
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .unwrap_or_default()
    })
    .split('\n')
    .nth(index)
    .unwrap_or_default()
}

macro_rules! messages {
    ($($name:ident = $text:literal;)*) => {
        #[cfg_attr(
            not(any(feature = "format-html", feature = "format-office")),
            allow(dead_code, reason = "only the package scan makes some of them")
        )]
        pub(super) enum Message {
            $($name,)*
        }

        #[cfg(test)]
        #[test]
        fn messages_match_the_source_text() {
            $(assert_eq!(Message::$name.text(), $text);)*
        }
    };
}

include!("../../data/shield/messages.rs");

const FIELDS_PER_RULE: usize = 3;

impl Message {
    pub(super) fn text(self) -> &'static str {
        field(FIELDS_PER_RULE * super::rules::ALL.len() + self as usize)
    }
}

fn field(index: usize) -> &'static str {
    static TABLE: OnceLock<Vec<&str>> = OnceLock::new();
    TABLE
        .get_or_init(|| section(RULES).split('\0').collect())
        .get(index)
        .copied()
        .unwrap_or_default()
}

pub(crate) fn rule_text(index: usize) -> (&'static str, &'static str, &'static str) {
    let start = index * FIELDS_PER_RULE;
    (field(start), field(start + 1), field(start + 2))
}

pub(crate) fn color(name: &str) -> Option<&'static str> {
    static TABLE: OnceLock<Vec<&str>> = OnceLock::new();
    let pairs = TABLE
        .get_or_init(|| section(COLORS).split('\0').collect())
        .as_chunks::<2>()
        .0;
    let index = pairs.binary_search_by(|&[key, _]| key.cmp(name)).ok()?;
    pairs.get(index).map(|&[_, hex]| hex)
}

pub(crate) struct Pattern {
    pub(crate) kind: Kind,
    pub(crate) english: bool,
    pub(crate) gap: usize,
    steps: &'static str,
}

impl Pattern {
    pub(crate) fn steps(&self) -> impl Iterator<Item = Split<'static, char>> {
        self.steps.split(STEP_END).map(|step| step.split('\0'))
    }
}

pub(crate) fn patterns(english_only: bool) -> impl Iterator<Item = Pattern> {
    section(PATTERNS)
        .split_terminator(PATTERN_END)
        .map_while(pattern)
        .filter(move |pattern| !english_only || pattern.english)
}

fn pattern(text: &'static str) -> Option<Pattern> {
    let (head, steps) = text.split_once(STEP_END)?;
    let (kind, gap) = head.split_once(' ')?;
    let english = kind.strip_prefix('E');
    Some(Pattern {
        english: english.is_some(),
        kind: *Kind::ALL.get(english.unwrap_or(kind).parse::<usize>().ok()?)?,
        gap: gap.parse().ok()?,
        steps,
    })
}

#[cfg(test)]
mod tests {
    use super::{BLOB, PATTERN_END, PATTERNS, STEP_END, patterns};

    #[test]
    fn each_record_of_the_pattern_blob_parses_in_the_order_of_the_scan() {
        let data = weavon_data::lzma_decompress_prefix(BLOB, usize::MAX).unwrap_or_default();
        let raw = String::from_utf8_lossy(&data);
        let text = raw.split('\n').nth(PATTERNS).unwrap_or_default();
        let records: Vec<_> = text.split_terminator(PATTERN_END).collect();
        let english = records.iter().filter(|row| row.starts_with('E')).count();
        assert!(english > 0 && english < records.len());
        assert_eq!(patterns(true).count(), english);
        assert_eq!(patterns(false).count(), records.len());
        for (pattern, record) in patterns(false).zip(records) {
            assert_eq!(
                Some(pattern.steps),
                record.split_once(STEP_END).map(|(_, steps)| steps)
            );
        }
    }
}
