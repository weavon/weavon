mod format;

use std::sync::OnceLock;

use super::intent::{Kind, Pattern};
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

pub(crate) fn rule_text(index: usize) -> (&'static str, &'static str) {
    static TEXT: OnceLock<String> = OnceLock::new();
    static TABLE: OnceLock<Vec<(&str, &str)>> = OnceLock::new();
    TABLE
        .get_or_init(|| pairs(inflate(&TEXT, RULES)))
        .get(index)
        .copied()
        .unwrap_or_default()
}

pub(crate) fn color(name: &str) -> Option<&'static str> {
    static TEXT: OnceLock<String> = OnceLock::new();
    static TABLE: OnceLock<Vec<(&str, &str)>> = OnceLock::new();
    let table = TABLE.get_or_init(|| pairs(inflate(&TEXT, COLORS)));
    let index = table.binary_search_by(|&(key, _)| key.cmp(name)).ok()?;
    table.get(index).map(|&(_, hex)| hex)
}

pub(crate) fn patterns() -> &'static [Pattern] {
    static TEXT: OnceLock<String> = OnceLock::new();
    static TABLE: OnceLock<Vec<Pattern>> = OnceLock::new();
    TABLE.get_or_init(|| {
        inflate(&TEXT, PATTERNS)
            .split_terminator(PATTERN_END)
            .map_while(pattern)
            .collect()
    })
}

fn pattern(text: &'static str) -> Option<Pattern> {
    let mut fields = text.split(STEP_END);
    let (kind, gap) = fields.next()?.split_once(' ')?;
    Some(Pattern {
        kind: *Kind::ALL.get(kind.parse::<usize>().ok()?)?,
        gap: gap.parse().ok()?,
        steps: fields.map(|step| step.split('\0').collect()).collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::{PATTERN_END, PATTERNS, patterns};

    #[test]
    fn each_record_of_the_pattern_blob_parses() {
        let text = weavon_data::inflate_zlib(PATTERNS).unwrap_or_default();
        let records = String::from_utf8_lossy(&text)
            .split_terminator(PATTERN_END)
            .count();
        assert!(records > 0);
        assert_eq!(patterns().len(), records);
    }
}
