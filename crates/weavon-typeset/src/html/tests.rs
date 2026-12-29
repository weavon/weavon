use std::borrow::Cow;

use weavon_ast::{Alignment, Attr, Block, Caption, Format, Inline, Pandoc, Target};
use weavon_core::{CompatMode, Context, NodePath};

use super::{CellRole, HtmlCoverage, prepare, visit_embedded_html};

fn native() -> Context {
    Context::pure().with_compat(CompatMode::Native)
}

fn raw(html: &str) -> Block {
    Block::raw_block(Format("html".into()), html.into())
}

fn raw_inline(html: &str) -> Inline {
    Inline::raw_inline(Format("html".into()), html.into())
}

fn words(text: &str) -> Vec<Inline> {
    let mut out = Vec::new();
    super::words(text, &mut out);
    out
}

fn doc(blocks: Vec<Block>) -> Pandoc {
    Pandoc {
        meta: Default::default(),
        blocks,
    }
}

fn convert(blocks: Vec<Block>) -> Vec<Block> {
    let doc = doc(blocks);
    prepare(&doc, &native()).unwrap().doc.into_owned().blocks
}

fn effects(blocks: Vec<Block>) -> Vec<(Vec<u32>, HtmlCoverage, Vec<String>)> {
    let mut out = Vec::new();
    visit_embedded_html(&doc(blocks), &native(), &mut |path, coverage, urls| {
        out.push((path.indices().to_vec(), coverage, urls.to_vec()));
    })
    .unwrap();
    out
}

fn attr(id: &str, classes: &[&str], pairs: &[(&str, &str)]) -> Attr {
    Attr::new(
        id,
        classes.iter().map(|c| (*c).into()).collect(),
        pairs
            .iter()
            .map(|(k, v)| ((*k).into(), (*v).into()))
            .collect(),
    )
}

fn image(pairs: &[(&str, &str)], alt: &str, src: &str) -> Inline {
    Inline::image(attr("", &[], pairs), words(alt), Target::new(src, ""))
}

/// The Markdown reader output of a `<figure>` in a native `<div>`.
fn markdown_figure() -> Vec<Block> {
    vec![Block::div(
        attr("", &["wrap"], &[]),
        vec![
            raw("<figure id=\"a\">"),
            Block::Plain(vec![raw_inline(
                "<img src=\"f.png\" alt=\"one\" width=\"24\">",
            )]),
            raw("<figcaption>"),
            Block::Plain(vec![
                Inline::Str("Cap".into()),
                Inline::Space,
                Inline::Strong(words("strong")),
            ]),
            raw("</figcaption>"),
            raw("</figure>"),
        ],
    )]
}

/// The Markdown reader output of a paragraph with a link and an image.
fn markdown_paragraph() -> Vec<Block> {
    vec![Block::Para(vec![
        Inline::Str("Go".into()),
        Inline::Space,
        raw_inline("<a href=\"#a\">"),
        Inline::Str("here".into()),
        Inline::Space,
        Inline::Emph(words("now")),
        raw_inline("</a>"),
        Inline::Space,
        raw_inline("<IMG SRC=\"f.svg\" ALT=\"A &amp; B\">"),
    ])]
}

#[test]
fn a_figure_of_markdown_blocks_becomes_a_native_figure() {
    let figure = Block::figure(
        attr("a", &[], &[]),
        Caption {
            short: None,
            long: vec![Block::Plain(vec![
                Inline::Str("Cap".into()),
                Inline::Space,
                Inline::Strong(words("strong")),
            ])],
        },
        vec![Block::Plain(vec![image(
            &[("width", "24")],
            "one",
            "f.png",
        )])],
    );
    let expected = vec![Block::div(attr("", &["wrap"], &[]), vec![figure])];
    assert_eq!(convert(markdown_figure()), expected);
}

