//! The locator parser gives the result of each test vector of
//! `docs/adr/0002-locators.md`, and each printed locator reads back as the
//! same locator.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "a broken vector table or a failed case stops the test"
)]

use std::num::NonZeroU32;

use weavon_core::locator::{
    BlockNo, Cell, CellRange, Clause, ColNo, FormatFamily, Loc, Locator, LocatorError, PageNo,
    Part, PlainPath, RowNo, SheetName,
};

const RECORD: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../docs/adr/0002-locators.md"
));

struct Vector {
    input: String,
    path: String,
    part: String,
    error: String,
}

fn vectors() -> Vec<Vector> {
    let lines: Vec<&str> = RECORD.lines().map(str::trim).collect();
    let header = lines
        .iter()
        .position(|line| *line == "| Input | Path | Part | Error |")
        .expect("the locator record has the table of test vectors");
    lines[header + 2..]
        .iter()
        .take_while(|line| line.starts_with('|'))
        .map(|line| {
            let cells: Vec<&str> = line.trim_matches('|').split('|').map(str::trim).collect();
            assert_eq!(cells.len(), 4, "{line}");
            Vector {
                input: unescape_u_codes(code(cells[0])),
                path: unescape_u_codes(code(cells[1])),
                part: code(cells[2]).to_owned(),
                error: cells[3].to_owned(),
            }
        })
        .collect()
}

fn code(cell: &str) -> &str {
    cell.strip_prefix('`')
        .and_then(|cell| cell.strip_suffix('`'))
        .unwrap_or(cell)
}

fn unescape_u_codes(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some((head, tail)) = rest.split_once("\\u") {
        out.push_str(head);
        let (hex, after) = tail.split_at(4);
        out.push(char::from_u32(u32::from_str_radix(hex, 16).unwrap()).unwrap());
        rest = after;
    }
    out.push_str(rest);
    out
}

fn family(path: &str) -> Option<FormatFamily> {
    let (_, extension) = path.rsplit_once('.')?;
    Some(match extension {
        "pdf" | "pptx" => FormatFamily::FixedPages,
        "md" | "docx" | "csv" => FormatFamily::Flow,
        "xlsx" => FormatFamily::Spreadsheet,
        other => panic!("give the family of the extension .{other}"),
    })
}

fn is_expected(error: &LocatorError, text: &str) -> bool {
    use FormatFamily::{FixedPages, Flow, Spreadsheet};
    use LocatorError as E;
    match text {
        "`page=N` does not take `/bM`" => matches!(error, E::PageParameterWithBlock),
        "Page numbers count from 1" => matches!(error, E::PageZero),
        "A number has no leading zero" => matches!(error, E::LeadingZero),
        "A number has ASCII digits only" => matches!(error, E::NonAsciiDigit),
        "Not a valid part. The page form uses a lower-case `p`" => {
            matches!(error, E::UpperCaseForm)
        }
        "PDF has fixed pages. Use `pN/bM`" => matches!(error, E::NoDocBlocks(FixedPages)),
        "Not a valid part. The part is empty" => matches!(error, E::EmptyPart),
        "DOCX has no fixed pages. Use `bM` or `hNUMBER`" => matches!(error, E::NoPages(Flow)),
        "A locator holds exactly one `#`. Write `#` in a name as `%23`"
        | "A locator holds exactly one `#`. Write `#` in a sheet name as `%23`" => {
            matches!(error, E::HashCount { count: 2 })
        }
        "A locator holds no control character" => matches!(error, E::ControlCharacter),
        "Not a valid part. A clause number has digits and dots only" => {
            matches!(error, E::ClauseCharacter)
        }
        "Each part of a clause number starts at 1" => matches!(error, E::ClausePartZero),
        "A clause number does not end with a dot" => matches!(error, E::ClauseTrailingDot),
        "Not a valid part. A range uses `/`, not `!`" => {
            matches!(error, E::RangeUsesBang { corrected: Some(_) })
        }
        "A spreadsheet has no `bM`. Use `SHEET/CELL:CELL`" => {
            matches!(error, E::NoDocBlocks(Spreadsheet))
        }
        "Column letters are upper case" => matches!(error, E::LowerCaseColumn),
        "XLSX has no fixed pages. `p1/b2` is a page and a block, not a cell" => {
            matches!(error, E::NoPages(Spreadsheet))
        }
        "The first cell is the top-left cell" => matches!(error, E::ReversedRange),
        "Row numbers count from 1" => matches!(error, E::RowZero),
        "A cell has no `$`" => matches!(error, E::CellDollar),
        "A cell has a column and a row" => matches!(error, E::CellForm),
        "The last column is `XFD`" => matches!(error, E::ColumnTooLarge),
        "A sheet name has at least one character" => matches!(error, E::EmptySheet),
        "A cell range is valid only on a spreadsheet" => matches!(error, E::NoCells),
        other => panic!("give the error of the vector error {other:?}"),
    }
}

