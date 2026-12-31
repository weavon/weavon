use weavon_base::Fuel;
use weavon_flow::{
    ChapterInput, CrossRefSpec, FlowBlock, IncrementalBook, OptimizeChooser, PageDpState,
    PageModelConfig,
};

fn fuel() -> Fuel {
    Fuel::new(2_000_000_000, 4_000_000_000, 8192)
}

#[test]
fn mixed_edits_match_the_recursive_global_solver() {
    compare_edits(0xb706_91a0_c82e_5d19, false);
}

#[test]
fn equal_cost_note_placements_match_on_both_sides_of_a_spread() {
    compare_edits(0xa597_92af_78ef_3b26, true);
}

fn compare_edits(mut seed: u64, vary_prices: bool) {
    let mut pick = |n: u32| {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (seed >> 32) as u32 % n
    };
    for case in 0..160 {
        let forced = case % 2 == 0;
        let cfg = PageModelConfig {
            recto_capacity_lines: 32 + pick(5),
            verso_capacity_lines: 32 + pick(5),
            verso_slack_balance_weight: 1 + u64::from(pick(11)),
            recto_slack_linear_weight: if vary_prices { u64::from(pick(23)) } else { 0 },
            verso_slack_linear_weight: if vary_prices { u64::from(pick(23)) } else { 0 },
            slack_quadratic_weight: if vary_prices { u64::from(pick(7)) } else { 4 },
            page_number_extra_slots_by_digits: [pick(2), pick(3), 2, 3, 2, 3],
            max_note_lines_per_page: 5 + pick(5),
            charge_last_page_slack: forced || pick(2) == 0,
            ..Default::default()
        };
        let mut blocks: Vec<_> = (0..12)
            .map(|id| {
                let mut b = FlowBlock::plain(id, if forced { 19 + pick(4) } else { 8 + pick(10) });
                b.break_after_penalty = u64::from(pick(25));
                if id % 4 == 0 {
                    b.cross_refs.push(CrossRefSpec {
                        target_id: 1,
                        extra_lines_by_digits: [0, 1, 1, 2, 2, 3],
                    });
                }
                b
            })
            .collect();
        blocks[8].target_id = Some(1);
        blocks[2].note_lines = 1 + pick(6);
        blocks[1].floats.bottom = 1;
        blocks[6].floats.top = 1;
        if !forced {
            blocks[4].floats.page = 1;
            blocks[5].continuation_lines_on_next = 1 + pick(3);
        }
        let ch = ChapterInput {
            island_id: "isl_seed".into(),
            chapter_ref: "Test".into(),
            blocks: blocks.clone(),
        };
        let mut book = IncrementalBook::new(vec![ch], cfg, 2, &mut fuel()).unwrap();
        for edit in 0..3 {
            if edit != 0 {
                let idx = if edit == 1 { 2 } else { pick(10) as usize };
                if edit == 1 {
                    blocks[idx].note_lines += 7;
                } else {
                    blocks[idx].base_lines += 1;
                }
                book.apply_local_edit(0, idx, blocks[idx].clone(), None, &mut fuel())
                    .unwrap();
            }
            let cold = OptimizeChooser::default()
                .paginate_cold_exact(&blocks, PageDpState::flushed(1), &cfg, &mut fuel())
                .unwrap();
            let actual = book.committed_solution();
            assert_eq!(
                (actual.total_cost, &actual.break_ends, &actual.target_digits),
                (cold.total_cost, &cold.break_ends, &cold.target_digits),
                "case {case}, edit {edit}"
            );
            assert_eq!(
                actual,
                &book.solve_cold_reference(&mut fuel()).unwrap(),
                "case {case}, edit {edit}"
            );
        }
    }
}

#[test]
fn moving_the_first_chapter_changes_its_page_number_range() {
    let cfg = PageModelConfig {
        page_number_extra_slots_by_digits: [0, 3, 1, 2, 2, 2],
        verso_slack_balance_weight: 2,
        ..Default::default()
    };
    let chapters = (0..4)
        .map(|i| ChapterInput {
            island_id: format!("isl_{i}"),
            chapter_ref: format!("Part {i}"),
            blocks: (0..6)
                .map(|j| {
                    let mut b = FlowBlock::plain(10 * i + j, 22 + j as u32);
                    if i == 0 && j == 4 {
                        b.target_id = Some(1);
                    }
                    if j == 0 {
                        b.cross_refs.push(CrossRefSpec {
                            target_id: 1,
                            extra_lines_by_digits: [0, 2, 2, 2, 2, 2],
                        });
                    }
                    if j == 3 {
                        b.note_lines = 2;
                    }
                    b
                })
                .collect(),
        })
        .collect();
    let mut book = IncrementalBook::new(chapters, cfg, 2, &mut fuel()).unwrap();
    for (from, to, width) in [(0, 3, 2), (3, 0, 1), (0, 2, 2), (2, 0, 1)] {
        book.move_chapter(from, to, None, &mut fuel()).unwrap();
        assert_eq!(book.committed_solution().target_digits[&1], width);
        assert_eq!(
            book.committed_solution(),
            &book.solve_cold_reference(&mut fuel()).unwrap()
        );
    }
}

#[test]
fn a_line_height_edit_keeps_bounds_but_rebuilds_the_page_geometry() {
    let chapters = (0..3)
        .map(|i| ChapterInput {
            island_id: format!("isl_{i}"),
            chapter_ref: format!("Part {i}"),
            blocks: (0..30)
                .map(|j| {
                    let mut b = FlowBlock::plain(100 * i + j, 9 + (j % 5) as u32);
                    if j % 7 == 1 {
                        b.note_lines = 5;
                    }
                    if j == 18 {
                        b.floats.top = 2;
                        b.floats.margin = 3;
                    }
                    b
                })
                .collect(),
        })
        .collect();
    let mut cfg = PageModelConfig::default();
    let mut book = IncrementalBook::new(chapters, cfg, 2, &mut fuel()).unwrap();
    let old = book.committed_solution().clone();
    cfg.line_height_sp.0 += 4096;
    book.apply_global_style_change(cfg, None, &mut fuel())
        .unwrap();
    assert_eq!(book.config(), &cfg);
    assert_eq!(&old, book.committed_solution());
    assert_eq!(
        book.committed_solution(),
        &book.solve_cold_reference(&mut fuel()).unwrap()
    );
    cfg.verso_slack_balance_weight = 4;
    book.apply_global_style_change(cfg, None, &mut fuel())
        .unwrap();
    assert_eq!(
        book.committed_solution(),
        &book.solve_cold_reference(&mut fuel()).unwrap()
    );
}
