//! CSS capability probes: each one records a boundary of the supported subset.
//!
//! A probe is a minimal document, a minimal style sheet and one coarse
//! observation (`applied` / `ignored` / `reset` / ...). The expected value is
//! checked in, so a change in the engine fails this test with the probe id.
//! Consumers in other repositories (DachuBook workarounds, the DachuFlow CSS
//! guard) refer to the probe ids.

use super::css_paged_media::{find_text_xy, media_boxes};
use super::*;

/// One rendered probe, decoded for observation.
struct Rendered {
    /// Decoded text of the whole file.
    file: String,
    /// Decoded content stream of each page, in page order.
    pages: Vec<String>,
    /// `/MediaBox` of each page, in page order.
    boxes: Vec<(f64, f64)>,
}

impl Rendered {
    fn count(&self, needle: &str) -> usize {
        self.file.matches(needle).count()
    }

    fn xy(&self, needle: &str) -> Option<(f64, f64)> {
        self.pages
            .iter()
            .find_map(|page| find_text_xy(page, needle))
    }

    fn page(&self, index: usize) -> &str {
        self.pages.get(index).map_or("", String::as_str)
    }
}

/// One capability boundary.
struct Probe {
    /// Stable name that consumers refer to.
    id: &'static str,
    css: &'static str,
    blocks: fn() -> Vec<Block>,
    observe: fn(&Rendered) -> String,
    /// The boundary as recorded today. A change here is a deliberate update.
    expected: &'static str,
}

fn render(css: &str, blocks: Vec<Block>) -> Rendered {
    let document = doc(&[], blocks);
    let options = EmbeddedPdfOptions {
        css: Some(css.to_owned()),
        ..EmbeddedPdfOptions::default()
    };
    let mut context = Context::pure();
    let pdf = write_embedded_pdf(&document, &options, &mut context).unwrap();
    check_structure(&pdf);
    assert!(context.diagnostics().is_empty(), "{:?}", codes(&context));

    let inflated = String::from_utf8_lossy(&inflate_streams(&pdf)).into_owned();
    let maps = unicode_maps(&inflated);
    let file = decode_with(&maps, &inflated);
    let pages = pages_of(&file);
    let boxes = media_boxes(&pdf);
    Rendered { file, pages, boxes }
}

/// The content stream of each page, in page order.
fn pages_of(file: &str) -> Vec<String> {
    let mut pages = Vec::new();
    let mut rest = file;
    while let Some(at) = rest.find("/Type /Page /") {
        let dict = &rest[at..rest[at..].find(" 0 obj").map_or(rest.len(), |end| at + end)];
        if let Some(contents_at) = dict.find("/Contents ") {
            let number: String = dict[contents_at + "/Contents ".len()..]
                .chars()
                .take_while(char::is_ascii_digit)
                .collect();
            if let Some(stream) = stream_of(file, &number) {
                pages.push(stream);
            }
        }
        rest = &rest[at + 1..];
    }
    pages
}

fn stream_of(file: &str, number: &str) -> Option<String> {
    let object = object_body(file, number)?;
    let stream_at = object.find("stream")? + "stream".len();
    let end_at = object[stream_at..].find("endstream")?;
    Some(object[stream_at..stream_at + end_at].to_owned())
}

// ── documents ──────────────────────────────────────────────────────

fn marker() -> Vec<Block> {
    vec![para("Marker")]
}

fn shifted() -> Vec<Block> {
    vec![Block::div(
        Attr::new("", vec!["shift".into()], vec![]),
        vec![para("Shifted")],
    )]
}

fn pinned() -> Vec<Block> {
    vec![Block::div(
        Attr::new("", vec!["pin".into()], vec![]),
        vec![para("Pinned")],
    )]
}

fn link_and_target() -> Vec<Block> {
    vec![
        Block::Para(vec![link("#target", "Go")]),
        header(1, "target", "Target"),
    ]
}

/// A cover page and two body pages, each a named page group.
fn page_groups() -> Vec<Block> {
    let div = |class: &str, text: &str| {
        Block::div(Attr::new("", vec![class.into()], vec![]), vec![para(text)])
    };
    vec![
        div("cover", "CoverText"),
        div("body", "BodyOne"),
        div("body", "BodyTwo"),
    ]
}

