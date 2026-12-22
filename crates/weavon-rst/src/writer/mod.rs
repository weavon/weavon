mod blocks;
mod inlines;
mod nesting;
mod standalone;
mod tables;
mod uri;

use crate::CrateResult as Result;
use weavon_ast::align::{NoteBodies, key};
use weavon_ast::slicing::SliceExt as _;
use weavon_ast::{Attr, Block, Inline, Pandoc, Target, Text};
use weavon_core::{Context, Error, WrapOption, WriterOptions};
use weavon_layout::{Parts, Stream, literal, nest, vcat, vsep};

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

fn app_error(message: &'static str) -> crate::BoxError {
    crate::BoxError::from(Error::App(weavon_core::shared::text_from(message)))
}

fn too_long() -> crate::BoxError {
    app_error("The reStructuredText document exceeds the output limit.")
}

fn too_much_repeated() -> crate::BoxError {
    app_error("The reStructuredText document repeats too much markup around links.")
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
    let mut out = Stream::limited(writer.width(), limit).with_stop(writer.context.layout_stop());
    writer.document(&doc.blocks, false, &mut out)?;
    let text = out.finish_limited();
    writer.context.check_deadline()?;
    (text.map(weavon_core::shared::text_owned)).ok_or_else(too_long)
}
