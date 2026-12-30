mod format;

use std::str::Split;
use std::sync::OnceLock;

use super::intent::Kind;
use format::{PATTERN_END, STEP_END};

static RULES: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/shield_rules.zlib"));
static COLORS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/shield_colors.zlib"));
static PATTERNS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/shield_patterns.zlib"));

fn inflate(cell: &'static OnceLock<String>, blob: &[u8]) -> &'static str {
    cell.get_or_init(|| {
        weavon_data::inflate_zlib(blob)
            .ok()
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .unwrap_or_default()
    })
}

fn pairs(text: &'static str) -> Vec<(&'static str, &'static str)> {
    let mut fields = text.split('\0');
    let mut pairs = Vec::new();
    while let (Some(first), Some(second)) = (fields.next(), fields.next()) {
        pairs.push((first, second));
    }
    pairs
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

#[cfg(feature = "format-office")]
#[cold]
#[inline(never)]
pub(crate) fn format_ops_msg(index: usize, args: &[&str]) -> String {
    const BASE: usize =
        FIELDS_PER_RULE * super::rules::ALL.len() + Message::UnreadData as usize + 1;
    let template = field(BASE + index);
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    for &arg in args {
        let Some((head, tail)) = rest.split_once("{}") else {
            break;
        };
        out.push_str(head);
        out.push_str(arg);
        rest = tail;
    }
    out.push_str(rest);
    out
}

fn field(index: usize) -> &'static str {
    static TEXT: OnceLock<String> = OnceLock::new();
    static TABLE: OnceLock<Vec<&str>> = OnceLock::new();
    TABLE
        .get_or_init(|| inflate(&TEXT, RULES).split('\0').collect())
        .get(index)
        .copied()
        .unwrap_or_default()
}

pub(crate) fn rule_text(index: usize) -> (&'static str, &'static str, &'static str) {
    let start = index * FIELDS_PER_RULE;
    (field(start), field(start + 1), field(start + 2))
}

pub(crate) fn color(name: &str) -> Option<&'static str> {
    static TEXT: OnceLock<String> = OnceLock::new();
    static TABLE: OnceLock<Vec<(&str, &str)>> = OnceLock::new();
    let table = TABLE.get_or_init(|| pairs(inflate(&TEXT, COLORS)));
    let index = table.binary_search_by(|&(key, _)| key.cmp(name)).ok()?;
    table.get(index).map(|&(_, hex)| hex)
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
    static TEXT: OnceLock<String> = OnceLock::new();
    inflate(&TEXT, PATTERNS)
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
    use super::{PATTERN_END, PATTERNS, STEP_END, patterns};

    #[cfg(feature = "format-office")]
    #[test]
    fn edit_ops_messages_match_the_source_text() {
        macro_rules! ops_messages {
            ($($name:ident = $text:literal;)*) => {{
                let expected = [$($text),*];
                for (index, text) in expected.iter().enumerate() {
                    assert_eq!(super::format_ops_msg(index, &[]), *text);
                }
            }};
        }
        include!("../../data/edit_ops_messages.rs");
    }

    #[test]
    fn each_record_of_the_pattern_blob_parses_in_the_order_of_the_scan() {
        let data = weavon_data::inflate_zlib(PATTERNS).unwrap_or_default();
        let text = String::from_utf8_lossy(&data);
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
