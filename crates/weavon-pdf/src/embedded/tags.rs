//! The structure tree of the pages.
//!
//! The layout opens a structure element for each block, for example `P` for a
//! paragraph. Each piece of page content goes into a marked-content sequence.
//! [`DrawOp::BeginTagged`] opens a sequence of document content, and
//! [`DrawOp::BeginArtifact`] opens a sequence of decoration such as rules,
//! fills and page numbers. The sequences never nest, so each sequence has
//! exactly one [`DrawOp::End`], also across page breaks.

use weavon_font::Direction;

use super::display::{Artifact, DisplayList, DrawOp, Saved};

/// A child of a structure element.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kid {
    /// A structure element, by its index in [`StructTree::elems`].
    Elem(usize),
    /// A marked-content sequence on a page.
    Mcid {
        /// The page index.
        page: usize,
        /// The identifier of the sequence on its page.
        mcid: usize,
    },
    /// A link annotation, by its index in the annotation list.
    Annot(usize),
}

/// What a table header cell heads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HeaderScope {
    /// The cells of its column.
    Column,
    /// The cells of its row.
    Row,
}

/// The attributes of a structure element.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Attributes {
    /// The inline direction of the text.
    Direction(Direction),
    /// The place of a figure or a formula.
    Placement {
        /// `true` on its own line, and `false` inside a line of text.
        block: bool,
        /// The left, bottom, right and top edges in points.
        bbox: [f64; 4],
    },
    /// The place of a table cell.
    Cell {
        /// `None` for a data cell.
        scope: Option<HeaderScope>,
        /// The number of columns that the cell spans.
        columns: usize,
        /// The number of rows that the cell spans.
        rows: usize,
    },
}

/// One structure element.
#[derive(Debug)]
pub(super) struct Elem {
    /// The structure type, for example `P` or `TD`.
    pub(super) tag: &'static str,
    /// The index of the parent in [`StructTree::elems`].
    pub(super) parent: usize,
    /// The children in reading order.
    pub(super) kids: Vec<Kid>,
    /// The alternate text of a figure or a formula.
    pub(super) alt: Option<String>,
    /// The attributes that are not the default.
    pub(super) attributes: Option<Attributes>,
}

/// The kind of the open marked-content sequence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Open {
    Tagged(usize),
    Artifact,
}

/// What a piece of content belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mark {
    /// The innermost open element.
    Content,
    /// A given element, for example a list label or a link.
    Elem(usize),
    /// Decoration that is not document content.
    Artifact,
}

/// The structure tree while the layout runs.
#[derive(Debug)]
pub(super) struct Tagger {
    elems: Vec<Elem>,
    stack: Vec<usize>,
    open: Option<Open>,
    /// While above zero, all content is artifact content, for example a
    /// table header that repeats on a new page.
    artifact_depth: usize,
    /// For each page, the element of each marked-content identifier.
    parents: Vec<Vec<usize>>,
    /// The inline offset of the content, for a second column. Each
    /// marked-content sequence applies it inside itself, so
    /// the graphics state stays balanced within the sequence.
    offset: f64,
    /// `true` while the open sequence has the offset applied.
    shifted: bool,
}

/// The index of the document element.
pub(super) const DOCUMENT: usize = 0;

impl Default for Tagger {
    fn default() -> Self {
        Tagger {
            elems: vec![Elem {
                tag: "Document",
                parent: DOCUMENT,
                kids: Vec::new(),
                alt: None,
                attributes: None,
            }],
            stack: vec![DOCUMENT],
            open: None,
            artifact_depth: 0,
            parents: Vec::new(),
            offset: 0.0,
            shifted: false,
        }
    }
}

impl Tagger {
    /// Returns the innermost open element.
    pub(super) fn top(&self) -> usize {
        self.stack.last().copied().unwrap_or(DOCUMENT)
    }

