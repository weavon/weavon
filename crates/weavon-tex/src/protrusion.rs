//! The characters that a line pushes into the margins, as the manual of pdfTeX
//! describes them for `\pdfprotrudechars`.

use crate::engine::{Engine, Run};
use crate::error::Problem;
use crate::fonts::{FontDimen, font_code};
use crate::node::{BoxKind, GlueKind, Glyph, KernKind, Margin, Node, Nodes};
use crate::primitives::{Expand, FontTable, GlueParam};
use crate::scaled::{Glue, Scaled, write_scaled};

#[derive(Debug, Clone, Copy)]
enum Edge {
    Glyph(Glyph),
    Other,
    Nothing,
}

impl Edge {
    fn of(node: &Node) -> Edge {
        match node {
            Node::Char(glyph) => Edge::Glyph(*glyph),
            Node::Ligature(ligature) => Edge::Glyph(ligature.glyph),
            node if has_no_size(node) => Edge::Nothing,
            _ => Edge::Other,
        }
    }
}

fn has_no_size(node: &Node) -> bool {
    match node {
        Node::Insert(_)
        | Node::Mark(_)
        | Node::Adjust(_)
        | Node::Penalty(_)
        | Node::Kern(_, KernKind::Font) => true,
        Node::Discretionary(parts) => {
            parts.pre.is_empty() && parts.post.is_empty() && parts.replace == 0
        }
        Node::Whatsit(whatsit) => whatsit.size().is_none(),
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
                Node::Box(boxed) if boxed.kind == BoxKind::Horizontal && !boxed.list.is_empty() => {
                    self.edge(boxed.list.nodes().iter(), margin)?.1
                }
                node => Edge::of(node),
            };
            if !matches!(found, Edge::Nothing) {
                return Ok((read, found));
            }
            read += 1;
        }
        Ok((read, Edge::Nothing))
    }

    pub(crate) fn protrusion<'n>(
        &mut self,
        nodes: impl DoubleEndedIterator<Item = &'n Node>,
        margin: Margin,
    ) -> Run<(usize, Scaled)> {
        let (read, edge) = self.edge(nodes, margin)?;
        Ok((read, self.edge_protrusion(edge, margin)))
    }

    /// The protrusion of a line that starts or ends with a part of a
    /// discretionary. pdfTeX reads only `node`, the node at the edge of this
    /// part. For the left margin of a finished line it reads all nodes.
    pub(crate) fn protrusion_of_part(&self, node: &Node, margin: Margin) -> Scaled {
        self.edge_protrusion(Edge::of(node), margin)
    }

    fn edge_protrusion(&self, edge: Edge, margin: Margin) -> Scaled {
        let Edge::Glyph(glyph) = edge else {
            return Scaled::ZERO;
        };
        let table = match margin {
            Margin::Left => FontTable::LeftProtrusion,
            Margin::Right => FontTable::RightProtrusion,
        };
        let index = font_code(glyph.font.into(), glyph.code.into());
        let quad = self.font(glyph.font).text_dimen(FontDimen::Quad);
        quad.thousandths(self.vars.scalar(table.into(), index))
    }

    pub(crate) fn add_margin_kerns(
        &mut self,
        line: &mut Nodes,
        start: usize,
        end: usize,
        part: Option<&Node>,
    ) -> Run<()> {
        for (margin, index) in [(Margin::Right, end), (Margin::Left, start)] {
            let size = match part {
                Some(last) if margin == Margin::Right => self.protrusion_of_part(last, margin),
                _ => self.protrusion(line[start..end].iter(), margin)?.1,
            };
            if size != Scaled::ZERO {
                line.insert(index, Node::Kern(-size, KernKind::Margin(margin)))?;
            }
        }
        Ok(())
    }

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
