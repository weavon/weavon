//! Links, compares, merges and checks documents on one alignment engine.
//!
//! * [`link`] links a filtered document to the layout model of its source.
//! * [`doc_diff`] gives the changes between two documents as records.
//! * [`merge3`] merges two edited copies of one document.
//! * [`matrix`] puts the clauses of many documents side by side.
//! * [`citations`] checks quotes and references against their sources.
//!
//! The last four engines take their caps from [`CompareLimits`] and call a
//! check of the caller at regular intervals.
//!
//! # Links to the source
//!
//! A reader of a page format makes a [`SceneDoc`] beside the document tree.
//! A Lua filter can then change the tree. [`link`] finds, for each block of
//! the filtered tree, the source block that gives its format and the place
//! (section and story) where it goes, so that the page layout draws the
//! filtered content in the format of the source file.
//!
//! The result has one [`Placed`] for each node of [`tree::nodes`](weavon_scene::tree::nodes) of the
//! filtered document, one [`InlineLink`] for each leaf with a format
//! source, the source paragraphs that no tree block holds ([`Ghost`]), the
//! floating drawings ([`Drawn`]) and the meta values with a source
//! ([`MetaPlaced`]). [`Linked::walk`] gives them in draw order.
//!
//! # The rules
//!
//! The rules run on one sequence of blocks at a time: the top level, the
//! children of a container, or a meta value. A `Div` with no
//! `custom-style` is transparent: its children take its place on both
//! sides. Nothing recurses on the input, and each step is counted in one
//! budget.
//!
//! 1. **Keys.** Each block has the key of its subtree from
//!    [`weavon_scene::tree::nodes`]. A `Note` adds a mark, not its body.
//! 2. **Chain.** The common prefix and suffix, then patience anchors (keys
//!    that occur one time on each side) over the whole rest, then in each
//!    gap a prefix and suffix, a Myers search up to 64 edits, and on the cap
//!    a pairing by rank with the longest increasing chain.
//! 3. **Equal key outside the chain.** An unpaired source with an equal key
//!    in the same gap. Else the nearest source with an equal key in the
//!    same story class (body, text box, table cell, note, comment), the
//!    earlier one on a tie. The second scope gives a format, never a place.
//! 4. **Edited blocks in a gap.** When a gap has equal counts and matching
//!    roles, a positional pair holds when its weighted Dice score is at
//!    least 0.25. Leftover blocks match through the inverted index below,
//!    with each tree block taking the source with the highest Dice score of
//!    rarity-weighted tokens at 0.40 or more, the later source on a tie. A
//!    token in more than 32 sources of the gap finds no candidate. When no
//!    join occurred in the gap, remaining unmatched equal-count pairs with
//!    matching roles pair by position when at least one side has at most
//!    one token, when the role is a structural container (`Table`,
//!    `BulletList`, `OrderedList`, or `DefinitionList`), when the sequence
//!    is inside a paired table, or when fewer than half of the translatable
//!    source units chained (excluding `Code`, `Rule`, and `Raw`, or all
//!    source units when none are translatable).
//! 5. **Splits and joins**, before the Dice score. A join holds at least
//!    half of the own tokens (weighted) of two or more sources and takes
//!    the last of them, because Word keeps the format of the last paragraph
//!    mark of a join. A split part has 80 % of its weight in one source,
//!    and the parts of that source together hold half of its weight.
//! 6. **Positional pairs.** The heaviest increasing chain of the pairs of
//!    rules 2 to 5, where each pair counts one and a chain pair wins a tie.
//!    The pairs of two gaps on the two sides of a chain run are also tried
//!    against each other, so that one moved block does not hold back the
//!    blocks that an edit changed (each block keeps its section).
//! 7. **New.** A block with no format source takes
//!    [`SceneDoc::style_id_for`] of its role.
//! 8. **Place.** A block with a positional pair takes the place of its
//!    source. Another block takes the section of the next positional pair,
//!    or of the last one at the end, and the story that its neighbours
//!    share. ECMA-376 17.6.17 stores the properties of a section in the
//!    last paragraph of that section, so a paragraph after that paragraph
//!    is in the next section: a new block at a section border takes the
//!    section of the next source paragraph. Sections never decrease in
//!    preorder.
//! 9. **Inline link.** The tokens of a tree leaf align with the tokens of
//!    its source leaf, and the scene maps those to the source runs. A
//!    `Kept` span keeps its run format and its source kind (a tab, a page
//!    break). A `Typed` span takes the format that Word gives typed text.
//!    A `SourceOnly` span is source content in an unchanged stretch that
//!    the tree does not hold, for example a positional tab.
//! 10. **Containers.** List items, definition list items, notes and the
//!     rows and then the columns of a table align as sequences. A cell
//!     takes the source cell at its row pair and column pair.
//! 11. **Ghosts and drawings.** A source paragraph or table that no leaf
//!     of the source tree holds is drawn after the nearest earlier drawn
//!     item of its story, else before the nearest later one, else at the
//!     start of its cell, its note or the document. A floating text box is drawn when its
//!     story still has drawn content, anchored at its anchor paragraph or
//!     at the nearest drawn block, or when it had no tree content and its
//!     anchor paragraph is drawn. Another floating drawing is drawn when
//!     its anchor paragraph is drawn.
//! 12. **Meta.** A meta value with source paragraphs aligns with its source
//!     value and is drawn at the place of those paragraphs. A meta value
//!     with no source is not drawn.
//! 13. **Bound.** Each rule is linear or `n log n` in the size of the two
//!     documents, with at most 64 × (N + M) Myers steps in a sequence and
//!     at most 32 postings for each token.
//!
//! # The similarity rule
//!
//! `tools/calibrate.py` measures the candidate rules on real text: the
//! paragraphs and headings of the Markdown files of this repository, and
//! Chinese, Japanese and Korean paragraphs in `tools/cjk_samples.txt`. It
//! makes edited pairs and unrelated pairs in each document and prints how
//! many each rule misses or matches by error. It also places the four
//! unrelated pairs of the review of the sketch (two short labels and two
//! long paragraphs with the same sentence frame) in each document.
//!
//! A token weighs `log2(1 + n / df)`: `n` is the number of source leaves
//! and `df` the number that hold the token. A common English function word
//! weighs nothing, because a short document cannot show how common it is:
//! with rarity alone, the reviewer's pairs matched in a quarter of the
//! documents. Real output (51 documents, 1,189 paragraphs, 440 headings):
//!
//! | Rule | Threshold | Missed edits (word changed, words added, heading) | False matches (paragraphs, headings, reviewer pairs) |
//! | --- | --- | --- | --- |
//! | Dice | 0.40 | 0.0 %, 0.0 %, 0.0 % | 1.4 %, 1.9 %, 100.0 % |
//! | Dice weighted by rarity | 0.40 | 0.0 %, 0.0 %, 0.0 % | 0.5 %, 0.6 %, 49.5 % |
//! | Dice weighted by rarity | 0.45 | 0.0 %, 0.0 %, 0.3 % | 0.5 %, 0.0 %, 24.0 % |
//! | Weighted, no function words | **0.40** | 0.0 %, 0.0 %, 1.1 % | 0.7 %, 0.6 %, 0.0 % |
//! | Weighted, no function words | 0.45 | 0.0 %, 0.0 %, 2.5 % | 0.5 %, 0.0 %, 0.0 % |
//!
//! | Split rule | Missed splits | Missed joins | A short insert takes a deleted paragraph |
//! | --- | --- | --- | --- |
//! | 80 % of the part in the source | 0.0 % | 4.5 % | 100.0 % |
//! | 80 %, and the parts hold 50 % of the source | 0.0 % | 4.5 % | 0.0 % |
//! | The same, weighted, no function words | 0.1 % | 1.9 % | 0.3 % |
//!
//! The link uses the weighted rules with no function words at 0.40. A
//! short insert in the tests is two words of the deleted paragraph itself,
//! which is the hardest case: with no coverage rule, each one took the
//! format of the paragraph.
//!
//! # Fields for the reader steps
//!
//! These fields add to `#[non_exhaustive]` records of `weavon-scene` and do
//! not change the shape of a type.
//!
//! | Record | Fields | Step |
//! | --- | --- | --- |
//! | `WordSection` | page borders, line numbers, text direction, form protection | DOCX reader |
//! | `ParaFormat` | `w:kinsoku`, `w:snapToGrid`, `w:wordWrap`, `w:textAlignment`, `w:suppressAutoHyphens`, `w:framePr` | DOCX reader |
//! | `RunFormat` | emphasis mark, outline, shadow, emboss, imprint, `w:w`, `w:fitText`, East Asian layout; ruby as a new `RunKind` variant | DOCX reader |
//! | `Border`, `Shading` | art borders, shadow and frame flags, shading pattern and pattern colour | DOCX reader |
//! | `TableFormat`, `CellFormat` | `w:tblLook`, `w:cnfStyle`, cell text direction, `w:hideMark`, overlap of floating tables | DOCX reader |
//! | `Drawing`, `ShapeFormat` | crop, effects, group transforms; chart and SmartArt as new `DrawingContent` variants | DOCX reader |
//! | `TextBoxFormat` | auto-fit, columns | DOCX reader |
//! | `NoteSettings`, `NotePlacement` | separator stories, numbering format, restart, position | DOCX reader |
//! | `Comment` | `commentsExtended` data other than the parent | DOCX reader |
//! | `SectionKind::Slide` | placeholders, notes page | PPTX reader |
//! | `SectionKind::Sheet` | print area, fit to page, print titles, freeze panes, gridlines, column widths in characters | XLSX reader |

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

