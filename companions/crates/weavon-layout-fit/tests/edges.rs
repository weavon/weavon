pub mod common;
use common::*;
use weavon_layout_fit::*;

fn anchor(page: usize, bounds: BboxSp) -> Anchor {
    Anchor {
        id: "photo".into(),
        page,
        bounds,
        alignment: Align::End,
        contour: vec![],
        clip: None,
        connector: vec![],
    }
}
fn check_min(i: &ValidatedFit, pages: usize) {
    let d = Domain::default();
    let fit = run(i, &d).unwrap();
    verify(i, &d, &fit, &mut fuel()).unwrap();
    let Fit::TooFull { witness, frame, .. } = &fit else {
        panic!()
    };
    assert_eq!(witness.minimum_achievable_pages, pages);
    assert_eq!(frame.pages.len(), pages);
    assert!(witness.required_reduction_sp > 0);
    let table = frame.domain_bytes(&mut fuel()).unwrap();
    let inv = measure_domain(
        i,
        &d,
        &mut Font,
        &mut labels(&mut Font, i.language),
        &mut fuel(),
    )
    .unwrap();
    replay_detached(
        &inv,
        Detached {
            source: &i.source,
            frame: &frame.bytes,
            table: &table,
            layout: fit.layout(),
            optimum: fit.optimum(),
            infeasibility: fit.infeasibility(),
        },
        &mut fuel(),
    )
    .unwrap();
}
#[test]
fn blanks_after_target() {
    let mut i = base(Sp(7), Sp(11), Sp(1), vec![fixed(7, 9)], 1);
    i.policy.allow_blanks = true;
    i.design.capacities = vec![Sp(7), Sp(6), Sp(11)];
    check_min(&i, 3);
}
#[test]
fn blank_page_can_skip_a_short_frame() {
    let mut i = base(
        Sp(12),
        Sp(12),
        Sp(1),
        vec![fixed(4, 4), fixed(5, 8), fixed(2, 7), fixed(3, 1)],
        1,
    );
    i.policy.allow_blanks = true;
    i.design.capacities = vec![Sp(12), Sp(6), Sp(9)];
    i.design
        .anchors
        .push(anchor(1, BboxSp::new(Sp(3), Sp(0), Sp(4), Sp(12)).unwrap()));
    check_min(&i, 3);
}
#[test]
fn late_figure() {
    for blanks in [true, false] {
        let mut i = base(pt(30), pt(50), pt(10), vec![fixed(1, 1)], 1);
        i.design.anchors.push(anchor(2, rect(20, 2, 10, 20)));
        i.policy.allow_blanks = blanks;
        check_min(&i, 2);
    }
}
#[test]
fn hyphens_and_han() {
    for text in [
        "well-known state-of-the-art",
        "中文排版支持汉字自动换行。",
        "spring/summer",
        "spring—summer",
    ] {
        let i = base(
            pt(60),
            pt(100),
            pt(10),
            vec![paragraph(Language::En, text)],
            1,
        );
        let fit = run(&i, &Domain::default()).unwrap();
        let lines: Vec<_> = fit.frame().pages[0]
            .placements
            .iter()
            .filter_map(|p| match &p.unit.content {
                Content::Text(l) => Some(l.logical.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(lines.concat().replace(' ', ""), text.replace(' ', ""));
        assert!(lines.len() > 1);
    }
}
#[test]
fn rational_tracking_endpoints() {
    let i = base(
        pt(100),
        pt(10),
        pt(10),
        vec![paragraph(Language::En, "fit")],
        1,
    );
    for numerator in [-9007199254740999, 9007199254740999] {
        let mut d = Domain {
            tracking: Axis::fixed(numerator, 180143985094819980),
            ..Domain::default()
        };
        let result = run(&i, &d).unwrap();
        verify(&i, &d, &result, &mut fuel()).unwrap();
        assert!(result.layout().contains("0.05"));
        d.tracking.denominator -= 1;
        assert!(d.validate().is_err());
    }
}

#[test]
fn caller_supplied_timing_is_checked_and_replays() {
    let i = spread(Language::Ar, 1, 2);
    let d = Domain::default();
    let fit = run(&i, &d).unwrap();
    for elapsed in [-1., f64::INFINITY, f64::NAN] {
        assert!(fit.emit_layout(elapsed, &mut fuel()).is_err());
    }
    let json = fit.emit_layout(18.125, &mut fuel()).unwrap();
    assert!(json.contains("\"elapsed_ms\":18.125"));
    let inv = measure_domain(
        &i,
        &d,
        &mut Font,
        &mut labels(&mut Font, i.language),
        &mut fuel(),
    )
    .unwrap();
    replay_detached(
        &inv,
        Detached {
            source: &i.source,
            frame: &fit.frame().bytes,
            table: &fit.frame().domain_bytes(&mut fuel()).unwrap(),
            layout: &json,
            optimum: fit.optimum(),
            infeasibility: fit.infeasibility(),
        },
        &mut fuel(),
    )
    .unwrap();
}

#[test]
fn locked_ties_choose_earliest_breaks() {
    for (n, target, blanks, expected) in
        [(10, 2, false, vec![1, 9]), (3, 4, true, vec![0, 0, 0, 3])]
    {
        let mut i = base(
            pt(5),
            pt(90),
            pt(10),
            vec![paragraph(Language::En, &vec!["x"; n].join(" "))],
            target,
        );
        i.policy.allow_blanks = blanks;
        let fit = run(&i, &Domain::default()).unwrap();
        let counts: Vec<_> = fit
            .frame()
            .pages
            .iter()
            .map(|p| p.placements.len())
            .collect();
        assert_eq!(counts, expected);
    }
}

#[test]
fn isolates_balance_on_every_line() {
    let s = "\u{2067} \u{2068}one two three four five\u{2069} \u{2069}";
    let i = base(pt(35), pt(100), pt(10), vec![paragraph(Language::En, s)], 1);
    let fit = run(&i, &Domain::default()).unwrap();
    let page = &fit.frame().pages[0];
    assert!(page.placements.len() > 1);
    let mut letters = String::new();
    for p in &page.placements {
        let Content::Text(l) = &p.unit.content else {
            panic!()
        };
        let mut level = 0;
        for ch in l.logical.chars() {
            match ch {
                '\u{2066}'..='\u{2068}' => level += 1,
                '\u{2069}' => level -= 1,
                ' ' => {}
                _ => {
                    assert_eq!(level, 2);
                    letters.push(ch);
                }
            }
            assert!(level >= 0);
        }
        assert_eq!(level, 0);
        assert!(l.runs.iter().all(|r| {
            !r.text
                .contains(['\u{2066}', '\u{2067}', '\u{2068}', '\u{2069}'])
        }));
    }
    assert_eq!(letters, "onetwothreefourfive");
}

#[test]
fn separators_and_terminators_keep_the_number_direction() {
    for s in ["$100", "10-20", "12/34", "100%%", "١٢٫٣٤"] {
        let runs = visual_runs(s, TextDirection::Rtl, &mut fuel()).unwrap();
        assert_eq!(runs.len(), 1, "{s}");
        assert_eq!(runs[0].direction(), TextDirection::Ltr, "{s}");
    }
}
