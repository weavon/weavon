#![cfg(test)]
//! Field codes, their results, date and number pictures, and tables of contents.

use weavon_office_layout_rules::fields::picture::{DateTime, format_date, format_number};
use weavon_office_layout_rules::fields::toc::{Candidate, Contents};
use weavon_office_layout_rules::fields::{
    Bookmark, DateKind, FieldSource, Instruction, Sequences, StyledText, evaluate, style_ref,
};
use weavon_office_layout_rules::numbers::NumberFormat;

const CREATED: DateTime = DateTime {
    year: 2024,
    month: 5,
    day: 1,
    hour: 9,
    minute: 5,
    second: 7,
};

struct Document;

impl FieldSource for Document {
    fn page(&self) -> Option<(i64, NumberFormat)> {
        Some((4, NumberFormat::LowerRoman))
    }

    fn page_count(&self) -> Option<i64> {
        Some(12)
    }

    fn section(&self) -> Option<i64> {
        Some(2)
    }

    fn section_page_count(&self) -> Option<i64> {
        Some(5)
    }

    fn bookmark(&self, name: &str) -> Option<Bookmark<'_>> {
        let mark = Bookmark {
            text: "the results",
            page: "7",
            number: "2.a.",
            above: true,
            same_page: false,
        };
        match name {
            "far" => Some(mark),
            "near" => Some(Bookmark {
                number: "",
                above: false,
                same_page: true,
                ..mark
            }),
            _ => None,
        }
    }

    fn styled_paragraph(&self, style: &str, last: bool) -> Option<Bookmark<'_>> {
        (style == "Heading 1").then_some(Bookmark {
            text: if last { "Last" } else { "First" },
            number: "3.",
            ..Bookmark::default()
        })
    }

    fn date(&self, kind: DateKind) -> Option<DateTime> {
        let day = match kind {
            DateKind::Now => return None,
            DateKind::Created => 1,
            DateKind::Saved => 2,
            DateKind::Printed => 3,
        };
        Some(DateTime { day, ..CREATED })
    }
}

fn result(code: &str) -> Option<String> {
    evaluate(
        &Instruction::parse(code)?,
        &Document,
        &mut Sequences::default(),
    )
}

#[track_caller]
fn shows(code: &str, text: &str) {
    assert_eq!(result(code).as_deref(), Some(text), "{code}");
}

