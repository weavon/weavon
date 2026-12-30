pub mod common;
use common::*;
use weavon_word_layout::*;
#[test]
fn repeat_headers_on_split_table() {
    for floating in [true, false] {
        let r = run(
            &format!("{}{}", table(floating, 5, 20), page(220, 61)),
            &mode(15),
        );
        let rows: Vec<_> = r
            .atoms
            .iter()
            .filter(|a| a.kind == AtomKind::Cell)
            .map(|a| (a.text.as_str(), a.page))
            .collect();
        assert_eq!(
            rows,
            [
                ("row0", 1),
                ("row1", 1),
                ("row2", 1),
                ("row0", 2),
                ("row3", 2),
                ("row4", 2)
            ]
        );
    }
}
#[test]
fn float_reserves_only_its_exclusion_and_distances() {
    let body = |float| format!("{}{}{}", table(float, 2, 20), p("go"), page(240, 100));
    let r = run(&body(true), &mode(15));
    assert_eq!(r.replay.lines[0].x_left_sp.0, 96 * PT);
    assert_eq!(r.replay.lines[0].y_top_sp.0, 0);
    assert!(run(&body(false), &mode(15)).replay.lines[0].y_top_sp.0 > 39 * PT);
}
#[test]
fn section_starts_and_repeated_rows_are_finite() {
    let xml = format!(
        r#"<w:p><w:pPr><w:sectPr/></w:pPr><w:r><w:t>A</w:t></w:r></w:p>{}{}"#,
        table(true, 3, 30),
        page(200, 20)
    );
    let r = run(&xml, "");
    assert_eq!(r.replay.pages.len(), 4);
}
