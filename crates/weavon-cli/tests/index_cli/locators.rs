use std::fmt::Write as _;
use std::time::{Duration, Instant};

use weavon_archive::zip::ArchiveWriter;

use super::Work;

const RELS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const SHEET: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const WORD: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

type Sheet<'a> = (&'a str, &'a [(&'a str, &'a str)]);
type Book = fn(&[Sheet<'_>]) -> Vec<u8>;

const BOOKS: [(&str, Book); 2] = [("book.xlsx", xlsx), ("book.ods", ods)];

const SALES: &[Sheet<'_>] = &[
    (
        "Sales",
        &[
            ("B2", "Region"),
            ("C2", "Total"),
            ("B3", "North"),
            ("C3", "10"),
            ("D3", "early"),
            ("B7", "South"),
            ("C7", "20"),
            ("D7", "late"),
        ],
    ),
    ("Empty", &[]),
    ("Sales Q1 2026", &[("A1", "Quarter"), ("AB40", "Widgets")]),
    ("Q1#2026 50%", &[("A1", "Escaped"), ("B2", "Name")]),
];

fn zip(entries: &[(&str, String)]) -> Vec<u8> {
    let mut zip = ArchiveWriter::new();
    for (name, text) in entries {
        zip.write_stored(name, text.as_bytes()).unwrap();
    }
    zip.finish().unwrap()
}

fn rels(entries: &[(&str, &str)]) -> String {
    let mut text = format!("<Relationships xmlns=\"{RELS}\">");
    for (number, (kind, target)) in entries.iter().enumerate() {
        write!(
            text,
            "<Relationship Id=\"rId{}\" Type=\"{REL}/{kind}\" Target=\"{target}\"/>",
            number + 1
        )
        .unwrap();
    }
    text + "</Relationships>"
}

fn column(cell: &str) -> (usize, usize) {
    let digits = cell.find(|c: char| c.is_ascii_digit()).unwrap();
    let column = cell[..digits]
        .bytes()
        .fold(0, |at, letter| at * 26 + usize::from(letter - b'A') + 1);
    (cell[digits..].parse().unwrap(), column)
}

fn xlsx(sheets: &[Sheet<'_>]) -> Vec<u8> {
    let mut book = format!("<workbook xmlns=\"{SHEET}\" xmlns:r=\"{REL}\"><sheets>");
    let mut targets = Vec::new();
    let mut parts = Vec::new();
    for (number, (name, cells)) in (1..).zip(sheets) {
        write!(
            book,
            "<sheet name=\"{name}\" sheetId=\"{number}\" r:id=\"rId{number}\"/>"
        )
        .unwrap();
        targets.push(format!("worksheets/sheet{number}.xml"));
        let mut data = format!("<worksheet xmlns=\"{SHEET}\"><sheetData>");
        for (cell, text) in *cells {
            let row = column(cell).0;
            let value = if text.parse::<f64>().is_ok() {
                format!("<c r=\"{cell}\"><v>{text}</v></c>")
            } else {
                format!("<c r=\"{cell}\" t=\"inlineStr\"><is><t>{text}</t></is></c>")
            };
            write!(data, "<row r=\"{row}\">{value}</row>").unwrap();
        }
        parts.push(data + "</sheetData></worksheet>");
    }
    let links: Vec<_> = targets
        .iter()
        .map(|to| ("worksheet", to.as_str()))
        .collect();
    let names: Vec<_> = targets.iter().map(|to| format!("xl/{to}")).collect();
    let mut entries = vec![
        (
            "_rels/.rels",
            rels(&[("officeDocument", "xl/workbook.xml")]),
        ),
        ("xl/workbook.xml", book + "</sheets></workbook>"),
        ("xl/_rels/workbook.xml.rels", rels(&links)),
    ];
    entries.extend(names.iter().map(String::as_str).zip(parts));
    zip(&entries)
}

fn ods(sheets: &[Sheet<'_>]) -> Vec<u8> {
    let mut body = String::new();
    for (name, cells) in sheets {
        write!(body, "<table:table table:name=\"{name}\">").unwrap();
        let (mut row, mut col) = (0, 0);
        for (cell, text) in *cells {
            let (to_row, to_col) = column(cell);
            if to_row != row {
                if row > 0 {
                    body.push_str("</table:table-row>");
                }
                if to_row > row + 1 {
                    write!(
                        body,
                        "<table:table-row table:number-rows-repeated=\"{}\"><table:table-cell table:number-columns-repeated=\"16384\"/></table:table-row>",
                        to_row - row - 1
                    )
                    .unwrap();
                }
                body.push_str("<table:table-row>");
                (row, col) = (to_row, 0);
            }
            if to_col > col + 1 {
                write!(
                    body,
                    "<table:table-cell table:number-columns-repeated=\"{}\"/>",
                    to_col - col - 1
                )
                .unwrap();
            }
            write!(
                body,
                "<table:table-cell office:value-type=\"string\"><text:p>{text}</text:p></table:table-cell>"
            )
            .unwrap();
            col = to_col;
        }
        if row > 0 {
            body.push_str("</table:table-row>");
        }
        body.push_str(
            "<table:table-row table:number-rows-repeated=\"1048000\"><table:table-cell table:number-columns-repeated=\"16384\"/></table:table-row></table:table>",
        );
    }
    ods_package(&body)
}

fn ods_package(tables: &str) -> Vec<u8> {
    let ns = "urn:oasis:names:tc:opendocument:xmlns";
    zip(&[
        (
            "mimetype",
            "application/vnd.oasis.opendocument.spreadsheet".to_owned(),
        ),
        (
            "content.xml",
            format!(
                "<office:document-content xmlns:office=\"{ns}:office:1.0\" xmlns:table=\"{ns}:table:1.0\" xmlns:text=\"{ns}:text:1.0\" office:version=\"1.3\"><office:body><office:spreadsheet>{tables}</office:spreadsheet></office:body></office:document-content>"
            ),
        ),
    ])
}

fn pptx(slides: &[(&str, &[&str])]) -> Vec<u8> {
    let ns = format!(
        "xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" xmlns:r=\"{REL}\""
    );
    let mut list = String::new();
    let mut targets = Vec::new();
    let mut parts = Vec::new();
    for (number, (title, paragraphs)) in (1..).zip(slides) {
        write!(
            list,
            "<p:sldId id=\"{}\" r:id=\"rId{number}\"/>",
            255 + number
        )
        .unwrap();
        targets.push(format!("slides/slide{number}.xml"));
        let shape = |kind: &str, text: &str| {
            format!(
                "<p:sp><p:nvSpPr><p:cNvPr id=\"2\" name=\"x\"/><p:cNvSpPr/><p:nvPr>{kind}</p:nvPr></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:p><a:r><a:t>{text}</a:t></a:r></a:p></p:txBody></p:sp>"
            )
        };
        let mut tree = shape("<p:ph type=\"title\"/>", title);
        for text in *paragraphs {
            tree += &shape("", text);
        }
        parts.push(format!(
            "<p:sld {ns}><p:cSld><p:spTree>{tree}</p:spTree></p:cSld></p:sld>"
        ));
    }
    let links: Vec<_> = targets.iter().map(|to| ("slide", to.as_str())).collect();
    let names: Vec<_> = targets.iter().map(|to| format!("ppt/{to}")).collect();
    let mut entries = vec![
        (
            "_rels/.rels",
            rels(&[("officeDocument", "ppt/presentation.xml")]),
        ),
        (
            "ppt/presentation.xml",
            format!("<p:presentation {ns}><p:sldIdLst>{list}</p:sldIdLst></p:presentation>"),
        ),
        ("ppt/_rels/presentation.xml.rels", rels(&links)),
    ];
    entries.extend(names.iter().map(String::as_str).zip(parts));
    zip(&entries)
}

fn numbered_docx(paragraphs: &[(&str, &str)]) -> Vec<u8> {
    let mut body = String::new();
    for (style, text) in paragraphs {
        let properties = match *style {
            "" => String::new(),
            "clause" => {
                "<w:pPr><w:numPr><w:ilvl w:val=\"1\"/><w:numId w:val=\"1\"/></w:numPr></w:pPr>"
                    .to_owned()
            }
            "item" => {
                "<w:pPr><w:numPr><w:ilvl w:val=\"2\"/><w:numId w:val=\"1\"/></w:numPr></w:pPr>"
                    .to_owned()
            }
            style => format!("<w:pPr><w:pStyle w:val=\"{style}\"/></w:pPr>"),
        };
        write!(body, "<w:p>{properties}<w:r><w:t>{text}</w:t></w:r></w:p>").unwrap();
    }
    let style = |level: usize| {
        format!(
            "<w:style w:type=\"paragraph\" w:styleId=\"Heading{0}\"><w:name w:val=\"heading {0}\"/><w:pPr><w:numPr><w:ilvl w:val=\"{1}\"/><w:numId w:val=\"1\"/></w:numPr><w:outlineLvl w:val=\"{1}\"/></w:pPr></w:style>",
            level,
            level - 1
        )
    };
    let level = |at: usize, format: &str, text: &str| {
        format!(
            "<w:lvl w:ilvl=\"{at}\"><w:start w:val=\"1\"/><w:numFmt w:val=\"{format}\"/><w:lvlText w:val=\"{text}\"/></w:lvl>"
        )
    };
    zip(&[
        (
            "_rels/.rels",
            rels(&[("officeDocument", "word/document.xml")]),
        ),
        (
            "word/document.xml",
            format!("<w:document xmlns:w=\"{WORD}\"><w:body>{body}</w:body></w:document>"),
        ),
        (
            "word/_rels/document.xml.rels",
            rels(&[("styles", "styles.xml"), ("numbering", "numbering.xml")]),
        ),
        (
            "word/styles.xml",
            format!(
                "<w:styles xmlns:w=\"{WORD}\">{}{}</w:styles>",
                style(1),
                style(2)
            ),
        ),
        (
            "word/numbering.xml",
            format!(
                "<w:numbering xmlns:w=\"{WORD}\"><w:abstractNum w:abstractNumId=\"0\"><w:multiLevelType w:val=\"multilevel\"/>{}{}{}</w:abstractNum><w:num w:numId=\"1\"><w:abstractNumId w:val=\"0\"/></w:num></w:numbering>",
                level(0, "decimal", "%1."),
                level(1, "decimal", "%1.%2"),
                level(2, "lowerLetter", "(%3)")
            ),
        ),
    ])
}

fn grep(work: &Work, words: &str) -> String {
    work.ok(&["index", "docs"]);
    let stored = work.ok(&["grep", words, "docs", "--index"]);
    assert_eq!(work.ok(&["grep", words, "docs"]), stored);
    stored
}

#[test]
fn hiding_one_slide_preserves_the_addresses_of_later_slides() {
    let work = Work::new();
    work.put(
        "deck.md",
        "# First\n\nOne\n\n# Hidden {.hidden}\n\nTwo\n\n# Last\n\nThree\n",
    );
    work.ok(&["deck.md", "-o", "deck.pptx"]);
    assert_eq!(work.ok(&["read", "deck.pptx#p3/b2"]), "Three\n");
    work.fails(&["read", "deck.pptx#p2"], 6);
}

#[test]
fn a_slide_has_a_page_address() {
    let work = Work::new();
    work.put(
        "docs/deck.pptx",
        pptx(&[
            ("Agenda", &["Welcome everyone"]),
            ("Budget", &["Costs rise", "Income doubles"]),
            ("Close", &["Questions"]),
        ]),
    );
    assert_eq!(grep(&work, "budget"), "docs/deck.pptx#p2/b1\tBudget\n");
    assert_eq!(
        grep(&work, "income doubles"),
        "docs/deck.pptx#p2/b3\tIncome doubles\n"
    );
    let slide = "## Budget\n\nCosts rise\n\nIncome doubles\n";
    assert_eq!(work.ok(&["read", "docs/deck.pptx#p2"]), slide);
    assert_eq!(work.ok(&["read", "docs/deck.pptx#page=2"]), slide);
    assert_eq!(work.ok(&["read", "docs/deck.pptx#p2/b1"]), "## Budget\n");
    assert_eq!(work.ok(&["read", "docs/deck.pptx#p2/b2"]), "Costs rise\n");
    let error = work.fails(&["read", "docs/deck.pptx#p4"], 6);
    assert!(
        error.contains("no part p4 with text. Its parts are p1/b1 to p3/b2."),
        "{error}"
    );
}

#[test]
fn an_address_of_a_different_format_family_names_the_correct_form() {
    let work = Work::new();
    work.put("deck.pptx", pptx(&[("Agenda", &["Welcome"])]));
    work.put("book.xlsx", xlsx(SALES));
    work.put("book.ods", ods(SALES));
    work.put("notes.md", "# Notes\n\nText.\n");
    for (address, hint) in [
        ("deck.pptx#b1", "`pN/bM`"),
        ("deck.pptx#Sheet1/A1:B2", "only on a spreadsheet"),
        ("notes.md#p1", "`bM` or `hNUMBER`"),
        ("notes.md#p1/b1", "`bM` or `hNUMBER`"),
        ("notes.md#Sheet1/A1:B2", "only on a spreadsheet"),
        ("book.xlsx#b1", "`SHEET/CELL:CELL`"),
        ("book.xlsx#p1", "`SHEET/CELL:CELL`"),
        ("book.xlsx#h4.2", "`SHEET/CELL:CELL`"),
        ("book.ods#b1", "`SHEET/CELL:CELL`"),
    ] {
        let error = work.fails(&["read", address], 6);
        assert!(error.contains(hint), "{address}: {error}");
    }
}

#[test]
fn a_row_of_a_sheet_has_a_cell_range_address() {
    for (name, book) in BOOKS {
        let work = Work::new();
        let path = format!("docs/{name}");
        work.put(&path, book(SALES));
        assert_eq!(
            grep(&work, "north"),
            format!("{path}#Sales/B3:D3\tNorth 10 early\n")
        );
        assert_eq!(
            grep(&work, "widgets"),
            format!("{path}#Sales Q1 2026/AB40:AB40\tWidgets\n")
        );
        assert_eq!(
            grep(&work, "escaped"),
            format!("{path}#Q1%232026 50%25/A1:A1\tEscaped\n")
        );
        assert_eq!(
            work.ok(&["grep", "sales", "docs", "--kind", "heading"]),
            format!("{path}#Sales/B2:D7\tSales\n")
        );
    }
}

#[test]
fn a_read_of_a_cell_range_gives_only_its_cells() {
    for (name, book) in BOOKS {
        let work = Work::new();
        work.put(name, book(SALES));
        for (range, text) in [
            ("Sales/B2:C3", "Region\tTotal\nNorth\t10\n"),
            ("Sales/C2:C2", "Total\n"),
            (
                "Sales/A1:XFD1048576",
                "Region\tTotal\t\nNorth\t10\tearly\nSouth\t20\tlate\n",
            ),
            ("Sales/C3:D7", "10\tearly\n20\tlate\n"),
            ("Sales Q1 2026/A1:B2", "Quarter\n"),
            ("Q1%232026 50%25/A1:B2", "Escaped\t\n\tName\n"),
            ("Q1%232026 50%/B2:B2", "Name\n"),
        ] {
            let address = format!("{name}#{range}");
            assert_eq!(work.ok(&["read", &address]), text, "{address}");
        }
        let error = work.fails(&["read", &format!("{name}#Sales/E1:F9")], 6);
        assert!(
            error.contains("Sales/E1:F9 holds no text. The cells with text are in Sales/B2:D7."),
            "{error}"
        );
        let error = work.fails(&["read", &format!("{name}#Empty/A1:B2")], 6);
        assert!(error.contains("The sheet Empty has no text."), "{error}");
        let error = work.fails(&["read", &format!("{name}#sales/A1:B2")], 6);
        assert!(
            error.contains(
                "no sheet sales. Its sheets are Sales, Empty, Sales Q1 2026, Q1#2026 50%."
            ),
            "{error}"
        );
    }
}

#[test]
fn a_read_of_a_book_names_each_sheet_with_text() {
    for (name, book) in BOOKS {
        let work = Work::new();
        work.put(
            name,
            book(&[
                ("One", &[("A1", "Item"), ("B1", "Price"), ("A3", "Tea")]),
                ("Two", &[("C9", "Last")]),
            ]),
        );
        assert_eq!(
            work.ok(&["read", name]),
            "## One\n\nItem\tPrice\nTea\t\n\n## Two\n\nLast\n"
        );
    }
}

#[test]
fn repeated_cells_of_an_ods_file_have_their_own_places() {
    let work = Work::new();
    work.put(
        "book.ods",
        ods_package(
            "<table:table table:name=\"S\"><table:table-header-rows><table:table-row><table:table-cell table:number-columns-repeated=\"2\"><text:p>a<text:s text:c=\"2\"/>b</text:p><text:p>c</text:p></table:table-cell><table:covered-table-cell/><table:table-cell office:value-type=\"float\" office:value=\"7\"/></table:table-row></table:table-header-rows><table:table-row-group><table:table-row table:number-rows-repeated=\"3\"><table:table-cell><office:annotation><text:p>note</text:p></office:annotation><text:p>x</text:p></table:table-cell></table:table-row></table:table-row-group></table:table>",
        ),
    );
    assert_eq!(work.ok(&["read", "book.ods#S/B1:D1"]), "a b c\t\t7\n");
    assert_eq!(work.ok(&["read", "book.ods#S/A3:A9"]), "x\nx\n");
    work.put(
        "bomb.ods",
        ods_package(
            "<table:table table:name=\"S\"><table:table-row table:number-rows-repeated=\"1048576\"><table:table-cell table:number-columns-repeated=\"16384\"><text:p>x</text:p></table:table-cell></table:table-row></table:table>",
        ),
    );
    let output = work.run(&["read", "bomb.ods#S/A1:A1"]);
    assert!(!output.status.success());
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(error.contains("cell limit"), "{error}");
}

fn ods_sheet(name: &str, rows: &str) -> String {
    format!("<table:table table:name=\"{name}\">{rows}</table:table>")
}

const EMPTY_ROWS: &str = "<table:table-row table:number-rows-repeated=\"1048576\"><table:table-cell table:number-columns-repeated=\"16384\"/></table:table-row>";

#[test]
fn repeated_empty_rows_of_an_ods_file_take_no_time() {
    let work = Work::new();
    let last = "<table:table-row table:number-rows-repeated=\"9\"><table:table-cell/></table:table-row><table:table-row><table:table-cell><text:p>end</text:p></table:table-cell></table:table-row>";
    work.put(
        "book.ods",
        ods_package(&(ods_sheet("Empty", EMPTY_ROWS).repeat(500) + &ods_sheet("Last", last))),
    );
    let start = Instant::now();
    assert_eq!(work.ok(&["read", "book.ods#Last/A10:A10"]), "end\n");
    let time = start.elapsed();
    if std::env::var_os("WEAVON_TIMING").is_some() {
        assert!(time < Duration::from_secs(2), "{time:?}");
    }
}

#[test]
fn an_ods_cell_with_an_empty_paragraph_shows_its_value() {
    let work = Work::new();
    work.put(
        "book.ods",
        ods_package(&ods_sheet(
            "S",
            "<table:table-row><table:table-cell office:value=\"7\"><text:p/></table:table-cell><table:table-cell office:string-value=\"two\nwords\"><text:p> </text:p></table:table-cell><table:table-cell office:value=\"8\"><text:p>eight</text:p></table:table-cell><table:table-cell office:string-value=\" \"><text:p/></table:table-cell></table:table-row>",
        )),
    );
    assert_eq!(
        work.ok(&["read", "book.ods#S/A1:D1"]),
        "7\ttwo words\teight\n"
    );
}

#[test]
fn a_changed_sheet_name_does_not_hide_a_sheet_with_that_name() {
    let work = Work::new();
    let row = |text: &str| {
        format!(
            "<table:table-row><table:table-cell><text:p>{text}</text:p></table:table-cell></table:table-row>"
        )
    };
    work.put(
        "docs/book.ods",
        ods_package(&(ods_sheet("Q1/Q2", &row("changed")) + &ods_sheet("Q1_Q2", &row("real")))),
    );
    assert_eq!(work.ok(&["read", "docs/book.ods#Q1_Q2/A1:A1"]), "real\n");
    assert_eq!(
        grep(&work, "changed"),
        "docs/book.ods#Q1_Q2 (1)/A1:A1\tchanged\n"
    );
    assert_eq!(
        work.ok(&["read", "docs/book.ods#Q1_Q2 (1)/A1:A1"]),
        "changed\n"
    );
}

#[test]
fn a_long_sheet_name_is_in_the_address_of_grep_and_read() {
    for (name, book) in BOOKS {
        for (sheet, address) in [
            ("a".repeat(3500), "a".repeat(3500)),
            ("#".repeat(1300), "%23".repeat(1300)),
        ] {
            let work = Work::new();
            let path = format!("docs/{name}");
            work.put(&path, book(&[(&sheet, &[("A1", "zebra")])]));
            let address = format!("{path}#{address}/A1:A1");
            assert_eq!(grep(&work, "zebra"), format!("{address}\tzebra\n"));
            assert_eq!(work.ok(&["read", &address]), "zebra\n");
        }
    }
}

#[test]
fn long_sheet_names_that_collide_do_not_damage_the_index() {
    let base = "A".repeat(4042);
    let kept: Vec<String> = (0..7)
        .map(|count| base.clone() + &" (10)".repeat(count))
        .collect();
    let changed = base.clone() + "/";
    let mut sheets: Vec<Sheet<'_>> = kept
        .iter()
        .map(|name| (name.as_str(), [("A1", "kept")].as_slice()))
        .collect();
    sheets.extend([
        ("Eight", [("A1", "kept")].as_slice()),
        ("Nine", &[("A1", "kept")]),
        (&changed, &[("XFD1048576", "zebra")]),
    ]);
    let work = Work::new();
    work.put("docs/ov3.xlsx", xlsx(&sheets));
    work.ok(&["index", "docs"]);
    let found = grep(&work, "zebra");
    let address = found.strip_suffix("\tzebra\n").unwrap();
    assert!(
        address.ends_with(" (11)/XFD1048576:XFD1048576"),
        "{address}"
    );
    assert_eq!(work.ok(&["read", address]), "zebra\n");
    let again: serde_json::Value =
        serde_json::from_str(&work.ok(&["index", "docs", "--json"])).unwrap();
    assert_eq!(again["unchanged"], 1, "{again}");
    assert_eq!(again["failed"], serde_json::json!([]), "{again}");
}

const CONTRACT: &str = "\
# 1 Parties

The buyer and the seller. See 4.2 for the payment.

# 2 Terms

## 2.1 Start

Starts now.

## 2.10 End

Ends later.

# 4. Money

## 4.1 Price

The price is fixed.

## 4.2. Payment

Pay in 30 days.

### 4.2.1 Late fees

Fees apply.

## 4.3 Tax

Tax is extra.

# 5 Law

Local law applies.

# Annex

## A.1 Forms

No forms.
";

const PAYMENT: &str = "Payment\n\nPay in 30 days.\n\n## 4.2.1 Late fees\n\nFees apply.\n";

#[test]
fn a_heading_number_reads_its_section() {
    let work = Work::new();
    work.put("contract.md", CONTRACT);
    work.ok(&["contract.md", "-o", "contract.docx"]);
    work.ok(&["contract.md", "-o", "contract.html"]);
    for name in ["contract.md", "contract.docx", "contract.html"] {
        let read = |part: &str| work.ok(&["read", &format!("{name}#{part}")]);
        assert_eq!(read("h4.2"), format!("## 4.2. {PAYMENT}"), "{name}");
        assert_eq!(read("h2.1"), "## 2.1 Start\n\nStarts now.\n");
        assert_eq!(read("h2.10"), "## 2.10 End\n\nEnds later.\n");
        assert_eq!(read("h4.2.1"), "## 4.2.1 Late fees\n\nFees apply.\n");
        let money = read("h4");
        assert!(money.starts_with("## 4. Money\n\n## 4.1 Price"), "{money}");
        assert!(money.ends_with("Tax is extra.\n"), "{money}");
        let error = work.fails(&["read", &format!("{name}#h4.4")], 6);
        assert!(
            error.contains("no heading or clause with the number 4.4"),
            "{error}"
        );
    }
}

#[test]
fn a_heading_number_reads_its_section_of_a_pdf() {
    let work = Work::new();
    work.put("contract.md", CONTRACT);
    work.ok(&["contract.md", "-o", "contract.pdf"]);
    let text = work.ok(&["read", "contract.pdf#h4.2"]);
    assert!(text.contains("Pay in 30 days."), "{text}");
    assert!(text.contains("Fees apply."), "{text}");
    assert!(!text.contains("Tax"), "{text}");
    assert!(!text.contains("The price is fixed."), "{text}");
}

#[test]
fn a_heading_number_with_two_matches_lists_each_candidate() {
    let work = Work::new();
    let text = "# 1 Body\n\n## 1.1 Scope\n\nBody scope.\n\n# Schedule\n\n## 1.1 Scope\n\nSchedule scope.\n";
    work.put("contract.md", text);
    let error = work.fails(&["read", "contract.md#h1.1"], 6);
    assert!(
        error.contains(
            "2 headings or clauses with the number 1.1. Read contract.md#b2 or contract.md#b5."
        ),
        "{error}"
    );
    work.put(
        "deck.pptx",
        pptx(&[
            ("1.1 Scope", &["One"]),
            ("Other", &[]),
            ("1.1 Scope", &["Two"]),
        ]),
    );
    let error = work.fails(&["read", "deck.pptx#h1.1"], 6);
    assert!(
        error.contains("Read deck.pptx#p1/b1 or deck.pptx#p3/b1."),
        "{error}"
    );
}

#[test]
fn a_paragraph_that_starts_with_its_number_is_a_clause() {
    let work = Work::new();
    work.put(
        "nda.txt",
        "4.1 Price. The price is fixed. See 4.2 for the payment.\n\n4.2 Payment. Pay in 30 days.\n\nA bank transfer is enough.\n\n4.2.1 Fees apply.\n\n4.3 Tax. Tax is extra.\n\n4.3 million people read this.\n",
    );
    assert_eq!(
        work.ok(&["read", "nda.txt#h4.2"]),
        "4.2 Payment. Pay in 30 days.\n\nA bank transfer is enough.\n\n4.2.1 Fees apply.\n"
    );
    assert_eq!(
        work.ok(&["read", "nda.txt#h4.3"]),
        "4.3 Tax. Tax is extra.\n\n4.3 million people read this.\n"
    );
}

#[test]
fn a_clause_ends_at_the_next_clause_that_is_not_a_part_of_it() {
    let work = Work::new();
    for next in ["4.3 Tax.", "4.3.1 Tax.", "5. Term.", "1.1 Schedule."] {
        work.put(
            "nda.html",
            format!("<p>4.2 Payment.<p>4.2.1 Fees.<p>1. By card.<p>{next}<p>The end."),
        );
        assert_eq!(
            work.ok(&["read", "nda.html#h4.2"]),
            "4.2 Payment.\n\n4.2.1 Fees.\n\n1. By card.\n",
            "{next}"
        );
    }
}

#[test]
fn a_line_of_the_table_of_contents_is_not_a_second_clause() {
    let work = Work::new();
    work.put(
        "contract.md",
        "1.1 Scope ........ 3\n\n1.2 Price 4\n\n# 1 Body\n\n## 1.1 Scope\n\nThe scope.\n\n## 1.2 Price\n\nThe price.\n",
    );
    assert_eq!(
        work.ok(&["read", "contract.md#h1.1"]),
        "## 1.1 Scope\n\nThe scope.\n"
    );
    assert_eq!(
        work.ok(&["read", "contract.md#h1.2"]),
        "## 1.2 Price\n\nThe price.\n"
    );
}

#[test]
fn a_body_sentence_with_a_number_is_not_a_second_match_of_a_heading() {
    let work = Work::new();
    for body in [
        "4.2 Payment terms are described below.",
        "Clause 4.2: Payment is final.",
        "4.2. Payment is final.",
        "4.2 Payment",
    ] {
        let text = format!(
            "# 4 Money\n\n## 4.2 Payment\n\nPay in 30 days.\n\n{body}\n\n# 5 Law\n\nDone.\n"
        );
        work.put("contract.md", text);
        assert_eq!(
            work.ok(&["read", "contract.md#h4.2"]),
            format!("## 4.2 Payment\n\nPay in 30 days.\n\n{body}\n")
        );
        work.ok(&["contract.md", "-o", "contract.pdf"]);
        let text = work.ok(&["read", "contract.pdf#h4.2"]);
        assert!(text.contains("Pay in 30 days."), "{body}: {text}");
        assert!(!text.contains("Done."), "{body}: {text}");
    }
}

#[test]
fn a_body_sentence_with_a_number_is_not_a_clause_of_a_document_with_headings() {
    let work = Work::new();
    for text in [
        "# Terms\n\n4.2 Payment is due in 30 days.\n",
        "# 4 Money\n\n## 4.1 Price\n\nThe price is fixed.\n\n4.2 Payment terms are in the annex.\n",
    ] {
        work.put("contract.md", text);
        let error = work.fails(&["read", "contract.md#h4.2"], 6);
        assert!(
            error.contains("no heading or clause with the number 4.2"),
            "{error}"
        );
    }
}

#[test]
fn the_clauses_of_a_document_with_headings_have_their_numbers() {
    let work = Work::new();
    for (text, part, clause) in [
        (
            "# Agreement\n\n4.1 The price is fixed.\n\n4.2 The buyer pays.\n\n4.3 Tax is extra.\n",
            "h4.2",
            "4.2 The buyer pays.\n",
        ),
        (
            "# 4 Money\n\n4.2 The buyer pays.\n\n# 5 Law\n",
            "h4.2",
            "4.2 The buyer pays.\n",
        ),
        (
            "# 4 Money\n\n## 4.1 Price\n\n4.1.1 The price is fixed.\n\n## 4.2 Tax\n",
            "h4.1.1",
            "4.1.1 The price is fixed.\n",
        ),
        (
            "# Agreement\n\n4.2. The buyer pays.\n\n# Annex\n",
            "h4.2",
            "4.2. The buyer pays.\n",
        ),
    ] {
        work.put("contract.md", text);
        assert_eq!(work.ok(&["read", &format!("contract.md#{part}")]), clause);
    }
}

#[test]
fn a_clause_with_a_mark_can_start_with_a_small_letter() {
    let work = Work::new();
    work.put(
        "nda.txt",
        "4.1. price is fixed.\n\n4.2. payment shall be made.\n\n4.2 kg of paper.\n\n4.3. tax applies.\n",
    );
    assert_eq!(
        work.ok(&["read", "nda.txt#h4.2"]),
        "4.2. payment shall be made.\n\n4.2 kg of paper.\n"
    );
}

#[test]
fn a_clause_holds_each_item_of_its_numbered_list() {
    let work = Work::new();
    for next in ["1.2 Tax.", "2. Term.<p>2.1 Start.", "<h1>2 Term</h1>"] {
        work.put(
            "nda.html",
            format!("<p>1.1 Payment.<p>1. By card.<p>2. By check.<p>3. In cash.<p>{next}"),
        );
        assert_eq!(
            work.ok(&["read", "nda.html#h1.1"]),
            "1.1 Payment.\n\n1. By card.\n\n2. By check.\n\n3. In cash.\n",
            "{next}"
        );
    }
    work.put(
        "nda.html",
        "<p>4294967295.1 Payment.<p>4294967295. By card.<p>1. By check.",
    );
    assert_eq!(
        work.ok(&["read", "nda.html#h4294967295.1"]),
        "4294967295.1 Payment.\n\n4294967295. By card.\n\n1. By check.\n"
    );
    for text in [
        "<p>1.1 Payment.<p>2. Term.",
        "<p>1.1 Payment.<p>2. Term.<p>2.1 Start.",
    ] {
        work.put("nda.html", text);
        assert_eq!(work.ok(&["read", "nda.html#h1.1"]), "1.1 Payment.\n");
    }
    work.put(
        "nda.html",
        "<p>1.1 Payment.<p>1. By card.<p>2. Term.<p>2.1 Start.",
    );
    assert_eq!(
        work.ok(&["read", "nda.html#h1.1"]),
        "1.1 Payment.\n\n1. By card.\n"
    );
}

#[test]
fn a_contents_line_with_a_page_number_is_not_a_clause() {
    let work = Work::new();
    for (line, title) in [
        ("1.1 Scope ........ iv", "1.1 Scope"),
        ("1.1 Scope ........ 3", "1.1. Scope"),
        ("1.1. Scope iv", "1.1 Scope"),
        ("1.1 Scope … XII", "1.1 Scope:"),
    ] {
        work.put(
            "contract.md",
            format!("{line}\n\n# 1 Body\n\n## {title}\n\nReal scope.\n"),
        );
        assert_eq!(
            work.ok(&["read", "contract.md#h1.1"]),
            format!("## {title}\n\nReal scope.\n"),
            "{line}"
        );
    }
    work.put(
        "contract.txt",
        "1.1 Scope ........ iv\n\n1.2 Price . . . . 12\n\n1.1 Scope. The scope.\n\n1.2 Price. The price.\n",
    );
    assert_eq!(
        work.ok(&["read", "contract.txt#h1.1"]),
        "1.1 Scope. The scope.\n"
    );
    assert_eq!(
        work.ok(&["read", "contract.txt#h1.2"]),
        "1.2 Price. The price.\n"
    );
}

#[test]
fn a_number_that_word_counts_is_a_number_of_the_document() {
    let work = Work::new();
    work.put(
        "docs/contract.docx",
        numbered_docx(&[
            ("Heading1", "Parties"),
            ("", "The buyer and the seller."),
            ("Heading1", "Payment"),
            ("Heading2", "Price"),
            ("", "The price is fixed."),
            ("Heading2", "Invoices"),
            ("", "Send each invoice by mail."),
            ("Heading1", "Duties"),
            ("clause", "The seller ships the goods."),
            ("clause", "The buyer inspects the goods."),
            ("item", "within ten days"),
            ("item", "at the port"),
            ("clause", "The buyer signs."),
            ("Heading1", "Law"),
        ]),
    );
    assert_eq!(
        work.ok(&["read", "docs/contract.docx#h2.2"]),
        "## 2.2 Invoices\n\nSend each invoice by mail.\n"
    );
    assert_eq!(
        work.ok(&["read", "docs/contract.docx#h3.2"]),
        "3.2 The buyer inspects the goods.\n(a) within ten days\n(b) at the port\n"
    );
    assert_eq!(
        grep(&work, "invoices"),
        "docs/contract.docx#b6\t2.2 Invoices\n"
    );
}

#[cfg(feature = "office-edit")]
#[test]
fn a_numbered_clause_edits_only_its_native_paragraphs() {
    let work = Work::new();
    work.put(
        "contract.docx",
        numbered_docx(&[
            ("Heading1", "Terms"),
            ("clause", "Due $50,000"),
            ("clause", "Due $50,000"),
            ("item", r"pay \$ today"),
            ("clause", "Due $50,000"),
        ]),
    );
    let read = |path| {
        let json = work.ok(&["read", path, "--json"]);
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        value["editable_text"].as_str().unwrap().to_owned()
    };
    assert_eq!(read("contract.docx#h1.2"), "Due $50,000\n\npay \\$ today");
    work.ok(&[
        "edit",
        "replace-text",
        "contract.docx#h1.2",
        "--find",
        "$50,000",
        "--replace",
        "€70",
        "-o",
        "changed.docx",
    ]);
    work.ok(&[
        "edit",
        "replace-text",
        "changed.docx",
        "--at",
        "h1.2",
        "--find",
        r"\$",
        "--replace",
        "£",
        "-o",
        "paid.docx",
    ]);
    assert_eq!(read("paid.docx#h1.1"), "Due $50,000");
    assert_eq!(read("paid.docx#h1.2"), "Due €70\n\npay £ today");
    assert_eq!(read("paid.docx#h1.3"), "Due $50,000");
}

#[test]
fn each_address_of_grep_is_an_input_of_read() {
    let work = Work::new();
    let text = "# 1 Alpha\n\nThe zebra runs.\n\n# 2 Beta\n\n- one zebra\n- two\n";
    work.put("docs/a.md", text);
    work.put("docs/q#1 50%.md", text);
    work.put("docs/rows.csv", "Name,Count\nzebra,4\n");
    for to in ["docs/a.docx", "docs/a.pdf", "docs/a.html", "docs/a.odt"] {
        work.ok(&["docs/a.md", "-o", to]);
    }
    work.put(
        "docs/deck.pptx",
        pptx(&[("Intro", &[]), ("Animals", &["A zebra slide"])]),
    );
    for (name, book) in BOOKS {
        work.put(
            &format!("docs/{name}"),
            book(&[("Q1#2026 50%", &[("C4", "zebra"), ("F4", "9")])]),
        );
    }
    let found = grep(&work, "zebra");
    assert_eq!(found.lines().count(), 10, "{found}");
    for line in found.lines() {
        let (address, snippet) = line.split_once('\t').unwrap();
        let read = work.ok(&["read", address]);
        let words: Vec<&str> = read.split_whitespace().collect();
        assert_eq!(words.join(" "), snippet, "{address}");
    }
}

#[test]
fn read_accepts_and_refuses_the_addresses_of_each_other_interface() {
    let parity = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../weavon-c/tests/parity");
    let table = std::fs::read(parity.join("expected/addresses.json")).unwrap();
    let table: serde_json::Value = serde_json::from_slice(&table).unwrap();
    let work = Work::new();
    for (fixture, expected) in table.as_object().unwrap() {
        let source = format!("addresses/{fixture}");
        work.put(&source, std::fs::read(parity.join(&source)).unwrap());
        for (address, expected) in expected["read"].as_object().unwrap() {
            if address.contains('#') {
                continue;
            }
            let input = format!("{source}#{address}");
            let Some(error) = expected["error"].as_str() else {
                let text = work.ok(&["read", &input]);
                let is_cell_range = address.contains(':');
                if is_cell_range {
                    assert_eq!(text.trim_end_matches('\n'), expected["text"], "{input}");
                }
                continue;
            };
            let refused = work.fails(&["read", &input], 6);
            let names_the_file = !error.starts_with("the document");
            if names_the_file {
                assert_eq!(
                    refused,
                    format!("{error} Run weavon inspect to list nearby addresses.\n"),
                    "{input}"
                );
            }
        }
    }
}
