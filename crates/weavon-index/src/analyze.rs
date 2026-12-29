use std::ops::Range;
use std::sync::Arc;

use weavon_ast::ucd::general_category;

use crate::limits::IndexConfig;
use crate::segment::{CjkSegmenter, SegmentMode, SegmenterId, is_cjk};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CharClass {
    Word,
    Cjk,
    Mark,
    Gap,
}

pub(crate) fn char_class(c: char) -> CharClass {
    if c.is_ascii() {
        return if c.is_ascii_alphanumeric() {
            CharClass::Word
        } else {
            CharClass::Gap
        };
    }
    if is_cjk(c) {
        return CharClass::Cjk;
    }
    let category = general_category(c);
    if category.is_mark() {
        CharClass::Mark
    } else if category.is_letter() || category.is_number() {
        CharClass::Word
    } else {
        CharClass::Gap
    }
}

pub(crate) fn ascii_words(text: &[u8]) -> impl Iterator<Item = Range<usize>> + '_ {
    let mut at = 0;
    std::iter::from_fn(move || {
        let start = at + text[at..].iter().position(u8::is_ascii_alphanumeric)?;
        let is_gap = |byte: &u8| !byte.is_ascii_alphanumeric();
        at = text[start..]
            .iter()
            .position(is_gap)
            .map_or(text.len(), |len| start + len);
        Some(start..at)
    })
}

#[derive(Clone)]
pub(crate) struct Analyzer {
    segmenter: Arc<dyn CjkSegmenter>,
    max_token_bytes: usize,
}

impl Analyzer {
    pub(crate) fn new(config: &IndexConfig) -> Self {
        Analyzer {
            segmenter: Arc::clone(&config.segmenter),
            max_token_bytes: config.limits.max_token_bytes as usize,
        }
    }

    pub(crate) fn segmenter_id(&self) -> SegmenterId {
        self.segmenter.id()
    }

    pub(crate) fn tokens(
        &self,
        folded: &str,
        mode: SegmentMode,
        token: &mut dyn FnMut(&str, Range<usize>),
    ) {
        if folded.is_ascii() {
            for word in ascii_words(folded.as_bytes()) {
                self.run(folded, word, false, mode, token);
            }
            return;
        }
        let mut run: Option<(usize, bool)> = None;
        for (offset, c) in folded.char_indices() {
            let class = char_class(c);
            let continues = match (run, class) {
                (Some(_), CharClass::Mark) => true,
                (Some((_, cjk)), CharClass::Cjk) => cjk,
                (Some((_, cjk)), CharClass::Word) => !cjk,
                _ => false,
            };
            if continues {
                continue;
            }
            if let Some((start, cjk)) = run.take() {
                self.run(folded, start..offset, cjk, mode, token);
            }
            run = match class {
                CharClass::Gap => None,
                CharClass::Cjk => Some((offset, true)),
                CharClass::Word | CharClass::Mark => Some((offset, false)),
            };
        }
        if let Some((start, cjk)) = run {
            self.run(folded, start..folded.len(), cjk, mode, token);
        }
    }

    fn run(
        &self,
        folded: &str,
        range: Range<usize>,
        cjk: bool,
        mode: SegmentMode,
        token: &mut dyn FnMut(&str, Range<usize>),
    ) {
        if !cjk {
            if range.len() <= self.max_token_bytes {
                token(&folded[range.clone()], range);
            }
            return;
        }
        let base = range.start;
        let max = self.max_token_bytes;
        let run = &folded[range];
        self.segmenter.segment(run, mode, &mut |part| {
            let Some(text) = run.get(part.clone()).filter(|text| !text.is_empty()) else {
                return;
            };
            let span = base + part.start..base + part.end;
            if text.len() <= max {
                token(text, span);
            } else if mode == SegmentMode::Query {
                pairs_or_chars(folded, span, max, token);
            }
        });
    }
}

fn pairs_or_chars(
    folded: &str,
    span: Range<usize>,
    max: usize,
    token: &mut dyn FnMut(&str, Range<usize>),
) {
    let mut bounds = Vec::new();
    for (offset, _) in folded[span.clone()].char_indices() {
        bounds.push(span.start + offset);
    }
    bounds.push(span.end);
    let width = if bounds.windows(3).all(|pair| pair[2] - pair[0] <= max) {
        2
    } else {
        1
    };
    for part in bounds.windows(width + 1) {
        let part = part[0]..part[width];
        if part.len() <= max {
            token(&folded[part.clone()], part);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fold::fold;

    fn tokens(text: &str, mode: SegmentMode) -> Vec<String> {
        let analyzer = Analyzer::new(&IndexConfig::default());
        let folded = fold(text);
        let mut out = Vec::new();
        analyzer.tokens(&folded, mode, &mut |token, _| out.push(token.to_owned()));
        out
    }

    #[test]
    fn latin_words_split_at_gaps_and_cjk_runs_split_by_script() {
        assert_eq!(
            tokens(
                "The Buyer's iPhone手机, Section 4.2(a) – naïve",
                SegmentMode::Query
            ),
            [
                "the", "buyer", "s", "iphone", "手机", "section", "4", "2", "a", "naïve"
            ]
        );
        assert_eq!(tokens("नमस्ते दुनिया", SegmentMode::Query), ["नमस्ते", "दुनिया"]);
        assert_eq!(tokens("東京", SegmentMode::Index), ["東", "京", "東京"]);
    }

    #[test]
    fn tokens_longer_than_the_limit_are_dropped() {
        let long = "x".repeat(65);
        assert_eq!(
            tokens(&format!("a {long} b"), SegmentMode::Index),
            ["a", "b"]
        );
    }
}
