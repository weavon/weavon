use super::static_prefix::{
    ASCII_DIGITS_MASK, ASCII_IDENT_MASK, ASCII_SPACES_MASK, static_regex_prefix_full,
};
use crate::regex;
use crate::syntax::{
    FirstCharIndex, INDEXED_RULES, KeywordList, LazyKeywordGroup, Matcher, Rule, SecondFilter,
};
use weavon_ast::slicing::SliceExt as _;
use weavon_highlight_core::SyntaxLookup;

const ASCII_OCT_DIGITS_MASK: u128 = 0x00ffu128 << b'0';

const CSTRING_ESC_MASK: u128 = (1u128 << b'x')
    | (1u128 << b'X')
    | (1u128 << b'0')
    | (1u128 << b'a')
    | (1u128 << b'b')
    | (1u128 << b'e')
    | (1u128 << b'f')
    | (1u128 << b'n')
    | (1u128 << b'r')
    | (1u128 << b't')
    | (1u128 << b'v')
    | (1u128 << b'"')
    | (1u128 << b'\'')
    | (1u128 << b'?')
    | (1u128 << b'\\');

fn plain_keyword_delims(rule: &Rule) -> Option<u128> {
    if rule.column.is_some()
        || rule.first_non_space
        || rule.dynamic
        || !rule.children.is_empty()
        || rule.lookahead
        || !rule.context_switch.is_empty()
    {
        return None;
    }
    let Matcher::Keyword(attr, KeywordList::Resolved(words)) = &rule.matcher else {
        return None;
    };
    if words.is_folded() {
        return None;
    }
    attr.delims.ascii_only()
}

fn rule_has_include(rule: &Rule) -> bool {
    matches!(rule.matcher, Matcher::IncludeRules(_)) || rule.children.iter().any(rule_has_include)
}

/// The index of `rules` by the next character, or `None` for fewer than two
/// rules unless a single rule is a cross-syntax include with a precomputed mask.
#[cold]
#[inline(never)]
pub(crate) fn build_rule_index(
    syntax_name: &str,
    rules: &[Rule],
    registry: &dyn SyntaxLookup,
) -> Option<Box<FirstCharIndex>> {
    let index_single = matches!(
        rules,
        [rule] if matches!(
            &rule.matcher,
            Matcher::IncludeRules((syn, ctx))
                if syn != syntax_name && registry.cross_include_mask(syn, ctx).is_some()
        )
    );
    if rules.len() < 2 && !index_single {
        return None;
    }
    let mut index = None;
    for part in rules.chunks(INDEXED_RULES).rev() {
        index = Some(part_index(syntax_name, part, index, registry));
    }
    index
}

