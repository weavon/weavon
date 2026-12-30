#[path = "../tests/common/mod.rs"]
pub mod common;
use common::*;
use std::time::Instant;
use weavon_layout_fit::*;

fn main() {
    let slot = SlotId("word".into());
    for n in [32_000, 64_000] {
        let content = (0..n)
            .map(|k| {
                if k % 2 == 0 {
                    Inline::Literal("A".into())
                } else {
                    Inline::Slot(slot.clone())
                }
            })
            .collect();
        let mut i = base(
            pt(5 * n),
            pt(10),
            pt(10),
            vec![Block::Paragraph(Paragraph {
                language: Language::En,
                content,
            })],
            1,
        );
        i.candidates.push(wording("word", 0, "م", Language::Ar, 0));
        let mut f = fuel();
        let steps = f.steps_left();
        let bytes = f.bytes_left();
        let start = Instant::now();
        let inv = measure_domain(
            &i,
            &Domain::default(),
            &mut Font,
            &mut labels(&mut Font, i.language),
            &mut f,
        )
        .unwrap();
        let us = start.elapsed().as_micros();
        let used = steps - f.steps_left();
        let charge = bytes - f.bytes_left();
        let fit = solve(inv, &mut f).unwrap();
        let Content::Text(line) = &fit.frame().pages[0].placements[0].unit.content else {
            unreachable!()
        };
        assert_eq!(line.runs.len(), n as usize);
        assert_eq!(line.logical, "Aم".repeat(n as usize / 2));
        println!(
            "chunks={n} us={us} bytes={charge} steps={used} runs={}",
            line.runs.len()
        );
    }
}