    /// Makes a child element of `parent` and returns its identifier. The
    /// element does not open.
    pub(super) fn create(&mut self, tag: &'static str, parent: usize) -> usize {
        let id = self.elems.len();
        self.elems.push(Elem {
            tag,
            parent,
            kids: Vec::new(),
            alt: None,
            attributes: None,
        });
        if let Some(p) = self.elems.get_mut(parent) {
            p.kids.push(Kid::Elem(id));
        }
        id
    }

    /// Makes a child element of the innermost open element and opens it.
    pub(super) fn begin(&mut self, tag: &'static str) -> usize {
        let id = self.create(tag, self.top());
        self.stack.push(id);
        id
    }

    /// Returns the element that takes a `/Note` for a call in the innermost
    /// open element. The note follows that element in its parent, and a
    /// table, a list or a link passes the note up to its own parent.
    pub(super) fn note_parent(&self) -> usize {
        let mut id = self
            .elems
            .get(self.top())
            .map_or(DOCUMENT, |elem| elem.parent);
        while let Some(elem) = self.elems.get(id)
            && id != DOCUMENT
            && weavon_ast::is_name!(
                elem.tag,
                "Table" | "THead" | "TBody" | "TFoot" | "TR" | "L" | "LI" | "Link" | "TOC" | "TOCI"
            )
        {
            id = elem.parent;
        }
        id
    }

    /// Opens an element again, for example a table cell after a page break.
    pub(super) fn push(&mut self, id: usize) {
        self.stack.push(id);
    }

    /// Closes the innermost element. The document element stays open.
    pub(super) fn end(&mut self) {
        if self.stack.len() > 1 {
            self.stack.pop();
        }
    }

    pub(super) fn set_alt(&mut self, id: usize, alt: &str) {
        if let Some(elem) = self.elems.get_mut(id) {
            elem.alt = Some(alt.to_owned());
        }
    }

    pub(super) fn set_attributes(&mut self, id: usize, attributes: Attributes) {
        if let Some(elem) = self.elems.get_mut(id) {
            elem.attributes = Some(attributes);
        }
    }

    /// Records the inline direction of an element that has no attributes.
    pub(super) fn set_direction(&mut self, id: usize, direction: Direction) {
        if let Some(elem) = self.elems.get_mut(id) {
            elem.attributes
                .get_or_insert(Attributes::Direction(direction));
        }
    }

    /// Makes the content that follows artifact content until the matching
    /// [`Tagger::end_artifact`].
    pub(super) fn begin_artifact(&mut self) {
        self.artifact_depth += 1;
    }

    /// Returns `true` while all content is artifact content.
    pub(super) fn is_artifact(&self) -> bool {
        self.artifact_depth > 0
    }

    pub(super) fn end_artifact(&mut self) {
        self.artifact_depth = self.artifact_depth.saturating_sub(1);
    }

    pub(super) fn mark(&mut self, out: &mut DisplayList, page: usize, mark: Mark) {
        let want = match mark {
            _ if self.artifact_depth > 0 => Open::Artifact,
            Mark::Artifact => Open::Artifact,
            Mark::Content => Open::Tagged(self.top()),
            Mark::Elem(id) => Open::Tagged(id),
        };
        if self.open == Some(want) {
            return;
        }
        self.close(out);
        match want {
            Open::Artifact => out.push(DrawOp::BeginArtifact(Artifact::Layout)),
            Open::Tagged(id) => {
                if self.parents.len() <= page {
                    self.parents.resize_with(page + 1, Vec::new);
                }
                if let (Some(p), Some(elem)) = (self.parents.get_mut(page), self.elems.get_mut(id))
                {
                    let mcid = p.len();
                    p.push(id);
                    elem.kids.push(Kid::Mcid { page, mcid });
                    let tag = elem.tag;
                    out.push(DrawOp::BeginTagged { tag, mcid });
                }
            }
        }
        if self.offset != 0.0 {
            out.push(DrawOp::Save(Saved::Shift(self.offset)));
            self.shifted = true;
        }
        self.open = Some(want);
    }

    /// Closes the open marked-content sequence, for example at the end of
    /// a page.
    pub(super) fn close(&mut self, out: &mut DisplayList) {
        if self.open.take().is_some() {
            if self.shifted {
                out.push(DrawOp::Restore);
                self.shifted = false;
            }
            out.push(DrawOp::End);
        }
    }

