mod blocks;
mod inlines;
mod nesting;
mod standalone;
mod tables;
mod uri;

use crate::CrateResult as Result;
use weavon_ast::{Attr, Block, Inline, Pandoc, Target, Text};
use weavon_core::{Context, Error, WrapOption, WriterOptions};
use weavon_layout::{Parts, Stream, literal, nest, vcat, vsep};

struct Writer<'a> {
    options: &'a WriterOptions,
    context: &'a mut Context,
    notes: Vec<Note>,
    links: Vec<(Vec<Inline>, Target)>,
    images: Vec<Image>,
    image_number: usize,
    raw_tex: bool,
    table_level: usize,
}

#[derive(Default)]
struct Note {
    blocks: Vec<Block>,
    depth: usize,
    table_level: usize,
}

#[derive(Clone, PartialEq)]
struct Image {
    label: Vec<Inline>,
    attr: Attr,
    url: Text,
    target: Option<Text>,
}

fn too_deep() -> crate::BoxError {
    crate::BoxError::from(Error::Parse(weavon_core::shared::text_from(
        "The reStructuredText document is nested too deeply.",
    )))
}

impl Writer<'_> {
    fn check_depth(&self, depth: usize) -> Result<()> {
        if depth >= self.context.limits.max_nesting_depth.min(128) {
            return Err(too_deep());
        }
        Ok(())
    }

    fn width(&self) -> Option<usize> {
        (self.options.wrap_text == WrapOption::WrapAuto)
            .then(|| usize::try_from(self.options.columns).ok())
            .flatten()
    }

    fn document(
        &mut self,
        blocks: &[Block],
        compact_headings: bool,
        out: &mut dyn Parts,
    ) -> Result<()> {
        self.blocks_into(blocks, 0, compact_headings, out)?;
        let mut notes = Vec::new();
        while let Some(note) = self.notes.get_mut(notes.len()) {
            let note = std::mem::take(note);
            self.table_level = note.table_level;
            let body = self.blocks(&note.blocks, note.depth)?;
            let number = crate::usize_str(notes.len() + 1);
            let label = literal(crate::concat_slices(&[".. [", &number, "]"]));
            notes.push(label.above(nest(3, body)));
        }
        out.push_below_blank(vsep(notes));
        let mut links = Vec::new();
        while let Some((label, target)) = self.links.get(links.len()).cloned() {
            links.push(self.link_definition(&label, &target.url)?);
        }
        out.push_below_blank(vcat(links));
        let mut images = Vec::new();
        for image in self.images.clone() {
            images.push(self.image_definition(&image)?);
        }
        out.push_below_blank(vcat(images));
        Ok(())
    }
}

pub(super) fn write(doc: &Pandoc, options: &WriterOptions, context: &mut Context) -> Result<Text> {
    let mut writer = Writer {
        options,
        context,
        notes: Vec::new(),
        links: Vec::new(),
        images: Vec::new(),
        image_number: 0,
        raw_tex: false,
        table_level: 0,
    };
    // The notes of the title are the first notes, also without a template.
    let titleblock = writer.titleblock(doc)?;
    if options.template.is_some() {
        return writer.standalone(doc, titleblock).map(Text::from);
    }
    let mut out = Stream::new(writer.width());
    writer.document(&doc.blocks, false, &mut out)?;
    Ok(weavon_core::shared::text_owned(out.finish()))
}