mod address;
mod chain;
pub mod citations;
mod compare;
mod digest;
pub mod doc_diff;
mod draw;
mod inline;
mod linker;
pub mod matrix;
pub mod merge3;
mod outline;
mod pairing;
mod positions;
mod seq;
mod similar;
#[cfg(test)]
mod tests;

pub use address::{Address, Step as AddressStep};
pub use compare::{CompareError, CompareLimits};
pub use digest::SemanticDigest;

use weavon_ast::{Block, Pandoc, Text};
use weavon_scene::tokens::{Markup, RunPos};
use weavon_scene::tree::{MetaPath, Slot, TreeNode};
use weavon_scene::{Content, DrawingId, NodeIx, ParaId, Role, RunFormatId, SceneDoc, SectionId};
use weavon_scene::{StoryKind, StyleId};

/// The preorder index of a node of the filtered document, as
/// [`tree::nodes`](weavon_scene::tree::nodes) gives it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TreeIx(u32);

impl TreeIx {
    /// The node at `index` of [`tree::nodes`](weavon_scene::tree::nodes).
    pub fn new(index: u32) -> Self {
        Self(index)
    }

    /// The preorder index.
    pub fn get(self) -> u32 {
        self.0
    }
}

/// Links `doc`, the filtered document, to `scene`. `link` never fails. Each
/// step and each byte of the result is charged to `max_bytes`. When the
/// budget ends, the blocks that remain get [`Format::New`] and the warning
/// `scene-link-budget`.
pub fn link<'s, 't>(scene: &'s SceneDoc, doc: &'t Pandoc, max_bytes: u64) -> Linked<'s, 't> {
    linker::run(scene, doc, max_bytes)
}

