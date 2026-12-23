mod blocks;
mod inlines;
mod nesting;
mod page;
mod standalone;
mod tables;
mod uri;

use crate::CrateResult as Result;
use weavon_ast::align::{NoteBodies, key};
use weavon_ast::slicing::SliceExt as _;
use weavon_ast::{Attr, Block, Inline, Pandoc, Target, Text};
use weavon_core::{Context, Error, WrapOption, WriterOptions};

use page::{Lead, Page, Position};

/// Pandoc ends markup at each link in it, and emphasis at each strong text in
/// it. Then it starts the markup again.
const MAX_REPEATED_BYTES: usize = 16 << 20;

const LABEL_BUCKETS: usize = 4_096;

struct Writer<'a> {
    options: &'a WriterOptions,
    context: &'a mut Context,
    notes: Vec<Note>,
    links: Vec<(Vec<Inline>, Target)>,
    link_labels: LabelBuckets,
    images: Vec<Image>,
    image_labels: LabelBuckets,
    image_number: usize,
    raw_tex: bool,
    table_level: usize,
    repeat_bytes_left: usize,
}

#[derive(Default)]
struct LabelBuckets(Vec<Vec<usize>>);

impl LabelBuckets {
    fn indices(&mut self, label: &[Inline]) -> &mut Vec<usize> {
        self.0.resize(LABEL_BUCKETS, Vec::new());
        let bucket = key(label, NoteBodies::Mark) as usize % LABEL_BUCKETS;
        self.0.at_mut(bucket)
    }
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
    title: Text,
    target: Option<Text>,
}

fn too_deep() -> crate::BoxError {
    crate::BoxError::from(Error::Parse(weavon_core::shared::text_from(
        "The reStructuredText document is nested too deeply.",
    )))
}

fn too_long() -> crate::BoxError {
    crate::app_err("The reStructuredText document exceeds the output limit.").into()
}

fn too_much_repeated() -> crate::BoxError {
    crate::app_err("The reStructuredText document repeats too much markup around links.").into()
}

fn output_limit(context: &Context) -> usize {
    usize::try_from(context.limits.max_output_size).unwrap_or(usize::MAX)
}

impl Writer<'_> {
    fn max_depth(&self) -> usize {
        self.context.limits.max_nesting_depth.min(128)
    }

    fn check_limits(&self, depth: usize) -> Result<()> {
        self.context.check_deadline()?;
        if depth >= self.max_depth() {
            return Err(too_deep());
        }
        Ok(())
    }

    fn width(&self) -> Option<usize> {
        (self.options.wrap_text == WrapOption::WrapAuto)
            .then(|| usize::try_from(self.options.columns).ok())
            .flatten()
    }

    fn document(&mut self, out: &mut Page, blocks: &[Block], compact_headings: bool) -> Result<()> {
        let start = out.position();
        self.sections(out, blocks, 0, compact_headings)?;
        let mut index = 0;
        while let Some(note) = self.notes.get_mut(index) {
            let note = std::mem::take(note);
            index += 1;
            self.table_level = note.table_level;
            if out.wrote_since(start) {
                out.blankline();
            }
            out.parts(&[".. [", &crate::usize_str(index), "]"]);
            let above = out.position();
            out.lead(Lead::Line);
            let nest = out.open_nest(3);
            self.blocks(out, &note.blocks, note.depth)?;
            out.close(nest);
            out.wrote_since(above);
        }
        let mut index = 0;
        while let Some((label, target)) = self.links.get(index).cloned() {
            list_break(out, start, index);
            index += 1;
            self.link_definition(out, &label, &target.url)?;
        }
        for (index, image) in self.images.clone().iter().enumerate() {
            list_break(out, start, index);
            self.image_definition(out, image)?;
        }
        Ok(())
    }
}

/// Ends the item before the item at `index` of a list of definitions.
fn list_break(out: &mut Page, start: Position, index: usize) {
    if index > 0 {
        out.cr();
    } else if out.wrote_since(start) {
        out.blankline();
    }
}

pub(super) fn write(doc: &Pandoc, options: &WriterOptions, context: &mut Context) -> Result<Text> {
    let limit = output_limit(context);
    let mut writer = Writer {
        options,
        context,
        notes: Vec::new(),
        links: Vec::new(),
        link_labels: LabelBuckets::default(),
        images: Vec::new(),
        image_labels: LabelBuckets::default(),
        image_number: 0,
        raw_tex: false,
        table_level: 0,
        repeat_bytes_left: MAX_REPEATED_BYTES.min(limit.saturating_mul(nesting::NEW_INLINE_BYTES)),
    };
    if !nesting::nests_within(&doc.blocks, writer.max_depth()) {
        return Err(too_deep());
    }
    // The notes of the title are the first notes, also without a template.
    let titleblock = writer.titleblock(doc)?;
    if options.template.is_some() {
        return writer.standalone(doc, titleblock).map(Text::from);
    }
    let mut out = Page::new(writer.width(), limit, writer.context.layout_stop());
    writer.document(&mut out, &doc.blocks, false)?;
    let text = out.finish();
    writer.context.check_deadline()?;
    (text.map(weavon_core::shared::text_owned)).ok_or_else(too_long)
}
