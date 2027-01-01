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
    /// Diagnostic codes emitted during the render.
    diagnostics: Vec<String>,
    /// Decoded text objects with their page coordinates.
    texts: Vec<Vec<(String, f64, f64)>>,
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

    fn glyph_xy(&self, needle: &str) -> Option<(f64, f64)> {
        self.texts
            .iter()
            .flatten()
            .find(|(text, _, _)| text == needle)
            .map(|(_, x, y)| (*x, *y))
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
    assert!(
        context
            .diagnostics()
            .iter()
            .all(|diagnostic| diagnostic.code == "W_PDF_CSS_IGNORED"),
        "{:?}",
        codes(&context)
    );

    inspect(&pdf, &context)
}

fn inspect(pdf: &[u8], context: &Context) -> Rendered {
    let inflated = String::from_utf8_lossy(&inflate_streams(pdf)).into_owned();
    let maps = unicode_maps(&inflated);
    let file = decode_with(&maps, &inflated);
    let pages = pages_of(&file);
    let boxes = media_boxes(pdf);
    let diagnostics = codes(context);
    let texts = super::footnotes::read_pages(pdf, 0.0)
        .into_iter()
        .map(|page| {
            page.texts
                .into_iter()
                .map(|glyphs| (glyphs.text, glyphs.x, glyphs.y))
                .collect()
        })
        .collect();
    Rendered {
        file,
        pages,
        boxes,
        diagnostics,
        texts,
    }
}

/// One diagnostic boundary of an opt-in mode.
struct DiagnosticProbe {
    /// Stable name that consumers refer to.
    id: &'static str,
    css: &'static str,
    strict: bool,
    observe: fn(&DiagnosticOutcome) -> String,
    /// The boundary as recorded today. A change here is a deliberate update.
    expected: &'static str,
}

struct DiagnosticOutcome {
    ok: bool,
    diagnostics: Vec<String>,
}

