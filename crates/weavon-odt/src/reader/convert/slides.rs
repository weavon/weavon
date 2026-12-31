use crate::CrateResult as Result;
use weavon_archive::gather::{Gather as _, Put as _, one};
use weavon_archive::xml::XmlElement;
use weavon_ast::{Attr, Block, Inline};
use weavon_core::shared::{blocks_to_inlines, text_from, words_to_inlines};

use super::Converter;
use super::inlines::is_effectively_empty;
use super::sheets::use_first_row_as_header;
use crate::ns::{DRAW, PRESENTATION, TABLE, is_el};

impl Converter<'_, '_> {
    #[inline(never)]
    pub(super) fn convert_presentation(&mut self, presentation: &XmlElement) -> Result<Vec<Block>> {
        let pages: Vec<&XmlElement> = presentation.children_ns(DRAW, "page").gather();
        for (index, page) in pages.iter().enumerate() {
            if let Some(name) = page.attr(DRAW, "name") {
                self.bookmark_ids
                    .entry(name.to_owned())
                    .or_insert_with(|| slide_id(index));
            }
        }
        let mut blocks = Vec::new();
        for (index, page) in pages.into_iter().enumerate() {
            self.context.check_deadline()?;
            self.convert_slide(index, page, &mut blocks)?;
        }
        Ok(blocks)
    }

    #[inline(never)]
    fn convert_slide(
        &mut self,
        index: usize,
        page: &XmlElement,
        out: &mut Vec<Block>,
    ) -> Result<()> {
        let title_box = page
            .children_ns(DRAW, "frame")
            .find(|frame| frame.attr(PRESENTATION, "class") == Some("title"));
        let mut title = Vec::new();
        if let Some(text_box) = title_box.and_then(|frame| frame.child(DRAW, "text-box")) {
            let blocks = self.convert_blocks(text_box, 1)?;
            title = blocks_to_inlines(&blocks, self.max_depth).unwrap_or_default();
            for inline in &mut title {
                if matches!(inline, Inline::LineBreak) {
                    *inline = Inline::Space;
                }
            }
        }
        if is_effectively_empty(&title) {
            title = words_to_inlines(&weavon_data::prefix_u64("Slide ", index as u64 + 1));
        }
        let hidden = page
            .attr(DRAW, "style-name")
            .is_some_and(|name| self.styles.is_hidden_page(name));
        let classes = hidden.then(|| text_from("hidden")).into_iter().gather();
        out.push(Block::header(
            2,
            Attr::new(slide_id(index), classes, vec![]),
            title,
        ));
        let shapes = page
            .elements()
            .filter(|shape| title_box.is_none_or(|title_box| !std::ptr::eq(*shape, title_box)));
        for shape in shapes {
            self.convert_shape(shape, 1, out)?;
        }

        let mut notes = Vec::new();
        for frame in page
            .children_ns(PRESENTATION, "notes")
            .flat_map(XmlElement::elements)
            .filter(|frame| frame.attr(PRESENTATION, "class") == Some("notes"))
        {
            self.convert_shape(frame, 1, &mut notes)?;
        }
        if !notes.is_empty() {
            out.put(Block::div(
                Attr::new("", one(text_from("notes")), vec![]),
                notes,
            ));
        }
        Ok(())
    }

    pub(super) fn convert_shape(
        &mut self,
        shape: &XmlElement,
        depth: usize,
        out: &mut Vec<Block>,
    ) -> Result<()> {
        self.check_depth(depth)?;
        let is_page_field = matches!(
            shape.attr(PRESENTATION, "class"),
            Some("header" | "footer" | "date-time" | "page-number")
        );
        if shape.name.ns.as_deref() != Some(DRAW)
            || is_page_field
            || shape.attr(PRESENTATION, "placeholder") == Some("true")
        {
            return Ok(());
        }
        if is_el(shape, DRAW, "g") {
            for child in shape.elements() {
                self.convert_shape(child, depth + 1, out)?;
            }
            return Ok(());
        }
        let is_frame = is_el(shape, DRAW, "frame");
        if let Some(table) = shape.child(TABLE, "table").filter(|_| is_frame) {
            let mut table = self.convert_table(table, depth + 1)?;
            use_first_row_as_header(&mut table);
            out.push(Block::Table(Box::new(table)));
            return Ok(());
        }
        let text = if is_frame {
            shape.child(DRAW, "text-box")
        } else {
            (!is_el(shape, DRAW, "a")).then_some(shape)
        };
        let blocks = if let Some(text) = text {
            self.convert_blocks(text, depth + 1)?
        } else {
            let mut inlines = Vec::new();
            self.convert_inline_element(shape, depth + 1, &mut inlines)?;
            vec![Block::Para(inlines)]
        };
        out.put_all(
            blocks
                .into_iter()
                .filter(|block| !matches!(block, Block::Para(text) if is_effectively_empty(text))),
        );
        Ok(())
    }
}

fn slide_id(index: usize) -> String {
    weavon_data::prefix_u64("slide-", index as u64 + 1)
}
