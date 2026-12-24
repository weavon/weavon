//! Regression cases checked against <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact -->.

use weavon_ast::{
    Alignment, Attr, Block, Caption, Cell, Citation, CitationMode, ColSpec, ColWidth, Format,
    Inline, MetaValue, Pandoc, Row, Table, TableBody, TableHead, Target,
};
use weavon_core::{Context, FormatSpec, Output, WrapOption, WriterOptions};

fn render(format: &str, doc: Pandoc, mut options: WriterOptions) -> String {
    let spec = FormatSpec::parse(format);
    options.extensions = spec.extensions().unwrap();
    let writer = crate::writer(&spec.name).unwrap();
    let Output::Text(text) = writer.write(&doc, &options, &mut Context::pure()).unwrap() else {
        unreachable!("the Markdown writer gives text");
    };
    if options.template.is_none() {
        crate::without_final_line(text).into_string()
    } else {
        text.into_string()
    }
}

fn render_with_logs(
    format: &str,
    doc: Pandoc,
    mut options: WriterOptions,
) -> (String, Vec<String>) {
    let spec = FormatSpec::parse(format);
    options.extensions = spec.extensions().unwrap();
    let writer = crate::writer(&spec.name).unwrap();
    let mut context = Context::pure();
    let Output::Text(text) = writer.write(&doc, &options, &mut context).unwrap() else {
        unreachable!("the Markdown writer gives text");
    };
    let out = if options.template.is_none() {
        crate::without_final_line(text).into_string()
    } else {
        text.into_string()
    };
    let logs = context
        .log()
        .iter()
        .map(|m| m.render().into_string())
        .collect();
    (out, logs)
}

fn document(blocks: Vec<Block>) -> Pandoc {
    Pandoc {
        blocks,
        ..Pandoc::default()
    }
}

fn write(format: &str, blocks: Vec<Block>) -> String {
    render(format, document(blocks), WriterOptions::default())
}

fn text(s: &str) -> Inline {
    Inline::Str(s.into())
}

fn para(s: &str) -> Block {
    Block::Para(vec![text(s)])
}

fn markdown_template() -> weavon_templates::Template {
    let source = weavon_data::default_template("markdown").unwrap();
    weavon_templates::Template::compile("markdown", source, 64, &mut |_| Err("no partials"))
        .unwrap()
}

fn plain_template() -> weavon_templates::Template {
    let source = weavon_data::default_template("plain").unwrap();
    weavon_templates::Template::compile("plain", source, 64, &mut |_| Err("no partials")).unwrap()
}

fn citation(id: &str) -> Inline {
    Inline::cite(
        vec![Citation {
            id: id.into(),
            prefix: vec![],
            suffix: vec![],
            mode: CitationMode::NormalCitation,
            note_num: 0,
            hash: 0,
        }],
        vec![text("fallback")],
    )
}

fn table_cell(content: Vec<Block>) -> Cell {
    Cell {
        content,
        ..Cell::default()
    }
}

fn table_row(cells: Vec<Cell>) -> Row {
    Row {
        cells,
        ..Row::default()
    }
}

/// Autolinks in plain text, in strong text and in small caps:
/// `https://example.test/a`, the same URL with `%20` for a space,
/// `mailto:` without a class, and an e-mail address.
fn autolinks() -> Vec<Block> {
    let link = |class: &str, label: &str, url: &str| {
        let classes = if class.is_empty() {
            vec![]
        } else {
            vec![class.into()]
        };
        Inline::link(
            Attr::new("", classes, vec![]),
            vec![text(label)],
            Target::new(url, ""),
        )
    };
    vec![
        Block::Para(vec![
            link("uri", "https://example.test/a", "https://example.test/a"),
            Inline::Space,
            link(
                "uri",
                "https://example.test/a b",
                "https://example.test/a%20b",
            ),
            Inline::Space,
            link("", "mailto:x@y.z", "mailto:x@y.z"),
            Inline::Space,
            link("email", "x@y.z", "mailto:x@y.z"),
        ]),
        Block::Para(vec![
            Inline::Strong(vec![link(
                "uri",
                "https://example.test/a",
                "https://example.test/a",
            )]),
            Inline::Space,
            Inline::SmallCaps(vec![link(
                "uri",
                "https://example.test/b",
                "https://example.test/b",
            )]),
            Inline::Space,
            Inline::Strong(vec![link("uri", "HTTPS://EX.TEST/", "HTTPS://EX.TEST/")]),
        ]),
    ]
}

mod layout_tests;
mod pandoc_314_round4_tests;
mod pandoc_314_tests;
mod rules_tests;