fn failure(vector: &Vector) -> Option<String> {
    let Vector {
        input,
        path,
        part,
        error,
    } = vector;
    let result = input.parse::<Loc>().and_then(|loc| match loc {
        Loc::Locator(locator) => {
            if let Some(family) = family(locator.path()) {
                locator.part().check_family(family)?;
            }
            Ok(Loc::Locator(locator))
        }
        plain => Ok(plain),
    });
    match result {
        Err(found) if is_expected(&found, error) => None,
        Err(found) => Some(format!("{input:?} gave {found:?}, not {error:?}")),
        Ok(_) if !error.is_empty() => Some(format!("{input:?} gave no error, not {error:?}")),
        Ok(Loc::Path(found)) if found.as_str() == input && path == input && part.is_empty() => None,
        Ok(Loc::Locator(locator))
            if locator.path() == path.as_str() && locator.part().to_string() == *part =>
        {
            None
        }
        Ok(found) => Some(format!(
            "{input:?} gave {found:?}, not the path {path:?} and the part {part:?}"
        )),
    }
}

#[test]
fn each_vector_of_the_locator_record_gives_its_result() {
    let vectors = vectors();
    assert!(
        vectors.len() >= 59,
        "the record has 59 vectors, and the table reader found {}",
        vectors.len()
    );
    let failures: Vec<String> = vectors.iter().filter_map(failure).collect();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn each_valid_vector_prints_a_locator_that_reads_back_as_the_same_locator() {
    for vector in vectors().iter().filter(|v| !v.part.is_empty()) {
        let locator: Locator = vector.input.parse().unwrap();
        let printed = locator.to_string();
        assert_eq!(printed.parse::<Locator>(), Ok(locator.clone()), "{printed}");
        assert_eq!(printed.parse::<Locator>().unwrap().to_string(), printed);
    }
}

#[test]
fn a_range_with_bang_gives_the_range_with_a_slash_as_its_correction() {
    let error = "book.xlsx#Sheet1!B4:F20".parse::<Locator>().unwrap_err();
    let LocatorError::RangeUsesBang {
        corrected: Some(part),
    } = &error
    else {
        panic!("{error:?}");
    };
    assert_eq!(part.to_string(), "Sheet1/B4:F20");
    assert_eq!(
        "book.xlsx#Sheet1!b4:f20".parse::<Locator>(),
        Err(LocatorError::RangeUsesBang { corrected: None })
    );
    let named: Locator = "book.xlsx#My!Sheet/A1:B2".parse().unwrap();
    assert_eq!(named.to_string(), "book.xlsx#My!Sheet/A1:B2");
}

#[test]
fn one_cell_is_the_short_form_of_the_range_of_that_cell() {
    for (input, part) in [
        ("book.xlsx#Data/B2", "Data/B2:B2"),
        ("book.xlsx#Sales/B2", "Sales/B2:B2"),
        ("book.xlsx#Sheet1/A1", "Sheet1/A1:A1"),
        ("book.xlsx#p1/B2", "p1/B2:B2"),
        (
            "book.xlsx#Q1%232026/XFD1048576",
            "Q1%232026/XFD1048576:XFD1048576",
        ),
    ] {
        let locator: Locator = input.parse().unwrap();
        assert_eq!(locator.part().to_string(), part, "{input}");
        assert_eq!(Ok(locator.clone()), format!("book.xlsx#{part}").parse());
        assert_eq!(
            locator.part().check_family(FormatFamily::Spreadsheet),
            Ok(())
        );
        assert_eq!(
            locator.part().check_family(FormatFamily::Flow),
            Err(LocatorError::NoCells)
        );
    }
    let block: Locator = "report.pdf#p1/b2".parse().unwrap();
    assert!(matches!(block.part(), Part::Block { .. }), "{block}");
    for (input, error) in [
        ("book.xlsx#Data/b2", LocatorError::UnknownForm),
        ("book.xlsx#dir/sub", LocatorError::UnknownForm),
        ("book.xlsx#Data/B0", LocatorError::RowZero),
        ("book.xlsx#Data/$B$2", LocatorError::CellDollar),
        ("book.xlsx#Data/XFE1", LocatorError::ColumnTooLarge),
        ("book.xlsx#Data/B", LocatorError::CellForm),
        ("book.xlsx#/B2", LocatorError::EmptySheet),
    ] {
        assert_eq!(input.parse::<Locator>(), Err(error), "{input}");
    }
}

#[test]
fn each_part_form_is_valid_only_on_its_format_families() {
    use FormatFamily::{FixedPages, Flow, Spreadsheet};
    let cases = [
        ("p3", [true, false, false]),
        ("page=3", [true, false, false]),
        ("p3/b1", [true, false, false]),
        ("b4", [false, true, false]),
        ("h4.2", [true, true, false]),
        ("Sheet1/A1:B2", [false, false, true]),
    ];
    for (part, valid) in cases {
        let locator: Locator = format!("file#{part}").parse().unwrap();
        for (family, valid) in [FixedPages, Flow, Spreadsheet].into_iter().zip(valid) {
            assert_eq!(
                locator.part().check_family(family).is_ok(),
                valid,
                "{part} on {family:?}"
            );
        }
    }
}

#[test]
fn column_letters_count_from_a_to_xfd() {
    for (number, letters) in [
        (1, "A"),
        (26, "Z"),
        (27, "AA"),
        (52, "AZ"),
        (53, "BA"),
        (702, "ZZ"),
        (703, "AAA"),
        (16_384, "XFD"),
    ] {
        assert_eq!(ColNo::new(number).unwrap().to_string(), letters);
    }
    for number in 1..=ColNo::MAX {
        let cell = Cell {
            col: ColNo::new(number).unwrap(),
            row: RowNo::new(1).unwrap(),
        };
        let locator: Locator = format!("b.xlsx#S/{cell}:{cell}").parse().unwrap();
        let Part::Range { range } = locator.part() else {
            panic!("{locator}");
        };
        assert_eq!(range.from(), cell);
    }
    assert_eq!(ColNo::new(0), None);
    assert_eq!(ColNo::new(ColNo::MAX + 1), None);
    assert_eq!(RowNo::new(RowNo::MAX + 1), None);
}

#[test]
fn a_control_character_at_any_place_of_a_locator_is_an_error() {
    let text = "dir/report.pdf#p12/b3";
    for code in (0..=0x1f).chain([0x7f]) {
        let control = char::from_u32(code).unwrap();
        for at in 0..=text.len() {
            let (head, tail) = text.split_at(at);
            let hostile = format!("{head}{control}{tail}");
            assert_eq!(
                hostile.parse::<Locator>(),
                Err(LocatorError::ControlCharacter),
                "{hostile:?}"
            );
        }
    }
    assert_eq!(
        "a\u{9}b.pdf".parse::<Loc>(),
        Ok(Loc::Path(PlainPath::new("a\u{9}b.pdf").unwrap()))
    );
}

#[test]
fn numbers_past_their_limits_are_errors() {
    let cases = [
        ("f#p4294967296", LocatorError::NumberTooLarge),
        (
            "f#p99999999999999999999999999999",
            LocatorError::NumberTooLarge,
        ),
        ("f#b4294967296", LocatorError::NumberTooLarge),
        ("f#p1/b4294967296", LocatorError::NumberTooLarge),
        ("f#h1.4294967296", LocatorError::NumberTooLarge),
        ("f#S/A1048577:A1048577", LocatorError::RowTooLarge),
        ("f#S/A99999999999:A99999999999", LocatorError::RowTooLarge),
        ("f#S/XFE1:XFE1", LocatorError::ColumnTooLarge),
        ("f#S/ZZZ1:ZZZ1", LocatorError::ColumnTooLarge),
        ("f#S/AAAA1:AAAA1", LocatorError::ColumnTooLarge),
        ("f#S/A1x:B2", LocatorError::CellForm),
        ("f#S/1:5", LocatorError::CellForm),
        ("f#p00", LocatorError::LeadingZero),
        ("f#b0", LocatorError::BlockZero),
        ("f#h1..2", LocatorError::ClauseEmptyPart),
        ("f#h.1", LocatorError::ClauseEmptyPart),
        ("f#page=1&", LocatorError::PageParameter),
        ("f#page=1&a b", LocatorError::PageParameter),
        ("f#A1:B2", LocatorError::UnknownForm),
        ("f#x12", LocatorError::UnknownForm),
        ("f#p", LocatorError::UnknownForm),
        ("f#h", LocatorError::UnknownForm),
        ("f#a/b/A1:B2", LocatorError::SheetCharacter('/')),
        ("f#a[1]/A1:B2", LocatorError::SheetCharacter('[')),
        ("#p1", LocatorError::EmptyPath),
        ("f", LocatorError::HashCount { count: 0 }),
    ];
    for (text, error) in cases {
        assert_eq!(text.parse::<Locator>(), Err(error), "{text}");
    }
    let last: Locator = "f#S/XFD1048576:XFD1048576".parse().unwrap();
    assert_eq!(last.to_string(), "f#S/XFD1048576:XFD1048576");
    let largest: Locator = "f#p4294967295/b4294967295".parse().unwrap();
    assert_eq!(largest.to_string(), "f#p4294967295/b4294967295");
}

#[test]
fn long_inputs_parse_without_a_stack_or_time_problem() {
    let path = "a%".repeat(500_000);
    let locator: Locator = format!("{path}#p1").parse().unwrap();
    assert_eq!(locator.path(), path);
    let clause = ["1"; 100_000].join(".");
    let locator: Locator = format!("f#h{clause}").parse().unwrap();
    assert_eq!(locator.to_string(), format!("f#h{clause}"));
    let sheet = "%23".repeat(100_000);
    let locator: Locator = format!("f#{sheet}/A1:B2").parse().unwrap();
    let Part::Range { range } = locator.part() else {
        panic!("{locator}");
    };
    assert_eq!(range.sheet().as_str(), "#".repeat(100_000));
}

#[test]
fn constructors_refuse_the_values_that_the_grammar_refuses() {
    let page = Part::Page {
        page: PageNo::new(1).unwrap(),
    };
    assert_eq!(Locator::new("", page.clone()), Err(LocatorError::EmptyPath));
    assert_eq!(
        Locator::new("a\nb", page.clone()),
        Err(LocatorError::ControlCharacter)
    );
    assert_eq!(PageNo::new(0), None);
    assert_eq!(BlockNo::new(0), None);
    assert_eq!(Clause::new(Vec::new()), None);
    assert_eq!(PlainPath::new("a#b.md"), None);
    assert_eq!(SheetName::new(""), Err(LocatorError::EmptySheet));
    assert_eq!(
        SheetName::new("a:b"),
        Err(LocatorError::SheetCharacter(':'))
    );
    let a1 = Cell {
        col: ColNo::new(1).unwrap(),
        row: RowNo::new(1).unwrap(),
    };
    let b2 = Cell {
        col: ColNo::new(2).unwrap(),
        row: RowNo::new(2).unwrap(),
    };
    let sheet = SheetName::new("S").unwrap();
    assert_eq!(
        CellRange::new(sheet.clone(), b2, a1),
        Err(LocatorError::ReversedRange)
    );
    let range = CellRange::new(sheet, a1, b2).unwrap();
    let locator = Locator::new("a#b%.xlsx", Part::Range { range }).unwrap();
    assert_eq!(locator.to_string(), "a%23b%25.xlsx#S/A1:B2");
}

struct XorShift64(u64);

impl XorShift64 {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, bound: u64) -> u64 {
        self.next() % bound
    }

    fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
        items[self.below(items.len() as u64) as usize]
    }

    fn number(&mut self) -> NonZeroU32 {
        let edges = [1, 2, 9, 10, 99, 100, u32::MAX - 1, u32::MAX];
        let number = match self.below(3) {
            0 => edges[self.below(edges.len() as u64) as usize],
            _ => (self.next() as u32).max(1),
        };
        NonZeroU32::new(number).unwrap()
    }

    fn text(&mut self, pieces: &[&str]) -> String {
        (0..1 + self.below(6)).map(|_| self.pick(pieces)).collect()
    }

    fn cell(&mut self) -> Cell {
        Cell {
            col: ColNo::new(1 + self.below(u64::from(ColNo::MAX)) as u16).unwrap(),
            row: RowNo::new(1 + self.below(u64::from(RowNo::MAX)) as u32).unwrap(),
        }
    }

    fn part(&mut self) -> Part {
        let page = PageNo::new(self.number().get()).unwrap();
        let block = BlockNo::new(self.number().get()).unwrap();
        match self.below(5) {
            0 => Part::Page { page },
            1 => Part::Block { page, block },
            2 => Part::DocBlock { block },
            3 => {
                let parts = (0..1 + self.below(5)).map(|_| self.number()).collect();
                Part::Heading {
                    clause: Clause::new(parts).unwrap(),
                }
            }
            _ => {
                let pieces = [
                    "a", "Z", "1", " ", "#", "%", "%23", "%25", "%2", "!", "=", "é", "日",
                ];
                let sheet = SheetName::new(self.text(&pieces)).unwrap();
                let (one, two) = (self.cell(), self.cell());
                let from = Cell {
                    col: one.col.min(two.col),
                    row: one.row.min(two.row),
                };
                let to = Cell {
                    col: one.col.max(two.col),
                    row: one.row.max(two.row),
                };
                Part::Range {
                    range: CellRange::new(sheet, from, to).unwrap(),
                }
            }
        }
    }
}