/// The result of [`link`].
#[derive(Debug)]
pub struct Linked<'s, 't> {
    scene: &'s SceneDoc,
    doc: &'t Pandoc,
    nodes: Vec<TreeNode<'t>>,
    placed: Vec<Placed>,
    inline: Vec<Option<InlineLink>>,
    ghosts: Vec<Ghost>,
    drawn: Vec<Drawn>,
    drawn_sections: Vec<SectionId>,
    meta: Vec<MetaPlaced>,
    warnings: Vec<LinkWarning>,
    steps: usize,
}

impl<'s, 't> Linked<'s, 't> {
    /// The scene of the source.
    pub fn scene(&self) -> &'s SceneDoc {
        self.scene
    }

    /// The filtered document.
    pub fn doc(&self) -> &'t Pandoc {
        self.doc
    }

    /// The nodes of the filtered document in preorder.
    pub fn nodes(&self) -> &[TreeNode<'t>] {
        &self.nodes
    }

    /// The format and the place of the node at `ix`. `None` only for an
    /// index outside the document.
    pub fn placed(&self, ix: TreeIx) -> Option<&Placed> {
        self.placed.get(ix.0 as usize)
    }

    /// The inline link of a leaf with a format source.
    pub fn inline(&self, ix: TreeIx) -> Option<&InlineLink> {
        self.inline.get(ix.0 as usize).and_then(Option::as_ref)
    }

    /// The source paragraphs and tables that no tree block holds.
    pub fn ghosts(&self) -> &[Ghost] {
        &self.ghosts
    }

    /// The meta values that are drawn.
    pub fn meta(&self) -> &[MetaPlaced] {
        &self.meta
    }

    /// The floating drawings of the body and of slides in `section`, in
    /// paint order. A header or a footer story owns its drawings.
    pub fn drawings(&self, section: SectionId) -> &[Drawn] {
        let start = self.drawn_sections.partition_point(|s| *s < section);
        let end = self.drawn_sections.partition_point(|s| *s <= section);
        &self.drawn[start..end]
    }

    /// The warnings of the link.
    pub fn warnings(&self) -> &[LinkWarning] {
        &self.warnings
    }

    /// The blocks, ghosts and meta values in draw order.
    pub fn walk(&self) -> Walk<'_, 't> {
        draw::walk(self)
    }
}

