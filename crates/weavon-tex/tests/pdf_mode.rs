//! Runs each file of `tests/pdf` in the PDF mode and compares the result with
//! the output and the PDF file of `etex`, which `tools/oracle.py` recorded.

use std::path::Path;

#[allow(dead_code, reason = "the test does not use `main` of the example")]
#[path = "../examples/case.rs"]
mod case;
#[path = "support/pdf_text.rs"]
mod pdf_text;

use pdf_text::is_same;

/// Returns the first lines that are different.
fn differences(found: &str, expected: &str) -> String {
    let (found, expected): (Vec<_>, Vec<_>) = (found.lines().collect(), expected.lines().collect());
    let mut text = String::new();
    for index in 0..found.len().max(expected.len()) {
        let line = |lines: &[&str]| lines.get(index).map_or("", |line| line).to_owned();
        let (one, two) = (line(&found), line(&expected));
        if !is_same(&one, &two) {
            text += &format!("line {}\n  found    {one}\n  expected {two}\n", index + 1);
        }
        if text.lines().count() > 24 {
            break;
        }
    }
    text
}

#[test]
fn each_case_gives_the_pages_of_the_pdf_file_of_etex() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/pdf");
    let mut names: Vec<String> = std::fs::read_dir(&folder)
        .expect("the case folder is present")
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter_map(|name| name.strip_suffix(".tex").map(str::to_owned))
        .collect();
    names.sort();
    assert!(names.len() > 5);
    let mut different = String::new();
    for name in names {
        let recorded = folder.join(format!("{name}.out"));
        let expected = std::fs::read_to_string(&recorded).expect("each case has a result");
        let found = case::result_with(&folder, &name, |engine| {
            let pages: Result<Vec<_>, _> = engine.display_pages().collect();
            Ok(pdf_text::pdf_text(&pages?, engine.document()))
        });
        let found = found.unwrap_or_else(|error| format!("{error}\n"));
        let differences = differences(&found, &expected);
        if !differences.is_empty() {
            different += &format!("{name}\n{differences}");
        }
    }
    assert!(
        different.is_empty(),
        "the engine and etex give different pages:\n{different}"
    );
}
