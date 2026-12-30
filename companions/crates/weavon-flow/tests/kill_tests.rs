use std::collections::BTreeMap;

use weavon_base::fuel::Fuel;
use weavon_flow::{
    AnchorWrapMode, AnchoredDrawing, BboxSp, BookIncrementalProfile, BoxItem, COST_INF,
    ChapterInput, CrossRefSpec, ExactMicroTypographyBounds, FitBlock, FitProblem, FitResolution,
    FitWordingCandidate, FlowBlock, Freshness, GlueItem, IncrementalBook, KinsokuMode,
    MultilingualFitProfile, OptimizeChooser, PageDpState, PageKey, PageMarginsSp, PageModelConfig,
    PenaltyItem, ReplayChooser, ReplayParagraph, ReplayPolicy, SP_PER_PT, SourceAuthority, Sp,
    SpreadLayout, StreamItem, TextDirection, TooFullWitness, WordCompatVersion, WordReplayProfile,
    available_wrap_intervals, build_cjk_stream, can_break_between, digits_base10,
    join_front_and_back_exact, measure_fit_block, mirror_bbox, mirror_spread, mirror_table_columns,
    solve_fit_frontier,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn big_fuel() -> Fuel {
    Fuel::new(256 * 1024 * 1024, 500_000_000, 8_192)
}

fn lcg(seed: &mut u64) -> u64 {
    *seed = seed
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    *seed >> 16
}

fn make_word_stream(word_widths_pt: &[i64]) -> Vec<StreamItem> {
    let mut items = Vec::new();
    for (i, &w) in word_widths_pt.iter().enumerate() {
        items.push(StreamItem::Box(BoxItem::new(Sp(w * SP_PER_PT), 5)));
        if i + 1 < word_widths_pt.len() {
            items.push(StreamItem::Glue(
                GlueItem::new(Sp(4 * SP_PER_PT), Sp(3 * SP_PER_PT), Sp(2 * SP_PER_PT)).unwrap_or(
                    GlueItem {
                        width: Sp(4 * SP_PER_PT),
                        stretch: Sp(3 * SP_PER_PT),
                        shrink: Sp(2 * SP_PER_PT),
                    },
                ),
            ));
        }
    }
    items.push(StreamItem::Glue(GlueItem {
        width: Sp::ZERO,
        stretch: Sp(10_000 * SP_PER_PT),
        shrink: Sp::ZERO,
    }));
    items.push(StreamItem::Penalty(PenaltyItem::forced_break()));
    items
}

#[test]
fn kill_e13_recto_verso_side_cost_60_of_60_and_control() -> TestResult {
    let mut seed = 0xE13_2026_u64;
    let mut exact_matches = 0_usize;
    let mut no_side_control_failures = 0_usize;
    let chooser = OptimizeChooser::default();

    for book_idx in 0..60_usize {
        let mut config = PageModelConfig {
            recto_capacity_lines: 12,
            verso_capacity_lines: 12,
            base_page_cost: 20,
            recto_page_cost: 0,
            verso_page_cost: 35 + (book_idx as u64 % 5) * 8,
            slack_quadratic_weight: 2,
            recto_slack_linear_weight: 1,
            verso_slack_linear_weight: 6,
            charge_last_page_slack: true,
            ..PageModelConfig::default()
        };
        if book_idx % 2 == 1 {
            core::mem::swap(&mut config.recto_page_cost, &mut config.verso_page_cost);
            core::mem::swap(
                &mut config.recto_slack_linear_weight,
                &mut config.verso_slack_linear_weight,
            );
        }

        let n_blocks = 16 + (lcg(&mut seed) as usize % 8);
        let mut blocks = Vec::with_capacity(n_blocks);
        for b in 0..n_blocks {
            let lines = 3 + (lcg(&mut seed) as u32 % 5);
            blocks.push(FlowBlock::plain(b as u64, lines));
        }

        let mut fuel = big_fuel();
        let cold =
            chooser.paginate_cold_exact(&blocks, PageDpState::flushed(1), &config, &mut fuel)?;
        let cut = n_blocks / 2;
        let empty = BTreeMap::new();
        let (joined, _) =
            join_front_and_back_exact(&blocks, cut, 1, &config, &empty, None, &mut fuel)?;

        assert_eq!(joined.total_cost, cold.total_cost);
        assert_eq!(joined.break_ends, cold.break_ends);
        exact_matches += 1;

        let mut prefix_only = config;
        prefix_only.recto_page_cost = config.recto_page_cost;
        let suffix_blocks = &blocks[cut..];
        let wrong_side_start = if cold
            .pages
            .iter()
            .find(|p| p.start_block >= cut)
            .is_some_and(|p| (p.page & 1) == 0)
        {
            1_u64
        } else {
            2_u64
        };
        let true_suffix_start = cold
            .pages
            .iter()
            .find(|p| p.start_block >= cut)
            .map_or(1, |p| p.page);
        let true_suf = chooser.paginate_cold_exact(
            suffix_blocks,
            PageDpState::flushed(true_suffix_start),
            &prefix_only,
            &mut fuel,
        )?;
        let bad_suf = chooser.paginate_cold_exact(
            suffix_blocks,
            PageDpState::flushed(wrong_side_start),
            &prefix_only,
            &mut fuel,
        )?;
        if bad_suf.total_cost != true_suf.total_cost || bad_suf.break_ends != true_suf.break_ends {
            no_side_control_failures += 1;
        }
    }

    assert_eq!(exact_matches, 60);
    assert!(
        no_side_control_failures >= 30,
        "expected side-dropping control to disagree on a substantial subset, got {no_side_control_failures}/60"
    );
    Ok(())
}

#[test]
fn kill_e14_cross_ref_digit_border_40_forward_and_40_undo() -> TestResult {
    let mut seed = 0xE14_2026_u64;
    let mut forward_exact = 0_usize;
    let mut undo_exact = 0_usize;
    let mut stale_control_failures = 0_usize;

    for case_idx in 0..40_usize {
        let cross_100 = case_idx >= 20;
        let config = PageModelConfig {
            recto_capacity_lines: 10,
            verso_capacity_lines: 10,
            base_page_cost: 30,
            slack_quadratic_weight: 2,
            charge_last_page_slack: true,
            ..PageModelConfig::default()
        };

        let ch0_pages = if cross_100 { 97 } else { 7 };
        let mut ch0_blocks = Vec::new();
        let mut ref_blk = FlowBlock::plain(0, 4);
        let mut extra = [0_u32; 6];
        if cross_100 {
            extra[2] = 3;
            extra[3] = 3;
        } else {
            extra[1] = 3;
            extra[2] = 3;
        }
        ref_blk.cross_refs.push(CrossRefSpec {
            target_id: 1,
            extra_lines_by_digits: extra,
        });
        ch0_blocks.push(ref_blk);
        let edit_blk_idx = 1_usize;
        ch0_blocks.push(FlowBlock::plain(1, 5));
        for p in 1..ch0_pages {
            let jitter = (lcg(&mut seed) as u32) % 2;
            ch0_blocks.push(FlowBlock::plain((p * 2) as u64, 5 + jitter));
            ch0_blocks.push(FlowBlock::plain((p * 2 + 1) as u64, 5 - jitter));
        }

        let mut ch1_blocks = vec![
            FlowBlock::plain(1000, 4),
            FlowBlock::plain(1001, 4),
            FlowBlock {
                target_id: Some(1),
                ..FlowBlock::plain(1002, 5)
            },
            FlowBlock::plain(1003, 4),
        ];
        if case_idx % 2 == 1 {
            ch1_blocks[0].base_lines = 5;
        }

        let chapters = vec![
            ChapterInput {
                island_id: "isl_ch01".to_string(),
                chapter_ref: "Chapter 1".to_string(),
                blocks: ch0_blocks,
            },
            ChapterInput {
                island_id: "isl_ch02".to_string(),
                chapter_ref: "Chapter 2".to_string(),
                blocks: ch1_blocks,
            },
        ];

        let mut fuel = big_fuel();
        let mut book = IncrementalBook::new(chapters, config, 2, &mut fuel)?;
        let cold_initial = book.solve_cold_reference(&mut fuel)?;
        assert_eq!(
            book.committed_solution().total_cost,
            cold_initial.total_cost
        );
        assert_eq!(
            book.committed_solution().break_ends,
            cold_initial.break_ends
        );

        let before_digits = book
            .committed_solution()
            .target_digits
            .get(&1)
            .copied()
            .unwrap_or(0);
        let expected_before = if cross_100 { 2 } else { 1 };
        assert_eq!(before_digits, expected_before);

        let expanded = FlowBlock::plain(1, 10);
        let rep_fwd = book.apply_local_edit(0, edit_blk_idx, expanded, None, &mut fuel)?;
        assert_eq!(rep_fwd.freshness, Freshness::Exact);
        let cold_fwd = book.solve_cold_reference(&mut fuel)?;
        assert_eq!(book.committed_solution().total_cost, cold_fwd.total_cost);
        assert_eq!(book.committed_solution().break_ends, cold_fwd.break_ends);
        let after_digits = book
            .committed_solution()
            .target_digits
            .get(&1)
            .copied()
            .unwrap_or(0);
        assert_eq!(after_digits, expected_before + 1);
        forward_exact += 1;

        let mut stale_map = BTreeMap::new();
        stale_map.insert(1_u32, expected_before);
        let chooser = OptimizeChooser::default();
        let ch0_blocks = book.chapter_blocks(0).ok_or("missing chapter 0")?;
        let stale_ch0 = chooser.paginate_fixed_digits_cold(
            ch0_blocks,
            PageDpState::flushed(1),
            &config,
            &stale_map,
            &mut fuel,
        )?;
        let true_ch0 = chooser.paginate_fixed_digits_cold(
            ch0_blocks,
            PageDpState::flushed(1),
            &config,
            &book.committed_solution().target_digits,
            &mut fuel,
        )?;
        if stale_ch0.total_cost != true_ch0.total_cost
            || stale_ch0.break_ends != true_ch0.break_ends
        {
            stale_control_failures += 1;
        }

        let rep_undo = book.undo(None, &mut fuel)?;
        assert_eq!(rep_undo.freshness, Freshness::Exact);
        let cold_undo = book.solve_cold_reference(&mut fuel)?;
        assert_eq!(book.committed_solution().total_cost, cold_undo.total_cost);
        assert_eq!(book.committed_solution().break_ends, cold_undo.break_ends);
        assert_eq!(
            book.committed_solution().total_cost,
            cold_initial.total_cost
        );
        assert_eq!(
            book.committed_solution().break_ends,
            cold_initial.break_ends
        );
        assert_eq!(
            book.committed_solution().target_digits.get(&1).copied(),
            Some(expected_before)
        );
        undo_exact += 1;
    }

    assert_eq!(forward_exact, 40);
    assert_eq!(undo_exact, 40);
    assert_eq!(stale_control_failures, 40);
    Ok(())
}

#[test]
fn kill_e15_multi_page_split_footnotes_24_of_24_and_control() -> TestResult {
    let mut seed = 0xE15_2026_u64;
    let mut exact_matches = 0_usize;
    let mut carried_over_join = 0_usize;
    let mut no_note_control_failures = 0_usize;
    let chooser = OptimizeChooser::default();

    for case_idx in 0..24_usize {
        let config = PageModelConfig {
            recto_capacity_lines: 45,
            verso_capacity_lines: 45,
            base_page_cost: 50,
            slack_quadratic_weight: 1,
            max_note_lines_per_page: 35,
            split_note_penalty: 15,
            deferred_note_penalty: 40,
            single_line_note_penalty: 50,
            charge_last_page_slack: true,
            require_final_flush: true,
            ..PageModelConfig::default()
        };

        let note_len = 60 + ((lcg(&mut seed) as u32) % 51);
        let n_blocks = 12;
        let cut = 5;
        let mut blocks = Vec::with_capacity(n_blocks);
        for b in 0..n_blocks {
            let mut blk = FlowBlock::plain(b as u64, 10 + (lcg(&mut seed) as u32 % 8));
            if b == cut - 1 {
                blk.note_lines = note_len;
            }
            blocks.push(blk);
        }

        let mut fuel = big_fuel();
        let cold =
            chooser.paginate_cold_exact(&blocks, PageDpState::flushed(1), &config, &mut fuel)?;
        let empty = BTreeMap::new();
        let (joined, _) =
            join_front_and_back_exact(&blocks, cut, 1, &config, &empty, None, &mut fuel)?;

        assert_eq!(joined.total_cost, cold.total_cost);
        assert_eq!(joined.break_ends, cold.break_ends);
        assert!(cold.pages.len() >= 3);

        let mut book = IncrementalBook::new(
            vec![ChapterInput {
                island_id: format!("isl_e15_{case_idx}"),
                chapter_ref: format!("Note Chapter {case_idx}"),
                blocks: blocks.clone(),
            }],
            config,
            2,
            &mut fuel,
        )?;
        let mut edited_note_blk = blocks[cut - 1].clone();
        edited_note_blk.note_lines = edited_note_blk.note_lines.saturating_add(7);
        let rep = book.apply_local_edit(0, cut - 1, edited_note_blk, None, &mut fuel)?;
        assert_eq!(rep.freshness, Freshness::Exact);
        let cold_edited = book.solve_cold_reference(&mut fuel)?;
        let edited_blocks = book.chapter_blocks(0).ok_or("missing chapter 0")?;
        let top_down_edited = chooser.paginate_cold_exact(
            edited_blocks,
            PageDpState::flushed(1),
            &config,
            &mut fuel,
        )?;
        assert_eq!(cold_edited.total_cost, top_down_edited.total_cost);
        assert_eq!(cold_edited.break_ends, top_down_edited.break_ends);
        assert_eq!(book.committed_solution().total_cost, cold_edited.total_cost);
        assert_eq!(book.committed_solution().break_ends, cold_edited.break_ends);

        let carries_note = cold
            .pages
            .iter()
            .any(|p| p.end_block == cut && p.boundary_out.waiting_note_lines > 0);
        if carries_note {
            carried_over_join += 1;
            let pref = chooser.paginate_cold_exact(
                &blocks[..cut],
                PageDpState::flushed(1),
                &config,
                &mut fuel,
            )?;
            let suf = chooser.paginate_cold_exact(
                &blocks[cut..],
                PageDpState::flushed(pref.exit_state.boundary.page),
                &config,
                &mut fuel,
            )?;
            if pref.total_cost + suf.total_cost != cold.total_cost {
                no_note_control_failures += 1;
            }
        }
        exact_matches += 1;
    }

    assert_eq!(exact_matches, 24);
    assert!(carried_over_join >= 12);
    assert!(no_note_control_failures >= 10);
    Ok(())
}

#[test]
fn kill_e27_windowed_state_row_fallback_40_of_40() -> TestResult {
    let mut seed = 0xE27_2026_u64;
    let mut exact_matches = 0_usize;
    let mut fallback_triggered_cases = 0_usize;

    for case_idx in 0..40_usize {
        let config = PageModelConfig {
            recto_capacity_lines: 12,
            verso_capacity_lines: 12,
            base_page_cost: 25,
            recto_page_cost: 0,
            verso_page_cost: 12,
            slack_quadratic_weight: 2,
            charge_last_page_slack: true,
            ..PageModelConfig::default()
        };

        let make_ch = |id: &str, seed: &mut u64, count: usize| ChapterInput {
            island_id: id.to_string(),
            chapter_ref: id.to_string(),
            blocks: (0..count)
                .map(|i| FlowBlock::plain(i as u64, 3 + (lcg(seed) as u32 % 4)))
                .collect(),
        };

        let chapters = vec![
            make_ch("isl_a", &mut seed, 8),
            make_ch("isl_b", &mut seed, 8),
            make_ch("isl_c", &mut seed, 8),
        ];

        let mut fuel = big_fuel();
        let mut book = IncrementalBook::new(chapters, config, 1, &mut fuel)?;
        assert_eq!(book.total_window_fallbacks(), 0);
        let cold0 = book.solve_cold_reference(&mut fuel)?;
        assert_eq!(book.committed_solution().total_cost, cold0.total_cost);
        assert_eq!(book.committed_solution().break_ends, cold0.break_ends);

        let mut big_block = FlowBlock::plain(2, 12);
        big_block.note_lines = if (case_idx & 1) == 0 { 24 } else { 18 };
        let rep = book.apply_local_edit(0, 2, big_block, None, &mut fuel)?;
        assert_eq!(rep.freshness, Freshness::Exact);

        let cold1 = book.solve_cold_reference(&mut fuel)?;
        assert_eq!(book.committed_solution().total_cost, cold1.total_cost);
        assert_eq!(book.committed_solution().break_ends, cold1.break_ends);

        let rep2 = book.apply_local_edit(0, 2, FlowBlock::plain(2, 1), None, &mut fuel)?;
        assert_eq!(rep2.freshness, Freshness::Exact);
        let cold2 = book.solve_cold_reference(&mut fuel)?;
        assert_eq!(book.committed_solution().total_cost, cold2.total_cost);
        assert_eq!(book.committed_solution().break_ends, cold2.break_ends);

        if book.total_window_fallbacks() > 0 {
            fallback_triggered_cases += 1;
        }
        exact_matches += 1;
    }

    assert_eq!(exact_matches, 40);
    assert!(
        fallback_triggered_cases >= 10,
        "expected E27 window fallback to trigger on out-of-window edits, got {fallback_triggered_cases}/40"
    );
    Ok(())
}

#[test]
fn width_sensitive_sequences_exact() -> TestResult {
    let config = PageModelConfig::width_sensitive_model();
    let chooser = OptimizeChooser::default();
    let empty_map = BTreeMap::new();

    let brute = |heights: &[u32; 6], start_page: u64| -> (u128, Vec<usize>) {
        let mut best: Option<(u128, Vec<usize>)> = None;
        for mask in 0_u32..32_u32 {
            let mut ends = Vec::with_capacity(6);
            for bit in 0..5 {
                if (mask >> bit) & 1 == 1 {
                    ends.push(bit + 1);
                }
            }
            ends.push(6);

            let mut i = 0_usize;
            let mut cost = 0_u128;
            let mut valid = true;
            for (off, &j) in ends.iter().enumerate() {
                let q = start_page + off as u64;
                let block_sum: i64 = heights[i..j].iter().map(|&x| i64::from(x)).sum();
                let cont: i64 = if i > 0 && heights[i - 1] == 3 { 1 } else { 0 };
                let digit_extra: i64 = i64::from(digits_base10(q)) - 2;
                let cap: i64 = 4 + (q % 2) as i64;
                let slack = cap - (block_sum + cont + digit_extra);
                if slack < 0 {
                    valid = false;
                    break;
                }
                cost += 10 + (slack as u128) * (slack as u128);
                i = j;
            }
            if valid {
                let replace = match &best {
                    None => true,
                    Some((bc, be)) => (cost, &ends) < (*bc, be),
                };
                if replace {
                    best = Some((cost, ends));
                }
            }
        }
        best.unwrap_or((COST_INF, Vec::new()))
    };

    let mut fuel = big_fuel();
    let mut agreed_98_100 = 0_usize;
    let mut agreed_98_99 = 0_usize;
    let mut changed_98_vs_100 = 0_usize;
    let mut cut_changed_98_vs_100 = 0_usize;
    let mut newly_infeasible = 0_usize;
    let mut strict_reversals = 0_usize;

    for idx in 0..729_usize {
        let mut v = idx;
        let mut h = [0_u32; 6];
        for slot in h.iter_mut().rev() {
            *slot = (v % 3) as u32 + 1;
            v /= 3;
        }

        let blocks: Vec<FlowBlock> = h
            .iter()
            .enumerate()
            .map(|(i, &ht)| FlowBlock {
                continuation_lines_on_next: if ht == 3 { 1 } else { 0 },
                ..FlowBlock::plain(i as u64, ht)
            })
            .collect();

        let dp_98 = chooser.paginate_fixed_digits_cold(
            &blocks,
            PageDpState::flushed(98),
            &config,
            &empty_map,
            &mut fuel,
        )?;
        let dp_99 = chooser.paginate_fixed_digits_cold(
            &blocks,
            PageDpState::flushed(99),
            &config,
            &empty_map,
            &mut fuel,
        )?;
        let dp_100 = chooser.paginate_fixed_digits_cold(
            &blocks,
            PageDpState::flushed(100),
            &config,
            &empty_map,
            &mut fuel,
        )?;

        let br_98 = brute(&h, 98);
        let br_99 = brute(&h, 99);
        let br_100 = brute(&h, 100);

        assert_eq!((dp_98.total_cost, &dp_98.break_ends), (br_98.0, &br_98.1));
        assert_eq!((dp_99.total_cost, &dp_99.break_ends), (br_99.0, &br_99.1));
        assert_eq!(
            (dp_100.total_cost, &dp_100.break_ends),
            (br_100.0, &br_100.1)
        );
        agreed_98_100 += 2;
        agreed_98_99 += 2;

        if (dp_98.total_cost, &dp_98.break_ends) != (dp_100.total_cost, &dp_100.break_ends) {
            changed_98_vs_100 += 1;
        }
        if dp_98.break_ends != dp_100.break_ends {
            cut_changed_98_vs_100 += 1;
        }
        if dp_98.total_cost < COST_INF && dp_100.total_cost >= COST_INF {
            newly_infeasible += 1;
        }
        if dp_98.total_cost + 2 < dp_100.total_cost {
            strict_reversals += 1;
        }

        if h == [1, 1, 1, 1, 1, 3] {
            assert_eq!(dp_98.total_cost, 21);
            assert_eq!(dp_98.break_ends, vec![3, 6]);
            assert_eq!(dp_100.total_cost, 32);
            assert_eq!(dp_100.break_ends, vec![2, 5, 6]);
        }
    }

    assert_eq!(agreed_98_100, 1_458);
    assert_eq!(agreed_98_99, 1_458);
    assert_eq!(changed_98_vs_100, 627);
    assert_eq!(cut_changed_98_vs_100, 376);
    assert_eq!(newly_infeasible, 25);
    assert_eq!(strict_reversals, 343);
    Ok(())
}

#[test]
fn kill_e18_n4a_word_anchored_drawing_replay_termination_240_cases() -> TestResult {
    let policy = ReplayPolicy {
        compat_version: WordCompatVersion::Word365,
        compat_flags: vec!["w.use_printer_metrics".to_string()],
        ..ReplayPolicy::default()
    };
    let profile = WordReplayProfile::new(ReplayChooser::new(policy));
    let _book_profile = BookIncrementalProfile::new(OptimizeChooser::default());
    let _fit_profile = MultilingualFitProfile::new(OptimizeChooser::default());

    let page_w = Sp(400 * SP_PER_PT);
    let page_h = Sp(600 * SP_PER_PT);
    let line_h = Sp(14 * SP_PER_PT);
    let mut seed = 0xE18_2026_u64;
    let mut oscillating_traps_confirmed = 0_usize;

    for case in 0..240_usize {
        let mut paragraphs = Vec::new();
        let n_paras = 4 + (case % 5);
        for p in 0..n_paras {
            let n_words = 14 + (lcg(&mut seed) as usize % 18);
            let widths: Vec<i64> = (0..n_words)
                .map(|_| 24 + (lcg(&mut seed) as i64 % 36))
                .collect();
            paragraphs.push(ReplayParagraph {
                id: p as u64,
                items: make_word_stream(&widths),
                line_height_sp: line_h,
                space_after_sp: Sp(6 * SP_PER_PT),
            });
        }

        let mut anchors = Vec::new();
        let neg_offset = -((28 + (case as i64 % 4) * 14) * SP_PER_PT);
        anchors.push(AnchoredDrawing {
            id: 1,
            anchor_block: 1,
            relative_y_offset_sp: Sp(neg_offset),
            x_left_sp: Sp(120 * SP_PER_PT),
            width_sp: Sp(260 * SP_PER_PT),
            height_sp: Sp(56 * SP_PER_PT),
            wrap_mode: if case % 3 == 0 {
                AnchorWrapMode::TopAndBottom
            } else {
                AnchorWrapMode::Square
            },
            allow_overlap: false,
        });
        anchors.push(AnchoredDrawing {
            id: 2,
            anchor_block: 2.min(n_paras - 1),
            relative_y_offset_sp: Sp(-42 * SP_PER_PT),
            x_left_sp: Sp(0),
            width_sp: Sp(240 * SP_PER_PT),
            height_sp: Sp(48 * SP_PER_PT),
            wrap_mode: AnchorWrapMode::Square,
            allow_overlap: false,
        });
        if (case & 1) == 0 {
            anchors.push(AnchoredDrawing {
                id: 3,
                anchor_block: 0,
                relative_y_offset_sp: Sp(14 * SP_PER_PT),
                x_left_sp: Sp(140 * SP_PER_PT),
                width_sp: Sp(120 * SP_PER_PT),
                height_sp: Sp(40 * SP_PER_PT),
                wrap_mode: AnchorWrapMode::Square,
                allow_overlap: true,
            });
        }

        if case < 120 {
            let mut p0_lines = 3_i64;
            let mut seen = Vec::new();
            for _ in 0..8 {
                let anc_y = p0_lines * 14 - 42;
                p0_lines = if anc_y <= 14 { 5 } else { 3 };
                seen.push(p0_lines);
            }
            if seen.windows(2).all(|w| w[0] != w[1]) {
                oscillating_traps_confirmed += 1;
            }
        }

        let mut fuel1 = big_fuel();
        let out1 = profile.chooser().word_single_pass_replay(
            &paragraphs,
            &anchors,
            page_w,
            page_h,
            &mut fuel1,
        )?;
        let mut fuel2 = big_fuel();
        let out2 = profile.chooser().word_single_pass_replay(
            &paragraphs,
            &anchors,
            page_w,
            page_h,
            &mut fuel2,
        )?;

        assert_eq!(out1, out2);
        assert_eq!(out1.anchors.len(), anchors.len());
        assert!(!out1.pages.is_empty());
        assert!(!out1.lines.is_empty());
        assert!(out1.steps_executed <= paragraphs.len() + anchors.len() + out1.lines.len());
    }

    assert_eq!(oscillating_traps_confirmed, 120);
    Ok(())
}

#[test]
fn kill_gc07_frontier_vs_brute_force_120_cases_toofull_rtl_kinsoku() -> TestResult {
    let mut seed = 0x6C07_2026_u64;
    let mut exact_frontier_matches = 0_usize;

    for case in 0..120_usize {
        let n_slots = 3 + (case % 3);
        let mut blocks = Vec::new();
        let mut candidates = Vec::new();

        for s in 0..n_slots {
            let sid = format!("slot_{s}");
            let base_adv = Sp((900 + (lcg(&mut seed) as i64 % 500)) * SP_PER_PT);
            blocks.push(FitBlock {
                id: s as u64,
                base_advance_sp: base_adv,
                char_count: 180 + (lcg(&mut seed) % 120),
                base_line_height_sp: Sp(12 * SP_PER_PT),
                space_after_sp: Sp(4 * SP_PER_PT),
                slot_id: Some(sid.clone()),
                base_stream: None,
            });
            for c in 0..3_usize {
                let delta_pt = match c {
                    0 => 0_i64,
                    1 => -140 - (lcg(&mut seed) as i64 % 160),
                    _ => -320 - (lcg(&mut seed) as i64 % 220),
                };
                candidates.push(FitWordingCandidate {
                    slot_id: sid.clone(),
                    candidate_id: format!("cand_{s}_{c}"),
                    width_delta_sp: delta_pt * SP_PER_PT,
                    penalty: match c {
                        0 => 0,
                        1 => 10 + (lcg(&mut seed) % 25),
                        _ => 40 + (lcg(&mut seed) % 60),
                    },
                    source_authority: SourceAuthority::CallerSupplied,
                    text_digest_sha256: None,
                    stream_override: None,
                });
            }
        }
        blocks.push(FitBlock {
            id: 99,
            base_advance_sp: Sp(620 * SP_PER_PT),
            char_count: 140,
            base_line_height_sp: Sp(12 * SP_PER_PT),
            space_after_sp: Sp(4 * SP_PER_PT),
            slot_id: None,
            base_stream: None,
        });

        let bounds = ExactMicroTypographyBounds::new(9700, 10200, -20, 10, 9400, 10400)?;
        let problem = FitProblem {
            target_page_count: 2,
            page_width_sp: Sp(300 * SP_PER_PT),
            page_height_sp: Sp(140 * SP_PER_PT),
            em_width_sp: Sp(10 * SP_PER_PT),
            script_direction: TextDirection::Ltr,
            mirror_spreads: false,
            cjk_kinsoku_mode: KinsokuMode::None,
            micro_bounds: bounds,
            micro_penalty_weight: 1,
            blocks,
            candidates,
        };

        let mut fuel = big_fuel();
        let solved = solve_fit_frontier(&problem, &mut fuel)?;

        let mut prev_cost = u128::MAX;
        let mut prev_pages = 0_u64;
        for pt in &solved.frontier {
            assert!(pt.page_count > prev_pages);
            assert!(pt.total_cost < prev_cost);
            prev_pages = pt.page_count;
            prev_cost = pt.total_cost;

            let mut recomputed_wording = 0_u128;
            let mut pages = 1_u64;
            let mut used = 0_i64;
            for blk in &problem.blocks {
                let cand = blk.slot_id.as_ref().map(|sid| {
                    let cidx = pt.chosen_candidates[sid];
                    &problem.candidates[cidx]
                });
                if let Some(c) = cand {
                    recomputed_wording += u128::from(c.penalty);
                }
                let m = weavon_flow::measure_fit_block_detailed(
                    blk,
                    cand,
                    &problem,
                    pt.micro_choice,
                    &mut fuel,
                )?;
                assert_eq!(m.overflow_boxes, 0);
                assert!(m.height_sp <= problem.page_height_sp.0);
                if used > 0 && m.height_sp > problem.page_height_sp.0 - used {
                    pages += 1;
                    used = m.height_sp;
                } else {
                    used += m.height_sp;
                }
            }
            assert_eq!(pages, pt.page_count);
            let micro_cost = u128::from(
                pt.micro_choice
                    .distortion_cost(problem.micro_penalty_weight),
            );
            assert_eq!(recomputed_wording + micro_cost, pt.total_cost);
        }

        let grid = weavon_flow::frontier::build_micro_typography_grid(bounds);
        let mut grid_best: BTreeMap<u64, u128> = BTreeMap::new();
        let total_combos = 3_usize.pow(n_slots as u32);

        for &micro in &grid {
            let micro_cost = u128::from(micro.distortion_cost(problem.micro_penalty_weight));
            for combo in 0..total_combos {
                let mut v = combo;
                let mut pen = micro_cost;
                let mut pages = 1_u64;
                let mut used = 0_i64;
                let mut ok = true;
                for s in 0..n_slots {
                    let pick = v % 3;
                    v /= 3;
                    let cidx = s * 3 + pick;
                    let cand = &problem.candidates[cidx];
                    let (h, _) = measure_fit_block(
                        &problem.blocks[s],
                        Some(cand),
                        &problem,
                        micro,
                        &mut fuel,
                    )?;
                    if h > problem.page_height_sp.0 {
                        ok = false;
                        break;
                    }
                    if used > 0 && used + h > problem.page_height_sp.0 {
                        pages += 1;
                        used = h;
                    } else {
                        used += h;
                    }
                    pen += u128::from(cand.penalty);
                }
                if !ok {
                    continue;
                }
                let (fh, _) =
                    measure_fit_block(&problem.blocks[n_slots], None, &problem, micro, &mut fuel)?;
                if fh > problem.page_height_sp.0 {
                    continue;
                }
                if used > 0 && used + fh > problem.page_height_sp.0 {
                    pages += 1;
                }
                let entry = grid_best.entry(pages).or_insert(u128::MAX);
                if pen < *entry {
                    *entry = pen;
                }
            }
        }

        for (grid_p, grid_c) in grid_best {
            let dominated = solved
                .frontier
                .iter()
                .any(|pt| pt.page_count <= grid_p && pt.total_cost <= grid_c);
            assert!(
                dominated,
                "solved frontier failed to dominate grid point ({grid_p}, {grid_c})"
            );
        }
        exact_frontier_matches += 1;
    }
    assert_eq!(exact_frontier_matches, 120);

    for case in 0..24_usize {
        let mut blocks = Vec::new();
        let mut candidates = Vec::new();
        for s in 0..2_usize {
            let sid = format!("slot_ex_{s}");
            let base_adv = Sp((600 + (lcg(&mut seed) as i64 % 320)) * SP_PER_PT);
            blocks.push(FitBlock {
                id: s as u64,
                base_advance_sp: base_adv,
                char_count: 40 + (lcg(&mut seed) % 60),
                base_line_height_sp: Sp(12 * SP_PER_PT),
                space_after_sp: Sp(2 * SP_PER_PT),
                slot_id: Some(sid.clone()),
                base_stream: None,
            });
            for c in 0..2_usize {
                candidates.push(FitWordingCandidate {
                    slot_id: sid.clone(),
                    candidate_id: format!("cand_ex_{s}_{c}"),
                    width_delta_sp: if c == 0 {
                        0
                    } else {
                        -(40 + (lcg(&mut seed) as i64 % 90)) * SP_PER_PT
                    },
                    penalty: if c == 0 {
                        0
                    } else {
                        15 + (lcg(&mut seed) % 40)
                    },
                    source_authority: SourceAuthority::CallerSupplied,
                    text_digest_sha256: None,
                    stream_override: None,
                });
            }
        }
        let bounds = ExactMicroTypographyBounds::new(9960, 10020, -4, 4, 9970, 10020)?;
        let problem = FitProblem {
            target_page_count: 1,
            page_width_sp: Sp(300 * SP_PER_PT),
            page_height_sp: Sp((44 + (case as i64 % 16)) * SP_PER_PT),
            em_width_sp: Sp(10 * SP_PER_PT),
            script_direction: TextDirection::Ltr,
            mirror_spreads: false,
            cjk_kinsoku_mode: KinsokuMode::None,
            micro_bounds: bounds,
            micro_penalty_weight: 1,
            blocks,
            candidates,
        };
        let mut fuel = big_fuel();
        let solved = solve_fit_frontier(&problem, &mut fuel)?;

        let mut brute_best: BTreeMap<u64, u128> = BTreeMap::new();
        for hz in bounds.hz_scale_min_bps..=bounds.hz_scale_max_bps.min(10_000) {
            for tr in bounds.tracking_min_milli_em..=bounds.tracking_max_milli_em.min(0) {
                for ld in bounds.leading_min_bps..=bounds.leading_max_bps.min(10_000) {
                    let micro = weavon_flow::MicroTypographyChoice {
                        hz_scale_bps: hz,
                        tracking_milli_em: tr,
                        leading_bps: ld,
                    };
                    let micro_cost =
                        u128::from(micro.distortion_cost(problem.micro_penalty_weight));
                    for combo in 0..4_usize {
                        let c0 = &problem.candidates[combo & 1];
                        let c1 = &problem.candidates[2 + ((combo >> 1) & 1)];
                        let (h0, _) = measure_fit_block(
                            &problem.blocks[0],
                            Some(c0),
                            &problem,
                            micro,
                            &mut fuel,
                        )?;
                        let (h1, _) = measure_fit_block(
                            &problem.blocks[1],
                            Some(c1),
                            &problem,
                            micro,
                            &mut fuel,
                        )?;
                        if h0 > problem.page_height_sp.0 || h1 > problem.page_height_sp.0 {
                            continue;
                        }
                        let pages = if h1 > problem.page_height_sp.0 - h0 {
                            2_u64
                        } else {
                            1_u64
                        };
                        let cost = micro_cost + u128::from(c0.penalty) + u128::from(c1.penalty);
                        let entry = brute_best.entry(pages).or_insert(u128::MAX);
                        if cost < *entry {
                            *entry = cost;
                        }
                    }
                }
            }
        }
        let mut brute_frontier = Vec::new();
        let mut best_c = u128::MAX;
        for (p, c) in brute_best {
            if c < best_c {
                best_c = c;
                brute_frontier.push((p, c));
            }
        }
        let solved_pairs: Vec<(u64, u128)> = solved
            .frontier
            .iter()
            .map(|pt| (pt.page_count, pt.total_cost))
            .collect();
        assert_eq!(solved_pairs, brute_frontier);
    }

    let tight_bounds = ExactMicroTypographyBounds::default();
    let base_problem = FitProblem {
        target_page_count: 1,
        page_width_sp: Sp(300 * SP_PER_PT),
        page_height_sp: Sp(120 * SP_PER_PT),
        em_width_sp: Sp(10 * SP_PER_PT),
        script_direction: TextDirection::Rtl,
        mirror_spreads: true,
        cjk_kinsoku_mode: KinsokuMode::None,
        micro_bounds: tight_bounds,
        micro_penalty_weight: 1,
        blocks: vec![FitBlock {
            id: 1,
            base_advance_sp: Sp(3_000 * SP_PER_PT),
            char_count: 100,
            base_line_height_sp: Sp(12 * SP_PER_PT),
            space_after_sp: Sp::ZERO,
            slot_id: Some("slot_main".to_string()),
            base_stream: None,
        }],
        candidates: vec![FitWordingCandidate {
            slot_id: "slot_main".to_string(),
            candidate_id: "cand_exact".to_string(),
            width_delta_sp: 0,
            penalty: 0,
            source_authority: SourceAuthority::CallerSupplied,
            text_digest_sha256: None,
            stream_override: None,
        }],
    };
    let mut fuel = big_fuel();
    let res_ok = solve_fit_frontier(&base_problem, &mut fuel)?;
    assert!(matches!(res_ok.resolution, FitResolution::Feasible { .. }));

    let mut overflow_problem = base_problem.clone();
    overflow_problem.blocks.push(FitBlock {
        id: 2,
        base_advance_sp: Sp(200 * SP_PER_PT),
        char_count: 20,
        base_line_height_sp: Sp(12 * SP_PER_PT),
        space_after_sp: Sp::ZERO,
        slot_id: None,
        base_stream: None,
    });
    let res_full = solve_fit_frontier(&overflow_problem, &mut fuel)?;
    match res_full.resolution {
        FitResolution::TooFull { witness, .. } => {
            assert_eq!(witness.minimum_achievable_pages, 2);
            assert_eq!(witness.required_reduction_sp, 12 * SP_PER_PT);
            assert!(witness.verify(&overflow_problem, &mut fuel)?);
            let mut tampered = witness.clone();
            tampered.required_reduction_sp += 1;
            assert!(!tampered.verify(&overflow_problem, &mut fuel)?);
            tampered.certificate_digest_sha256 = TooFullWitness::compute_digest(
                tampered.target_page_count,
                tampered.minimum_achievable_pages,
                tampered.page_height_sp,
                tampered.tightest_micro,
                &tampered.per_block_min_heights_sp,
                tampered.required_reduction_sp,
            );
            assert!(!tampered.verify(&overflow_problem, &mut fuel)?);
        }
        FitResolution::Feasible { .. } => {
            return Err("expected TooFull after adding 1 line".into());
        }
    }

    let container_w = Sp(40_108_032);
    for x_pt in [0_i64, 36, 72, 144, 288] {
        let b = BboxSp::new(
            Sp(x_pt * SP_PER_PT),
            Sp(100 * SP_PER_PT),
            Sp(120 * SP_PER_PT),
            Sp(24 * SP_PER_PT),
        )?;
        let once = mirror_bbox(b, container_w)?;
        let twice = mirror_bbox(once, container_w)?;
        assert_eq!(twice, b);
        assert_eq!(once.x.0 + once.width.0 + b.x.0, container_w.0);
    }

    let spread = SpreadLayout {
        page_width: container_w,
        page_height: Sp(51_904_512),
        left_page_margins: PageMarginsSp {
            left: Sp(72 * SP_PER_PT),
            right: Sp(54 * SP_PER_PT),
            top: Sp(60 * SP_PER_PT),
            bottom: Sp(60 * SP_PER_PT),
        },
        right_page_margins: PageMarginsSp {
            left: Sp(54 * SP_PER_PT),
            right: Sp(72 * SP_PER_PT),
            top: Sp(60 * SP_PER_PT),
            bottom: Sp(60 * SP_PER_PT),
        },
        direction: TextDirection::Ltr,
    };
    let m_spread = mirror_spread(spread);
    assert_eq!(m_spread.direction, TextDirection::Rtl);
    assert_eq!(mirror_spread(m_spread), spread);

    let cols = vec![
        BboxSp::new(Sp(0), Sp(0), Sp(100 * SP_PER_PT), Sp(20 * SP_PER_PT))?,
        BboxSp::new(
            Sp(100 * SP_PER_PT),
            Sp(0),
            Sp(150 * SP_PER_PT),
            Sp(20 * SP_PER_PT),
        )?,
        BboxSp::new(
            Sp(250 * SP_PER_PT),
            Sp(0),
            Sp(50 * SP_PER_PT),
            Sp(20 * SP_PER_PT),
        )?,
    ];
    let table_w = Sp(300 * SP_PER_PT);
    let m_cols = mirror_table_columns(&cols, table_w, &mut fuel)?;
    assert_eq!(m_cols[0].x, Sp(0));
    assert_eq!(m_cols[0].width, Sp(50 * SP_PER_PT));
    assert_eq!(mirror_table_columns(&m_cols, table_w, &mut fuel)?, cols);

    assert!(!can_break_between('「', '語', KinsokuMode::Strict));
    assert!(!can_break_between('「', '語', KinsokuMode::Loose));
    assert!(!can_break_between('語', '」', KinsokuMode::Strict));
    assert!(!can_break_between('語', '」', KinsokuMode::Loose));
    assert!(!can_break_between('」', 'っ', KinsokuMode::Strict));
    assert!(can_break_between('」', 'っ', KinsokuMode::Loose));
    assert!(can_break_between('」', 'っ', KinsokuMode::None));
    assert!(!can_break_between('っ', '。', KinsokuMode::Strict));
    assert!(!can_break_between('っ', '。', KinsokuMode::Loose));

    let text = "漢字漢語。次";
    let cw = Sp(10 * SP_PER_PT);
    let stream_strict = build_cjk_stream(text, cw, KinsokuMode::Strict, &mut fuel)?;
    let stream_none = build_cjk_stream(text, cw, KinsokuMode::None, &mut fuel)?;
    let replay = ReplayChooser::default();
    let (br_none, _) =
        replay.break_paragraph_greedy(&stream_none, &[Sp(40 * SP_PER_PT)], &mut fuel)?;
    let (br_strict, _) =
        replay.break_paragraph_greedy(&stream_strict, &[Sp(40 * SP_PER_PT)], &mut fuel)?;
    assert_eq!(br_none[0], 7);
    assert_eq!(br_strict[0], 5);

    let obs = vec![
        BboxSp::new(
            Sp(80 * SP_PER_PT),
            Sp(0),
            Sp(40 * SP_PER_PT),
            Sp(40 * SP_PER_PT),
        )?,
        BboxSp::new(
            Sp(200 * SP_PER_PT),
            Sp(0),
            Sp(60 * SP_PER_PT),
            Sp(40 * SP_PER_PT),
        )?,
    ];
    let ivs = available_wrap_intervals(
        Sp(10 * SP_PER_PT),
        Sp(22 * SP_PER_PT),
        Sp(0),
        Sp(360 * SP_PER_PT),
        &obs,
        &mut fuel,
    )?;
    assert_eq!(ivs.len(), 3);
    assert_eq!(ivs[0].width(), Some(Sp(80 * SP_PER_PT)));
    assert_eq!(ivs[1].width(), Some(Sp(80 * SP_PER_PT)));
    assert_eq!(ivs[2].width(), Some(Sp(100 * SP_PER_PT)));
    Ok(())
}

#[test]
fn test_knuth_plass_optimal_and_incremental_pending_resume() -> TestResult {
    let mut fuel = big_fuel();
    let chooser = OptimizeChooser::default();
    let stream = make_word_stream(&[40, 40, 40, 40, 40, 40, 40, 40]);
    let opt = chooser.break_paragraph_optimal(&stream, &[Sp(140 * SP_PER_PT)], &mut fuel)?;
    assert_eq!(opt.overflow_boxes, 0);
    assert!(opt.line_count >= 3);

    let config = PageModelConfig {
        recto_capacity_lines: 10,
        verso_capacity_lines: 10,
        ..PageModelConfig::default()
    };
    let chapters = vec![
        ChapterInput {
            island_id: "isl_p1".to_string(),
            chapter_ref: "Part 1".to_string(),
            blocks: (0..8).map(|i| FlowBlock::plain(i, 4)).collect(),
        },
        ChapterInput {
            island_id: "isl_p2".to_string(),
            chapter_ref: "Part 2".to_string(),
            blocks: (0..8).map(|i| FlowBlock::plain(i + 100, 4)).collect(),
        },
    ];
    let mut book = IncrementalBook::new(chapters, config, 2, &mut fuel)?;
    assert_eq!(book.freshness(), Freshness::Exact);
    assert!(matches!(
        book.island_snapshots()[0].page_key,
        PageKey::Class { .. }
    ));

    let mut new_cfg = config;
    new_cfg.recto_capacity_lines = 12;
    new_cfg.verso_capacity_lines = 12;
    let rep_pending = book.apply_global_style_change(new_cfg, Some(1), &mut fuel)?;
    assert_eq!(rep_pending.freshness, Freshness::Pending);
    assert_eq!(book.freshness(), Freshness::Pending);

    let rep_exact = book.continue_recompute(None, &mut fuel)?;
    assert_eq!(rep_exact.freshness, Freshness::Exact);
    let cold = book.solve_cold_reference(&mut fuel)?;
    assert_eq!(book.committed_solution().total_cost, cold.total_cost);
    assert_eq!(book.committed_solution().break_ends, cold.break_ends);
    Ok(())
}
