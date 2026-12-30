pub mod common;
use common::*;
use weavon_word_layout::*;
#[test]
fn arabic_runs_and_mirrored_indents() {
    let r = run(
        r#"<w:p><w:pPr><w:bidi/><w:ind w:start="400" w:end="80"/></w:pPr><w:r><w:t>سلام 12</w:t></w:r></w:p>"#,
        "",
    );
    assert_eq!(string(&r), "12 مالس");
    assert_eq!(r.atoms[0].logical_byte, 9);
    let last = r.atoms.last().unwrap();
    assert_eq!(last.bbox.right().unwrap().0, 520 * PT);
}
#[test]
fn visual_columns_keep_logical_text() {
    let xml = r#"<w:tbl><w:tblPr><w:bidiVisual/><w:tblLayout w:type="fixed"/></w:tblPr><w:tblGrid><w:gridCol w:w="600"/><w:gridCol w:w="1500"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>A</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>B</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#;
    let r = run(xml, "");
    let cells: Vec<_> = r
        .atoms
        .iter()
        .filter(|a| a.kind == AtomKind::Cell)
        .collect();
    assert_eq!(cells[0].text, "A");
    assert!(cells[0].bbox.x > cells[1].bbox.x);
}
fn japanese(t: &str, props: &str) -> WordLayoutResult {
    run(
        &format!(
            "<w:p><w:pPr>{props}</w:pPr><w:r><w:t>{t}</w:t></w:r></w:p>{}",
            page(22, 100)
        ),
        "",
    )
}
#[test]
fn strict_small_kana_and_hanging_punctuation() {
    let strict = japanese("日本ぁ語", "<w:kinsoku/>");
    let loose = japanese("日本ぁ語", r#"<w:kinsoku w:val="0"/>"#);
    assert_eq!(
        (
            strict.replay.lines[0].end_item_index,
            loose.replay.lines[0].end_item_index
        ),
        (1, 2)
    );
    let no = japanese("日本。語", r#"<w:overflowPunct w:val="0"/>"#);
    let hang = japanese("日本。語", "<w:overflowPunct/>");
    assert_eq!(
        (
            no.replay.lines[0].end_item_index,
            hang.replay.lines[0].end_item_index
        ),
        (1, 3)
    );
}
#[test]
fn quarter_em_glue_and_compressed_bracket() {
    for (ch, key) in [("3", "autoSpaceDN"), ("A", "autoSpaceDE")] {
        let t = format!("字{ch}");
        let a = japanese(&t, &format!(r#"<w:{key} w:val="0"/>"#));
        let b = japanese(&t, &format!("<w:{key}/>"));
        assert_eq!(
            b.atoms[1].bbox.width.0 - a.atoms[1].bbox.width.0,
            11 * PT / 4
        );
    }
    assert_eq!(
        japanese("「文", "<w:topLinePunct/>").atoms[0].bbox.width.0,
        11 * PT / 2
    );
}

#[test]
fn numbers_keep_decimal_separators_and_isolates_do_not_paint() {
    let r = run(&p("سلام 12.34"), "");
    assert_eq!(string(&r), "12.34 مالس");
    let r = run(&p("abc \u{2067}سلام\u{2069} xyz"), "");
    assert_eq!(string(&r), "abc مالس xyz");
    let r = run(&p("abc \u{202e}abc\u{202c}"), "");
    assert_eq!(string(&r), "abc cba");
}