#[cold]
#[inline(never)]
fn part_index(
    syntax_name: &str,
    rules: &[Rule],
    rest: Option<Box<FirstCharIndex>>,
    registry: &dyn SyntaxLookup,
) -> Box<FirstCharIndex> {
    let mut kw_groups = Vec::new();
    let mut kw_group_of = [u8::MAX; 64];
    let mut start = 0usize;
    while start < rules.len() {
        let Some(delims) = plain_keyword_delims(&rules[start]) else {
            start += 1;
            continue;
        };
        let mut end = start + 1;
        while end < rules.len() && plain_keyword_delims(&rules[end]) == Some(delims) {
            end += 1;
        }
        if end - start >= 2
            && kw_groups.len() < usize::from(u8::MAX)
            && let (Ok(start_u8), Ok(len_u8)) = (u8::try_from(start), u8::try_from(end - start))
        {
            let gi = kw_groups.len() as u8;
            kw_groups.push(LazyKeywordGroup::new(start_u8, len_u8, delims));
            for slot in kw_group_of.at_mut(start..end) {
                *slot = gi;
            }
        }
        start = end;
    }
    let mut second_filter = vec![SecondFilter::ANY; rules.len()];
    let mut index = Box::new(FirstCharIndex {
        ascii: [0; 128],
        other: 0,
        static_mask: 0,
        deferred_rules: 0,
        first_non_space_mask: 0,
        second_filter_mask: 0,
        plain_leaf_mask: 0,
        has_includes: false,
        used_embedded_cross_masks: false,
        second_filter: Box::new([]),
        kw_groups: kw_groups.into_boxed_slice(),
        kw_group_of,
        rest,
    });
    for (i, rule) in rules.iter().enumerate() {
        let bit = 1u64 << i;
        if rule.first_non_space {
            index.first_non_space_mask |= bit;
        }
        if !rule.dynamic
            && !rule.lookahead
            && rule.children.is_empty()
            && rule.context_switch.is_empty()
            && rule.column.is_none()
            && !rule.first_non_space
        {
            index.plain_leaf_mask |= bit;
        }
        if rule_has_include(rule) {
            index.has_includes = true;
        }
        let cross_mask = match &rule.matcher {
            Matcher::IncludeRules((syn, ctx)) if syn != syntax_name => {
                registry.cross_include_mask(syn, ctx)
            }
            _ => None,
        };
        if cross_mask.is_some() {
            index.used_embedded_cross_masks = true;
        }
        let is_deferred = match &rule.matcher {
            Matcher::IncludeRules(_) => {
                cross_mask.is_none()
                    && rule.column.is_none()
                    && !rule.first_non_space
                    && rule.children.is_empty()
                    && !rule.lookahead
                    && rule.context_switch.is_empty()
            }
            Matcher::StringDetect(s) => {
                rule.dynamic
                    && rule.case_sensitive
                    && rule.column.is_none()
                    && !rule.first_non_space
                    && rule.children.is_empty()
                    && s.len() == 2
                    && s.as_bytes()[0] == b'%'
                    && s.as_bytes()[1].is_ascii_digit()
            }
            _ => false,
        };
        if is_deferred {
            index.deferred_rules |= bit;
        }
        let (ascii_mask, non_ascii, second) = match cross_mask {
            Some((ascii, allow_other)) => (ascii, allow_other, SecondFilter::ANY),
            None => {
                let (ascii, second) = rule_prefix_masks(rule);
                (ascii, may_start_non_ascii(rule), second)
            }
        };
        *second_filter.at_mut(i) = second;
        if second != SecondFilter::ANY {
            index.second_filter_mask |= bit;
        }
        if !is_deferred {
            index.static_mask |= ascii_mask;
        }
        if ascii_mask == u128::MAX {
            for slot in &mut index.ascii {
                *slot |= bit;
            }
        } else {
            let mut m = ascii_mask;
            while m != 0 {
                let b = m.trailing_zeros() as usize;
                index.ascii[b] |= bit;
                m &= m - 1;
            }
        }
        if non_ascii {
            index.other |= bit;
        }
    }
    index.second_filter = second_filter.into_boxed_slice();
    index
}