/// A warning of the link.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkWarning {
    /// The name, for example `scene-link-budget`.
    pub name: &'static str,
    /// What happened.
    pub detail: Text,
}

/// The format and the place of a tree node.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placed {
    /// Where the format comes from.
    pub format: Format,
    /// Where the node goes.
    pub at: At,
    /// The style of the `custom-style` attribute of a `Div`, when the
    /// source document has a style of that name.
    pub custom_style: Option<StyleId>,
}

/// Where the format of a tree node comes from.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// The node is equal to a source node.
    Unchanged {
        /// The source node that is equal to this node.
        source: NodeIx,
    },
    /// The node is an edited source node.
    Edited {
        /// The source node that this node is an edit of.
        source: NodeIx,
    },
    /// The node has no source.
    New {
        /// The role of the node.
        role: Role,
        /// The style of the source document for the role.
        style: Option<StyleId>,
    },
}

impl Format {
    /// The source node of an unchanged or edited node.
    pub fn source(&self) -> Option<NodeIx> {
        match *self {
            Self::Unchanged { source } | Self::Edited { source } => Some(source),
            Self::New { .. } => None,
        }
    }
}

/// The place of a tree node.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct At {
    /// The first and the last section that hold the node.
    pub sections: SectionSpan,
    /// The story that holds the node, or `Mixed`.
    pub stories: StorySpan,
}

/// The first and the last section of a node.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SectionSpan {
    /// The first section that holds the node.
    pub first: SectionId,
    /// The last section that holds the node.
    pub last: SectionId,
}

impl SectionSpan {
    /// `None` when `last` is before `first`.
    pub fn new(first: SectionId, last: SectionId) -> Option<Self> {
        (first <= last).then_some(Self { first, last })
    }

    pub(crate) fn one(section: SectionId) -> Self {
        Self {
            first: section,
            last: section,
        }
    }
}

/// The story of a node.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StorySpan {
    /// One story.
    One {
        /// The story that holds all paragraphs of the node.
        story: StoryRef,
    },
    /// Paragraphs of more than one story.
    Mixed,
}

/// A story that a node goes into. Table cells and notes follow the tree.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StoryRef {
    /// The main text.
    Body,
    /// The story of a text box.
    TextBox {
        /// The drawing that holds the text box.
        drawing: DrawingId,
    },
}

/// The link of the tokens of a tree leaf to the runs of its source.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct InlineLink {
    spans: Vec<InlineSpan>,
    sections: Vec<SectionChange>,
}

impl InlineLink {
    /// The spans in order. The tree spans cover each tree token one time.
    pub fn spans(&self) -> &[InlineSpan] {
        &self.spans
    }

    /// Each token where the source paragraph changes section.
    pub fn sections(&self) -> &[SectionChange] {
        &self.sections
    }
}

/// A span of an inline link.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InlineSpan {
    /// Tree tokens that matched source tokens.
    Kept {
        /// The tree tokens that match the source tokens in `source`.
        tree: TokenRange,
        /// The source runs that hold the matched source tokens.
        source: RunRange,
        /// The markup of the tree, where it differs from the source.
        restyle: Option<Restyle>,
    },
    /// New tree tokens.
    Typed {
        /// The tree tokens that match no source token.
        tree: TokenRange,
        /// The run format that Word gives typed text at this place.
        format: RunFormatId,
    },
    /// Source run content that the tree does not hold, in an unchanged
    /// stretch.
    SourceOnly {
        /// The source runs that the tree does not hold.
        source: RunRange,
    },
}

