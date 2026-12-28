//! The ODS, ODP, FODS and FODP readers. LibreOffice 26.8.3 wrote the files in `fixtures/`.

use weavon_archive::zip::{ArchiveError, ArchiveWriter};
use weavon_ast::{Block, Cell, Inline, MetaValue, Pandoc, Row};
use weavon_core::shared::stringify;
use weavon_core::{
    CompatMode, Context, ConversionLimits, Error, Limits, Reader, ReaderOptions, Result, Sources,
};

const BOOK_ODS: &[u8] = include_bytes!("fixtures/book.ods");
const BOOK_FODS: &str = include_str!("fixtures/book.fods");
const DECK_ODP: &[u8] = include_bytes!("fixtures/deck.odp");
const DECK_FODP: &str = include_str!("fixtures/deck.fodp");

const NAMESPACES: &str = concat!(
    r#"xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" "#,
    r#"xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0" "#,
    r#"xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" "#,
    r#"xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" "#,
    r#"xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" "#,
    r#"xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0" "#,
    r#"xmlns:presentation="urn:oasis:names:tc:opendocument:xmlns:presentation:1.0" "#,
    r#"xmlns:xlink="http://www.w3.org/1999/xlink""#,
);

fn native() -> Context {
    Context::pure().with_compat(CompatMode::Native)
}

fn limited(limits: Limits) -> Context {
    let mut context = native();
    context.set_conversion_limits(ConversionLimits::new(limits));
    context
}

fn read_bytes(format: &str, bytes: &[u8], context: &mut Context) -> Result<Pandoc> {
    match weavon_odt::reader(format) {
        Some(Reader::Binary(reader)) => reader.read(bytes, &ReaderOptions::default(), context),
        _ => Err(Error::Fatal(
            "the format has a different type of reader".into(),
        )),
    }
}

fn read_text(format: &str, text: &str, context: &mut Context) -> Result<Pandoc> {
    match weavon_odt::reader(format) {
        Some(Reader::Text(reader)) => reader.read(
            &Sources::from_text(text),
            &ReaderOptions::default(),
            context,
        ),
        _ => Err(Error::Fatal(
            "the format has a different type of reader".into(),
        )),
    }
}

fn flat(styles: &str, body: &str) -> String {
    format!(
        "<office:document {NAMESPACES}><office:automatic-styles>{styles}</office:automatic-styles>\
         <office:body>{body}</office:body></office:document>"
    )
}

fn sheets(styles: &str, tables: &str) -> String {
    flat(
        styles,
        &format!("<office:spreadsheet>{tables}</office:spreadsheet>"),
    )
}

fn slides(pages: &str) -> String {
    flat(
        "",
        &format!("<office:presentation>{pages}</office:presentation>"),
    )
}

fn outline(blocks: &[Block]) -> Vec<String> {
    let mut lines = Vec::new();
    for block in blocks {
        match block {
            Block::Header(header) => {
                let (level, attr, text) = &**header;
                let classes: String = attr.classes.iter().map(|c| format!(".{c}")).collect();
                lines.push(format!(
                    "h{level} #{}{classes} {}",
                    attr.id,
                    stringify(text)
                ));
            }
            Block::Plain(text) | Block::Para(text) => lines.push(inlines(text)),
            Block::BulletList(items) => {
                for item in items {
                    for (index, line) in outline(item).into_iter().enumerate() {
                        lines.push(format!("{}{line}", if index == 0 { "- " } else { "  " }));
                    }
                }
            }
            Block::Div(div) => {
                lines.push(format!("div .{}", div.0.classes.join(".")));
                lines.extend(outline(&div.1).into_iter().map(|line| format!("  {line}")));
            }
            Block::Table(table) => {
                lines.extend(
                    table
                        .head
                        .rows
                        .iter()
                        .map(|row| format!("th {}", cells(row))),
                );
                for body in &table.bodies {
                    lines.extend(body.body.iter().map(|row| format!("td {}", cells(row))));
                }
            }
            other => lines.push(format!("{other:?}")),
        }
    }
    lines
}

