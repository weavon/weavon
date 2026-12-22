//! The changed ranges of the words of two leaves.

use std::ops::Range;

use weavon_ast::MetaValue;
use weavon_ast::align::Budget;
use weavon_ast::slicing::SliceExt as _;
use weavon_scene::tokens::{LeafTokens, Markup, Token, TokenKind, node_tokens, text_tokens};
use weavon_scene::tree::{NodeRef, TreeNode};

use crate::chain::chain;
use crate::compare::{mix, stable_hash};
use crate::pairing::{Stretch, stretches};

/// The tokens of a leaf, with a key that holds the text of an equation.
pub(super) struct Words {
    leaf: LeafTokens,
    pub(super) keys: Vec<u64>,
    char_offsets: Vec<u32>,
}

impl Words {
    pub(super) fn of(node: &TreeNode<'_>) -> Self {
        let leaf = match node.node {
            NodeRef::Meta(MetaValue::MetaBool(flag)) => {
                text_tokens(if *flag { "true" } else { "false" })
            }
            _ => node_tokens(node).unwrap_or_default(),
        };
        let keys = leaf
            .tokens()
            .iter()
            .map(|token| match token.kind {
                TokenKind::Math => {
                    mix(token.key() ^ stable_hash(leaf.token_text(token).as_bytes()))
                }
                _ => token.key(),
            })
            .collect();
        let mut at = 0;
        let mut char_offsets = vec![0];
        char_offsets.extend(leaf.tokens().iter().map(|token| {
            at += leaf.token_text(token).chars().count() as u32;
            at
        }));
        Self {
            leaf,
            keys,
            char_offsets,
        }
    }

    pub(super) fn token(&self, index: usize) -> &Token {
        self.leaf.tokens().at(index)
    }

    pub(super) fn is_word(&self, index: usize) -> bool {
        !matches!(self.token(index).kind, TokenKind::Space | TokenKind::Break)
    }

    pub(super) fn count_words(&self, range: Range<usize>) -> usize {
        range.filter(|&index| self.is_word(index)).count()
    }

    pub(super) fn all(&self) -> Range<usize> {
        0..self.keys.len()
    }

    pub(super) fn text(&self, range: Range<usize>) -> String {
        let mut out = String::new();
        for token in self.leaf.tokens().at(range) {
            out.push_str(match token.kind {
                TokenKind::Image { .. } => "[image]",
                TokenKind::Note => "[note]",
                _ => self.leaf.token_text(token),
            });
        }
        out
    }

    pub(super) fn span(&self, range: &Range<usize>) -> Range<u32> {
        self.char_offsets.copy_at(range.start)..self.char_offsets.copy_at(range.end)
    }

    pub(super) fn markup(&self, index: usize) -> String {
        let markup = self.token(index).markup;
        let mut names: Vec<&str> = MARKUP
            .iter()
            .filter(|(flag, _)| markup.flags & flag != 0)
            .map(|(_, name)| *name)
            .collect();
        names.extend(self.leaf.style_of(markup));
        names.join(" ")
    }
}

const MARKUP: [(u16, &str); 9] = [
    (Markup::STRONG, "strong"),
    (Markup::EMPH, "emph"),
    (Markup::UNDERLINE, "underline"),
    (Markup::STRIKEOUT, "strikeout"),
    (Markup::SUPERSCRIPT, "superscript"),
    (Markup::SUBSCRIPT, "subscript"),
    (Markup::SMALL_CAPS, "small_caps"),
    (Markup::CODE, "code"),
    (Markup::LINK, "link"),
];

/// A range of tokens on each side.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Ranges {
    pub(super) a: Range<usize>,
    pub(super) b: Range<usize>,
}

pub(super) struct TextDiff {
    /// The ranges with different words.
    pub(super) hunks: Vec<Ranges>,
    /// The ranges with equal words and different markup.
    pub(super) restyled: Vec<Ranges>,
    pub(super) kept_percent: usize,
}

pub(super) fn text_diff(a: &Words, b: &Words, budget: &mut Budget<'_>) -> TextDiff {
    let pairs = chain(&a.keys, &b.keys, budget);
    let mut hunks: Vec<Ranges> = Vec::new();
    let mut restyled: Vec<Ranges> = Vec::new();
    let mut last_word_pair = true;
    let mut kept = 0usize;
    for stretch in stretches(&pairs, a.keys.len(), b.keys.len()) {
        match stretch {
            Stretch::Pair(i, j) => {
                let (i, j) = (i as usize, j as usize);
                if a.is_word(i) {
                    last_word_pair = true;
                    kept += 1;
                }
                if a.token(i).kind == TokenKind::Space || a.markup(i) == b.markup(j) {
                    continue;
                }
                match restyled.last_mut() {
                    Some(last)
                        if a.count_words(last.a.end..i) == 0
                            && b.count_words(last.b.end..j) == 0
                            && a.markup(last.a.start) == a.markup(i)
                            && b.markup(last.b.start) == b.markup(j) =>
                    {
                        (last.a.end, last.b.end) = (i + 1, j + 1);
                    }
                    _ => restyled.push(Ranges {
                        a: i..i + 1,
                        b: j..j + 1,
                    }),
                }
            }
            Stretch::Gap(ra, rb) => {
                let (ra, rb) = (
                    ra.start as usize..ra.end as usize,
                    rb.start as usize..rb.end as usize,
                );
                match hunks.last_mut() {
                    Some(last) if !last_word_pair => {
                        (last.a.end, last.b.end) = (ra.end, rb.end);
                    }
                    _ => hunks.push(Ranges { a: ra, b: rb }),
                }
                last_word_pair = false;
            }
        }
    }
    for index in 0..hunks.len() {
        let next = hunks.get(index + 1).map(|next| next.a.start);
        slide(hunks.at_mut(index), next, a, b);
    }
    let total = a.count_words(a.all()) + b.count_words(b.all());
    TextDiff {
        hunks,
        restyled,
        kept_percent: (200 * kept).checked_div(total).unwrap_or(100),
    }
}

/// Changes `a[ b] c` to `a [b ]c`, so that a deletion or an insertion starts
/// with a word.
fn slide(hunk: &mut Ranges, next: Option<usize>, a: &Words, b: &Words) {
    let own = match (hunk.a.is_empty(), hunk.b.is_empty()) {
        (false, true) => (a, &hunk.a),
        (true, false) => (b, &hunk.b),
        _ => return,
    };
    let is_space = |words: &Words, index: usize| {
        index < words.keys.len() && words.token(index).kind == TokenKind::Space
    };
    let (words, range) = own;
    if is_space(words, range.start)
        && is_space(a, hunk.a.end)
        && is_space(b, hunk.b.end)
        && next.is_none_or(|next| hunk.a.end < next)
    {
        hunk.a = hunk.a.start + 1..hunk.a.end + 1;
        hunk.b = hunk.b.start + 1..hunk.b.end + 1;
    }
}
