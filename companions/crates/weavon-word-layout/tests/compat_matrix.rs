pub mod common;
use common::*;
use weavon_word_layout::*;
fn changed(body: &str, flag: &str, rule: &str) {
    let a = run(body, "");
    let b = run(body, &format!("<w:{flag}/>"));
    assert!(
        b.profile
            .chooser()
            .policy
            .compat_flags
            .iter()
            .any(|s| s == rule)
    );
    assert!(
        a.atoms != b.atoms || a.replay.lines != b.replay.lines,
        "unchanged {flag}"
    );
    assert_eq!(
        a.atoms,
        run(body, &format!(r#"<w:{flag} w:val="off"/>"#)).atoms
    );
}
#[test]
fn printer_metrics() {
    changed(
        &p("x").repeat(30),
        "usePrinterMetrics",
        "w.use_printer_metrics",
    );
}
#[test]
fn no_leading() {
    changed(&p("x").repeat(2), "noLeading", "w.no_leading");
}
#[test]
fn paragraph_auto_spacing() {
    let body = r#"<w:p><w:pPr><w:spacing w:after="120"/></w:pPr></w:p><w:p><w:pPr><w:spacing w:before="180"/></w:pPr><w:r><w:t>x</w:t></w:r></w:p>"#;
    changed(
        body,
        "doNotUseHTMLParagraphAutoSpacing",
        "w.no_html_paragraph_autospacing",
    );
}
#[test]
fn wrapped_table_breaks() {
    changed(
        &format!(
            "{}{}{}",
            p("x").repeat(3),
            table(true, 3, 20).replace("<w:tblpPr ", r#"<w:tblpPr w:vertAnchor="text" "#),
            page(200, 70)
        ),
        "doNotBreakWrappedTables",
        "w.do_not_break_wrapped_tables",
    );
}
#[test]
fn page_mark() {
    changed(
        &format!(
            r#"<w:p><w:r><w:t>before</w:t><w:br w:type="page"/></w:r></w:p>{}"#,
            p("after")
        ),
        "splitPgBreakAndParaMark",
        "w.split_pg_break_and_para_mark",
    );
}
#[test]
fn half_width_latin() {
    changed(
        &p("漢A字"),
        "balanceSingleByteDoubleByteWidth",
        "w.balance_single_byte_double_byte_width",
    );
}
#[test]
fn underline_trailing_space() {
    changed(
        r#"<w:p><w:r><w:rPr><w:u w:val="single"/></w:rPr><w:t>ABC  </w:t></w:r></w:p>"#,
        "ulTrailSpace",
        "w.ul_trail_space",
    );
}
#[test]
fn wrap_trailing_spaces() {
    changed(
        &format!("{}{}", p("ABC  "), page(21, 100)),
        "wrapTrailSpaces",
        "w.wrap_trail_spaces",
    );
}
#[test]
fn shift_return() {
    changed(
        r#"<w:p><w:pPr><w:jc w:val="both"/></w:pPr><w:r><w:t>a b</w:t><w:br/><w:t>tail</w:t></w:r></w:p>"#,
        "doNotExpandShiftReturn",
        "w.do_not_expand_shift_return",
    );
}
#[test]
fn fixed_cell() {
    let body = r#"<w:tbl><w:tblPr/><w:tr><w:tc><w:tcPr><w:tcW w:w="250" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>longword</w:t></w:r></w:p></w:tc></w:tr><w:tr><w:tc><w:p><w:r><w:t>two words</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#;
    changed(
        body,
        "autofitToFirstFixedWidthCell",
        "w.autofit_first_fixed_cell",
    );
}
fn modes(body: &str, rule: &str) -> (WordLayoutResult, WordLayoutResult) {
    let a = run(body, &mode(12));
    let b = run(body, &mode(15));
    assert_eq!(a.atoms, run(body, &mode(14)).atoms);
    assert_eq!(a.atoms, run(body, "").atoms);
    assert!(
        b.profile
            .chooser()
            .policy
            .compat_flags
            .iter()
            .any(|s| s == rule)
    );
    (a, b)
}
#[test]
fn border_alignment() {
    let (a, b) = modes(&table(false, 1, 20), "w.align_table_borders");
    assert_ne!(a.atoms[0].bbox.x, b.atoms[0].bbox.x);
}
#[test]
fn body_clamp() {
    let (a, b) = modes(
        &format!("<w:p>{}</w:p>", anchor(1, "Square", 50, 10, 0, -40)),
        "w.keep_drawings_in_body",
    );
    assert_eq!(a.replay.anchors[0].bbox.y.0, 32 * PT);
    assert_eq!(b.replay.anchors[0].bbox.y.0, 72 * PT);
}
#[test]
fn after_break() {
    let (a, b) = modes(
        r#"<w:p><w:r><w:br w:type="page"/></w:r></w:p><w:p><w:pPr><w:spacing w:before="240"/></w:pPr><w:r><w:t>next</w:t></w:r></w:p>"#,
        "w.drop_space_after_page_break",
    );
    assert_eq!(
        a.replay.lines[1].y_top_sp.0 - b.replay.lines[1].y_top_sp.0,
        12 * PT
    );
}
#[test]
fn keep_next_tail() {
    let body = format!(
        r#"{}<w:p><w:pPr><w:keepNext/></w:pPr><w:r><w:t>a</w:t><w:br/><w:t>b</w:t><w:br/><w:t>c</w:t><w:br/><w:t>d</w:t></w:r></w:p>{}{}"#,
        p("first"),
        p("last"),
        page(200, 62)
    );
    let (a, b) = modes(&body, "w.split_keep_next_tail");
    assert_eq!((a.replay.lines[1].page, b.replay.lines[1].page), (2, 1));
}
#[test]
fn row_top() {
    let body = table(false, 2, 14).replace("exact", "atLeast").replacen(
        "<w:tcPr>",
        r#"<w:tcPr><w:tcBorders><w:bottom w:sz="32"/></w:tcBorders>"#,
        1,
    );
    let (a, b) = modes(&body, "w.row_top_border_own");
    assert!(a.atoms[2].bbox.height > b.atoms[2].bbox.height);
}