fn cells(row: &Row) -> String {
    let cell = |cell: &Cell| {
        let mut text = outline(&cell.content).join(" / ");
        if (cell.row_span, cell.col_span) != (1, 1) {
            text.push_str(&format!(" [{}x{}]", cell.row_span, cell.col_span));
        }
        text
    };
    row.cells.iter().map(cell).collect::<Vec<_>>().join(" | ")
}

fn inlines(text: &[Inline]) -> String {
    text.iter()
        .map(|inline| match inline {
            Inline::Strong(text) => format!("*{}*", inlines(text)),
            Inline::Link(link) => format!("{}<{}>", inlines(&link.1), link.2.url),
            Inline::Image(image) => {
                format!("!{}<{} {}>", inlines(&image.1), image.2.url, image.2.title)
            }
            Inline::LineBreak => "\\".to_owned(),
            other => stringify(std::slice::from_ref(other)).to_string(),
        })
        .collect()
}

fn meta(doc: &Pandoc, key: &str) -> String {
    match doc.meta.get(key) {
        Some(MetaValue::MetaInlines(text)) => stringify(text).to_string(),
        Some(MetaValue::MetaList(items)) => items
            .iter()
            .map(|item| match item {
                MetaValue::MetaInlines(text) => stringify(text).to_string(),
                other => format!("{other:?}"),
            })
            .collect::<Vec<_>>()
            .join(","),
        other => format!("{other:?}"),
    }
}

#[test]
fn a_calc_workbook_gives_a_heading_and_a_table_for_each_sheet() {
    let package = read_bytes("ods", BOOK_ODS, &mut native()).unwrap();
    let flat = read_text("fods", BOOK_FODS, &mut native()).unwrap();
    assert_eq!(
        outline(&package.blocks),
        [
            "h2 #sheet-1 Sales",
            "th Sales by region [1x4]",
            "td *Region* | *Units* | *Price* | *Total*",
            "td North | 10 | $2.50 | $25.00",
            "td South | 4 | $3.25 | $13.00",
            "td All [1x3] | $38.00",
            "td  |  |  | ",
            "td Updated | 2026-12-22 | TRUE | ",
            "td Line one\\Line two | Source data<https://example.org/data> | Jump<#sheet-2> | ",
            "h2 #sheet-2 Second",
            "th Lonely |  | ",
            "td same | same | same",
            "td same | same | same",
            "td same | same | same",
            "h2 #sheet-3 Empty",
        ]
    );
    assert_eq!(package, flat);
    for (key, value) in [
        ("title", "Sales report"),
        ("author", "Ada Example"),
        ("date", "2026-12-22"),
        ("subject", "Test data"),
        ("description", "A small file for tests."),
        ("keywords", "alpha,beta"),
    ] {
        assert_eq!(meta(&package, key), value, "{key}");
    }
}

#[test]
fn a_formula_cell_keeps_its_value_and_its_formula() {
    let doc = read_bytes("ods", BOOK_ODS, &mut native()).unwrap();
    let Block::Table(table) = &doc.blocks[1] else {
        panic!("the first sheet has a table");
    };
    let total = &table.bodies[0].body[3].cells[1];
    assert_eq!(outline(&total.content), ["$38.00"]);
    assert_eq!(
        total.attr.attributes,
        [("formula".into(), "=SUM([.D3:.D4])".into())]
    );
}