/// Two chapters, each starting on a new page, so page 2 can carry the
/// running header of chapter 1 while its own heading starts at the top.
fn two_chapters() -> Vec<Block> {
    let chapter = |id: &str, title: &str, new_page: bool| {
        let attrs = if new_page {
            vec![("style".into(), "break-before: page".into())]
        } else {
            Vec::new()
        };
        Block::div(
            Attr::new("", vec!["chapter".into()], attrs),
            vec![header(1, id, title), para(&"filler ".repeat(120))],
        )
    };
    vec![
        chapter("alpha", "Alpha", false),
        chapter("beta", "Beta", true),
    ]
}

fn flex_cards() -> Vec<Block> {
    let card =
        |text: &str| Block::div(Attr::new("", vec!["card".into()], vec![]), vec![para(text)]);
    vec![Block::div(
        Attr::new("", vec!["row".into()], vec![]),
        vec![card("CardA"), card("CardB")],
    )]
}

fn cell(text: &str) -> Cell {
    Cell {
        content: vec![para(text)],
        ..Cell::default()
    }
}

/// A table from rows of cells, with `columns` column specifications.
fn table_with(columns: usize, rows: Vec<Vec<Cell>>) -> Vec<Block> {
    let body = TableBody {
        body: rows
            .into_iter()
            .map(|cells| Row {
                cells,
                ..Row::default()
            })
            .collect(),
        ..TableBody::default()
    };
    vec![Block::Table(Box::new(Table {
        col_specs: (0..columns).map(|_| ColSpec::default()).collect(),
        bodies: vec![body],
        ..Table::default()
    }))]
}

/// Two columns: a long wrapping left cell and a short right cell.
fn table_long_left() -> Vec<Block> {
    table_with(
        2,
        vec![vec![
            cell("LeftCell with a much longer text that should wrap over several lines"),
            cell("RightCell"),
        ]],
    )
}

/// Five columns with mixed content lengths.
fn table_many_columns() -> Vec<Block> {
    table_with(
        5,
        vec![
            vec![
                cell("A"),
                cell("MediumColumn"),
                cell("C"),
                cell("AnotherMedium"),
                cell("LastCell"),
            ],
            vec![
                cell("A longer first row value"),
                cell("B"),
                cell("C"),
                cell("D"),
                cell("E"),
            ],
        ],
    )
}

/// A spanned first cell followed by a normal row.
fn table_spans() -> Vec<Block> {
    table_with(
        3,
        vec![
            vec![
                Cell {
                    col_span: 2,
                    ..cell("SpanCell")
                },
                cell("TailCell"),
            ],
            vec![cell("One"), cell("Two"), cell("Three")],
        ],
    )
}

/// A table of contents link to a chapter that starts on page 2.
fn toc_and_target() -> Vec<Block> {
    vec![
        Block::Para(vec![link("#chapter", "ChapterLink")]),
        Block::div(
            Attr::new(
                "",
                vec![],
                vec![("style".into(), "break-before: page".into())],
            ),
            vec![header(1, "chapter", "ChapterTitle")],
        ),
    ]
}

/// Three pages, each after a page break.
fn three_pages() -> Vec<Block> {
    let page = |text: &str| {
        Block::div(
            Attr::new(
                "",
                vec![],
                vec![("style".into(), "break-before: page".into())],
            ),
            vec![para(text)],
        )
    };
    vec![para("One"), page("Two"), page("Three")]
}

// ── observations ───────────────────────────────────────────────────

fn shifted_x(rendered: &Rendered) -> String {
    match rendered.xy("Shifted") {
        Some((x, _)) if x > 150.0 => "applied".into(),
        Some(_) => "ignored".into(),
        None => "unknown".into(),
    }
}

fn pinned_x(rendered: &Rendered) -> String {
    match rendered.xy("Pinned") {
        Some((x, _)) if x > 150.0 => "applied".into(),
        Some(_) => "ignored".into(),
        None => "unknown".into(),
    }
}

fn before_content(rendered: &Rendered) -> String {
    if rendered.count("BeforeMark") > 0 {
        "applied".into()
    } else {
        "ignored".into()
    }
}

fn link_content(rendered: &Rendered) -> String {
    if rendered.count("BangMark") > 0 {
        "applied".into()
    } else {
        "ignored".into()
    }
}

/// Whether the footer of the first body page restarts at 1.
fn first_body_footer(rendered: &Rendered) -> String {
    if rendered.page(1).contains("(1) Tj") {
        "reset".into()
    } else {
        "not-reset".into()
    }
}

fn header_kept(rendered: &Rendered) -> String {
    if rendered.count("HeadMarker") > 0 {
        "kept".into()
    } else {
        "lost".into()
    }
}