#[test]
fn a_link_pairs_its_tags_across_parsed_inlines() {
    let link = Inline::link(
        Attr::default(),
        vec![
            Inline::Str("here".into()),
            Inline::Space,
            Inline::Emph(words("now")),
        ],
        Target::new("#a", ""),
    );
    let expected = vec![Block::Para(vec![
        Inline::Str("Go".into()),
        Inline::Space,
        link,
        Inline::Space,
        image(&[], "A & B", "f.svg"),
    ])];
    assert_eq!(convert(markdown_paragraph()), expected);
}

#[test]
fn one_raw_block_of_html_becomes_native_blocks() {
    let html = "<div class=\"wrap\" data-x=\"1\">\n<figure id=\"a\"><img src=\"f.png\" \
                alt=\"one\" width=\"24\"><figcaption>Cap <b>bold</b></figcaption></figure>\n</div>";
    let figure = Block::figure(
        attr("a", &[], &[]),
        Caption {
            short: None,
            long: vec![Block::Plain(vec![
                Inline::Str("Cap".into()),
                Inline::Space,
                raw_inline("<b>"),
                Inline::Str("bold".into()),
                raw_inline("</b>"),
            ])],
        },
        vec![Block::Plain(vec![image(
            &[("width", "24")],
            "one",
            "f.png",
        )])],
    );
    let expected = vec![Block::div(attr("", &["wrap"], &[]), vec![figure])];
    assert_eq!(convert(vec![raw(html)]), expected);
}

#[test]
fn a_table_of_markdown_blocks_keeps_its_groups_and_cells() {
    let blocks = vec![
        raw("<table>"),
        raw("<thead>"),
        raw("<tr>"),
        raw("<th>"),
        Block::Plain(words("H")),
        raw("</th>"),
        raw("</tr>"),
        raw("</thead>"),
        raw("<tbody>"),
        raw("<tr>"),
        raw("<td align=\"right\" style=\"color: red\">"),
        Block::Plain(vec![
            Inline::Str("x".into()),
            Inline::Space,
            Inline::Strong(words("y")),
        ]),
        raw("</td>"),
        raw("</tr>"),
        raw("</tbody>"),
        raw("</table>"),
    ];
    let doc = doc(blocks);
    let prepared = prepare(&doc, &native()).unwrap();
    let [Block::Table(table)] = prepared.doc.blocks.as_slice() else {
        panic!("{:?}", prepared.doc.blocks);
    };
    assert_eq!(table.col_specs.len(), 1);
    let head = &table.head.rows[0].cells[0];
    assert_eq!(head.content, vec![Block::Plain(words("H"))]);
    let cell = &table.bodies[0].body[0].cells[0];
    assert_eq!(cell.align, Alignment::AlignRight);
    assert_eq!(cell.attr, attr("", &[], &[("style", "color: red")]));
    assert_eq!(
        prepared.tables.cell_role(head),
        Some(CellRole::ColumnHeader)
    );
    assert_eq!(prepared.tables.cell_role(cell), Some(CellRole::Data));
    let strong = NodePath::from_indices([0, 2, 0, 2]);
    assert_eq!(
        prepared.tables.original_path(&strong),
        NodePath::from_indices([11, 2])
    );
}

#[test]
fn table_spans_and_scopes_follow_html() {
    let html = "<table><caption>Cap</caption><colgroup><col span=\"2\"></colgroup>\
                <tr><th scope=\"row\">A<td colspan=\"2\">B\
                <tr><th>C</th><td rowspan=\"0\">D</td><td>E</td></tr>\
                <tfoot><tr><td colspan=\"9999\">F</td></tr></tfoot></table>";
    let doc = doc(vec![raw(html)]);
    let prepared = prepare(&doc, &native()).unwrap();
    let [Block::Table(table)] = prepared.doc.blocks.as_slice() else {
        panic!("{:?}", prepared.doc.blocks);
    };
    assert_eq!(table.caption.long, vec![Block::Plain(words("Cap"))]);
    assert!(table.head.rows.is_empty());
    let body = &table.bodies[0];
    assert_eq!(body.row_head_columns, 1);
    let spans: Vec<Vec<(i64, i64)>> = body
        .body
        .iter()
        .map(|row| row.cells.iter().map(|c| (c.col_span, c.row_span)).collect())
        .collect();
    assert_eq!(
        spans,
        vec![vec![(1, 1), (2, 1)], vec![(1, 1), (1, 1), (1, 1)]]
    );
    let roles: Vec<_> = body.body[1]
        .cells
        .iter()
        .map(|cell| prepared.tables.cell_role(cell))
        .collect();
    let data = Some(CellRole::Data);
    assert_eq!(roles, vec![Some(CellRole::RowHeader), data, data]);
    let foot = &table.foot.rows[0].cells[0];
    assert_eq!(foot.col_span, 1000);
    assert_eq!(table.col_specs.len(), 1000);
}