#[test]
fn an_impress_deck_gives_slides_with_lists_tables_images_and_notes() {
    let mut context = native();
    let package = read_bytes("odp", DECK_ODP, &mut context).unwrap();
    let image = "Pictures/10000000000000020000000258A39A43.png";
    let expected = |image: &str| {
        vec![
            "h2 #slide-1 Project review".to_owned(),
            "Winter 2026".to_owned(),
            "h2 #slide-2 Goals".to_owned(),
            "- *Ship* the release".to_owned(),
            "  - Write tests".to_owned(),
            "  - Fix bugs".to_owned(),
            "- Plan the next step".to_owned(),
            "div .notes".to_owned(),
            "  Remember the dates.".to_owned(),
            "  Thank the team.".to_owned(),
            "h2 #slide-3 Numbers".to_owned(),
            "th Name | Count".to_owned(),
            "td Apples | 3".to_owned(),
            "td Pears | 5".to_owned(),
            format!("!Four dots<{image} Dots>"),
            "h2 #slide-4 Slide 4".to_owned(),
            "A free text box".to_owned(),
            "Box text".to_owned(),
            "Arrow text".to_owned(),
            "h2 #slide-5.hidden Backup".to_owned(),
            "Hidden detail".to_owned(),
        ]
    };
    assert_eq!(outline(&package.blocks), expected(image));
    assert_eq!(context.media.get(image).unwrap().mime_type, "image/png");
    assert_eq!(meta(&package, "title"), "Project review");

    let mut context = native();
    let flat = read_text("fodp", DECK_FODP, &mut context).unwrap();
    assert_eq!(outline(&flat.blocks), expected("Pictures/image1.png"));
    assert!(context.media.get("Pictures/image1.png").is_some());
    assert_eq!(flat.meta, package.meta);
}

#[test]
fn compat_mode_does_not_know_the_formats_that_pandoc_does_not_know() {
    let mut context = Context::pure();
    for format in ["ods", "odp"] {
        assert_eq!(
            read_bytes(format, BOOK_ODS, &mut context),
            Err(Error::UnknownReader(format.into()))
        );
    }
    for format in ["fods", "fodp"] {
        assert_eq!(
            read_text(format, BOOK_FODS, &mut context),
            Err(Error::UnknownReader(format.into()))
        );
    }
}

#[test]
fn merged_cells_keep_their_places_with_and_without_covered_cells() {
    let covered = r#"<table:covered-table-cell/>"#;
    for covered in [covered, ""] {
        let doc = read_text(
            "fods",
            &sheets(
                "",
                &format!(
                    r#"<table:table table:name="A"><table:table-row>
                    <table:table-cell table:number-rows-spanned="2"><text:p>Area</text:p></table:table-cell>
                    <table:table-cell table:number-columns-spanned="2"><text:p>Year</text:p></table:table-cell>{covered}
                    </table:table-row><table:table-row><table:covered-table-cell/>
                    <table:table-cell><text:p>2025</text:p></table:table-cell>
                    <table:table-cell><text:p>2026</text:p></table:table-cell>
                    </table:table-row><table:table-row>
                    <table:table-cell table:number-rows-spanned="4000000000"><text:p>North</text:p></table:table-cell>
                    <table:table-cell office:value-type="float" office:value="7"/>
                    <table:table-cell table:number-columns-spanned="4000000000"><text:p>8</text:p></table:table-cell>
                    </table:table-row></table:table>"#
                ),
            ),
            &mut native(),
        )
        .unwrap();
        assert_eq!(
            outline(&doc.blocks),
            [
                "h2 #sheet-1 A",
                "th Area [2x1] | Year [1x2]",
                "th 2025 | 2026",
                "td North | 7 | 8",
            ]
        );
    }
}