fn render_diagnostic(css: &str, strict: bool) -> DiagnosticOutcome {
    let document = doc(&[("pdf-css", meta_text(css))], vec![para("Body")]);
    let mut options = WriterOptions::default();
    if strict {
        options.variables.insert("pdf-css-strict", "true");
    }
    let mut context = Context::pure();
    let ok = write_embedded_pdf_from_writer_options(&document, &options, &mut context).is_ok();
    DiagnosticOutcome {
        ok,
        diagnostics: codes(&context),
    }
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

/// A page whose text precedes the element that sets the running string, then a
/// second page that carries the value without setting it again.
fn string_after_content() -> Vec<Block> {
    vec![
        para("LeadText"),
        Block::div(
            Attr::new("", vec!["mark".into()], vec![]),
            vec![para("BodyText")],
        ),
        Block::div(
            Attr::new("", vec!["next".into()], vec![]),
            vec![para("NextPage")],
        ),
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

fn div_block(class: &str, text: &str) -> Block {
    Block::div(Attr::new("", vec![class.into()], vec![]), vec![para(text)])
}

fn div_title() -> Vec<Block> {
    vec![div_block("title", "TitleText")]
}

fn div_centered() -> Vec<Block> {
    vec![div_block("center", "CenteredText")]
}

fn div_line_spacing() -> Vec<Block> {
    let long = (0..80)
        .map(|i| format!("word{i}"))
        .collect::<Vec<_>>()
        .join(" ");
    vec![div_block("spaced", &long)]
}

fn padding_left_only() -> Vec<Block> {
    let plain = div_block("plain", "AlignMark");
    let indented = Block::div(
        Attr::new(
            "",
            vec!["indent".into()],
            vec![("style".into(), "break-before: page".into())],
        ),
        vec![para("AlignMark")],
    );
    vec![plain, indented]
}

fn padding_uncapped_doc() -> Vec<Block> {
    vec![div_block("pad", "PaddedText")]
}

fn single_side_border_doc() -> Vec<Block> {
    vec![div_block("rule", "RuledText")]
}

fn string_literal_doc() -> Vec<Block> {
    vec![
        div_block("cover", "CoverText"),
        div_block("toc", "ContentsText"),
        Block::div(
            Attr::new("body", vec!["body".into()], vec![]),
            vec![para("BodyText")],
        ),
    ]
}

fn two_paragraphs() -> Vec<Block> {
    vec![para("FirstPara"), para("SecondPara")]
}

fn paragraph_then_heading() -> Vec<Block> {
    vec![para("FirstLine"), header(1, "", "HeadingLine")]
}

fn link_only() -> Vec<Block> {
    vec![Block::Para(vec![link("https://example.com/", "Redlink")])]
}

fn named_margin_target() -> Vec<Block> {
    vec![
        div_block("cover", "CoverMark"),
        Block::div(
            Attr::new("", vec!["toc".into()], vec![]),
            vec![Block::Para(vec![link("#body", "ToBody")])],
        ),
        Block::div(
            Attr::new("body", vec!["body".into()], vec![]),
            vec![para("BodyMark")],
        ),
    ]
}

/// A link with a `data-tag` attribute and the heading that it targets.
fn tagged_link_doc() -> Vec<Block> {
    let attr = Attr::new("", vec![], vec![("data-tag".into(), "TagValue".into())]);
    vec![
        Block::Para(vec![Inline::link(
            attr,
            words("LinkText"),
            Target::new("#target", ""),
        )]),
        header(1, "target", "Target"),
    ]
}

/// Two pages: `Two` must start on a right-hand page, so page 2 is blank.
fn blank_page_doc() -> Vec<Block> {
    vec![
        para("One"),
        Block::div(
            Attr::new(
                "",
                vec![],
                vec![("style".into(), "break-before: right".into())],
            ),
            vec![para("Two")],
        ),
    ]
}

/// A cover page and a div with a `data-short` attribute on the second page.
fn attr_string_doc() -> Vec<Block> {
    vec![
        Block::div(
            Attr::new("", vec!["cover".into()], vec![]),
            vec![para("CoverText")],
        ),
        Block::div(
            Attr::new(
                "",
                vec!["named".into()],
                vec![
                    ("data-short".into(), "ShortMarker".into()),
                    ("style".into(), "break-before: page".into()),
                ],
            ),
            vec![para("LongBodyText")],
        ),
    ]
}

/// A paragraph and a div with generated `::before` content and its text.
fn pseudo_string_doc() -> Vec<Block> {
    vec![
        para("FirstPage"),
        Block::div(
            Attr::new(
                "",
                vec!["titled".into()],
                vec![("style".into(), "break-before: page".into())],
            ),
            vec![para("AlphaBody")],
        ),
    ]
}

fn column_div_doc() -> Vec<Block> {
    vec![
        Block::div(
            Attr::new("", vec!["cols".into()], vec![]),
            vec![
                para("ColOne"),
                para("ColTwo"),
                para("ColThree"),
                para("ColFour"),
            ],
        ),
        para("AfterColumns"),
    ]
}

fn column_paragraphs_doc() -> Vec<Block> {
    vec![
        para("ColOne"),
        para("ColTwo"),
        para("ColThree"),
        para("ColFour"),
    ]
}

fn six_column_doc() -> Vec<Block> {
    let items = [
        "SixOne", "SixTwo", "SixThree", "SixFour", "SixFive", "SixSix",
    ]
    .into_iter()
    .map(para)
    .collect();
    vec![Block::div(
        Attr::new("", vec!["cols".into()], vec![]),
        items,
    )]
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

fn string_start(rendered: &Rendered) -> String {
    second_page_string(rendered)
}

fn string_start_after_content(rendered: &Rendered) -> String {
    let first = rendered.page(0);
    let second = rendered.page(1);
    if !first.contains("MarkValue") && second.contains("MarkValue") {
        "carried".into()
    } else if first.contains("MarkValue") {
        "set-on-page".into()
    } else {
        "missing".into()
    }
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

fn div_font_size(rendered: &Rendered) -> String {
    if rendered.count("30 Tf") > 0 {
        "applied".into()
    } else {
        "not-applied".into()
    }
}

fn div_line_height(rendered: &Rendered) -> String {
    let page = rendered.page(0);
    let (Some((_, y0)), Some((_, y1))) =
        (find_text_xy(page, "word0"), find_text_xy(page, "word79"))
    else {
        return "unknown".into();
    };
    let delta = y0 - y1;
    let lines = (delta / 30.0).round();
    if page.contains("20 Tf") && lines >= 2.0 && (delta - lines * 30.0).abs() < 0.2 {
        "applied".into()
    } else {
        "not-applied".into()
    }
}

fn div_text_align(rendered: &Rendered) -> String {
    match rendered.xy("CenteredText") {
        Some((x, _)) if x > 150.0 => "applied".into(),
        Some(_) => "left".into(),
        None => "unknown".into(),
    }
}

/// Right-aligned text keeps its x position when only the left padding is set.
fn padding_four_side(rendered: &Rendered) -> String {
    let Some((plain, _)) = find_text_xy(rendered.page(0), "AlignMark") else {
        return "unknown".into();
    };
    let Some((indented, _)) = find_text_xy(rendered.page(1), "AlignMark") else {
        return "unknown".into();
    };
    if (plain - indented).abs() < 1.0 {
        "left-only".into()
    } else if indented < plain {
        "both-sides".into()
    } else {
        "unknown".into()
    }
}

fn padding_uncapped(rendered: &Rendered) -> String {
    match rendered.xy("PaddedText") {
        Some((x, y)) if x > 115.0 && y < 620.0 => "independent".into(),
        Some(_) => "capped".into(),
        None => "unknown".into(),
    }
}

fn single_side_border(rendered: &Rendered) -> String {
    let page = rendered.page(0);
    let red = page.contains("1 0 0 RG");
    let strokes = page.matches(" l S").count();
    if red && strokes == 1 {
        "bottom-only".into()
    } else if red {
        "multiple-sides".into()
    } else {
        "ignored".into()
    }
}

fn string_set_literal(rendered: &Rendered) -> String {
    let first = rendered.page(0);
    let second = rendered.page(1);
    if second.contains("(BOOK-TITLE) Tj") && !first.contains("BOOK-TITLE") {
        "picks-literal".into()
    } else if !second.contains("BOOK-TITLE") {
        "missing".into()
    } else {
        "starts-early".into()
    }
}

fn paragraph_margin(rendered: &Rendered) -> String {
    match (rendered.xy("FirstPara"), rendered.xy("SecondPara")) {
        (Some((_, first)), Some((_, second))) if first - second > 50.0 => "applied".into(),
        (Some(_), Some(_)) => "ignored".into(),
        _ => "unknown".into(),
    }
}

fn heading_margin_collapse(rendered: &Rendered) -> String {
    match (rendered.xy("FirstLine"), rendered.xy("HeadingLine")) {
        (Some((_, first)), Some((_, heading))) => {
            let gap = first - heading;
            if (70.0..100.0).contains(&gap) {
                "collapsed".into()
            } else if gap >= 100.0 {
                "summed".into()
            } else {
                "missing-margin".into()
            }
        }
        _ => "unknown".into(),
    }
}

fn link_color(rendered: &Rendered) -> String {
    rendered
        .pages
        .iter()
        .flat_map(|page| page.lines())
        .find(|line| line.contains("Redlink"))
        .map_or("missing", |line| {
            if line.contains("1 0 0 rg") {
                "applied"
            } else {
                "default"
            }
        })
        .into()
}

fn named_page_margin_target_counter(rendered: &Rendered) -> String {
    let height = rendered.boxes.first().map_or(0.0, |(_, height)| *height);
    let (Some((cover_x, cover_y)), Some((toc_x, _)), Some((body_x, _))) = (
        find_text_xy(rendered.page(0), "CoverMark"),
        find_text_xy(rendered.page(1), "ToBody"),
        find_text_xy(rendered.page(2), "BodyMark"),
    ) else {
        return "unknown".into();
    };
    let cover_drop = height - 80.0 - cover_y;
    let stable = (cover_x - 20.0).abs() < 1.0
        && cover_drop > 0.0
        && cover_drop < 20.0
        && (toc_x - 100.0).abs() < 1.0
        && (body_x - 50.0).abs() < 1.0;
    if stable {
        "stable".into()
    } else {
        "shifted".into()
    }
}

fn has_ignored_warning(rendered: &Rendered) -> bool {
    rendered
        .diagnostics
        .iter()
        .any(|code| code == "W_PDF_CSS_IGNORED")
}

fn column_x(rendered: &Rendered, label: &str) -> Option<f64> {
    rendered.glyph_xy(label).map(|(x, _)| x)
}

fn scoped_two_columns(rendered: &Rendered) -> String {
    let (Some(first), Some(last), Some(after)) = (
        column_x(rendered, "ColOne"),
        column_x(rendered, "ColFour"),
        column_x(rendered, "AfterColumns"),
    ) else {
        return "missing".into();
    };
    if first < 100.0 && last > 250.0 && after < 100.0 {
        "two-columns".into()
    } else if last < 100.0 && after < 100.0 {
        "one-column".into()
    } else {
        "other".into()
    }
}

fn body_two_columns(rendered: &Rendered) -> String {
    let (Some(first), Some(last)) = (column_x(rendered, "ColOne"), column_x(rendered, "ColFour"))
    else {
        return "missing".into();
    };
    if first < 100.0 && last > 250.0 {
        "two-columns".into()
    } else if last < 100.0 {
        "one-column".into()
    } else {
        "other".into()
    }
}

fn columns_width_ignored(rendered: &Rendered) -> String {
    match scoped_two_columns(rendered).as_str() {
        "two-columns" if has_ignored_warning(rendered) => "two-columns-warned".into(),
        "two-columns" => "two-columns-unwarned".into(),
        other => other.into(),
    }
}

fn columns_width_only(rendered: &Rendered) -> String {
    let all_left = ["ColOne", "ColTwo", "ColThree", "ColFour", "AfterColumns"]
        .into_iter()
        .all(|label| column_x(rendered, label).is_some_and(|x| x < 100.0));
    if !all_left {
        "columns".into()
    } else if has_ignored_warning(rendered) {
        "one-column-warned".into()
    } else {
        "one-column-unwarned".into()
    }
}

fn columns_max_six(rendered: &Rendered) -> String {
    let mut buckets: Vec<i64> = [
        "SixOne", "SixTwo", "SixThree", "SixFour", "SixFive", "SixSix",
    ]
    .into_iter()
    .filter_map(|label| column_x(rendered, label))
    .map(|x| (x / 10.0).round() as i64)
    .collect();
    buckets.sort_unstable();
    buckets.dedup();
    if buckets.len() == 6 {
        "six".into()
    } else {
        format!("columns={}", buckets.len())
    }
}

fn columns_gap(rendered: &Rendered) -> String {
    let (Some(left), Some(right)) = (column_x(rendered, "ColOne"), column_x(rendered, "ColThree"))
    else {
        return "missing".into();
    };
    if right - left > 260.0 {
        "wide".into()
    } else {
        "default".into()
    }
}

fn columns_fill(rendered: &Rendered) -> String {
    let Some(last) = column_x(rendered, "ColFour") else {
        return "missing".into();
    };
    if last > 250.0 {
        "balanced".into()
    } else {
        "left-filled".into()
    }
}

fn column_rule(rendered: &Rendered) -> String {
    let page = rendered.page(0);
    if page.contains("1 0 0 rg") || page.contains("1 0 0 RG") {
        "drawn".into()
    } else {
        "missing".into()
    }
}

fn outcome_warned(outcome: &DiagnosticOutcome) -> String {
    if outcome.ok && outcome.diagnostics.len() == 1 && outcome.diagnostics[0] == "W_PDF_CSS_IGNORED"
    {
        "warned".into()
    } else if outcome.ok && outcome.diagnostics.is_empty() {
        "silent".into()
    } else {
        format!("ok={} codes={:?}", outcome.ok, outcome.diagnostics)
    }
}

fn outcome_warned_once(outcome: &DiagnosticOutcome) -> String {
    if outcome.ok && outcome.diagnostics.len() == 1 && outcome.diagnostics[0] == "W_PDF_CSS_IGNORED"
    {
        "once".into()
    } else {
        format!("ok={} codes={:?}", outcome.ok, outcome.diagnostics)
    }
}

fn outcome_strict_failed(outcome: &DiagnosticOutcome) -> String {
    if !outcome.ok
        && outcome.diagnostics.len() == 1
        && outcome.diagnostics[0] == "E_PDF_CSS_IGNORED"
    {
        "failed".into()
    } else {
        format!("ok={} codes={:?}", outcome.ok, outcome.diagnostics)
    }
}

fn outcome_clean(outcome: &DiagnosticOutcome) -> String {
    if outcome.ok && outcome.diagnostics.is_empty() {
        "clean".into()
    } else {
        format!("ok={} codes={:?}", outcome.ok, outcome.diagnostics)
    }
}

fn link_pseudo_attr(rendered: &Rendered) -> String {
    if rendered.page(0).contains("[TagValue]") {
        "applied".into()
    } else {
        "ignored".into()
    }
}

fn page_blank_margin_box(rendered: &Rendered) -> String {
    if rendered.page(1).contains("BLANK") && !rendered.page(0).contains("BLANK") {
        "applied".into()
    } else {
        "ignored".into()
    }
}

fn page_nth_unnamed(rendered: &Rendered) -> String {
    if rendered.page(1).contains("NTH2") && !rendered.page(0).contains("NTH2") {
        "second".into()
    } else {
        "missing".into()
    }
}

fn nth_second_page_reset(rendered: &Rendered) -> String {
    if rendered.page(2).contains("(7) Tj") {
        "reset".into()
    } else {
        "not-reset".into()
    }
}

fn margin_box_corners_and_sides(rendered: &Rendered) -> String {
    let page = rendered.page(0);
    let marks = [
        "TLC", "TRC", "BLC", "BRC", "LT", "LM", "LB", "RT", "RM", "RB",
    ];
    if marks.iter().all(|mark| page.contains(mark)) {
        "all".into()
    } else {
        let missing: Vec<&str> = marks
            .iter()
            .copied()
            .filter(|mark| !page.contains(mark))
            .collect();
        format!("missing:{}", missing.join(","))
    }
}

fn page_background_border(rendered: &Rendered) -> String {
    let page = rendered.page(0);
    let background = page.contains("0.93 0.93 0.93 rg");
    let border = page.contains("1 0 0 rg");
    let shifted = rendered
        .xy("Marker")
        .is_some_and(|(x, _)| (x - 48.0).abs() < 1.0);
    if background && border && shifted {
        "applied".into()
    } else {
        format!("background={background} border={border} shifted={shifted}")
    }
}

fn margin_box_properties(rendered: &Rendered) -> String {
    let page = rendered.page(0);
    let background = page.contains("1 0.93 0.93 rg");
    let border = page.contains("0 0 0 RG") && page.matches(" l S").count() >= 4;
    let placed =
        find_text_xy(page, "Head").is_some_and(|(x, y)| (110.0..190.0).contains(&x) && y < 385.0);
    if background && border && placed {
        "styled".into()
    } else {
        format!("background={background} border={border} placed={placed}")
    }
}

fn margin_box_overflow(rendered: &Rendered) -> String {
    let page = rendered.page(0);
    let clipped = page.contains('\u{2026}');
    let full = page.contains("ABCDEFGHIJKLMNOPQRSTUVWXYZ");
    if clipped && !full {
        "clipped".into()
    } else if !clipped {
        "unclipped".into()
    } else {
        "not-clipped".into()
    }
}

fn string_set_attr(rendered: &Rendered) -> String {
    if rendered.page(1).contains("ShortMarker") && !rendered.page(0).contains("ShortMarker") {
        "attr".into()
    } else {
        "missing".into()
    }
}

fn string_set_content_before(rendered: &Rendered) -> String {
    if rendered.page(1).contains("PreMarker") && rendered.page(1).contains("(A) Tj") {
        "applied".into()
    } else {
        "missing".into()
    }
}

fn margin_box_custom_counter(rendered: &Rendered) -> String {
    if rendered.page(1).contains("(XI) Tj") && rendered.page(0).contains("(I) Tj") {
        "custom".into()
    } else {
        "missing".into()
    }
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
            expected: "applied",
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
            expected: "applied",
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
            expected: "reset",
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
            id: "string-start",
            css: "@page { margin: 36pt; @top-left { content: string(ch, start); } } \
                  h1 { string-set: ch content(text); }",
            blocks: two_chapters,
            observe: string_start,
            expected: "picks-new",
        },
        Probe {
            id: "string-start-after-content",
            css: "@page { margin: 36pt; @top-left { content: string(ch, start); } } \
                  .mark { string-set: ch \"MarkValue\"; } \
                  .next { break-before: page; }",
            blocks: string_after_content,
            observe: string_start_after_content,
            expected: "carried",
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
        Probe {
            id: "div-font-size",
            css: ".title { font-size: 30pt; }",
            blocks: div_title,
            observe: div_font_size,
            expected: "applied",
        },
        Probe {
            id: "div-line-height",
            css: ".spaced { font-size: 20pt; line-height: 1.5; }",
            blocks: div_line_spacing,
            observe: div_line_height,
            expected: "applied",
        },
        Probe {
            id: "div-text-align",
            css: ".center { text-align: center; }",
            blocks: div_centered,
            observe: div_text_align,
            expected: "applied",
        },
        Probe {
            id: "padding-four-side",
            css: ".plain, .indent { text-align: right; } \
                  .indent { break-before: page; padding-left: 8mm; }",
            blocks: padding_left_only,
            observe: padding_four_side,
            expected: "left-only",
        },
        Probe {
            id: "padding-uncapped",
            css: ".pad { padding: 46mm 18mm 0; }",
            blocks: padding_uncapped_doc,
            observe: padding_uncapped,
            expected: "independent",
        },
        Probe {
            id: "single-side-border",
            css: ".rule { border-bottom: 2pt solid #ff0000; }",
            blocks: single_side_border_doc,
            observe: single_side_border,
            expected: "bottom-only",
        },
        Probe {
            id: "string-set-literal",
            css: "@page { margin: 72pt; @top-right { content: string(run); } } \
                  .cover { break-after: page; } \
                  .toc { page: toc; string-set: run \"BOOK-TITLE\"; break-after: page; }",
            blocks: string_literal_doc,
            observe: string_set_literal,
            expected: "picks-literal",
        },
        Probe {
            id: "paragraph-margin",
            css: "p { margin-bottom: 60pt; }",
            blocks: two_paragraphs,
            observe: paragraph_margin,
            expected: "applied",
        },
        Probe {
            id: "heading-margin-collapse",
            css: "p { margin-bottom: 60pt; } h1 { margin-top: 40pt; }",
            blocks: paragraph_then_heading,
            observe: heading_margin_collapse,
            expected: "collapsed",
        },
        Probe {
            id: "link-color",
            css: "a { color: #ff0000; }",
            blocks: link_only,
            observe: link_color,
            expected: "applied",
        },
        Probe {
            id: "named-page-margin-target-counter",
            css: "@page { size: 420pt 600pt; margin: 50pt; } \
                  @page cover { size: 420pt 600pt; margin: 80pt 20pt 20pt 20pt; } \
                  @page toc { size: 420pt 600pt; margin: 50pt 100pt 50pt 100pt; } \
                  .cover { page: cover; break-after: page; } \
                  .toc { page: toc; break-after: page; } \
                  .toc a::after { content: \" \" target-counter(attr(href), page); } \
                  .body { page: body; }",
            blocks: named_margin_target,
            observe: named_page_margin_target_counter,
            expected: "stable",
        },
        Probe {
            id: "link-pseudo-attr",
            css: "a::after { content: \"[\" attr(data-tag) \"]\"; }",
            blocks: tagged_link_doc,
            observe: link_pseudo_attr,
            expected: "applied",
        },
        Probe {
            id: "page-blank-margin-box",
            css: "@page { margin: 36pt; @top-center { content: \"D\" counter(page); } } \
                  @page :blank { @top-center { content: \"BLANK\"; } }",
            blocks: blank_page_doc,
            observe: page_blank_margin_box,
            expected: "applied",
        },
        Probe {
            id: "page-nth-unnamed",
            css: "@page { margin: 36pt; @top-left { content: \"P\" counter(page); } } \
                  @page :nth(2) { @top-right { content: \"NTH2\"; } }",
            blocks: three_pages,
            observe: page_nth_unnamed,
            expected: "second",
        },
        Probe {
            id: "nth-second-page-counter-reset",
            css: "@page { margin: 36pt; @bottom-center { content: counter(page); } } \
                  @page cover { @bottom-center { content: none; } } \
                  @page :nth(2 of body) { counter-reset: page 7; } \
                  .cover { page: cover; break-after: page; } \
                  .body { page: body; break-before: page; }",
            blocks: page_groups,
            observe: nth_second_page_reset,
            expected: "reset",
        },
        Probe {
            id: "margin-box-corners-and-sides",
            css: "@page { margin: 36pt; \
                  @top-left-corner { content: \"TLC\"; } @top-right-corner { content: \"TRC\"; } \
                  @bottom-left-corner { content: \"BLC\"; } @bottom-right-corner { content: \"BRC\"; } \
                  @left-top { content: \"LT\"; } @left-middle { content: \"LM\"; } @left-bottom { content: \"LB\"; } \
                  @right-top { content: \"RT\"; } @right-middle { content: \"RM\"; } @right-bottom { content: \"RB\"; } }",
            blocks: marker,
            observe: margin_box_corners_and_sides,
            expected: "all",
        },
        Probe {
            id: "page-background-border",
            css: "@page { size: 300pt 420pt; margin: 40pt; background-color: #eeeeee; \
                  border: 2pt solid #ff0000; padding: 6pt; }",
            blocks: marker,
            observe: page_background_border,
            expected: "applied",
        },
        Probe {
            id: "margin-box-properties",
            css: "@page { size: 300pt 420pt; margin: 50pt; \
                  @top-center { content: \"Head\"; font-size: 10pt; background-color: #ffeeee; \
                  border: 1pt solid #000000; padding: 3pt; width: 100%; vertical-align: bottom; } }",
            blocks: marker,
            observe: margin_box_properties,
            expected: "styled",
        },
        Probe {
            id: "margin-box-overflow",
            css: "@page { size: 300pt 420pt; margin: 50pt; \
                  @top-left { content: \"ABCDEFGHIJKLMNOPQRSTUVWXYZ\"; font-size: 10pt; \
                  width: 30pt; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; } }",
            blocks: marker,
            observe: margin_box_overflow,
            expected: "clipped",
        },
        Probe {
            id: "string-set-attr",
            css: "@page { margin: 36pt; @top-right { content: string(ch, last); } } \
                  .cover { break-after: page; } \
                  .named { string-set: ch attr(data-short); }",
            blocks: attr_string_doc,
            observe: string_set_attr,
            expected: "attr",
        },
        Probe {
            id: "string-set-content-before",
            css: "@page { margin: 36pt; @top-left { content: string(ch); } @top-right { content: string(first); } } \
                  .titled::before { content: \"PreMarker\"; } \
                  .titled { string-set: ch content(before), first content(first-letter); }",
            blocks: pseudo_string_doc,
            observe: string_set_content_before,
            expected: "applied",
        },
        Probe {
            id: "margin-box-custom-counter",
            css: "@page { margin: 36pt; counter-increment: section; \
                  @bottom-center { content: counter(section, upper-roman); } } \
                  @page :nth(2) { counter-reset: section 10; }",
            blocks: three_pages,
            observe: margin_box_custom_counter,
            expected: "custom",
        },
        Probe {
            id: "div-columns-two",
            css: ".cols { columns: 2; }",
            blocks: column_div_doc,
            observe: scoped_two_columns,
            expected: "two-columns",
        },
        Probe {
            id: "body-columns-two",
            css: "body { columns: 2; column-fill: balance; }",
            blocks: column_paragraphs_doc,
            observe: body_two_columns,
            expected: "two-columns",
        },
        Probe {
            id: "columns-shorthand-width",
            css: ".cols { columns: 2 100pt; }",
            blocks: column_div_doc,
            observe: columns_width_ignored,
            expected: "two-columns-warned",
        },
        Probe {
            id: "columns-width-only",
            css: ".cols { columns: 100pt; }",
            blocks: column_div_doc,
            observe: columns_width_only,
            expected: "one-column-warned",
        },
        Probe {
            id: "columns-max-six",
            css: ".cols { column-count: 99; }",
            blocks: six_column_doc,
            observe: columns_max_six,
            expected: "six",
        },
        Probe {
            id: "columns-gap",
            css: ".cols { columns: 2; column-gap: 72pt; }",
            blocks: column_div_doc,
            observe: columns_gap,
            expected: "wide",
        },
        Probe {
            id: "columns-fill-auto",
            css: ".cols { columns: 2; column-fill: auto; }",
            blocks: column_div_doc,
            observe: columns_fill,
            expected: "left-filled",
        },
        Probe {
            id: "columns-fill-balance",
            css: ".cols { columns: 2; column-fill: balance; }",
            blocks: column_div_doc,
            observe: columns_fill,
            expected: "balanced",
        },
        Probe {
            id: "column-rule",
            css: ".cols { columns: 2; column-rule: 2pt solid #ff0000; }",
            blocks: column_div_doc,
            observe: column_rule,
            expected: "drawn",
        },
    ]
}

fn diagnostic_probes() -> Vec<DiagnosticProbe> {
    vec![
        DiagnosticProbe {
            id: "css-ignored-warning",
            css: "body { position: absolute; }",
            strict: false,
            observe: outcome_warned,
            expected: "warned",
        },
        DiagnosticProbe {
            id: "css-ignored-strict",
            css: "body { position: absolute; }",
            strict: true,
            observe: outcome_strict_failed,
            expected: "failed",
        },
        DiagnosticProbe {
            id: "css-ignored-deduplicated",
            css: "body { position: absolute; } p { position: static; }",
            strict: false,
            observe: outcome_warned_once,
            expected: "once",
        },
        DiagnosticProbe {
            id: "css-supported-clean",
            css: "body { font-size: 12pt; }",
            strict: true,
            observe: outcome_clean,
            expected: "clean",
        },
        DiagnosticProbe {
            id: "css-columns-width-warning",
            css: ".cols { columns: 2 100pt; }",
            strict: false,
            observe: outcome_warned,
            expected: "warned",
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
    for probe in diagnostic_probes() {
        let outcome = render_diagnostic(probe.css, probe.strict);
        let got = (probe.observe)(&outcome);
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

fn render_native_checked(css: &str, blocks: Vec<Block>) -> Rendered {
    render_native(css, blocks, 0)
}

fn render_native(css: &str, blocks: Vec<Block>, ignored: usize) -> Rendered {
    let document = doc(&[], blocks);
    let options = EmbeddedPdfOptions {
        css: Some(css.to_owned()),
        ..EmbeddedPdfOptions::default()
    };
    let mut context = Context::pure().with_compat(weavon_core::CompatMode::Native);
    let pdf = write_embedded_pdf(&document, &options, &mut context).unwrap();
    check_structure(&pdf);
    assert_eq!(codes(&context), vec!["W_PDF_CSS_IGNORED"; ignored], "{css}");
    inspect(&pdf, &context)
}

fn class_paragraph(class: &str, text: &str) -> Block {
    Block::div(
        Attr::new("", vec![class.into()], vec![("wrapper".into(), "1".into())]),
        vec![para(text)],
    )
}

fn selector_div_p_doc() -> Vec<Block> {
    vec![
        Block::div(Attr::default(), vec![para("HIDDEN_DIV_P")]),
        para("VISIBLE_OUTSIDE_P"),
    ]
}

fn selector_child_combinator_doc() -> Vec<Block> {
    vec![Block::div(
        Attr::new("", vec!["outer".into()], vec![]),
        vec![
            para("HIDDEN_DIRECT_CHILD"),
            Block::div(Attr::default(), vec![para("VISIBLE_NESTED_P")]),
        ],
    )]
}

fn selector_first_child_doc() -> Vec<Block> {
    vec![Block::div(
        Attr::default(),
        vec![para("HIDDEN_FIRST_CHILD"), para("VISIBLE_SECOND_CHILD")],
    )]
}

fn selector_nth_child_table_doc() -> Vec<Block> {
    table_with(
        1,
        vec![
            vec![cell("ROW1CELL")],
            vec![cell("ROW2CELL")],
            vec![cell("ROW3CELL")],
        ],
    )
}

fn selector_universal_doc() -> Vec<Block> {
    vec![para("UNIVERSAL_RED")]
}

fn selector_class_paragraph_doc() -> Vec<Block> {
    vec![
        class_paragraph("hl", "HIGHLIGHTED"),
        class_paragraph("gone", "CLASS_HIDDEN"),
    ]
}

fn selector_media_doc() -> Vec<Block> {
    vec![
        para("BaseText"),
        class_paragraph("p-hide", "HiddenInPrint"),
        class_paragraph("s-hide", "VisibleOnPrint"),
        class_paragraph("p-show", "RedInPrint"),
        class_paragraph("s-show", "NotBlueInPrint"),
        class_paragraph("all-show", "GreenInAll"),
        class_paragraph("notprint-hide", "VisibleWhenPrint"),
    ]
}

fn selector_unsupported_doc() -> Vec<Block> {
    vec![class_paragraph("keep", "KEEP_VISIBLE")]
}

fn selector_list_doc() -> Vec<Block> {
    vec![Block::BulletList(vec![
        vec![para("HIDDEN_ITEM")],
        vec![para("VISIBLE_ITEM")],
    ])]
}

fn selector_header_inline_doc() -> Vec<Block> {
    let span = |class: &str, text: &str| {
        Inline::Span(Box::new((
            Attr::new("", vec![class.into()], vec![]),
            vec![Inline::Str(text.into())],
        )))
    };
    vec![Block::Header(Box::new((
        1,
        Attr::new("", vec!["title".into()], vec![]),
        vec![
            Inline::Str("StyledHeading".into()),
            Inline::Space,
            span("badge", "HiddenBadge"),
            Inline::Space,
            span("show", "BlueBadge"),
        ],
    )))]
}

fn pair_presence(page: &str, first: &str, second: &str) -> String {
    let shown = |word: &str| {
        if page.contains(word) {
            "shown"
        } else {
            "hidden"
        }
    };
    format!("{},{}", shown(first), shown(second))
}

fn selector_div_p_observe(rendered: &Rendered) -> String {
    pair_presence(rendered.page(0), "HIDDEN_DIV_P", "VISIBLE_OUTSIDE_P")
}

fn selector_child_observe(rendered: &Rendered) -> String {
    pair_presence(rendered.page(0), "HIDDEN_DIRECT_CHILD", "VISIBLE_NESTED_P")
}

fn selector_first_child_observe(rendered: &Rendered) -> String {
    pair_presence(
        rendered.page(0),
        "HIDDEN_FIRST_CHILD",
        "VISIBLE_SECOND_CHILD",
    )
}

fn selector_nth_child_table_observe(rendered: &Rendered) -> String {
    let page = rendered.page(0);
    let flag = |word: &str| {
        if page.contains(word) {
            "shown"
        } else {
            "hidden"
        }
    };
    format!(
        "{},{},{}",
        flag("ROW1CELL"),
        flag("ROW2CELL"),
        flag("ROW3CELL")
    )
}

fn selector_universal_observe(rendered: &Rendered) -> String {
    let page = rendered.page(0);
    let line = page.lines().find(|line| line.contains("UNIVERSAL_RED"));
    match line {
        Some(line) if line.contains("1 0 0 rg") => "red".into(),
        Some(_) => "default".into(),
        None => "missing".into(),
    }
}

fn selector_class_paragraph_observe(rendered: &Rendered) -> String {
    let page = rendered.page(0);
    let color = page
        .lines()
        .find(|line| line.contains("HIGHLIGHTED"))
        .map_or("missing", |line| {
            if line.contains("0 0 1 rg") {
                "blue"
            } else {
                "default"
            }
        });
    let background = if page.contains("1 1 0 rg") {
        "yellow"
    } else {
        "none"
    };
    let size = if page.contains("14 Tf") {
        "14"
    } else {
        "other"
    };
    let hidden = if page.contains("CLASS_HIDDEN") {
        "shown"
    } else {
        "hidden"
    };
    format!("{color},{background},{size},{hidden}")
}

fn selector_list_observe(rendered: &Rendered) -> String {
    let page = rendered.page(0);
    let hidden = if page.contains("HIDDEN_ITEM") {
        "shown"
    } else {
        "hidden"
    };
    let shown = if page.contains("VISIBLE_ITEM") {
        "shown"
    } else {
        "hidden"
    };
    let color = page
        .lines()
        .find(|line| line.contains("VISIBLE_ITEM"))
        .map_or("missing", |line| {
            if line.contains("1 0 0 rg") {
                "red"
            } else {
                "default"
            }
        });
    format!("{hidden},{shown},{color}")
}

fn selector_header_inline_observe(rendered: &Rendered) -> String {
    let page = rendered.page(0);
    let hidden = page.contains("HiddenBadge");
    let shown = page.contains("BlueBadge");
    let red = page
        .lines()
        .find(|line| line.contains("StyledHeading"))
        .is_some_and(|line| line.contains("1 0 0 rg"));
    let blue = page
        .lines()
        .find(|line| line.contains("BlueBadge"))
        .is_some_and(|line| line.contains("0 0 1 rg"));
    format!("hidden={hidden},shown={shown},red={red},blue={blue}")
}

fn selector_media_observe(rendered: &Rendered) -> String {
    let page = rendered.page(0);
    let flags = [
        "HiddenInPrint",
        "VisibleOnPrint",
        "RedInPrint",
        "NotBlueInPrint",
        "GreenInAll",
        "VisibleWhenPrint",
    ];
    let mut out = Vec::new();
    for word in flags {
        let shown = page.contains(word);
        out.push(format!("{word}={shown}"));
    }
    let red_line = page.lines().find(|line| line.contains("RedInPrint"));
    out.push(format!(
        "red={}",
        red_line.is_some_and(|line| line.contains("1 0 0 rg"))
    ));
    let green_line = page.lines().find(|line| line.contains("GreenInAll"));
    out.push(format!(
        "green={}",
        green_line.is_some_and(|line| line.contains("0 0.67 0 rg"))
    ));
    out.push(format!("blue={}", page.contains("0 0 1 rg")));
    out.join(",")
}

fn selector_unsupported_observe(rendered: &Rendered) -> String {
    let page = rendered.page(0);
    let visible = page.contains("KEEP_VISIBLE");
    let colored = page
        .lines()
        .find(|line| line.contains("KEEP_VISIBLE"))
        .is_some_and(|line| line.contains("1 0 0 rg"));
    format!("visible={visible},red={colored}")
}

fn selector_probes() -> Vec<Probe> {
    vec![
        Probe {
            id: "selector-div-p",
            css: "div p { display: none; }",
            blocks: selector_div_p_doc,
            observe: selector_div_p_observe,
            expected: "hidden,shown",
        },
        Probe {
            id: "selector-child-combinator",
            css: ".outer > p { display: none; }",
            blocks: selector_child_combinator_doc,
            observe: selector_child_observe,
            expected: "hidden,shown",
        },
        Probe {
            id: "selector-first-child",
            css: "p:first-child { display: none; }",
            blocks: selector_first_child_doc,
            observe: selector_first_child_observe,
            expected: "hidden,shown",
        },
        Probe {
            id: "selector-nth-child-table",
            css: "tbody tr:nth-child(even) td { display: none; }",
            blocks: selector_nth_child_table_doc,
            observe: selector_nth_child_table_observe,
            expected: "shown,hidden,shown",
        },
        Probe {
            id: "selector-universal",
            css: "* { color: #ff0000; }",
            blocks: selector_universal_doc,
            observe: selector_universal_observe,
            expected: "red",
        },
        Probe {
            id: "selector-paragraph-class",
            css: "p.hl { color: #0000ff; background-color: #ffff00; font-size: 14pt; } \
                  p.gone { display: none; }",
            blocks: selector_class_paragraph_doc,
            observe: selector_class_paragraph_observe,
            expected: "blue,yellow,14,hidden",
        },
        Probe {
            id: "selector-list-item",
            css: "li:first-child { display: none; } li:nth-child(2) { color: #ff0000; }",
            blocks: selector_list_doc,
            observe: selector_list_observe,
            expected: "hidden,shown,red",
        },
        Probe {
            id: "selector-heading-and-inline",
            css: "h1.title { color: #ff0000; } \
                  h1.title span.badge { display: none; } \
                  h1.title span.show { color: #0000ff; }",
            blocks: selector_header_inline_doc,
            observe: selector_header_inline_observe,
            expected: "hidden=false,shown=true,red=true,blue=true",
        },
        Probe {
            id: "media-print-and-screen",
            css: "@media print { .p-hide { display: none; } .p-show { color: #ff0000; } } \
                  @media screen { .s-hide { display: none; } .s-show { color: #0000ff; } } \
                  @media all { .all-show { color: #00aa00; } } \
                  @media not print { .notprint-hide { display: none; } }",
            blocks: selector_media_doc,
            observe: selector_media_observe,
            expected: "HiddenInPrint=false,VisibleOnPrint=true,RedInPrint=true,NotBlueInPrint=true,GreenInAll=true,VisibleWhenPrint=true,red=true,green=true,blue=false",
        },
        Probe {
            id: "selector-and-media-unsupported",
            css: "p[class] { display: none; } p:hover { display: none; } \
                  @media screen { p { display: none; } } \
                  @media print and (color) { p { display: none; } } \
                  p { color: #ff0000; }",
            blocks: selector_unsupported_doc,
            observe: selector_unsupported_observe,
            expected: "visible=true,red=true",
        },
    ]
}

#[test]
fn body_children_exclude_nested_paragraphs() {
    let rendered = render_native("html > body > p { display: none }", selector_div_p_doc(), 0);
    assert_eq!(rendered.count("VISIBLE_OUTSIDE_P"), 0);
    assert_eq!(rendered.count("HIDDEN_DIV_P"), 1);
}

#[test]
fn css_selector_probes_match_the_recorded_semantics() {
    let mut changed = Vec::new();
    for probe in selector_probes() {
        let ignored = if probe.id == "selector-and-media-unsupported" {
            3
        } else {
            0
        };
        let rendered = render_native(probe.css, (probe.blocks)(), ignored);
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
        "CSS selector probe boundaries changed:\n{}",
        changed.join("\n")
    );
}

// ── CSS T4 generated content, counters, list style and variables ───

fn t4_list_attributes() -> ListAttributes {
    ListAttributes {
        start: 1,
        style: ListNumberStyle::Decimal,
        delim: ListNumberDelim::Period,
    }
}

fn t4_counter_doc() -> Vec<Block> {
    let item = |text: &str| vec![Block::Plain(words(text))];
    vec![Block::OrderedList(Box::new((
        t4_list_attributes(),
        vec![item("AlphaItem"), item("BetaItem"), item("GammaItem")],
    )))]
}

fn t4_nested_counter_doc() -> Vec<Block> {
    let inner = Block::OrderedList(Box::new((
        t4_list_attributes(),
        vec![vec![Block::Plain(words("InnerOne"))]],
    )));
    vec![Block::OrderedList(Box::new((
        t4_list_attributes(),
        vec![
            vec![Block::Plain(words("OuterOne")), inner],
            vec![Block::Plain(words("OuterTwo"))],
        ],
    )))]
}

fn t4_list_style_doc() -> Vec<Block> {
    vec![
        Block::OrderedList(Box::new((
            t4_list_attributes(),
            vec![
                vec![Block::Plain(words("FirstItem"))],
                vec![Block::Plain(words("SecondItem"))],
            ],
        ))),
        Block::BulletList(vec![vec![Block::Plain(words("BulletItem"))]]),
    ]
}

fn t4_var_doc() -> Vec<Block> {
    vec![
        class_paragraph("accent", "VarRedText"),
        class_paragraph("fallback", "VarBlueText"),
        class_paragraph("bad", "VarBadText"),
    ]
}

fn t4_attr_pseudo_doc() -> Vec<Block> {
    let attr = Attr::new(
        "",
        vec!["tag".into()],
        vec![
            ("wrapper".into(), "1".into()),
            ("data-tag".into(), "TAGMARK".into()),
        ],
    );
    vec![Block::div(attr, vec![para("BodyText")])]
}

fn t4_pseudo_observe(rendered: &Rendered) -> String {
    let page = rendered.page(0);
    let text = page.contains("PRE_") && page.contains("_POST") && page.contains("Marker");
    let red = page.contains("1 0 0 rg");
    let yellow = page.contains("1 1 0 rg");
    format!("text={text},red={red},yellow={yellow}")
}

fn t4_counter_observe(rendered: &Rendered) -> String {
    let page = rendered.page(0);
    let marker = |letter: &str| {
        let needle = format!("({letter}\\)");
        page.lines()
            .any(|line| line.contains("1 0 0 rg") && line.contains(&needle))
    };
    let words =
        page.contains("AlphaItem") && page.contains("BetaItem") && page.contains("GammaItem");
    let decimal = page.contains("(1.)");
    format!(
        "a={},b={},c={},words={words},decimal={decimal}",
        marker("a"),
        marker("b"),
        marker("c")
    )
}

fn t4_nested_counter_observe(rendered: &Rendered) -> String {
    let page = rendered.page(0);
    let has = |text: &str| page.contains(text);
    format!(
        "outer={},inner={},second={}",
        has("1 OuterOne"),
        has("1.1 InnerOne"),
        has("2 OuterTwo")
    )
}

fn line_y(line: &str) -> Option<&str> {
    let tokens: Vec<&str> = line.split_whitespace().collect();
    let pos = tokens.iter().position(|token| *token == "Td")?;
    tokens.get(pos.checked_sub(1)?).copied()
}

fn t4_list_style_observe(rendered: &Rendered) -> String {
    let page = rendered.page(0);
    let first = page.contains("(I.)");
    let second = page.contains("(II.)");
    let bullet_only = page
        .lines()
        .find(|line| line.contains("BulletItem"))
        .and_then(line_y)
        .is_some_and(|y| {
            page.lines()
                .filter(|line| line.contains(" Tj ") && line_y(line) == Some(y))
                .count()
                == 1
        });
    format!("I={first},II={second},bullet_only={bullet_only}")
}

fn t4_var_observe(rendered: &Rendered) -> String {
    let page = rendered.page(0);
    let color = |word: &str| {
        page.lines()
            .find(|line| line.contains(word))
            .map_or("missing", |line| {
                if line.contains("1 0 0 rg") {
                    "red"
                } else if line.contains("0 0 1 rg") {
                    "blue"
                } else {
                    "default"
                }
            })
    };
    format!(
        "red={},blue={},bad={}",
        color("VarRedText"),
        color("VarBlueText"),
        color("VarBadText")
    )
}

fn t4_attr_pseudo_observe(rendered: &Rendered) -> String {
    let page = rendered.page(0);
    format!("attr={}", page.contains("TAGMARK"))
}

fn t4_probes() -> Vec<Probe> {
    vec![
        Probe {
            id: "t4-pseudo-before-after",
            css: "p::before { content: \"PRE_\"; color: #ff0000; } \
                  p::after { content: \"_POST\"; background-color: #ffff00; }",
            blocks: marker,
            observe: t4_pseudo_observe,
            expected: "text=true,red=true,yellow=true",
        },
        Probe {
            id: "t4-counter-lower-alpha",
            css: "ol { counter-reset: item; list-style: none; padding-left: 0; } \
                  li { counter-increment: item; } \
                  li::before { content: counter(item, lower-alpha) \") \"; color: #ff0000; }",
            blocks: t4_counter_doc,
            observe: t4_counter_observe,
            expected: "a=true,b=true,c=true,words=true,decimal=false",
        },
        Probe {
            id: "t4-counter-nested",
            css: "ol { counter-reset: item; list-style: none; padding-left: 0; } \
                  li { counter-increment: item; } \
                  li::before { content: counters(item, \".\") \" \"; }",
            blocks: t4_nested_counter_doc,
            observe: t4_nested_counter_observe,
            expected: "outer=true,inner=true,second=true",
        },
        Probe {
            id: "t4-list-style",
            css: "ol { list-style: upper-roman; } ul { list-style: none; }",
            blocks: t4_list_style_doc,
            observe: t4_list_style_observe,
            expected: "I=true,II=true,bullet_only=true",
        },
        Probe {
            id: "t4-var-fallback",
            css: ":root { --accent: #ff0000; } \
                  p.accent { color: var(--accent); } \
                  p.fallback { color: var(--missing, #0000ff); } \
                  p.bad { color: var(--missing); }",
            blocks: t4_var_doc,
            observe: t4_var_observe,
            expected: "red=red,blue=blue,bad=default",
        },
        Probe {
            id: "t4-pseudo-attr-content",
            css: ".tag::before { content: attr(data-tag); }",
            blocks: t4_attr_pseudo_doc,
            observe: t4_attr_pseudo_observe,
            expected: "attr=true",
        },
        Probe {
            id: "t4-pseudo-var-content",
            css: ":root { --pre: \"PRE_\"; --post: \"_POST\"; } \
                  p::before { content: var(--pre); color: #ff0000; } \
                  p::after { content: var(--post); background-color: #ffff00; }",
            blocks: marker,
            observe: t4_pseudo_observe,
            expected: "text=true,red=true,yellow=true",
        },
    ]
}

#[test]
fn css_t4_probes_match_the_recorded_semantics() {
    let mut changed = Vec::new();
    for probe in t4_probes() {
        let rendered = render_native_checked(probe.css, (probe.blocks)());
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
        "CSS T4 probe boundaries changed:\n{}",
        changed.join("\n")
    );
}
