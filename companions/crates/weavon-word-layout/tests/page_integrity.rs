//! Each letter shows once, on the page, and above the notes. The inputs are the smallest ones that
//! a generator of random documents found.
pub mod common;
use common::*;
use weavon_flow::Sp;
use weavon_word_layout::*;

fn notes(items: &[&str]) -> String {
    let notes = items.iter().enumerate();
    let notes: String = notes
        .map(|(i, text)| format!(r#"<w:footnote w:id="{}">{}</w:footnote>"#, i + 1, p(text)))
        .collect();
    format!(r#"<w:footnotes xmlns:w="{W}">{notes}</w:footnotes>"#)
}
fn with_notes(body: &str, items: &[&str]) -> WordLayoutResult {
    render(&doc(
        body,
        &mode(15),
        &[("word/footnotes.xml", &notes(items))],
    ))
}
fn noted(before: &str, id: usize, after: &str) -> String {
    format!(
        r#"<w:p><w:r><w:t>{before}</w:t></w:r><w:r><w:footnoteReference w:id="{id}"/></w:r><w:r><w:t>{after}</w:t></w:r></w:p>"#
    )
}
fn cell(content: &str) -> String {
    format!("<w:tbl><w:tr><w:tc>{content}<w:p/></w:tc></w:tr></w:tbl>")
}
fn continuous(w: i64, h: i64) -> String {
    let kind = r#"<w:sectPr><w:type w:val="continuous"/>"#;
    page(w, h).replace("<w:sectPr>", kind)
}
/// The text of a kind of atoms without its spaces.
fn shown(r: &WordLayoutResult, kind: AtomKind) -> String {
    let own = r.atoms.iter().filter(|a| a.kind == kind);
    own.flat_map(|a| a.text.split_whitespace()).collect()
}
fn overflow(r: &WordLayoutResult) -> u64 {
    r.replay.pages.iter().map(|page| page.overflow_boxes).sum()
}
/// The top and the bottom of the atoms of a kind on a page.
fn extent(r: &WordLayoutResult, page: u64, kind: AtomKind) -> (i64, i64) {
    let own = r.atoms.iter().filter(|a| a.page == page && a.kind == kind);
    own.fold((i64::MAX, i64::MIN), |(top, bottom), a| {
        let end = a.bbox.bottom().unwrap().0;
        (top.min(a.bbox.y.0), bottom.max(end))
    })
}

#[test]
fn a_note_leaves_room_for_the_line_that_stays_with_its_reference() {
    let note = "nnnnn ".repeat(20);
    let body = format!("{}{}", noted("aaaaa", 1, " bbbbb ccccc"), page(80, 80));
    let r = with_notes(&body, &[note.trim()]);
    assert_eq!(overflow(&r), 0);
    assert_eq!(r.replay.lines[1].page, 1);
    assert!(extent(&r, 1, AtomKind::Text).1 <= extent(&r, 1, AtomKind::Footnote).0);
    assert_eq!(shown(&r, AtomKind::Footnote), "n".repeat(100));
}

#[test]
fn a_note_goes_on_at_the_same_letter_in_a_wider_column() {
    let words: Vec<String> = (0..60).map(|i| format!("n{i}")).collect();
    let next = page(200, 80);
    let first = page(60, 80);
    let body = format!(
        "{}<w:p><w:pPr>{first}</w:pPr></w:p>{}{next}",
        noted("a", 1, ""),
        p("b")
    );
    let r = with_notes(&body, &[&words.join(" ")]);
    assert_eq!(shown(&r, AtomKind::Footnote), words.concat());
    let widest = |page: u64| {
        let own = r.atoms.iter().filter(|a| a.page == page);
        let own = own.filter(|a| a.kind == AtomKind::Footnote && a.text != " ");
        own.map(|a| a.bbox.right().unwrap().0).max().unwrap()
    };
    assert!(widest(1) <= 60 * PT && widest(2) > 150 * PT);
}

#[test]
fn notes_of_two_sections_on_one_page_keep_their_order_and_their_room() {
    let columns = page(200, 100).replace("</w:sectPr>", r#"<w:cols w:num="2"/></w:sectPr>"#);
    let next = continuous(200, 100);
    let body = format!(
        "{}<w:p><w:pPr>{columns}</w:pPr></w:p>{}{}{next}",
        noted("a", 1, ""),
        noted("b", 2, ""),
        p("c").repeat(6)
    );
    let r = with_notes(&body, &["first", "second"]);
    assert_eq!(shown(&r, AtomKind::Footnote), "firstsecond");
    let top = |c: &str| {
        let own = r.atoms.iter().filter(|a| a.kind == AtomKind::Footnote);
        own.filter(|a| a.text == c)
            .map(|a| a.bbox.y.0)
            .max()
            .unwrap()
    };
    assert!(extent(&r, 1, AtomKind::Text).1 <= top("f"));
    assert!(top("f") + 12 * PT <= top("o"));
}

#[test]
fn a_note_in_a_repeated_header_row_shows_once() {
    let header = format!(
        "<w:tr><w:trPr><w:tblHeader/></w:trPr><w:tc>{}</w:tc></w:tr>",
        noted("head", 1, "")
    );
    let row = format!("<w:tr><w:tc>{}</w:tc></w:tr>", p("row"));
    let table = format!("<w:tbl>{header}{}</w:tbl>{}", row.repeat(12), page(200, 90));
    let r = with_notes(&table, &["note"]);
    assert!(r.replay.pages.len() > 1);
    assert_eq!(shown(&r, AtomKind::Footnote), "note");
}

#[test]
fn a_nested_table_with_a_note_splits_when_the_note_takes_the_room() {
    let inner = cell(&format!("{}{}", noted("a", 1, ""), p("b")));
    let body = format!("{}{}", cell(&inner), page(200, 20));
    let r = with_notes(&body, &["note"]);
    let at = |c: &str| r.atoms.iter().find(|a| a.text.contains(c)).unwrap().page;
    assert!(at("a") < at("b"));
    assert_eq!(overflow(&r), 0);
}

#[test]
fn a_nested_row_that_waits_for_the_next_page_shows_once() {
    let whole = "<w:trPr><w:cantSplit/></w:trPr>";
    let inner = format!(
        "<w:tbl><w:tr><w:tc>{}</w:tc></w:tr><w:tr>{whole}<w:tc>{}</w:tc></w:tr></w:tbl>",
        p("one"),
        p("tall").repeat(6)
    );
    let merged = |kind: &str| format!("<w:tcPr><w:vMerge {kind}/></w:tcPr>");
    let body = format!(
        "<w:tbl><w:tr><w:tc>{}{inner}</w:tc><w:tc>{}</w:tc></w:tr><w:tr><w:tc>{}</w:tc></w:tr></w:tbl>{}",
        merged(r#"w:val="restart""#),
        p("side").repeat(7),
        merged(""),
        page(200, 65)
    );
    let text = shown(&run(&body, &mode(15)), AtomKind::Cell);
    let count = |word: &str| text.matches(word).count();
    assert_eq!((count("one"), count("tall"), count("side")), (1, 6, 7));
}

#[test]
fn the_space_below_a_split_nested_table_takes_room() {
    let spaced =
        r#"<w:p><w:pPr><w:spacing w:before="400"/></w:pPr><w:r><w:t>below</w:t></w:r></w:p>"#;
    let (first, second) = (cell(&p("line").repeat(6)), cell(&p("last")));
    let content = format!("{first}{spaced}{second}");
    let r = run(&format!("{}{}", cell(&content), page(200, 62)), &mode(15));
    for page in &r.replay.pages {
        assert!(extent(&r, page.page, AtomKind::Cell).1 <= page.height_sp.0);
    }
    assert_eq!(overflow(&r), 0);
}

#[test]
fn text_that_an_exact_row_hides_counts_as_overflow() {
    let height = r#"<w:trPr><w:trHeight w:val="240" w:hRule="exact"/></w:trPr>"#;
    let rows = |lines: usize| {
        let content = p("x").repeat(lines);
        let body = format!("<w:tbl><w:tr>{height}<w:tc>{content}</w:tc></w:tr></w:tbl>");
        overflow(&run(&body, &mode(15)))
    };
    assert_eq!((rows(1), rows(3)), (0, 1));
}

#[test]
fn the_empty_paragraph_before_a_continuous_section_takes_no_line() {
    let next = page(200, 200).replace("<w:sectPr>", r#"<w:sectPr><w:type w:val="continuous"/>"#);
    let body = format!("{}<w:p><w:pPr>{next}</w:pPr></w:p>{}{next}", p("a"), p("b"));
    let r = run(&body, &mode(15));
    let y = |c: &str| r.atoms.iter().find(|a| a.text == c).unwrap().bbox.y.0;
    assert!((y("b") - y("a") - 12 * PT).abs() < PT / 4);
}

#[test]
fn a_column_that_fits_its_text_does_not_break_a_word() {
    for word in ["side", "tall", "abcdefg", "abcdefghijk"] {
        let r = run(&cell(&p(word)), &mode(15));
        let row = r.atoms.iter().find(|a| a.kind == AtomKind::Table).unwrap();
        assert_eq!(row.bbox.height.0 / PT, 24, "{word}");
    }
}

#[test]
fn a_table_place_without_attributes_does_not_float() {
    let plain = table(false, 2, 20);
    let empty = plain.replace("<w:tblPr>", "<w:tblPr><w:tblpPr/>");
    let atoms = |table: &str| {
        let r = run(
            &format!("{table}{}{}", p("after"), page(200, 200)),
            &mode(15),
        );
        let own = r.atoms.iter().map(|a| (a.kind, a.bbox, a.text.clone()));
        own.collect::<Vec<_>>()
    };
    assert_eq!(atoms(&empty), atoms(&plain));
}

#[test]
fn a_nested_row_with_a_least_height_ends_in_its_room() {
    let height = r#"<w:trPr><w:trHeight w:val="600" w:hRule="atLeast"/></w:trPr>"#;
    let inner = format!(
        "<w:tbl><w:tr/><w:tr>{height}<w:tc>{}</w:tc></w:tr></w:tbl>",
        p("x")
    );
    let header = format!(
        "<w:tr><w:trPr><w:tblHeader/></w:trPr><w:tc>{}</w:tc></w:tr>",
        p("head").repeat(3)
    );
    let body = format!(
        "<w:tbl>{header}<w:tr><w:tc>{}<w:p/></w:tc></w:tr></w:tbl>{}",
        cell(&inner),
        page(200, 62)
    );
    let r = run(&body, &mode(15));
    for page in &r.replay.pages {
        assert!(extent(&r, page.page, AtomKind::Table).1 <= page.height_sp.0);
    }
    assert_eq!(overflow(&r), 0);
}

/// Lines of a height on a page. All lengths are in twips, and `margin` is above and below the body.
#[derive(Clone, Copy)]
struct Sheet {
    line: i64,
    lines: usize,
    body: i64,
    margin: i64,
}
/// The number of lines on each page and the overflow count. The lines are paragraphs of their own,
/// or with `joined` the lines of one paragraph.
fn exact_lines(sheet: Sheet, joined: bool, grid_600dpi: bool) -> (Vec<u64>, u64) {
    let Sheet {
        line,
        lines,
        body,
        margin,
    } = sheet;
    let height = body + 2 * margin;
    let rules = format!(
        r#"<w:pPr><w:widowControl w:val="0"/><w:spacing w:line="{line}" w:lineRule="exact"/></w:pPr>"#
    );
    let text = if joined {
        let breaks = "<w:br/>".repeat(lines - 1);
        format!("<w:p>{rules}<w:r>{breaks}<w:t>a</w:t></w:r></w:p>")
    } else {
        format!("<w:p>{rules}</w:p>").repeat(lines)
    };
    let page = format!(
        r#"<w:sectPr><w:pgSz w:w="4000" w:h="{height}"/><w:pgMar w:top="{margin}" w:bottom="{margin}" w:left="0" w:right="0" w:header="0" w:footer="0"/></w:sectPr>"#
    );
    let config = WordLayoutConfig {
        grid_600dpi,
        ..WordLayoutConfig::default()
    };
    let bytes = doc(&format!("{text}{page}"), &mode(15), &[]);
    let r = layout_docx(
        &bytes,
        &config,
        &mut Metrics,
        &mut Shapes,
        &mut default_fuel(),
    )
    .unwrap();
    let pages = r.replay.pages.iter().map(|page| page.line_count);
    (pages.collect(), overflow(&r))
}

#[test]
fn two_lines_that_end_on_a_half_dot_stay_on_their_page() {
    let sheet = |body| Sheet {
        line: 207,
        lines: 2,
        body,
        margin: 0,
    };
    for grid in [true, false] {
        assert_eq!(exact_lines(sheet(414), false, grid), (vec![2], 0), "{grid}");
        let short = exact_lines(sheet(408), false, grid);
        assert_eq!(short, (vec![1, 1], 0), "{grid}");
    }
}

#[test]
fn lines_that_fill_the_page_exactly_stay_on_it() {
    for grid in [true, false] {
        let mut cases = 0;
        let mut spills = Vec::new();
        for line in 200..=400 {
            for lines in 2..=30 {
                cases += 1;
                let sheet = Sheet {
                    line,
                    lines,
                    body: line * lines as i64,
                    margin: 0,
                };
                let pages = exact_lines(sheet, false, grid);
                if pages != (vec![lines as u64], 0) {
                    spills.push((line, lines, pages));
                }
            }
        }
        println!("grid_600dpi {grid}: {} / {cases} spills", spills.len());
        assert_eq!((cases, spills), (5829, Vec::new()), "{grid}");
    }
}

/// One dot is 2.4 twips, and a half dot rounds up. The text of these lines ends where the line
/// ends. Below a higher line Word lets the space under the text leave the page.
#[test]
fn a_page_holds_the_lines_that_end_on_its_last_dot() {
    let dot = |twips: i64| (twips * 10 + 12) / 24;
    let mut wrong = Vec::new();
    for joined in [false, true] {
        for margin in [0, 1, 3, 721] {
            for line in 200..=220 {
                for fill in 2..=14 {
                    for less in 0..=3 {
                        let body = line * fill - less;
                        let last = dot(margin + body);
                        let ends = (1..=fill).map(|n| dot(margin + n * line));
                        let fit = ends.filter(|&end| end <= last).count();
                        let sheet = Sheet {
                            line,
                            lines: fill as usize + 1,
                            body,
                            margin,
                        };
                        let (pages, _) = exact_lines(sheet, joined, true);
                        if pages[0] != fit as u64 {
                            wrong.push((joined, margin, line, fill, less, fit, pages));
                        }
                    }
                }
            }
        }
    }
    let first = &wrong[..wrong.len().min(8)];
    assert!(wrong.is_empty(), "{} {first:?}", wrong.len());
}

#[test]
fn text_and_a_note_that_fill_the_page_exactly_stay_on_it() {
    let rules = |line: i64| {
        format!(
            r#"<w:pPr><w:widowControl w:val="0"/><w:spacing w:line="{line}" w:lineRule="exact"/></w:pPr>"#
        )
    };
    let pages = |line: i64, note: i64, lines: i64, less: i64, grid_600dpi: bool| {
        let own = rules(note);
        let notes = format!(
            r#"<w:footnotes xmlns:w="{W}"><w:footnote w:type="separator" w:id="0"><w:p>{own}</w:p></w:footnote><w:footnote w:id="1"><w:p>{own}<w:r><w:t>n</w:t></w:r></w:p></w:footnote></w:footnotes>"#
        );
        let own = rules(line);
        let text = format!("<w:p>{own}</w:p>").repeat(lines as usize - 1);
        let height = line * lines + 2 * note - less;
        let body = format!(
            r#"{text}<w:p>{own}<w:r><w:footnoteReference w:id="1"/></w:r></w:p><w:sectPr><w:pgSz w:w="4000" w:h="{height}"/><w:pgMar w:top="0" w:bottom="0" w:left="0" w:right="0" w:header="0" w:footer="0"/></w:sectPr>"#
        );
        let config = WordLayoutConfig {
            grid_600dpi,
            ..WordLayoutConfig::default()
        };
        let bytes = doc(&body, &mode(15), &[("word/footnotes.xml", &notes)]);
        let fuel = &mut default_fuel();
        let r = layout_docx(&bytes, &config, &mut Metrics, &mut Shapes, fuel).unwrap();
        (r.replay.pages.len(), overflow(&r))
    };
    for grid in [true, false] {
        let mut wrong = Vec::new();
        for line in 200..=220 {
            for note in 200..=220 {
                for lines in 2..=4 {
                    let full = pages(line, note, lines, 0, grid);
                    let short = pages(line, note, lines, 6, grid);
                    if (full, short) != ((1, 0), (2, 0)) {
                        wrong.push((line, note, lines, full, short));
                    }
                }
            }
        }
        let first = &wrong[..wrong.len().min(8)];
        assert!(wrong.is_empty(), "{grid} {} {first:?}", wrong.len());
    }
}

/// 414 twips are 172.5 dots, and a half dot rounds up.
#[test]
fn the_first_line_starts_on_the_dot_of_the_top_margin() {
    let page = page(200, 200).replace(r#"w:top="0""#, r#"w:top="414""#);
    let r = run(&format!("{}{page}", p("a")), &mode(15));
    let dot = |dots: i64| Sp((dots * PT * 72 + 300) / 600);
    assert_eq!(r.replay.lines[0].y_top_sp, dot(173));
}
