use super::*;

impl Renderer<'_> {
    /// Writes a div as a Typst block. Like Pandoc, a div that starts with a
    /// heading without an identifier is a section: its blocks are written
    /// without a block, and the heading takes the identifier of the div.
    pub(super) fn div(
        &mut self,
        out: &mut Page,
        attr: &Attr,
        blocks: &[Block],
        depth: usize,
    ) -> Result<()> {
        if attr.id == "refs"
            && (attr.has_class("hanging-indent") || attr.get("entry-spacing").is_some())
        {
            self.csl = attr.clone();
        }
        if is_section(blocks) {
            self.section(out, blocks, Some(&attr.id), depth)?;
            if !ends_inline(blocks) {
                out.blankline();
            }
            return Ok(());
        }
        let (params, settings) = properties(attr, attr.get("lang"), self.native);
        if params.is_empty() {
            out.text("#block[\n");
        } else {
            out.parts(&["#block(", &params.join(", "), ")[\n"]);
        }
        if !settings.is_empty() {
            out.parts(&[&settings, "\n"]);
        }
        let start = out.position();
        self.blocks(out, blocks, depth)?;
        if out.wrote_since(start) && !ends_inline(blocks) {
            out.text("\n\n");
        } else if !blocks.is_empty() {
            out.text("\n");
        }
        out.ascii("]");
        let label = block_label(attr);
        if !label.is_empty() {
            out.parts(&[" ", &label]);
        }
        Ok(())
    }
}

/// True when no blank line follows the last block.
fn ends_inline(blocks: &[Block]) -> bool {
    matches!(
        blocks.last(),
        Some(Block::Plain(_) | Block::Header(..) | Block::RawBlock(..) | Block::Div(..))
    )
}

/// True for the blocks of a div that Pandoc writes as a section.
pub(super) fn is_section(blocks: &[Block]) -> bool {
    matches!(blocks, [Block::Header(header), ..] if header.1.id.is_empty())
}
