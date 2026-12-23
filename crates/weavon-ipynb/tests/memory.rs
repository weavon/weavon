//! The memory that the writer uses before it reports the output limit.

use std::num::NonZeroUsize;
use weavon_alloc::CountingAllocator;
use weavon_ast::{Attr, Block, Format, Inline, MetaValue, Pandoc, Target, Text};
use weavon_core::{Context, MediaItem, Writer, WriterOptions};

#[global_allocator]
static HEAP: CountingAllocator = CountingAllocator::new();

const COUNT: usize = 200;
const SIZE: usize = 100_000;
const OUTPUT_LIMIT: u64 = 65_536;
const EXTRA_HEAP: usize = 2 << 20;

fn limit(bytes: usize) {
    HEAP.limit(NonZeroUsize::new(bytes).unwrap_or(NonZeroUsize::MAX));
}

fn div(classes: &[&str], attributes: Vec<(Text, Text)>, blocks: Vec<Block>) -> Block {
    let classes = classes.iter().map(|&class| class.into()).collect();
    Block::div(Attr::new("", classes, attributes), blocks)
}

fn code(classes: &[&str], text: &str) -> Block {
    let classes = classes.iter().map(|&class| class.into()).collect();
    Block::code_block(Attr::new("", classes, vec![]), text.into())
}

fn code_cell(outputs: Vec<Block>) -> Block {
    let mut blocks = vec![code(&[], "")];
    blocks.extend(outputs);
    div(&["cell", "code"], vec![], blocks)
}

fn metadata(value: &MetaValue) -> Pandoc {
    let fields = (0..COUNT).map(|index| (index.to_string().into(), value.clone()));
    let mut document = Pandoc::default();
    let fields = MetaValue::MetaMap(fields.collect());
    document.meta.insert("jupyter", fields);
    document
}

fn documents() -> Vec<(&'static str, Pandoc)> {
    let text = "a".repeat(SIZE);
    let json = format!("[\"{text}\"]");
    let word = || vec![Inline::Str(text.as_str().into())];
    let attributes = |value: &str| {
        (0..COUNT)
            .map(|index| (index.to_string().into(), value.into()))
            .collect()
    };
    let output = |classes: &[&str], inner: Block| div(classes, vec![], vec![inner]);
    let shown = ["output", "display_data"];
    let raw = Block::raw_block(Format("html".into()), text.as_str().into());
    let images = (0..COUNT).map(|index| {
        let target = Target::new(format!("{index}.png"), "");
        Inline::image(Attr::default(), vec![], target)
    });
    let cells = [
        (
            "code cells",
            vec![div(&["cell", "code"], vec![], vec![code(&[], &text)]); COUNT],
        ),
        (
            "raw cells",
            vec![div(&["cell", "raw"], vec![], vec![raw.clone()]); COUNT],
        ),
        (
            "markdown cells",
            vec![div(&["cell", "markdown"], vec![], vec![Block::Para(word())]); COUNT],
        ),
        (
            "text attributes",
            vec![div(&["cell", "code"], attributes(&text), vec![])],
        ),
        (
            "JSON attributes",
            vec![div(&["cell", "code"], attributes(&json), vec![])],
        ),
        (
            "stream outputs",
            vec![code_cell(vec![
                output(
                    &["output", "stream", "stdout"],
                    code(&[], &text)
                );
                COUNT
            ])],
        ),
        (
            "text outputs",
            vec![code_cell(vec![output(&shown, code(&[], &text)); COUNT])],
        ),
        (
            "raw outputs",
            vec![code_cell(vec![output(&shown, raw); COUNT])],
        ),
        (
            "JSON outputs",
            vec![code_cell(vec![
                output(&shown, code(&["json"], &json));
                COUNT
            ])],
        ),
        (
            "JSON data of one output",
            vec![code_cell(vec![div(
                &shown,
                vec![],
                vec![code(&["json"], &json); COUNT],
            )])],
        ),
        ("attachments", vec![Block::Para(images.collect())]),
    ];
    let blocks = |blocks| Pandoc {
        blocks,
        ..Pandoc::default()
    };
    let mut documents: Vec<_> = cells
        .into_iter()
        .map(|(name, cells)| (name, blocks(cells)))
        .collect();
    let string = MetaValue::MetaString(text.as_str().into());
    documents.push(("metadata strings", metadata(&string)));
    documents.push((
        "metadata lists",
        metadata(&MetaValue::MetaList(vec![string])),
    ));
    documents.push(("metadata text", metadata(&MetaValue::MetaInlines(word()))));
    documents
}

#[test]
fn a_writer_reports_the_output_limit_before_it_keeps_the_document_twice() {
    let Some(Writer::Text(writer)) = weavon_ipynb::writer("ipynb") else {
        unreachable!("no notebook writer");
    };
    limit(usize::MAX);
    let options = WriterOptions::default();
    for (name, document) in documents() {
        let mut context = Context::pure();
        context.limits.max_output_size = OUTPUT_LIMIT;
        for index in 0..COUNT {
            let item = MediaItem {
                mime_type: "image/png".into(),
                contents: vec![0; SIZE / 8],
            };
            context.media.insert(format!("{index}.png"), item);
        }
        eprintln!("{name}");
        limit(HEAP.live() + EXTRA_HEAP);
        let result = writer.write(&document, &options, &mut context);
        limit(usize::MAX);
        assert!(result.is_err(), "{name}");
    }
}