#[test]
fn each_random_locator_reads_back_from_its_printed_form() {
    let mut rng = XorShift64(0x9e37_79b9_7f4a_7c15);
    let pieces = [
        "a", ".", "/", " ", "#", "%", "%23", "%25", "%2", "page=", "日本",
    ];
    for _ in 0..20_000 {
        let locator = Locator::new(rng.text(&pieces), rng.part()).unwrap();
        let printed = locator.to_string();
        assert_eq!(printed.parse::<Locator>(), Ok(locator.clone()), "{printed}");
        assert_eq!(
            printed.parse::<Loc>(),
            Ok(Loc::Locator(locator)),
            "{printed}"
        );
    }
}

#[test]
fn random_text_gives_a_result_and_each_valid_text_prints_a_stable_form() {
    let mut rng = XorShift64(0x2545_f491_4f6c_dd1d);
    let pieces = [
        "#", "p", "b", "h", "P", "/", ":", "!", "$", ".", "&", "=", "page=", "%", "%23", "%25",
        "0", "1", "9", "A", "Z", "XFD", "a", "１", "\u{7f}", "\u{0}", "é",
    ];
    for _ in 0..50_000 {
        let text = rng.text(&pieces);
        if let Ok(locator) = text.parse::<Locator>() {
            let printed = locator.to_string();
            assert_eq!(printed.parse::<Locator>(), Ok(locator), "{text:?}");
        }
    }
}