/// What the running header of page 2 shows: the new chapter or the old one.
fn second_page_string(rendered: &Rendered) -> String {
    let page = rendered.page(1);
    if page.matches("Beta").count() >= 2 {
        "picks-new".into()
    } else if page.contains("Alpha") {
        "carries-old".into()
    } else {
        "empty".into()
    }
}

fn string_first(rendered: &Rendered) -> String {
    second_page_string(rendered)
}

fn string_last(rendered: &Rendered) -> String {
    second_page_string(rendered)
}

fn flex_row(rendered: &Rendered) -> String {
    match (rendered.xy("CardA"), rendered.xy("CardB")) {
        (Some((ax, ay)), Some((bx, by))) if (ay - by).abs() < 1.0 && ax != bx => "row".into(),
        _ => "stacked".into(),
    }
}

fn a5_page(rendered: &Rendered) -> String {
    match rendered.boxes.first() {
        Some((w, h)) if (*w - 419.53).abs() < 1.0 && (*h - 595.28).abs() < 1.0 => "applied".into(),
        _ => "not-applied".into(),
    }
}

/// Where a marker cell starts, as a rounded percentage of the page width.
fn column_percent(rendered: &Rendered, marker: &str) -> String {
    let Some((x, _)) = rendered.xy(marker) else {
        return "unknown".into();
    };
    let width = rendered.boxes.first().map_or(595.0, |(w, _)| *w);
    let percent = (x / width * 100.0 / 5.0).round() * 5.0;
    format!("{percent:.0}%")
}

fn right_cell_position(rendered: &Rendered) -> String {
    column_percent(rendered, "RightCell")
}

fn last_cell_position(rendered: &Rendered) -> String {
    column_percent(rendered, "LastCell")
}

fn tail_cell_position(rendered: &Rendered) -> String {
    column_percent(rendered, "TailCell")
}

/// The target page number of the contents link, if it is printed.
fn toc_number(rendered: &Rendered) -> String {
    if rendered.page(0).contains('2') {
        "resolved".into()
    } else {
        "missing".into()
    }
}

/// The footer of the first body page: `counter(page)/counter(group-pages)`.
fn group_footer(rendered: &Rendered) -> String {
    for token in rendered.page(1).split('(').skip(1) {
        if let Some((value, _)) = token.split_once(") Tj")
            && let Some((_, group)) = value.split_once('/')
        {
            return format!("group={group}");
        }
    }
    "missing".into()
}

/// The margin-box mark of the first three pages, in order.
fn page_parity(rendered: &Rendered) -> String {
    let marks: Vec<&str> = rendered
        .pages
        .iter()
        .take(3)
        .map(|page| {
            if page.contains("(L) Tj") {
                "L"
            } else if page.contains("(R) Tj") {
                "R"
            } else {
                "?"
            }
        })
        .collect();
    marks.join(",")
}

// ── probes ─────────────────────────────────────────────────────────