#[test]
fn leading_rows_of_header_cells_become_the_head() {
    let html = "<table><tr><th>A</th><th>B</th></tr><tr><td>1</td><td>2</td></tr></table>";
    let blocks = convert(vec![raw(html)]);
    let [Block::Table(table)] = blocks.as_slice() else {
        panic!("{blocks:?}");
    };
    assert_eq!(table.head.rows.len(), 1);
    assert_eq!(table.bodies[0].body.len(), 1);
}

#[test]
fn unsupported_tags_stay_raw_inside_a_converted_element() {
    let html = "<div><abbr title=\"x\">HTML</abbr> <script>bad()</script> ok</div>";
    let expected = vec![Block::div(
        Attr::default(),
        vec![Block::Plain(vec![
            raw_inline("<abbr title=\"x\">"),
            Inline::Str("HTML".into()),
            raw_inline("</abbr>"),
            Inline::Space,
            raw_inline("<script>"),
            Inline::Space,
            Inline::Str("ok".into()),
        ])],
    )];
    assert_eq!(convert(vec![raw(html)]), expected);
    assert_eq!(
        effects(vec![raw(html)]),
        vec![(vec![0], HtmlCoverage::Partial, vec![])]
    );
}

#[test]
fn html_without_a_supported_element_stays_as_it_is() {
    let blocks = vec![
        raw("<section>"),
        Block::Plain(words("Keep")),
        raw("</section>"),
    ];
    let doc = doc(blocks);
    let prepared = prepare(&doc, &native()).unwrap();
    assert!(matches!(prepared.doc, Cow::Borrowed(_)));
    let unsupported = HtmlCoverage::Unsupported;
    assert_eq!(
        prepared
            .effects
            .iter()
            .map(|e| (e.path.indices().to_vec(), e.coverage))
            .collect::<Vec<_>>(),
        vec![(vec![0], unsupported), (vec![2], unsupported)]
    );
}

#[test]
fn an_unclosed_element_goes_back_to_raw_html() {
    let blocks = vec![
        raw("<div class=\"x\">"),
        Block::Plain(words("a")),
        raw("<a href=\"#x\">"),
    ];
    assert_eq!(convert(blocks.clone()), blocks);
    let para = vec![Block::Para(vec![
        raw_inline("<a href=\"#x\">"),
        Inline::Str("a".into()),
    ])];
    assert_eq!(convert(para.clone()), para);
}

#[test]
fn a_link_without_an_action_keeps_its_text_and_reports_the_destination() {
    let blocks = vec![Block::Para(vec![
        raw_inline("<a href=\"javascript:alert(1)\" id=\"j\">"),
        Inline::Str("x".into()),
        raw_inline("</a>"),
        raw_inline("<a name=\"n\">"),
        raw_inline("</a>"),
    ])];
    let expected = vec![Block::Para(vec![
        Inline::span(attr("j", &[], &[]), words("x")),
        Inline::span(attr("n", &[], &[]), vec![]),
    ])];
    assert_eq!(convert(blocks.clone()), expected);
    let lost = HtmlCoverage::LostDestination;
    let complete = HtmlCoverage::Complete;
    assert_eq!(
        effects(blocks),
        vec![
            (vec![0, 0], lost, vec!["javascript:alert(1)".to_owned()]),
            (vec![0, 0], complete, vec![]),
            (vec![0, 2], complete, vec![]),
            (vec![0, 3], complete, vec![]),
            (vec![0, 4], complete, vec![]),
        ]
    );
}

