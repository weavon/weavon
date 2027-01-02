//! Small builders and views of inlines and blocks that two or more crates need.

use crate::shared::text_from;
use weavon_ast::{Block, Inline};

/// Returns the words of `text` as `Str` inlines with one `Space` between two words.
/// Each Unicode white space character separates two words.
pub fn words_to_inlines(text: &str) -> Vec<Inline> {
    words(text.split_whitespace())
}

/// Returns the words of `text` as `Str` inlines with one `Space` between two words.
/// Only an ASCII white space character separates two words.
pub fn ascii_words_to_inlines(text: &str) -> Vec<Inline> {
    words(text.split_ascii_whitespace())
}

fn words<'a>(words: impl Iterator<Item = &'a str>) -> Vec<Inline> {
    let mut out = Vec::new();
    for word in words {
        if !out.is_empty() {
            out.push(Inline::Space);
        }
        out.push(Inline::Str(text_from(word)));
    }
    out
}

/// Removes the leading and trailing `Space` and `SoftBreak` items of `items`, and
/// moves the other items into a vector with the exact capacity. `items` keeps its
/// capacity, so that a caller can use it again as a scratch buffer.
#[inline]
#[cfg_attr(weavon_dist, optimize(speed))]
pub fn drain_trimmed_exact(items: &mut Vec<Inline>) -> Vec<Inline> {
    while matches!(items.last(), Some(Inline::Space | Inline::SoftBreak)) {
        items.pop();
    }
    if items.is_empty() {
        return Vec::new();
    }
    let lead = items
        .iter()
        .take_while(|inline| matches!(inline, Inline::Space | Inline::SoftBreak))
        .count();
    let mut exact = Vec::with_capacity(items.len() - lead);
    if lead == 0 {
        exact.append(items);
    } else {
        exact.extend(items.drain(lead..));
        items.clear();
    }
    exact
}

/// Returns the name of the constructor of a block, for example `Para`.
pub fn block_kind_name(block: &Block) -> &'static str {
    const NAMES: &str = "PlainParaLineBlockCodeBlockRawBlockBlockQuoteOrderedListBulletListDefinitionListHeaderHorizontalRuleTableFigureDiv";
    const OFFSETS: [u8; 15] = [0, 5, 9, 18, 27, 35, 45, 56, 66, 80, 86, 100, 105, 111, 114];
    let idx = match block {
        Block::Plain(_) => 0,
        Block::Para(_) => 1,
        Block::LineBlock(_) => 2,
        Block::CodeBlock(_) => 3,
        Block::RawBlock(_) => 4,
        Block::BlockQuote(_) => 5,
        Block::OrderedList(_) => 6,
        Block::BulletList(_) => 7,
        Block::DefinitionList(_) => 8,
        Block::Header(_) => 9,
        Block::HorizontalRule => 10,
        Block::Table(_) => 11,
        Block::Figure(_) => 12,
        Block::Div(_) => 13,
    };
    &NAMES[usize::from(OFFSETS[idx])..usize::from(OFFSETS[idx + 1])]
}
