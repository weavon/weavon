pub mod common;
use common::*;
use weavon_flow::LayoutDocument;
use weavon_office_metrics::{LayoutGrid, Sp};
use weavon_word_layout::*;

#[test]
fn tika_controls_are_unscored() {
    let controls = controls::load();
    if controls.is_empty() {
        return;
    }
    assert_eq!(controls.len(), 11);
    let mut anchors = 0;
    for (key, bytes) in controls {
        let r = layout_docx(
            &bytes,
            &WordLayoutConfig::default(),
            &mut Metrics,
            &mut Shapes,
            &mut default_fuel(),
        )
        .unwrap_or_else(|e| panic!("{key} {e:?}"));
        let layout = LayoutDocument::from_json_verified(
            std::str::from_utf8(&r.rfc13_json).unwrap(),
            &mut default_fuel(),
        )
        .unwrap();
        if key == "tika-testword-multi-authors" {
            assert_eq!(
                (layout.page_count, r.replay.lines.len(), r.atoms.len()),
                (1, 1, 0)
            );
        } else {
            assert!(!r.atoms.is_empty(), "{key}");
        }
        anchors += r.replay.anchors.len();
        println!(
            "{key} pages={} anchors={} atoms={}",
            layout.page_count,
            r.replay.anchors.len(),
            r.atoms.len()
        );
    }
    assert_eq!(anchors, 3);
}
#[test]
fn dot_rounding_carries_fractional_line_advances() {
    let line = r#"<w:p><w:pPr><w:spacing w:line="413" w:lineRule="exact"/></w:pPr><w:r><w:t>grid</w:t></w:r></w:p>"#;
    let r = run(&format!("{}{}", line.repeat(25), page(200, 800)), "");
    assert_eq!(r.replay.lines.len(), 25);
    for (i, l) in r.replay.lines.iter().enumerate() {
        let expected = (i * 2065 + 6) / 12;
        assert_eq!(l.y_top_sp.0, Sp::from_dots(expected as i64).0);
        assert_eq!(
            LayoutGrid::Word600Dpi.snap(Sp(l.y_top_sp.0)).0,
            l.y_top_sp.0
        );
    }
}