/// A range of the tokens of a tree leaf.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TokenRange {
    /// The first token.
    pub start: u32,
    /// The token after the last.
    pub end: u32,
}

/// A range of the runs of a source paragraph.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunRange {
    /// The paragraph.
    pub para: ParaId,
    /// The position of the first byte.
    pub start: RunPos,
    /// The end, after the last byte.
    pub end: RunPos,
}

/// The tree markup of a kept span.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Restyle {
    /// The markup of the tree tokens. Its `style` is an index of the styles
    /// of the tree leaf tokens.
    pub markup: Markup,
    /// The source style of the `custom-style` of the tree markup.
    pub style: Option<StyleId>,
}

/// A token where the source paragraph changes section.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SectionChange {
    /// The tree token.
    pub token: u32,
    /// The section from this token on.
    pub section: SectionId,
}

/// A source paragraph or table that no tree block holds.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ghost {
    /// The paragraph or the table.
    pub content: Content,
    /// Where it is drawn.
    pub at: Gap,
}

/// A place between the children of a tree node.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Gap {
    /// The parent, or `None` for the top level.
    pub parent: Option<TreeIx>,
    /// The slot of the parent.
    pub slot: Slot,
    /// The index in the slot of the child that comes after the gap.
    pub index: u32,
}

impl Gap {
    pub(crate) const TOP: Self = Self {
        parent: None,
        slot: Slot::Top,
        index: 0,
    };

    pub(crate) fn start(parent: u32, slot: Slot) -> Self {
        Self {
            parent: Some(TreeIx(parent)),
            slot,
            index: 0,
        }
    }
}

/// A floating drawing that is drawn.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Drawn {
    /// The floating drawing.
    pub drawing: DrawingId,
    /// The block, the ghost paragraph or the section that the drawing is anchored to.
    pub anchor: AnchorAt,
}

/// The anchor of a drawn drawing.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnchorAt {
    /// A tree block.
    Block {
        /// The block.
        ix: TreeIx,
    },
    /// A ghost paragraph.
    Ghost {
        /// The paragraph.
        para: ParaId,
    },
    /// The section, for a drawing anchored to a page.
    Section,
}

/// A meta value that is drawn.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetaPlaced {
    /// The node of the meta value.
    pub ix: TreeIx,
    /// The path of the meta value.
    pub path: MetaPath,
    /// Where the format comes from.
    pub format: Format,
    /// Where it is drawn.
    pub after: Gap,
}

/// One step of [`Linked::walk`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy)]
pub enum Step<'a, 't> {
    /// A tree block.
    Block {
        /// The node.
        ix: TreeIx,
        /// The block of the filtered document at `ix`.
        block: &'t Block,
        /// Its format and place.
        placed: &'a Placed,
    },
    /// A source paragraph or table that no tree block holds.
    Ghost {
        /// The content of the ghost and its gap.
        ghost: &'a Ghost,
    },
    /// A meta value. The blocks of a `MetaBlocks` value follow it.
    Meta {
        /// The meta value.
        meta: &'a MetaPlaced,
    },
}

/// The steps of [`Linked::walk`].
#[derive(Debug)]
pub struct Walk<'a, 't> {
    steps: std::vec::IntoIter<Step<'a, 't>>,
}

impl<'a, 't> Iterator for Walk<'a, 't> {
    type Item = Step<'a, 't>;

    fn next(&mut self) -> Option<Self::Item> {
        self.steps.next()
    }
}

/// The story class of rule 3.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Class {
    Body,
    TextBox,
    Cell,
    Note,
    Comment,
}

impl Class {
    fn of(kind: StoryKind) -> Self {
        match kind {
            StoryKind::TextBox { .. } => Self::TextBox,
            StoryKind::Cell { .. } => Self::Cell,
            StoryKind::Note { .. } => Self::Note,
            StoryKind::Comment { .. } => Self::Comment,
            _ => Self::Body,
        }
    }
}
