pub mod common;
use common::*;
use weavon_layout_fit::*;

fn budget(i: &ValidatedFit, d: &Domain) -> Result<(usize, usize)> {
    let mut f = fuel();
    let bytes = f.bytes_left();
    let steps = f.steps_left();
    let inv = measure_domain(i, d, &mut Font, &mut labels(&mut Font, i.language), &mut f)?;
    let measured = bytes - f.bytes_left();
    let output = solve(inv, &mut f)?;
    let total = bytes - f.bytes_left();
    let used = steps - f.steps_left();
    verify(i, d, &output, &mut f)?;
    let frame = output.frame();
    let words = frame
        .pages
        .iter()
        .flat_map(|p| &p.placements)
        .map(|p| match &p.unit.content {
            Content::Text(l) => l.logical.split_whitespace().count(),
            _ => 0,
        })
        .sum::<usize>();
    println!(
        "words={words} pages={} tuples={} measure={measured} fit={total} steps={used} verified={} verified_steps={}",
        frame.pages.len(),
        frame.rows.len(),
        bytes - f.bytes_left(),
        steps - f.steps_left()
    );
    assert!(matches!(output, Fit::Feasible { .. }));
    Ok((words, total))
}
#[test]
fn sixteen_paragraphs() {
    let i = base(
        pt(300),
        pt(2000),
        pt(10),
        vec![paragraph(Language::En, &["river"; 100].join(" ")); 16],
        1,
    );
    for scales in [1, 3] {
        let d = Domain {
            hz_scale: Axis {
                first: 100,
                last: 99 + scales,
                step: 1,
                denominator: 100,
            },
            ..Default::default()
        };
        let (words, bytes) = budget(&i, &d).unwrap();
        assert!(bytes < scales as usize * (32 << 20));
        assert_eq!(words, 1600);
    }
}
#[test]
fn figure_beside_normal_paragraph() {
    for n in [60, 120] {
        let mut i = base(
            pt(300),
            pt(400),
            pt(10),
            vec![paragraph(Language::En, &vec!["river"; n].join(" "))],
            1,
        );
        i.design.anchors.push(Anchor {
            id: "photo".into(),
            page: 1,
            bounds: rect(200, 0, 100, 60),
            alignment: Align::End,
            clip: None,
            contour: vec![],
            connector: vec![],
        });
        let (words, bytes) = budget(&i, &Domain::default()).unwrap();
        assert!(bytes < 128 << 20);
        assert_eq!(words, n);
    }
}
#[test]
fn distinct_words_on_sixteen_paragraphs() {
    let blocks = (0..16)
        .map(|j| {
            let words = (0..100)
                .map(|i| format!("w{j:02}{i:02}"))
                .collect::<Vec<_>>()
                .join(" ");
            paragraph(Language::En, &words)
        })
        .collect();
    let i = base(pt(300), pt(2000), pt(10), blocks, 1);
    let d = Domain {
        hz_scale: Axis {
            first: 100,
            last: 102,
            step: 1,
            denominator: 100,
        },
        ..Domain::default()
    };
    let (words, bytes) = budget(&i, &d).unwrap();
    assert_eq!(words, 1600);
    assert!(bytes < 128 << 20);
}