fn probes() -> Vec<Probe> {
    vec![
        Probe {
            id: "a5-page-size",
            css: "@page { size: A5; }",
            blocks: marker,
            observe: a5_page,
            expected: "applied",
        },
        Probe {
            id: "custom-property-padding",
            css: "body { --gap: 120pt; } .shift { padding-left: var(--gap); }",
            blocks: shifted,
            observe: shifted_x,
            expected: "ignored",
        },
        Probe {
            id: "absolute-position",
            css: ".pin { position: absolute; left: 200pt; }",
            blocks: pinned,
            observe: pinned_x,
            expected: "ignored",
        },
        Probe {
            id: "non-link-pseudo",
            css: "p::before { content: \"BeforeMark\"; }",
            blocks: marker,
            observe: before_content,
            expected: "ignored",
        },
        Probe {
            id: "link-pseudo",
            css: "a::after { content: \"BangMark\"; }",
            blocks: link_and_target,
            observe: link_content,
            expected: "applied",
        },
        Probe {
            id: "nth-page-counter-reset",
            css: "@page { margin: 36pt; @bottom-center { content: counter(page); } } \
                  @page cover { @bottom-center { content: none; } } \
                  @page :nth(1 of body) { counter-reset: page 1; } \
                  .cover { page: cover; break-after: page; } \
                  .body { page: body; break-before: page; }",
            blocks: page_groups,
            observe: first_body_footer,
            expected: "not-reset",
        },
        Probe {
            id: "named-page-first-reset",
            css: "@page { margin: 36pt; @bottom-center { content: counter(page); } } \
                  @page cover { @bottom-center { content: none; } } \
                  @page body:first { counter-reset: page 1; } \
                  .cover { page: cover; break-after: page; } \
                  .body { page: body; break-before: page; }",
            blocks: page_groups,
            observe: first_body_footer,
            expected: "reset",
        },
        Probe {
            id: "second-page-rule",
            css: "@page { margin: 36pt; @top-left { content: \"HeadMarker\"; } } \
                  @page { margin: 48pt; }",
            blocks: marker,
            observe: header_kept,
            expected: "kept",
        },
        Probe {
            id: "second-page-rule-with-box",
            css: "@page { margin: 36pt; @top-left { content: \"HeadMarker\"; } } \
                  @page { @bottom-center { content: \"FootMarker\"; } }",
            blocks: marker,
            observe: header_kept,
            expected: "kept",
        },
        Probe {
            id: "string-first",
            // DachuBook switched to `last` because `first` missed the new
            // heading value; on this version the probe no longer reproduces it.
            css: "@page { margin: 36pt; @top-left { content: string(ch, first); } } \
                  h1 { string-set: ch content(text); }",
            blocks: two_chapters,
            observe: string_first,
            expected: "picks-new",
        },
        Probe {
            id: "string-last",
            css: "@page { margin: 36pt; @top-left { content: string(ch, last); } } \
                  h1 { string-set: ch content(text); }",
            blocks: two_chapters,
            observe: string_last,
            expected: "picks-new",
        },
        Probe {
            id: "flex-row",
            css: ".row { display: flex; gap: 12pt; } .card { flex: 1; }",
            blocks: flex_cards,
            observe: flex_row,
            expected: "row",
        },
        Probe {
            id: "table-long-1em",
            css: "table { font-size: 1em; }",
            blocks: table_long_left,
            observe: right_cell_position,
            expected: "80%",
        },
        Probe {
            id: "table-long-relative",
            css: "table { font-size: 0.8em; }",
            blocks: table_long_left,
            observe: right_cell_position,
            expected: "80%",
        },
        Probe {
            id: "table-many-1em",
            css: "table { font-size: 1em; }",
            blocks: table_many_columns,
            observe: last_cell_position,
            expected: "80%",
        },
        Probe {
            id: "table-many-relative",
            css: "table { font-size: 0.8em; }",
            blocks: table_many_columns,
            observe: last_cell_position,
            expected: "80%",
        },
        Probe {
            id: "table-span-1em",
            css: "table { font-size: 1em; }",
            blocks: table_spans,
            observe: tail_cell_position,
            expected: "55%",
        },
        Probe {
            id: "table-span-relative",
            css: "table { font-size: 0.8em; }",
            blocks: table_spans,
            observe: tail_cell_position,
            expected: "55%",
        },
        Probe {
            id: "toc-target-counter",
            css: r#"a::after { content: leader('.') target-counter(attr(href), page); }"#,
            blocks: toc_and_target,
            observe: toc_number,
            expected: "resolved",
        },
        Probe {
            id: "group-pages-counter",
            css: "@page { margin: 36pt; @bottom-center { content: counter(page) \"/\" counter(group-pages); } } \
                  @page cover { @bottom-center { content: none; } } \
                  .cover { page: cover; break-after: page; } \
                  .body { page: body; break-before: page; }",
            blocks: page_groups,
            observe: group_footer,
            expected: "group=2",
        },
        Probe {
            id: "named-page-parity",
            css: "@page { margin: 36pt; @top-left { content: \"?\"; } } \
                  @page :left { @top-left { content: \"L\"; } } \
                  @page :right { @top-left { content: \"R\"; } }",
            blocks: three_pages,
            observe: page_parity,
            expected: "R,L,R",
        },
    ]
}

#[test]
fn css_probes_match_the_recorded_boundaries() {
    let mut changed = Vec::new();
    for probe in probes() {
        let rendered = render(probe.css, (probe.blocks)());
        let got = (probe.observe)(&rendered);
        if got != probe.expected {
            changed.push(format!(
                "- {}: expected {}, got {}",
                probe.id, probe.expected, got
            ));
        }
    }
    assert!(
        changed.is_empty(),
        "CSS probe boundaries changed:\n{}\n\
         Update the probe table, then check the DachuBook workarounds and the \
         DachuFlow CSS guard.",
        changed.join("\n")
    );
}