#[test]
fn a_cell_takes_the_style_of_its_row_or_its_column() {
    let bold = |name| {
        format!(
            r#"<style:style style:name="{name}" style:family="table-cell"><style:text-properties fo:font-weight="bold"/></style:style>"#
        )
    };
    let row = |attr: &str| {
        format!(
            r#"<table:table-row {attr}><table:table-cell><text:p>a</text:p></table:table-cell><table:table-cell><text:p>b</text:p></table:table-cell></table:table-row>"#
        )
    };
    let doc = read_text(
        "fods",
        &sheets(
            &(bold("col") + &bold("row")),
            &format!(
                r#"<table:table table:name="A"><table:table-columns><table:table-column/><table:table-column table:default-cell-style-name="col"/></table:table-columns>{}{}</table:table>"#,
                row(""),
                row(r#"table:default-cell-style-name="row""#),
            ),
        ),
        &mut native(),
    )
    .unwrap();
    assert_eq!(
        outline(&doc.blocks),
        ["h2 #sheet-1 A", "th a | *b*", "td *a* | *b*"]
    );
}

#[test]
fn a_link_to_a_sheet_with_a_quoted_name_points_to_its_heading() {
    let doc = read_text(
        "fods",
        &sheets(
            "",
            r##"<table:table table:name="My data"><table:table-row><table:table-cell><text:p><text:a xlink:href="#$'My%20data'.$B$2">go</text:a></text:p></table:table-cell></table:table-row></table:table>"##,
        ),
        &mut native(),
    )
    .unwrap();
    assert_eq!(
        outline(&doc.blocks),
        ["h2 #sheet-1 My data", "th go<#sheet-1>"]
    );
}

#[test]
fn empty_repeated_cells_after_the_data_cost_nothing() {
    let doc = read_text(
        "fods",
        &sheets(
            "",
            r#"<table:table table:name="A"><table:table-row>
            <table:table-cell><text:p>x</text:p></table:table-cell>
            <table:table-cell table:number-columns-repeated="16383"/></table:table-row>
            <table:table-row table:number-rows-repeated="999999999">
            <table:table-cell table:number-columns-repeated="999999999"/></table:table-row></table:table>"#,
        ),
        &mut limited(Limits {
            max_table_cells: 1,
            ..Limits::restricted()
        }),
    )
    .unwrap();
    assert_eq!(outline(&doc.blocks), ["h2 #sheet-1 A", "th x"]);
}

#[test]
fn only_cells_that_the_file_does_not_store_use_the_cell_limit() {
    let limits = Limits {
        max_table_cells: 2,
        ..Limits::restricted()
    };
    let cell = "<table:table-cell><text:p>x</text:p></table:table-cell>";
    let table = |row: &str| {
        sheets(
            "",
            &format!(
                "<table:table><table:table-row>{row}</table:table-row><table:table-row>{}</table:table-row></table:table>",
                cell.repeat(5)
            ),
        )
    };
    assert!(read_text("fods", &table(&cell.repeat(5)), &mut limited(limits)).is_ok());
    assert!(read_text("fods", &table(&cell.repeat(3)), &mut limited(limits)).is_ok());
    assert!(matches!(
        read_text("fods", &table(&cell.repeat(2)), &mut limited(limits)),
        Err(Error::Parse(message)) if message.contains("cell count exceeded limit of 2")
    ));
}

#[test]
fn repeated_text_stops_before_it_uses_memory() {
    let long = "y".repeat(100_000);
    let long = format!(
        r#"<table:table-row><table:table-cell table:number-columns-repeated="999999999"><text:p>{long}</text:p></table:table-cell></table:table-row>"#
    );
    for (limit, table) in [
        ("repeated content", long),
        ("table cell count", r#"<table:table-row table:number-rows-repeated="999999999"><table:table-cell table:number-columns-repeated="999999999"><text:p>x</text:p></table:table-cell></table:table-row>"#.to_owned()),
        ("table cell count", r#"<table:table-row><table:table-cell><text:p>x</text:p></table:table-cell></table:table-row><table:table-row table:number-rows-repeated="1048574"/><table:table-row><table:table-cell table:number-columns-repeated="16383"/><table:table-cell><text:p>x</text:p></table:table-cell></table:table-row>"#.to_owned()),
    ] {
        let text = sheets("", &format!("<table:table>{table}</table:table>"));
        assert!(matches!(
            read_text("fods", &text, &mut native()),
            Err(Error::Parse(message)) if message.contains(limit)
        ));
    }
}

#[test]
fn deep_shapes_stop_at_the_depth_limit_on_a_small_stack() {
    let deep = |tag: &str, count: usize| {
        slides(&format!(
            "<draw:page>{}<draw:frame><draw:text-box><text:p>in</text:p></draw:text-box></draw:frame>{}</draw:page>",
            format!("<{tag}>").repeat(count),
            format!("</{tag}>").repeat(count),
        ))
    };
    std::thread::Builder::new()
        .stack_size(2 << 20)
        .spawn(move || {
            let doc = read_text("fodp", &deep("draw:g", 60), &mut native()).unwrap();
            assert_eq!(outline(&doc.blocks), ["h2 #slide-1 Slide 1", "in"]);
            for tag in [
                "draw:g",
                "draw:a",
                "draw:frame",
                "text:section",
                "text:list",
            ] {
                assert!(
                    matches!(
                        read_text("fodp", &deep(tag, 20_000), &mut native()),
                        Err(Error::Xml { .. })
                    ),
                    "{tag}"
                );
            }
            let mut context = limited(Limits {
                max_nesting_depth: 20,
                ..Limits::restricted()
            });
            assert!(read_text("fodp", &deep("draw:g", 60), &mut context).is_err());
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn a_broken_file_gives_an_error() {
    let package = |content: Option<&[u8]>| {
        let mut zip = ArchiveWriter::new();
        zip.write_stored(
            "mimetype",
            b"application/vnd.oasis.opendocument.spreadsheet",
        )
        .unwrap();
        if let Some(content) = content {
            zip.write_stored("content.xml", content).unwrap();
        }
        zip.finish().unwrap()
    };
    for bytes in [
        b"not a zip file".to_vec(),
        BOOK_ODS[..BOOK_ODS.len() / 2].to_vec(),
        package(None),
        package(Some(b"\xff\xfe\x00bad")),
        package(Some(b"<unclosed")),
        package(Some(b"<other/>")),
        DECK_ODP.to_vec(),
    ] {
        assert!(read_bytes("ods", &bytes, &mut native()).is_err());
    }
    for text in ["", "<unclosed", "<other/>", DECK_FODP] {
        assert!(read_text("fods", text, &mut native()).is_err());
    }
    let mut context = limited(Limits {
        max_input_size: 1000,
        ..Limits::restricted()
    });
    assert!(matches!(
        read_text("fods", BOOK_FODS, &mut context),
        Err(Error::Parse(message)) if message.ends_with("exceeds limit of 1000 bytes")
    ));
}

#[test]
fn a_package_needs_no_styles_and_no_metadata() {
    let content = sheets(
        "",
        r#"<table:table table:name="A"><table:table-row><table:table-cell><text:p>x</text:p></table:table-cell></table:table-row></table:table>"#,
    )
    .replace("office:document", "office:document-content");
    let mut zip = ArchiveWriter::new();
    zip.write_stored("content.xml", content.as_bytes()).unwrap();
    let doc = read_bytes("ods", &zip.finish().unwrap(), &mut native()).unwrap();
    assert_eq!(outline(&doc.blocks), ["h2 #sheet-1 A", "th x"]);
}

const LOCAL_HEADER_SIZE: usize = 30;
const PIXEL: &[u8] = b"GIF89a\x01\0\x01\0\0\0\0;";

fn zip_error(error: ArchiveError) -> Error {
    Error::App(error.to_string().into())
}

fn package_with_images(kind: &str, urls: &[&str], entry: (&str, &[u8])) -> Result<Vec<u8>> {
    let image =
        |url: &&str| format!(r#"<draw:frame><draw:image xlink:href="{url}"/></draw:frame>"#);
    let images: String = urls.iter().map(image).collect();
    let body = match kind {
        "text" => format!("<text:p>{images}</text:p>"),
        "spreadsheet" => format!(
            "<table:table><table:table-row><table:table-cell><text:p>{images}</text:p></table:table-cell></table:table-row></table:table>"
        ),
        _ => format!("<draw:page>{images}</draw:page>"),
    };
    let content = flat("", &format!("<office:{kind}>{body}</office:{kind}>"))
        .replace("office:document ", "office:document-content ")
        .replace("office:document>", "office:document-content>");
    let mut zip = ArchiveWriter::new();
    zip.write_deflated(entry.0, entry.1).map_err(zip_error)?;
    zip.write_stored("content.xml", content.as_bytes())
        .map_err(zip_error)?;
    let styles =
        format!("<office:document-styles {NAMESPACES}><office:styles/></office:document-styles>");
    zip.write_stored("styles.xml", styles.as_bytes())
        .map_err(zip_error)?;
    zip.finish().map_err(zip_error)
}

fn damage_first_entry(package: &mut [u8], name: &str) {
    let data = LOCAL_HEADER_SIZE + name.len();
    package[data] ^= 1;
}

fn image_urls(blocks: &[Block]) -> Vec<String> {
    let inline = |inline: &Inline| match inline {
        Inline::Image(image) => image.2.url.to_string(),
        other => format!("{other:?}"),
    };
    let mut urls = Vec::new();
    for block in blocks {
        match block {
            Block::Para(text) | Block::Plain(text) => urls.extend(text.iter().map(inline)),
            Block::Table(table) => {
                let rows = table.head.rows.iter().flat_map(|row| &row.cells);
                urls.extend(rows.flat_map(|cell| image_urls(&cell.content)));
            }
            _ => {}
        }
    }
    urls
}

#[test]
fn an_image_has_the_address_of_its_media_file() {
    for (format, kind) in [
        ("odt", "text"),
        ("odp", "presentation"),
        ("ods", "spreadsheet"),
    ] {
        let addresses = ["./Pictures/a.gif", "Pictures/a.gif", "./no.gif", "../b.gif"];
        let bytes = package_with_images(kind, &addresses, ("Pictures/a.gif", PIXEL)).unwrap();
        let mut context = native();
        let doc = read_bytes(format, &bytes, &mut context).unwrap();
        assert_eq!(
            image_urls(&doc.blocks),
            ["Pictures/a.gif", "Pictures/a.gif", "./no.gif", "b.gif"],
            "{format}"
        );
        assert_eq!(context.media.get("Pictures/a.gif").unwrap().contents, PIXEL);
    }
    let address = "./Pictures/a.gif";
    let bytes = package_with_images("text", &[address], ("Pictures/a.gif", PIXEL)).unwrap();
    let doc = read_bytes("odt", &bytes, &mut Context::pure()).unwrap();
    assert_eq!(image_urls(&doc.blocks), [address]);
}

#[test]
fn an_image_over_a_limit_is_an_error_and_a_damaged_image_is_not() {
    let name = "Pictures/bomb.png";
    let zeros = vec![0; 12 << 20];
    for (format, kind) in [
        ("odt", "text"),
        ("odp", "presentation"),
        ("ods", "spreadsheet"),
    ] {
        let bytes = package_with_images(kind, &[name], (name, &zeros)).unwrap();
        let result = read_bytes(format, &bytes, &mut native());
        assert!(
            matches!(&result, Err(Error::Parse(message)) if message.contains(name)),
            "{format} {result:?}"
        );
        let mut context = limited(Limits {
            max_resource_size: 2000,
            ..Limits::restricted()
        });
        let bytes = package_with_images(kind, &[name], (name, &zeros[..2001])).unwrap();
        assert!(
            read_bytes(format, &bytes, &mut context).is_err(),
            "{format}"
        );

        let mut bytes = package_with_images(kind, &[name], (name, PIXEL)).unwrap();
        damage_first_entry(&mut bytes, name);
        let doc = read_bytes(format, &bytes, &mut native()).unwrap();
        assert_eq!(image_urls(&doc.blocks), [name], "{format}");
    }
    let bytes = package_with_images("text", &[name], (name, &zeros)).unwrap();
    assert!(read_bytes("odt", &bytes, &mut Context::pure()).is_err());
}

#[test]
fn a_cell_with_only_an_image_is_part_of_the_table() {
    let image = r#"<text:p><draw:frame><draw:image xlink:href="a.png"/></draw:frame></text:p>"#;
    let row = |cells: &str| format!("<table:table-row>{cells}</table:table-row>");
    let cell = |content: &str| format!("<table:table-cell>{content}</table:table-cell>");
    for (rows, expected) in [
        (row(&cell(image)), vec!["th !<a.png >"]),
        (
            row(&(cell("<text:p>x</text:p>") + &cell(image))) + &row(&cell(image)),
            vec!["th x | !<a.png >", "td !<a.png > | "],
        ),
        (row(&cell("<text:p><draw:line/></text:p>")), vec![]),
    ] {
        let text = sheets(
            "",
            &format!(r#"<table:table table:name="A">{rows}</table:table>"#),
        );
        let doc = read_text("fods", &text, &mut native()).unwrap();
        assert_eq!(outline(&doc.blocks)[1..], expected);
    }
}

#[test]
fn a_flat_file_with_an_external_entity_is_refused_by_its_format_name() {
    for (format, kind) in [
        ("fodt", "text"),
        ("fods", "spreadsheet"),
        ("fodp", "presentation"),
    ] {
        let document = flat("", &format!("<office:{kind}>&x;</office:{kind}>"));
        let text = format!(r#"<!DOCTYPE d [<!ENTITY x SYSTEM "file:///secret">]>{document}"#);
        let result = read_text(format, &text, &mut native());
        let start = format!(
            "The {} file uses the external entity",
            format.to_uppercase()
        );
        assert!(
            matches!(&result, Err(Error::Parse(message)) if message.starts_with(&start)),
            "{result:?}"
        );
    }
}

fn style(name: &str, parent: &str, properties: &str) -> String {
    format!(
        r#"<style:style style:name="{name}" style:family="paragraph" style:parent-style-name="{parent}">{properties}</style:style>"#
    )
}

fn styled(styles: &str, name: &str) -> Result<String> {
    let text = format!(
        r#"<office:text><text:p text:style-name="{name}"><text:span text:style-name="{name}">x</text:span></text:p></office:text>"#
    );
    let doc = read_text("fodt", &flat(styles, &text), &mut native())?;
    let mut shown = String::new();
    let mut blocks = doc.blocks;
    while let Some(block) = blocks.pop() {
        match block {
            Block::BlockQuote(inner) => {
                shown.push_str("quote ");
                blocks = inner;
            }
            Block::Div(div) => {
                shown.push_str(&format!("{} ", div.0.attributes[0].1));
                blocks = div.1;
            }
            Block::CodeBlock(_) => shown.push_str("code"),
            Block::Para(text) => {
                for inline in text {
                    match inline {
                        Inline::Span(span) => shown.push_str(&span.0.attributes[0].1),
                        other => shown.push_str(&stringify(&[other])),
                    }
                }
            }
            other => shown.push_str(&format!("{other:?}")),
        }
    }
    Ok(shown)
}

const QUOTE: &str = r#"<style:paragraph-properties fo:margin-left="1cm"/>"#;
const NO_QUOTE: &str = r#"<style:paragraph-properties fo:margin-left="0cm"/>"#;
const RTL: &str = r#"<style:paragraph-properties style:writing-mode="rl-tb"/>"#;
const FRENCH: &str = r#"<style:text-properties fo:language="fr"/>"#;
const NO_LANGUAGE: &str = r#"<style:text-properties fo:language="none"/>"#;

#[test]
fn a_style_takes_each_missing_property_from_the_nearest_parent() {
    let styles = [
        style("rtl", "none", &(RTL.to_owned() + FRENCH)),
        style("quote", "rtl", QUOTE),
        style("both", "quote", NO_LANGUAGE),
        style("flat", "both", NO_QUOTE),
        style("code", "Preformatted_20_Text", ""),
        style("late", "code", ""),
    ]
    .concat();
    for (name, expected) in [
        ("rtl", "rtl fr"),
        ("quote", "quote fr"),
        ("both", "quote x"),
        ("flat", "rtl x"),
        ("late", "code"),
        ("none", "x"),
        ("Preformatted_Text", "code"),
    ] {
        assert_eq!(styled(&styles, name).unwrap(), expected, "{name}");
    }
}

#[test]
fn styles_that_are_their_own_parents_share_their_properties() {
    let styles = [
        style("in", "a", ""),
        style("a", "b", RTL),
        style("b", "c", FRENCH),
        style("c", "a", NO_LANGUAGE),
        style("self", "self", FRENCH),
    ]
    .concat();
    for (name, expected) in [
        ("in", "rtl fr"),
        ("a", "rtl fr"),
        ("b", "rtl fr"),
        ("c", "rtl x"),
        ("self", "fr"),
    ] {
        assert_eq!(styled(&styles, name).unwrap(), expected, "{name}");
    }
}

#[test]
fn a_style_gets_a_property_from_any_number_of_parents() {
    let last = 5000;
    let mut styles = style("s0", "none", &(QUOTE.to_owned() + FRENCH));
    for number in 1..=last {
        styles.push_str(&style(
            &format!("s{number}"),
            &format!("s{}", number - 1),
            "",
        ));
    }
    assert_eq!(styled(&styles, &format!("s{last}")).unwrap(), "quote fr");
}