#[test]
fn each_raw_node_reports_its_original_path_and_images() {
    let mut blocks = markdown_figure();
    blocks.extend(markdown_paragraph());
    let complete = HtmlCoverage::Complete;
    let found = effects(blocks);
    let expected = vec![
        (vec![0, 1, 0], complete, vec!["f.png".to_owned()]),
        (vec![0, 0], complete, vec![]),
        (vec![0, 2], complete, vec![]),
        (vec![0, 4], complete, vec![]),
        (vec![0, 5], complete, vec![]),
        (vec![1, 2], complete, vec![]),
        (vec![1, 6], complete, vec![]),
        (vec![1, 8], complete, vec!["f.svg".to_owned()]),
    ];
    let mut sorted = found.clone();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
    let mut want = expected.clone();
    want.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(sorted, want);
}

#[test]
fn an_empty_alt_marks_decoration_and_a_fig_title_stays_a_title() {
    let blocks = vec![Block::Plain(vec![
        raw_inline("<img src=\"a.png\" alt=\"\" title=\"fig:x\" style=\"width: 2em\" width=\"9\">"),
        raw_inline("<img src=\"b.png\">"),
        raw_inline("<img alt=\"no source\">"),
    ])];
    let doc = doc(blocks);
    let prepared = prepare(&doc, &native()).unwrap();
    let [Block::Plain(inlines)] = prepared.doc.blocks.as_slice() else {
        panic!("{:?}", prepared.doc.blocks);
    };
    let [Inline::Image(a), Inline::Image(b), Inline::RawInline(_)] = inlines.as_slice() else {
        panic!("{inlines:?}");
    };
    assert_eq!(a.2.title, " fig:x");
    assert_eq!(
        a.0.attributes,
        vec![
            ("style".into(), "width: 2em".into()),
            ("width".into(), "2em".into())
        ]
    );
    assert!(prepared.tables.is_decorative(&a.0));
    assert!(!prepared.tables.is_decorative(&b.0));
}

#[test]
fn a_paragraph_wrapper_becomes_a_para_with_its_attributes_preserved() {
    let wrapper = Block::div(
        Attr::new(
            "note",
            vec!["lead".into()],
            vec![("wrapper".into(), "1".into())],
        ),
        vec![Block::Para(words("Hello"))],
    );
    let doc = doc(vec![wrapper]);
    let prepared = prepare(&doc, &native()).unwrap();
    let [Block::Para(_)] = prepared.doc.blocks.as_slice() else {
        panic!("{:?}", prepared.doc.blocks);
    };
    let attr = prepared
        .tables
        .para_attr(&prepared.doc.blocks[0])
        .expect("paragraph attributes");
    assert_eq!(attr.id, "note");
    assert!(attr.classes.iter().any(|class| class == "lead"));
    assert_eq!(attr.get("wrapper"), None);
}

#[test]
fn compat_mode_and_documents_without_html_stay_borrowed() {
    let doc = doc(markdown_figure());
    let mut calls = 0;
    visit_embedded_html(&doc, &Context::pure(), &mut |_, _, _| calls += 1).unwrap();
    assert_eq!(calls, 0);
    let plain = self::doc(vec![Block::Plain(words("text"))]);
    assert!(matches!(
        prepare(&plain, &native()).unwrap().doc,
        Cow::Borrowed(_)
    ));
}

#[test]
fn limits_stop_the_step_with_an_error() {
    let deep = format!("{}x", "<div>".repeat(200));
    assert!(prepare(&doc(vec![raw(&deep)]), &native()).is_err());
    let mut context = native();
    context.limits.max_table_cells = 2;
    let table = raw("<table><tr><td>1<td>2<td>3</table>");
    assert!(prepare(&doc(vec![table]), &context).is_err());
    let mut context = native();
    context.limits.max_input_size = 8;
    assert!(prepare(&doc(vec![raw("<div>long text</div>")]), &context).is_err());
}
