pub mod common;
use common::*;
use std::collections::BTreeSet;
use weavon_base::Fuel;
use weavon_word_layout::*;

#[test]
fn tall_line_and_unterminated_tail() {
    let result = run(&format!("{}{}", p("last"), page(200, 5)), "");
    assert_eq!(result.replay.lines.len(), 1);
    assert!(result.replay.lines[0].is_overfull);
    assert_eq!(string(&result), "last");
}
#[test]
fn no_wrap_still_occupies_space_and_collision_sweep_orders_by_top() {
    let body = format!(
        "<w:p>{}{}{}{}<w:r><w:t>end</w:t></w:r></w:p>",
        anchor(3, "Square", 90, 30, 0, 0),
        anchor(1, "None", 90, 30, 0, 30),
        anchor(2, "Square", 90, 30, 0, 0),
        anchor(4, "Square", 90, 30, 0, 0)
    );
    let r = run(&body, "");
    let ys: Vec<_> = r.replay.anchors.iter().map(|a| a.bbox.y.0 / PT).collect();
    assert_eq!(ys, [102, 72, 132, 162]);
    assert_eq!(r.replay.lines[0].x_left_sp.0, 162 * PT);
    let no = run(
        &format!("<w:p>{}</w:p>", anchor(1, "None", 90, 30, 0, 0)),
        "",
    );
    assert_eq!(no.replay.lines[0].x_left_sp.0, 72 * PT);
}
#[test]
fn twenty_thousand_forward_replays() {
    let mut max_steps = 0;
    let mut states = BTreeSet::new();
    for i in 0..20_000 {
        let bytes = stress(i);
        let replay = || {
            let mut f = Fuel::new(8 << 20, 5_000_000, 96);
            let r = layout_docx(
                &bytes,
                &WordLayoutConfig::default(),
                &mut Metrics,
                &mut Shapes,
                &mut f,
            )
            .unwrap_or_else(|e| panic!("{i}: {e:?}"));
            assert_eq!(f.depth(), 0);
            assert_eq!(r.replay.steps_executed, 5_000_000 - f.steps_left());
            assert_eq!(r.replay.anchors.len(), 1);
            assert!(r.atoms.iter().any(|a| a.kind == AtomKind::Table));
            let first = &r.replay.lines[0];
            assert_eq!((first.block_index, first.end_item_index), (0, 21));
            let anchor = r.replay.anchors[0].bbox;
            let width: i64 = r
                .atoms
                .iter()
                .filter(|a| a.block == 0)
                .map(|a| a.bbox.width.0)
                .sum();
            assert!(width <= first.measure_sp.0 && width > first.measure_sp.0 - anchor.width.0);
            assert!(width / 2 < first.measure_sp.0 - anchor.width.0);
            assert_eq!(anchor.y.0, 0);
            let reflow = |lines: i64| {
                if (lines - 1) * 12 * PT < 12 * PT && width > first.measure_sp.0 - anchor.width.0 {
                    2
                } else {
                    1
                }
            };
            assert_eq!((reflow(1), reflow(2)), (2, 1));
            assert!(r.replay.lines.windows(2).all(|p| p[0].page < p[1].page
                || (p[0].page == p[1].page
                    && p[0].y_top_sp <= p[1].y_top_sp
                    && (p[0].block_index, p[0].end_item_index)
                        < (p[1].block_index, p[1].end_item_index))));
            r
        };
        let a = replay();
        let b = replay();
        assert_eq!(a.page_atoms_digest, b.page_atoms_digest);
        assert_eq!(a.rfc13_json, b.rfc13_json);
        assert_eq!(a.replay, b.replay);
        max_steps = max_steps.max(a.replay.steps_executed);
        let mut state: Vec<i64> = Vec::new();
        for line in &a.replay.lines {
            state.extend([
                line.page as i64,
                line.y_top_sp.0,
                line.x_left_sp.0,
                line.measure_sp.0,
            ]);
        }
        for anchor in &a.replay.anchors {
            let bbox = anchor.bbox;
            state.extend([bbox.x.0, bbox.y.0, bbox.width.0, bbox.height.0]);
        }
        states.insert(state);
    }
    assert_eq!(states.len(), 20_000);
    println!("20000 deterministic pairs, max steps {max_steps}");
}
