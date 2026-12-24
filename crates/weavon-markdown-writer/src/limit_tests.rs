//! The writer stops soon after the output passes its limit, and it reads the
//! deadline while it writes.

use weavon_ast::{Block, Inline, Pandoc};
use weavon_core::{Context, WriterOptions, default_extensions};

use crate::{Variant, W};

fn options(template: Option<&str>) -> WriterOptions {
    let mut options = WriterOptions::default();
    options.extensions = default_extensions("markdown");
    options.columns = 100_000;
    options.template = template.map(|source| {
        weavon_templates::Template::compile("t", source, 8, &mut |_| Err("no partials"))
            .expect("the template compiles")
    });
    options
}

/// Writes `blocks` with a small output limit and returns the writer.
fn write_to_limit<'a>(options: &'a WriterOptions, blocks: Vec<Block>) -> W<'a> {
    let mut context = Context::pure();
    context.limits.max_output_size = 1_024;
    let doc = Pandoc {
        meta: Default::default(),
        blocks,
    };
    let mut w = W::for_context(options, Variant::Markdown, &context);
    let result = match &options.template {
        Some(template) => w
            .standalone(&doc, &doc.blocks, template, &context)
            .map(|_| ()),
        None => w.document(&doc.blocks).map_err(Into::into),
    };
    let error = result.expect_err("the output passes the limit").to_string();
    assert!(error.contains("output limit"), "{error}");
    w
}

const TEMPLATES: [Option<&str>; 3] = [None, Some("$body$\n"), Some("$body$\n$body$\n")];

#[test]
fn the_writer_stops_at_the_first_block_over_the_output_limit() {
    let note = Inline::Note(vec![Block::Para(vec![Inline::Str("n".into())])]);
    for template in TEMPLATES {
        let options = options(template);
        let blocks = (0..500)
            .flat_map(|_| [Block::HorizontalRule, Block::Para(vec![note.clone()])])
            .collect();
        assert_eq!(
            write_to_limit(&options, blocks).note_count,
            0,
            "{template:?}"
        );
    }
}

#[test]
fn the_writer_stops_at_the_first_table_cells_over_the_output_limit() {
    let note = Inline::Note(vec![Block::Para(vec![Inline::Str("n".into())])]);
    let cell = weavon_ast::Cell {
        attr: Default::default(),
        align: weavon_ast::Alignment::AlignDefault,
        row_span: 1,
        col_span: 1,
        content: vec![Block::Para(vec![note]), Block::HorizontalRule],
    };
    let row = weavon_ast::Row {
        attr: Default::default(),
        cells: vec![cell],
    };
    let table = Block::Table(Box::new(weavon_ast::Table {
        attr: Default::default(),
        caption: Default::default(),
        col_specs: vec![Default::default()],
        head: Default::default(),
        bodies: vec![weavon_ast::TableBody {
            attr: Default::default(),
            row_head_columns: 0,
            head: Vec::new(),
            body: vec![row; 500],
        }],
        foot: Default::default(),
    }));
    for template in TEMPLATES {
        let options = options(template);
        let w = write_to_limit(&options, vec![table.clone()]);
        assert!(w.note_count <= 2, "{template:?}: {} cells", w.note_count);
    }
}

#[test]
fn the_writer_reads_the_deadline_inside_long_content() {
    let words = |n: usize| {
        let word = [Inline::Str("word".into()), Inline::Space];
        vec![Block::Para(vec![word; n].concat())]
    };
    let cases = [
        ("rules", vec![Block::HorizontalRule; 100], 100),
        ("words", words(500_000), 8),
        (
            "empty lists",
            vec![Block::BulletList(vec![Vec::new(); 100_000])],
            50,
        ),
    ];
    for (name, blocks, expected) in cases {
        for template in [None, Some("$body$\n")] {
            let options = options(template);
            let mut w = W::for_context(&options, Variant::Markdown, &Context::pure());
            match &options.template {
                Some(template) => {
                    let doc = Pandoc {
                        meta: Default::default(),
                        blocks: blocks.clone(),
                    };
                    w.standalone(&doc, &doc.blocks, template, &Context::pure())
                        .expect("the document is within the limits");
                }
                None => w
                    .document(&blocks)
                    .expect("the document is within the limits"),
            }
            let checks = w.deadline_checks.get();
            assert!(checks >= expected, "{name} {template:?}: {checks} checks");
        }
    }
}