#[test]
fn a_field_code_has_a_name_arguments_and_switches() {
    let field = Instruction::parse(r#" toc \o "1-3" \h \z \t "My Title,1" "#).unwrap();
    assert_eq!(field.name, "TOC");
    assert_eq!(
        (field.value('o'), field.value('t')),
        (Some("1-3"), Some("My Title,1"))
    );
    assert!(field.has('h') && field.has('z') && !field.has('u'));
    assert_eq!(field.value('h'), None);
    assert!(field.arguments.is_empty());
}

#[test]
fn quotation_marks_keep_spaces_and_a_backslash_protects_them() {
    let field = Instruction::parse(r#"QUOTE "a b" “c d” "say \"hi\"" "C:\\x""#).unwrap();
    assert_eq!(field.arguments, ["a b", "c d", r#"say "hi""#, r"C:\x"]);
}

#[test]
fn a_switch_without_a_value_leaves_the_argument_after_it() {
    let field = Instruction::parse(r"REF \h mark").unwrap();
    assert_eq!(field.arguments, ["mark"]);
    assert_eq!(Instruction::parse("  "), None);
    assert_eq!(Instruction::parse(r"\h"), None);
}

#[test]
fn page_fields_use_the_format_of_the_section_or_their_own() {
    shows("PAGE", "iv");
    shows(r"PAGE \* Arabic", "4");
    shows(r"PAGE \* MERGEFORMAT", "iv");
    shows("NUMPAGES", "12");
    shows(r"NUMPAGES \* ROMAN", "XII");
    shows(r"NUMPAGES \* roman", "xii");
    shows("SECTION", "2");
    shows(r"SECTIONPAGES \* CardText", "five");
    shows(r"SECTIONPAGES \* OrdText \* FirstCap", "Fifth");
    shows(r"NUMPAGES \# 000", "012");
}

#[test]
fn a_reference_shows_the_text_the_number_or_the_place() {
    shows(r"REF far \h", "the results");
    shows(r"REF far \* Caps", "The Results");
    shows(r"REF far \r", "2.a");
    shows(r"REF far \n \p", "2.a above");
    shows(r"REF far \p", "above");
    shows(r"REF near \p", "below");
    shows(r"REF near \n", "0");
    assert_eq!(result("REF missing"), None);
}

#[test]
fn a_page_reference_shows_the_page_or_the_place() {
    shows(r"PAGEREF far \h", "7");
    shows(r"PAGEREF far \p", "on page 7");
    shows(r"PAGEREF near \p", "below");
}

#[test]
fn a_style_reference_shows_the_text_or_the_number() {
    shows(r#"STYLEREF "Heading 1""#, "First");
    shows(r#"STYLEREF "Heading 1" \l"#, "Last");
    shows(r#"STYLEREF "Heading 1" \n"#, "3");
    assert_eq!(result("STYLEREF Missing"), None);
}

#[test]
fn a_style_reference_takes_the_page_then_the_text_before_then_the_text_after() {
    let item = |page, text| StyledText { page, text };
    let paragraphs = [item(1, "a"), item(3, "b"), item(3, "c"), item(5, "d")];
    let on = |page, last| style_ref(&paragraphs, page, last);
    assert_eq!((on(3, false), on(3, true)), (Some("b"), Some("c")));
    assert_eq!((on(4, false), on(4, true)), (Some("c"), Some("c")));
    assert_eq!((on(0, false), on(9, false)), (Some("a"), Some("d")));
    assert_eq!(style_ref(&[], 0, false), None);
}

#[test]
fn a_condition_compares_numbers_as_numbers_and_text_as_text() {
    shows(r#"IF 9 < 10 "yes" "no""#, "yes");
    shows(r#"IF "9 a" < "10 a" "yes" "no""#, "no");
    shows(r#"IF 2.0 = 2 "yes" "no""#, "yes");
    shows(r#"IF 2 <> 2 "yes" "no""#, "no");
    shows(r#"IF 3 >= 3 "yes" "no""#, "yes");
    shows(r#"IF 3 > 3 "yes" "no""#, "no");
    shows(r#"IF 3 <= 2 "yes" "no""#, "no");
    shows(r#"IF "Boston" = "B*n" "yes" "no""#, "yes");
    shows(r#"IF "Bern" = "B??n" "yes" "no""#, "yes");
    shows(r#"IF "Born" = "B?n" "yes" "no""#, "no");
    shows(r#"IF 1 = 2 "yes""#, "");
    assert_eq!(result(r#"IF 1 ~ 2 "yes" "no""#), None);
}

fn numbers(codes: &[&str]) -> Vec<String> {
    let mut sequences = Sequences::default();
    codes
        .iter()
        .filter_map(|code| match code.strip_prefix("heading ") {
            Some(level) => {
                sequences.pass_heading(level.parse().unwrap_or_default());
                None
            }
            None => evaluate(&Instruction::parse(code)?, &Document, &mut sequences),
        })
        .collect()
}

#[test]
fn sequences_count_by_name() {
    let codes = [
        "SEQ Figure",
        "SEQ Table",
        "SEQ figure",
        r"SEQ Figure \* ROMAN",
    ];
    assert_eq!(numbers(&codes), ["1", "1", "2", "III"]);
}

#[test]
fn a_sequence_can_repeat_hide_and_reset_its_number() {
    let codes = [
        r"SEQ a \r 5",
        r"SEQ a \c",
        r"SEQ a \h",
        "SEQ a",
        r"SEQ a \n",
    ];
    assert_eq!(numbers(&codes), ["5", "5", "", "7", "8"]);
}

#[test]
fn a_sequence_can_restart_at_a_heading() {
    let code = r"SEQ a \s 1";
    let codes = [
        code,
        code,
        "heading 2",
        code,
        "heading 1",
        "heading 2",
        code,
        code,
    ];
    assert_eq!(numbers(&codes), ["1", "2", "3", "1", "2"]);
}

#[test]
fn dates_use_their_picture_or_the_default_one() {
    shows("CREATEDATE", "5/1/2024 9:05:07 AM");
    shows(r#"SAVEDATE \@ "d MMMM yyyy""#, "2 May 2024");
    shows(r#"PRINTDATE \@ "dddd" \* Upper"#, "FRIDAY");
    assert_eq!(result("DATE"), None);
}

#[test]
fn a_date_picture_replaces_its_letters_only() {
    let write = |picture| format_date(&CREATED, picture);
    assert_eq!(write("dddd, MMMM dd, yyyy"), "Wednesday, May 01, 2024");
    assert_eq!(write("ddd d-MMM-yy"), "Wed 1-May-24");
    assert_eq!(write("M/d/yyyy h:mm am/pm"), "5/1/2024 9:05 AM");
    assert_eq!(write("yyyy-MM-ddTHH:mm:ss"), "2024-05-01T09:05:07");
    assert_eq!(write("d 'days in' MMMM"), "1 days in May");
}

#[test]
fn a_clock_of_twelve_hours_has_no_zero() {
    let write = |hour| format_date(&DateTime { hour, ..CREATED }, "h H hh HH AM/PM");
    assert_eq!(write(0), "12 0 12 00 AM");
    assert_eq!(write(12), "12 12 12 12 PM");
    assert_eq!(write(13), "1 13 01 13 PM");
}

/// The examples of the documentation of Word for the switch `\#`.
#[test]
fn number_pictures_follow_the_documentation_of_word() {
    for (number, picture, text) in [
        (9.0, "00.00", "09.00"),
        (15.0, "$###", "$ 15"),
        (222_492.0, "x##", "492"),
        (0.125, "0.00x", "0.125"),
        (0.75, ".x", ".8"),
        (2_456_800.0, "$#,###,###", "$2,456,800"),
        (33.0, "##%", "33%"),
        (-5.0, "$#,##0.00;($#,##0.00)", "($5.00)"),
        (0.0, "0.00;-0.00;'none'", "none"),
    ] {
        assert_eq!(format_number(number, picture), text, "{picture}");
    }
}

#[test]
fn number_pictures_round_a_half_up_and_group_thousands() {
    for (number, picture, text) in [
        (2.5, "0", "3"),
        (0.25, "0.0", "0.3"),
        (-0.4, "0", "0"),
        (-1234.5, "#,##0.0", "-1,234.5"),
        (1_234_567.0, "#,##0", "1,234,567"),
        (7.0, "000", "007"),
        (3.0, "0.##", "3.  "),
    ] {
        assert_eq!(format_number(number, picture), text, "{picture}");
    }
}

fn level(code: &str, style: &str, outline: Option<usize>) -> Option<usize> {
    let candidate = Candidate {
        text: "Results",
        style,
        outline,
    };
    Contents::new(&Instruction::parse(code)?, ',').level(&candidate)
}

#[test]
fn a_table_of_contents_chooses_headings_styles_and_outline_levels() {
    let code = r#"TOC \o "1-2" \t "My Title,3" \u"#;
    assert_eq!(level(code, "heading 2", Some(2)), Some(2));
    assert_eq!(level(code, "heading 3", Some(3)), None);
    assert_eq!(level(code, "my title", None), Some(3));
    assert_eq!(level(code, "Normal", Some(1)), Some(1));
    assert_eq!(level(code, "Normal", Some(3)), None);
    assert_eq!(level(r#"TOC \o "1-2""#, "Normal", Some(1)), None);
    assert_eq!(level("TOC", "heading 9", None), Some(9));
    assert_eq!(level(r#"TOC \t "My Title,3""#, "heading 1", Some(1)), None);
}

#[test]
fn each_style_switch_contributes_to_the_table_of_contents() {
    let code = r#"TOC \t "Title,1" \t "Appendix,3,Notes,2""#;
    assert_eq!(level(code, "Title", None), Some(1));
    assert_eq!(level(code, "Notes", None), Some(2));
    assert_eq!(level(code, "Appendix", None), Some(3));
    assert_eq!(level(code, "Body", None), None);
}

#[test]
fn a_table_of_figures_lists_a_sequence() {
    let contents = |code| Contents::new(&Instruction::parse(code).unwrap_or_default(), ',');
    assert_eq!(
        contents(r#"TOC \c "Figure""#).sequence(),
        Some(("figure", false))
    );
    assert_eq!(
        contents(r#"TOC \a "Figure""#).sequence(),
        Some(("figure", true))
    );
    assert_eq!(
        contents(r#"TOC \c "Figure""#).entry_style(1),
        "table of figures"
    );
    assert_eq!(contents("TOC").entry_style(2), "toc 2");
    assert_eq!(level(r#"TOC \c "Figure""#, "heading 1", Some(1)), None);
}

#[test]
fn an_entry_has_its_number_its_text_and_its_page() {
    let contents = |code| Contents::new(&Instruction::parse(code).unwrap_or_default(), ',');
    assert_eq!(
        contents("TOC").entry(1, "1.", " Results ", "7"),
        "1.\tResults\t7"
    );
    assert_eq!(
        contents(r#"TOC \p " ""#).entry(1, "", "Results", "7"),
        "Results 7"
    );
    assert_eq!(
        contents(r#"TOC \n "2-3""#).entry(2, "", "Results", "7"),
        "Results"
    );
    assert_eq!(
        contents(r#"TOC \n "2-3""#).entry(1, "", "Results", "7"),
        "Results\t7"
    );
    assert_eq!(contents(r"TOC \n").entry(1, "", "Results", "7"), "Results");
}

#[test]
fn an_empty_paragraph_has_no_entry() {
    let contents = Contents::new(&Instruction::parse("TOC").unwrap(), ',');
    let empty = Candidate {
        text: "  ",
        style: "heading 1",
        outline: Some(1),
    };
    assert_eq!(contents.level(&empty), None);
}

#[test]
fn decimal_pictures_round_the_written_digits_and_carry() {
    assert_eq!(format_number(1.005, "0.00"), "1.01");
    assert_eq!(format_number(-9.995, "0.00"), "-10.00");
    assert_eq!(format_number(1.004999999999, "0.00"), "1.00");
    assert_eq!(format_number(12.0, "#,##0"), "12");
    assert_eq!(format_number(12.0, "###"), " 12");
    assert_eq!(format_number(0.0, "0;0;'zero x0'"), "zero x0");
}

#[test]
fn pictures_handle_non_finite_numbers_and_long_fractions() {
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(format_number(value, "0.00"), "");
    }
    let zeros = "0".repeat(65536);
    assert_eq!(
        format_number(1.0, &format!("0.{zeros}")),
        format!("1.{zeros}")
    );
}

#[test]
fn page_pictures_keep_all_integer_digits() {
    struct Large;
    impl FieldSource for Large {
        fn page(&self) -> Option<(i64, NumberFormat)> {
            Some((i64::MAX, NumberFormat::Decimal))
        }
        fn page_count(&self) -> Option<i64> {
            Some(i64::MAX)
        }
    }
    for code in [r"PAGE \# 0", r"NUMPAGES \# 0"] {
        let field = Instruction::parse(code).unwrap();
        assert_eq!(
            evaluate(&field, &Large, &mut Sequences::default()),
            Some(i64::MAX.to_string())
        );
    }
}

#[test]
fn the_weekday_repeats_every_four_hundred_years() {
    let january = |year| {
        DateTime {
            year,
            month: 1,
            ..CREATED
        }
        .weekday()
    };
    assert_eq!(january(i64::MIN), january(i64::MIN + 400));
    assert_eq!(format_date(&CREATED, "YYYY"), "2024");
}
