//! The limits, the errors and the text helpers that the engines share.

use std::fmt;

use weavon_ast::align::Budget;
use weavon_ast::walk::Visitor;
use weavon_ast::{Block, Pandoc};
use weavon_core::Limits;
use weavon_scene::tokens::{inline_tokens, leaf_tokens};
use weavon_scene::tree::{self, TreeNode};

/// The caps of one comparison.
///
/// A document above a size cap gives [`CompareError::TooLarge`] before the
/// comparison starts. The step cap does not stop a comparison: the part that
/// remains has fewer pairs, and the result says that it is not complete.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompareLimits {
    /// The most blocks, terms and meta values of one document. In a matrix,
    /// the cap applies to all documents together.
    pub max_nodes: usize,
    /// The most bytes of text of one document. In a matrix and in a citation
    /// check, the cap applies to all documents, sources or quotes together.
    pub max_text_bytes: usize,
    /// The deepest nesting of blocks.
    pub max_depth: usize,
    /// The most documents of a matrix and the most sources of a citation
    /// check.
    pub max_documents: usize,
    /// The most alignment steps of one call.
    pub max_steps: usize,
}

impl Default for CompareLimits {
    fn default() -> Self {
        Self::from(&Limits::default())
    }
}

impl From<&Limits> for CompareLimits {
    fn from(limits: &Limits) -> Self {
        Self {
            max_nodes: 2_000_000,
            max_text_bytes: usize::try_from(limits.max_input_size)
                .unwrap_or(usize::MAX)
                .min(256 << 20),
            max_depth: limits.max_nesting_depth,
            max_documents: 1_000,
            max_steps: 400_000_000,
        }
    }
}

/// The error of a comparison.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompareError {
    /// An input is above a cap of [`CompareLimits`].
    TooLarge {
        /// What is too large, for example `blocks`.
        what: &'static str,
        /// The cap.
        limit: usize,
    },
    /// The check of the caller stopped the work.
    Cancelled,
}

impl fmt::Display for CompareError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge { what, limit } => {
                write!(f, "The comparison accepts at most {limit} {what}.")
            }
            Self::Cancelled => f.write_str("The comparison was stopped before it completed."),
        }
    }
}

impl std::error::Error for CompareError {}

pub(crate) fn cap(what: &'static str, size: usize, limit: usize) -> Result<(), CompareError> {
    if size > limit {
        return Err(CompareError::TooLarge { what, limit });
    }
    Ok(())
}

pub(crate) fn not_cancelled(budget: &mut Budget<'_>) -> Result<(), CompareError> {
    if budget.poll() {
        Ok(())
    } else {
        Err(CompareError::Cancelled)
    }
}

/// The nodes of a document, after the checks of their number and depth.
pub(crate) fn checked_nodes<'t>(
    doc: &'t Pandoc,
    limits: &CompareLimits,
) -> Result<Vec<TreeNode<'t>>, CompareError> {
    let nodes = tree::nodes(doc);
    cap("blocks", nodes.len(), limits.max_nodes)?;
    let mut depth = Vec::with_capacity(nodes.len());
    for node in &nodes {
        let level = node
            .parent
            .and_then(|parent| depth.get(parent as usize))
            .map_or(1, |level: &usize| level + 1);
        cap("nested levels", level, limits.max_depth)?;
        depth.push(level);
    }
    Ok(nodes)
}

struct Lines(String);

impl Lines {
    fn push(&mut self, text: &str) {
        if !text.is_empty() {
            if !self.0.is_empty() {
                self.0.push('\n');
            }
            self.0.push_str(text);
        }
    }
}

impl Visitor for Lines {
    fn block(&mut self, block: &Block) {
        if let Block::DefinitionList(items) = block {
            for (term, _) in items {
                self.push(inline_tokens(term).text());
            }
        } else if let Some(tokens) = leaf_tokens(block) {
            self.push(tokens.text());
        }
    }
}

/// The text of blocks, with one line for each leaf.
pub(crate) fn text_of(blocks: &[Block]) -> String {
    let mut lines = Lines(String::new());
    for block in blocks {
        weavon_ast::walk::query(block, &mut lines);
    }
    lines.0
}

/// Letters and digits of `text` in lower case, with one space between words.
pub(crate) fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for word in text.split(|c: char| !c.is_alphanumeric()) {
        if word.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.extend(word.chars().flat_map(char::to_lowercase));
    }
    out
}

/// A 64-bit hash that is the same in each build and on each machine.
pub(crate) fn stable_hash(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for &byte in bytes {
        hash = (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
    }
    mix(hash)
}

/// The finalizer of SplitMix64.
pub(crate) fn mix(mut hash: u64) -> u64 {
    hash = (hash ^ (hash >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    hash = (hash ^ (hash >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    hash ^ (hash >> 31)
}