    pub(super) fn set_offset(&mut self, out: &mut DisplayList, offset: f64) {
        self.close(out);
        self.offset = offset;
    }

    /// Changes the structure type of an element, for example a `/Link`
    /// element whose target is not in the document.
    pub(super) fn retag(&mut self, id: usize, tag: &'static str) {
        if let Some(elem) = self.elems.get_mut(id) {
            elem.tag = tag;
        }
    }

    /// Adds a link annotation to an element.
    pub(super) fn add_annot(&mut self, id: usize, annot: usize) {
        if let Some(elem) = self.elems.get_mut(id) {
            elem.kids.push(Kid::Annot(annot));
        }
    }

    /// Returns the finished tree.
    pub(super) fn finish(self, pages: usize) -> StructTree {
        let mut parents = self.parents;
        parents.resize_with(pages, Vec::new);
        StructTree {
            elems: self.elems,
            parents,
        }
    }
}

/// The finished structure tree.
#[derive(Debug)]
pub(super) struct StructTree {
    /// The elements. A child comes after its parent, and [`DOCUMENT`] is the
    /// first element. An element can have no content.
    pub(super) elems: Vec<Elem>,
    /// For each page, the element of each marked-content identifier.
    pub(super) parents: Vec<Vec<usize>>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::embedded::display::TEST_CANVAS;

    #[test]
    fn balances_marked_content_and_keeps_its_identifiers() {
        let mut tagger = Tagger::default();
        let mut out = DisplayList::new(TEST_CANVAS);
        let para = tagger.begin("P");
        tagger.mark(&mut out, 0, Mark::Content);
        tagger.mark(&mut out, 0, Mark::Content);
        tagger.mark(&mut out, 0, Mark::Artifact);
        tagger.mark(&mut out, 0, Mark::Elem(para));
        tagger.end();
        tagger.close(&mut out);
        assert!(matches!(
            out.ops(),
            [
                DrawOp::BeginTagged { tag: "P", mcid: 0 },
                DrawOp::End,
                DrawOp::BeginArtifact(Artifact::Layout),
                DrawOp::End,
                DrawOp::BeginTagged { tag: "P", mcid: 1 },
                DrawOp::End,
            ]
        ));
        let tree = tagger.finish(2);
        assert_eq!(tree.parents, [vec![para, para], vec![]]);
        assert_eq!(
            tree.elems[para].kids,
            [
                Kid::Mcid { page: 0, mcid: 0 },
                Kid::Mcid { page: 0, mcid: 1 }
            ]
        );
    }

    #[test]
    fn a_note_follows_its_block_outside_table_and_list_structure() {
        let mut tagger = Tagger::default();
        let div = tagger.begin("Div");
        tagger.begin("P");
        assert_eq!(tagger.note_parent(), div);
        tagger.end();
        tagger.begin("Table");
        let row = tagger.create("TR", tagger.top());
        tagger.push(row);
        tagger.begin("TD");
        assert_eq!(tagger.note_parent(), div);
        tagger.end();
        tagger.end();
        tagger.end();
        tagger.begin("L");
        tagger.begin("LI");
        let body = tagger.begin("LBody");
        tagger.begin("P");
        assert_eq!(tagger.note_parent(), body);
    }

    #[test]
    fn a_direction_does_not_replace_other_attributes() {
        let mut tagger = Tagger::default();
        let cell = tagger.begin("TD");
        tagger.set_direction(cell, Direction::Rtl);
        tagger.set_direction(cell, Direction::Ltr);
        let span = Attributes::Cell {
            scope: None,
            columns: 2,
            rows: 1,
        };
        assert_eq!(
            tagger.elems[cell].attributes,
            Some(Attributes::Direction(Direction::Rtl))
        );
        tagger.set_attributes(cell, span);
        tagger.set_direction(cell, Direction::Rtl);
        assert_eq!(tagger.elems[cell].attributes, Some(span));
    }
}
