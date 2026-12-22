//! The characters that a line pushes into the margins, as the manual of pdfTeX
//! describes them for `\pdfprotrudechars`.

use crate::engine::{Engine, Run};
use crate::error::Problem;
use crate::fonts::{FontDimen, font_code};
use crate::node::{BoxKind, GlueKind, Glyph, KernKind, Margin, Node, Nodes};
use crate::primitives::{Expand, FontTable, GlueParam};
use crate::scaled::{Glue, Scaled, write_scaled};

/// What a walk from an edge of a line finds first.
#[derive(Debug, Clone, Copy)]
enum Edge {
    Glyph(Glyph),
    /// A node with a size.
    Other,
    /// Only nodes with no size.
    Nothing,
}

fn has_no_size(node: &Node) -> bool {
    match node {
        Node::Insert(_)
        | Node::Mark(_)
        | Node::Adjust(_)
        | Node::Penalty(_)
        | Node::Whatsit(_)
        | Node::Kern(_, KernKind::Font) => true,
        Node::Discretionary(parts) => {
            parts.pre.is_empty() && parts.post.is_empty() && parts.replace == 0
        }
        Node::Math(_, width) | Node::Kern(width, _) => *width == Scaled::ZERO,
        Node::Glue(glue, _) => *glue == Glue::default(),
        Node::Leaders(leaders) => leaders.glue == Glue::default(),
        Node::Box(boxed) => {
            boxed.kind == BoxKind::Horizontal
                && boxed.list.is_empty()
                && [boxed.width, boxed.height, boxed.depth] == [Scaled::ZERO; 3]
        }
        _ => false,
    }
}

impl Engine<'_> {
    /// Finds the first character of a list, also in the boxes at its start.
    /// For the right margin, the walk is from the end.
    fn edge<'n>(
        &mut self,
        nodes: impl DoubleEndedIterator<Item = &'n Node>,
        margin: Margin,
    ) -> Run<(usize, Edge)> {
        let mut nodes = nodes;
        let mut read = 0;
        let mut next = || match margin {
            Margin::Left => nodes.next(),
            Margin::Right => nodes.next_back(),
        };
        while let Some(node) = next() {
            self.charge(1)?;
            let found = match node {
                Node::Char(glyph) => Edge::Glyph(*glyph),
                Node::Ligature(ligature) => Edge::Glyph(ligature.glyph),
                Node::Box(boxed) if boxed.kind == BoxKind::Horizontal && !boxed.list.is_empty() => {
                    self.edge(boxed.list.nodes().iter(), margin)?.1
                }
                node if has_no_size(node) => Edge::Nothing,
                _ => Edge::Other,
            };
            if !matches!(found, Edge::Nothing) {
                return Ok((read, found));
            }
            read += 1;
        }
        Ok((read, Edge::Nothing))
    }

    /// Returns how far the first character at the edge of a list goes into the
    /// margin, and the number of nodes before that character.
    pub(crate) fn protrusion<'n>(
        &mut self,
        nodes: impl DoubleEndedIterator<Item = &'n Node>,
        margin: Margin,
    ) -> Run<(usize, Scaled)> {
        let (read, edge) = self.edge(nodes, margin)?;
        let Edge::Glyph(glyph) = edge else {
            return Ok((read, Scaled::ZERO));
        };
        let table = match margin {
            Margin::Left => FontTable::LeftProtrusion,
            Margin::Right => FontTable::RightProtrusion,
        };
        let index = font_code(glyph.font.into(), glyph.code.into());
        let quad = self.font(glyph.font).text_dimen(FontDimen::Quad);
        let size = quad.thousandths(self.vars.scalar(table.into(), index));
        Ok((read, size))
    }

    /// Adds the kerns that move the two edges of a line into the margins. The
    /// text of the line has the indexes from `start` to `end`.
    pub(crate) fn add_margin_kerns(
        &mut self,
        line: &mut Nodes,
        start: usize,
        end: usize,
    ) -> Run<()> {
        for (margin, index) in [(Margin::Right, end), (Margin::Left, start)] {
            let (_, size) = self.protrusion(line[start..end].iter(), margin)?;
            if size != Scaled::ZERO {
                line.insert(index, Node::Kern(-size, KernKind::Margin(margin)))?;
            }
        }
        Ok(())
    }

    /// Removes the kerns of the margins from the list of a line.
    pub(crate) fn remove_margin_kerns(&mut self, nodes: &mut Nodes) -> Run<()> {
        let is_margin = |node: &Node| matches!(node, Node::Kern(_, KernKind::Margin(_)));
        if !nodes.iter().any(is_margin) {
            return Ok(());
        }
        self.charge(nodes.len())?;
        let mut rest = self.nodes();
        rest.extend(nodes.drain(..).filter(|node| !is_margin(node)))?;
        *nodes = rest;
        Ok(())
    }

    /// Runs `\leftmarginkern` and `\rightmarginkern`.
    pub(crate) fn write_margin_kern(&mut self, code: Expand, register: u32) -> Run<()> {
        let (margin, side) = match code {
            Expand::LeftMarginKern => (Margin::Left, GlueParam::LeftSkip),
            _ => (Margin::Right, GlueParam::RightSkip),
        };
        let boxed = self
            .vars
            .boxed(register)
            .filter(|boxed| boxed.kind == BoxKind::Horizontal && !boxed.list.is_empty());
        let Some(boxed) = boxed.cloned() else {
            self.report(Problem::IncompatibleList, "")?;
            return self.push_string("0pt");
        };
        let mut nodes = boxed.list.nodes().iter();
        let mut size = "0pt".to_owned();
        while let Some(node) = match margin {
            Margin::Left => nodes.next(),
            Margin::Right => nodes.next_back(),
        } {
            self.charge(1)?;
            match node {
                Node::Kern(kern, KernKind::Margin(found)) if *found == margin => {
                    size.clear();
                    write_scaled(&mut size, kern.0, "pt");
                }
                Node::Glue(_, GlueKind::Param(param)) if *param == side => continue,
                node if has_no_size(node) => continue,
                _ => {}
            }
            break;
        }
        self.push_string(&size)
    }
}