/// 128-bit mask of ASCII bytes that `rule` may start with, plus a conservative
/// second-byte filter, computed without eagerly compiling simple `RegExpr`s.
fn rule_prefix_masks(rule: &Rule) -> (u128, SecondFilter) {
    match &rule.matcher {
        Matcher::DetectChar(d) => {
            let first = if rule.dynamic && d.is_ascii_digit() {
                u128::MAX
            } else if d.is_ascii() {
                1u128 << (*d as u8)
            } else {
                0
            };
            (first, SecondFilter::ANY)
        }
        Matcher::Detect2Chars(d, e) => {
            if rule.dynamic && (d.is_ascii_digit() || e.is_ascii_digit()) {
                let first = if d.is_ascii_digit() {
                    u128::MAX
                } else if d.is_ascii() {
                    1u128 << (*d as u8)
                } else {
                    0
                };
                (first, SecondFilter::ANY)
            } else if d.is_ascii() {
                let second = if e.is_ascii() {
                    SecondFilter {
                        ascii: 1u128 << (*e as u8),
                        allow_other: false,
                    }
                } else {
                    SecondFilter::ANY
                };
                (1u128 << (*d as u8), second)
            } else {
                (0, SecondFilter::ANY)
            }
        }
        Matcher::AnyChar(set) => (set.ascii_mask(), SecondFilter::ANY),
        Matcher::StringDetect(s) => {
            if rule.dynamic || !rule.case_sensitive {
                (u128::MAX, SecondFilter::ANY)
            } else {
                let sb = s.as_bytes();
                match sb.first() {
                    Some(&b0) if b0 < 128 => {
                        let second = match sb.get(1) {
                            Some(&b1) if b1 < 128 => SecondFilter {
                                ascii: 1u128 << b1,
                                allow_other: false,
                            },
                            _ => SecondFilter::ANY,
                        };
                        (1u128 << b0, second)
                    }
                    _ => (0, SecondFilter::ANY),
                }
            }
        }
        Matcher::WordDetect(s) => {
            if !rule.case_sensitive {
                (u128::MAX, SecondFilter::ANY)
            } else {
                let sb = s.as_bytes();
                match sb.first() {
                    Some(&b0) if b0 < 128 => {
                        let second = match sb.get(1) {
                            Some(&b1) if b1 < 128 => SecondFilter {
                                ascii: 1u128 << b1,
                                allow_other: false,
                            },
                            _ => SecondFilter::ANY,
                        };
                        (1u128 << b0, second)
                    }
                    _ => (0, SecondFilter::ANY),
                }
            }
        }
        Matcher::RegExpr(re) => {
            if rule.dynamic {
                (u128::MAX, SecondFilter::ANY)
            } else if let Some((ascii, _, second)) =
                static_regex_prefix_full(&re.source, re.case_sensitive)
            {
                (ascii, second)
            } else {
                match re.compiled_with(regex::compile) {
                    Ok(compiled) => {
                        let second =
                            compiled
                                .second
                                .map_or(SecondFilter::ANY, |(ascii, allow_other)| SecondFilter {
                                    ascii,
                                    allow_other,
                                });
                        (compiled.ascii_start_mask(), second)
                    }
                    Err(_) => (u128::MAX, SecondFilter::ANY),
                }
            }
        }
        Matcher::Keyword(attr, KeywordList::Resolved(words)) => (
            !attr.delims.ascii_mask() & words.first_ascii_mask(),
            SecondFilter::ANY,
        ),
        Matcher::Int => (ASCII_DIGITS_MASK, SecondFilter::ANY),
        Matcher::HlCOct => (
            1u128 << b'0',
            SecondFilter {
                ascii: ASCII_OCT_DIGITS_MASK,
                allow_other: false,
            },
        ),
        Matcher::HlCHex => (
            1u128 << b'0',
            SecondFilter {
                ascii: (1u128 << b'x') | (1u128 << b'X'),
                allow_other: false,
            },
        ),
        Matcher::Float => (
            ASCII_DIGITS_MASK | (1u128 << b'.'),
            SecondFilter {
                ascii: ASCII_DIGITS_MASK | (1u128 << b'.'),
                allow_other: false,
            },
        ),
        Matcher::HlCStringChar => (
            1u128 << b'\\',
            SecondFilter {
                ascii: CSTRING_ESC_MASK,
                allow_other: false,
            },
        ),
        Matcher::HlCChar => (1u128 << b'\'', SecondFilter::ANY),
        Matcher::DetectSpaces => (ASCII_SPACES_MASK, SecondFilter::ANY),
        Matcher::DetectIdentifier => (ASCII_IDENT_MASK, SecondFilter::ANY),
        Matcher::LineContinue(d) | Matcher::RangeDetect(d, _) => {
            let first = if d.is_ascii() { 1u128 << (*d as u8) } else { 0 };
            (first, SecondFilter::ANY)
        }
        Matcher::Keyword(_, KeywordList::Unresolved(_)) | Matcher::IncludeRules(_) => {
            (u128::MAX, SecondFilter::ANY)
        }
    }
}

/// False when `rule` cannot match before a non-ASCII character.
fn may_start_non_ascii(rule: &Rule) -> bool {
    match &rule.matcher {
        Matcher::DetectChar(d) | Matcher::Detect2Chars(d, _) => {
            rule.dynamic && d.is_ascii_digit() || !d.is_ascii()
        }
        Matcher::LineContinue(d) | Matcher::RangeDetect(d, _) => !d.is_ascii(),
        Matcher::StringDetect(s) => {
            rule.dynamic || !rule.case_sensitive || s.bytes().next().is_some_and(|b| b >= 128)
        }
        Matcher::WordDetect(s) => {
            !rule.case_sensitive || s.bytes().next().is_some_and(|b| b >= 128)
        }
        Matcher::AnyChar(set) => set.has_non_ascii(),
        Matcher::Int
        | Matcher::HlCOct
        | Matcher::HlCHex
        | Matcher::Float
        | Matcher::HlCStringChar
        | Matcher::HlCChar
        | Matcher::DetectSpaces
        | Matcher::DetectIdentifier => false,
        Matcher::RegExpr(_) | Matcher::Keyword(..) | Matcher::IncludeRules(_) => true,
    }
}
