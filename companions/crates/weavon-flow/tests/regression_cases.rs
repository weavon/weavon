use std::collections::BTreeMap;

use weavon_base::fuel::{BudgetError, Fuel};
use weavon_base::hash::Sha256;
use weavon_flow::{
    AnchorWrapMode, AnchoredDrawing, BoxItem, CertificatePinRole, ChapterInput, CrossRefSpec,
    ExactMicroTypographyBounds, FitBlock, FitProblem, FitResolution, FlowBlock, FlowError,
    Freshness, GlueItem, IncrementalBook, KinsokuMode, LayoutDocument, OptimizeChooser,
    PageDpState, PageModelConfig, PenaltyItem, ReplayChooser, ReplayParagraph, ReplayPolicy, Sp,
    StreamItem, StreamPrefixSums, TextDirection, WireError, solve_fit_frontier,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn big_fuel() -> Fuel {
    Fuel::new(256 * 1024 * 1024, 500_000_000, 8_192)
}

fn cfg(cap: u32) -> PageModelConfig {
    PageModelConfig {
        recto_capacity_lines: cap,
        verso_capacity_lines: cap,
        line_height_sp: Sp(1),
        ..PageModelConfig::default()
    }
}

fn make_chapter(id: &str, heights: &[u32], base_id: u64) -> ChapterInput {
    ChapterInput {
        island_id: format!("isl_{id}"),
        chapter_ref: format!("Chapter {id}"),
        blocks: heights
            .iter()
            .enumerate()
            .map(|(i, &h)| FlowBlock::plain(base_id + i as u64, h))
            .collect(),
    }
}

fn default_fit_problem(heights: &[i64], target_pages: u64) -> FitProblem {
    FitProblem {
        target_page_count: target_pages,
        page_width_sp: Sp(100),
        page_height_sp: Sp(10),
        em_width_sp: Sp(10),
        script_direction: TextDirection::Ltr,
        mirror_spreads: false,
        cjk_kinsoku_mode: KinsokuMode::None,
        micro_bounds: ExactMicroTypographyBounds::default(),
        micro_penalty_weight: 1,
        blocks: heights
            .iter()
            .enumerate()
            .map(|(i, &h)| FitBlock {
                id: (i + 1) as u64,
                base_advance_sp: Sp(50),
                char_count: 1,
                base_line_height_sp: Sp(h),
                space_after_sp: Sp::ZERO,
                slot_id: None,
                base_stream: None,
            })
            .collect(),
        candidates: Vec::new(),
    }
}

/// Independent exhaustive forward-DP reference solver for multi-chapter books.
/// Uses zero chapter summaries, zero windows, zero side bounds, zero pruning, and
/// enumerates all legal positive footnote splits and all target digit tuples in range.
mod independent_dp {
    use super::*;
    use weavon_flow::{FloatQueueCounts, NoteTailState, digits_base10};

    #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
    struct RefState {
        chapter: usize,
        block: usize,
        waiting_notes: u64,
        note_tail: NoteTailState,
        top: u64,
        bottom: u64,
        page_f: u64,
        margin: u64,
        verso_slack_sp: Option<i64>,
    }

    fn ref_capacity(cfg: &PageModelConfig, page: u64) -> u32 {
        let base = if page % 2 == 1 {
            cfg.recto_capacity_lines
        } else {
            cfg.verso_capacity_lines
        };
        let d = digits_base10(page);
        let idx = usize::from(d.saturating_sub(1)).min(5);
        base.saturating_sub(cfg.page_number_extra_slots_by_digits[idx])
    }

    fn ref_place_floats(
        top: u64,
        bottom: u64,
        page_f: u64,
        margin: u64,
        rem_lines: u32,
        cfg: &PageModelConfig,
    ) -> (u32, FloatQueueCounts) {
        let mut r_top = top;
        let mut r_bot = bottom;
        let mut r_mar = margin;
        r_mar -= r_mar.min(u64::from(cfg.max_margin_floats_per_page));
        let mut placed_tb = 0_u32;
        if cfg.float_lines_per_item > 0 && cfg.max_floats_per_page > 0 {
            let max_tb = (rem_lines / cfg.float_lines_per_item).min(cfg.max_floats_per_page);
            let take_top = r_top.min(u64::from(max_tb)) as u32;
            r_top -= u64::from(take_top);
            placed_tb += take_top;
            let take_bot = r_bot.min(u64::from(max_tb - placed_tb)) as u32;
            r_bot -= u64::from(take_bot);
            placed_tb += take_bot;
        }
        (
            placed_tb,
            FloatQueueCounts {
                top: r_top,
                bottom: r_bot,
                page: page_f,
                margin: r_mar,
            },
        )
    }

    struct RefPageCostArgs {
        page: u64,
        slack: u32,
        break_pen: u64,
        rem_notes: u64,
        placed_notes: u64,
        total_avail_notes: u64,
        next_tail: NoteTailState,
        rem_floats: FloatQueueCounts,
        in_verso: Option<i64>,
        is_last: bool,
    }

    fn ref_page_cost(cfg: &PageModelConfig, a: &RefPageCostArgs) -> u128 {
        let is_recto = a.page % 2 == 1;
        let mut c = u128::from(cfg.base_page_cost)
            + u128::from(if is_recto {
                cfg.recto_page_cost
            } else {
                cfg.verso_page_cost
            })
            + u128::from(a.break_pen);
        if !a.is_last || cfg.charge_last_page_slack {
            let s = u128::from(a.slack);
            c += u128::from(cfg.slack_quadratic_weight) * (s * s);
            c += u128::from(if is_recto {
                cfg.recto_slack_linear_weight
            } else {
                cfg.verso_slack_linear_weight
            }) * s;
        }
        if a.rem_notes > 0 {
            c += match a.next_tail {
                NoteTailState::DeferredOverflow => u128::from(cfg.deferred_note_penalty),
                NoteTailState::SplitContinued => u128::from(cfg.split_note_penalty),
                NoteTailState::None => 0,
            };
            if a.total_avail_notes > 1 && (a.placed_notes == 1 || a.rem_notes == 1) {
                c += u128::from(cfg.single_line_note_penalty);
            }
        }
        let wf = a.rem_floats.top + a.rem_floats.bottom + a.rem_floats.page + a.rem_floats.margin;
        if wf > 0 {
            c += u128::from(cfg.float_defer_penalty) * u128::from(wf);
        }
        if cfg.verso_slack_balance_weight > 0
            && is_recto
            && let Some(vs) = a.in_verso
        {
            let rs = i128::from(cfg.line_height_sp.0) * i128::from(a.slack);
            let diff = (rs - i128::from(vs)).unsigned_abs() / (cfg.line_height_sp.0 as u128);
            c += u128::from(cfg.verso_slack_balance_weight) * diff;
        }
        c
    }

    pub fn solve_book_fixed_digits(
        chapters: &[ChapterInput],
        cfg: &PageModelConfig,
        digits: &BTreeMap<u32, u8>,
    ) -> Option<(u128, Vec<usize>)> {
        let mut ch_offsets = Vec::with_capacity(chapters.len());
        let mut off = 0_usize;
        for ch in chapters {
            ch_offsets.push(off);
            off += ch.blocks.len();
        }
        let mut layer: BTreeMap<RefState, (u128, Vec<usize>)> = BTreeMap::new();
        layer.insert(
            RefState {
                chapter: 0,
                block: 0,
                waiting_notes: 0,
                note_tail: NoteTailState::None,
                top: 0,
                bottom: 0,
                page_f: 0,
                margin: 0,
                verso_slack_sp: None,
            },
            (0, Vec::new()),
        );
        let mut best: Option<(u128, Vec<usize>)> = None;
        let mut page = 1_u64;

        while !layer.is_empty() {
            let mut next_layer: BTreeMap<RefState, (u128, Vec<usize>)> = BTreeMap::new();
            let raw_cap = ref_capacity(cfg, page);
            let page_d = digits_base10(page);

            let mut relax = |st: RefState, cost: u128, ends: Vec<usize>| {
                let flushed = st.waiting_notes == 0
                    && st.top == 0
                    && st.bottom == 0
                    && st.page_f == 0
                    && st.margin == 0;
                if st.chapter == chapters.len() - 1
                    && st.block == chapters[st.chapter].blocks.len()
                    && (!cfg.require_final_flush || flushed)
                {
                    let take = match &best {
                        None => true,
                        Some((bc, be)) => (cost, &ends) < (*bc, be),
                    };
                    if take {
                        best = Some((cost, ends));
                    }
                    return;
                }
                let next_st = if st.block == chapters[st.chapter].blocks.len() && flushed {
                    if st.chapter + 1 < chapters.len() {
                        RefState {
                            chapter: st.chapter + 1,
                            block: 0,
                            waiting_notes: 0,
                            note_tail: NoteTailState::None,
                            top: 0,
                            bottom: 0,
                            page_f: 0,
                            margin: 0,
                            verso_slack_sp: st.verso_slack_sp,
                        }
                    } else {
                        st
                    }
                } else {
                    st
                };
                let replace = match next_layer.get(&next_st) {
                    None => true,
                    Some((cur_c, cur_e)) => (cost, &ends) < (*cur_c, cur_e),
                };
                if replace {
                    next_layer.insert(next_st, (cost, ends));
                }
            };

            for (st, (cost, ends)) in layer {
                let blocks = &chapters[st.chapter].blocks;
                let global_off = ch_offsets[st.chapter];
                let has_waiting = st.waiting_notes > 0
                    || st.top > 0
                    || st.bottom > 0
                    || st.page_f > 0
                    || st.margin > 0;

                if has_waiting {
                    let mut pushed = false;
                    if cfg.allow_float_only_pages && st.page_f > 0 {
                        let max_n = if cfg.max_note_lines_per_page > 0 {
                            st.waiting_notes
                                .min(u64::from(raw_cap))
                                .min(u64::from(cfg.max_note_lines_per_page))
                        } else {
                            0
                        };
                        for placed_n in 0..=max_n {
                            let rem_n = st.waiting_notes - placed_n;
                            let tail = if rem_n == 0 {
                                NoteTailState::None
                            } else {
                                NoteTailState::SplitContinued
                            };
                            let nf = FloatQueueCounts {
                                top: st.top,
                                bottom: st.bottom,
                                page: st.page_f - 1,
                                margin: st.margin,
                            };
                            let slack = raw_cap - placed_n as u32;
                            let is_last = st.block == blocks.len() && rem_n == 0 && nf.is_empty();
                            let pc = ref_page_cost(
                                cfg,
                                &RefPageCostArgs {
                                    page,
                                    slack,
                                    break_pen: 0,
                                    rem_notes: rem_n,
                                    placed_notes: placed_n,
                                    total_avail_notes: st.waiting_notes,
                                    next_tail: tail,
                                    rem_floats: nf,
                                    in_verso: st.verso_slack_sp,
                                    is_last,
                                },
                            );
                            let nv = if cfg.verso_slack_balance_weight > 0 && (page & 1) == 0 {
                                Some(cfg.line_height_sp.0 * i64::from(slack))
                            } else {
                                None
                            };
                            let mut ne = ends.clone();
                            ne.push(global_off + st.block);
                            relax(
                                RefState {
                                    chapter: st.chapter,
                                    block: st.block,
                                    waiting_notes: rem_n,
                                    note_tail: tail,
                                    top: nf.top,
                                    bottom: nf.bottom,
                                    page_f: nf.page,
                                    margin: nf.margin,
                                    verso_slack_sp: nv,
                                },
                                cost + pc,
                                ne,
                            );
                        }
                        pushed = true;
                    }

                    if st.waiting_notes > 0 && cfg.max_note_lines_per_page > 0 {
                        let max_fit = st
                            .waiting_notes
                            .min(u64::from(raw_cap))
                            .min(u64::from(cfg.max_note_lines_per_page));
                        for placed_n in 1..=max_fit {
                            let rem_n = st.waiting_notes - placed_n;
                            let tail = if rem_n == 0 {
                                NoteTailState::None
                            } else {
                                NoteTailState::SplitContinued
                            };
                            let (ptb, nf) = ref_place_floats(
                                st.top,
                                st.bottom,
                                st.page_f,
                                st.margin,
                                raw_cap - placed_n as u32,
                                cfg,
                            );
                            let used = placed_n as u32 + ptb * cfg.float_lines_per_item;
                            let slack = raw_cap - used;
                            let is_last = st.block == blocks.len() && rem_n == 0 && nf.is_empty();
                            let pc = ref_page_cost(
                                cfg,
                                &RefPageCostArgs {
                                    page,
                                    slack,
                                    break_pen: 0,
                                    rem_notes: rem_n,
                                    placed_notes: placed_n,
                                    total_avail_notes: st.waiting_notes,
                                    next_tail: tail,
                                    rem_floats: nf,
                                    in_verso: st.verso_slack_sp,
                                    is_last,
                                },
                            );
                            let nv = if cfg.verso_slack_balance_weight > 0 && (page & 1) == 0 {
                                Some(cfg.line_height_sp.0 * i64::from(slack))
                            } else {
                                None
                            };
                            let mut ne = ends.clone();
                            ne.push(global_off + st.block);
                            relax(
                                RefState {
                                    chapter: st.chapter,
                                    block: st.block,
                                    waiting_notes: rem_n,
                                    note_tail: tail,
                                    top: nf.top,
                                    bottom: nf.bottom,
                                    page_f: nf.page,
                                    margin: nf.margin,
                                    verso_slack_sp: nv,
                                },
                                cost + pc,
                                ne,
                            );
                            pushed = true;
                        }
                    }

                    if !pushed
                        && st.block == blocks.len()
                        && (st.top > 0 || st.bottom > 0 || st.page_f > 0 || st.margin > 0)
                    {
                        let (ptb, nf) =
                            ref_place_floats(st.top, st.bottom, st.page_f, st.margin, raw_cap, cfg);
                        if nf.top != st.top
                            || nf.bottom != st.bottom
                            || nf.page != st.page_f
                            || nf.margin != st.margin
                        {
                            let used = ptb * cfg.float_lines_per_item;
                            let slack = raw_cap - used;
                            let is_last = st.waiting_notes == 0 && nf.is_empty();
                            let pc = ref_page_cost(
                                cfg,
                                &RefPageCostArgs {
                                    page,
                                    slack,
                                    break_pen: 0,
                                    rem_notes: st.waiting_notes,
                                    placed_notes: 0,
                                    total_avail_notes: st.waiting_notes,
                                    next_tail: st.note_tail,
                                    rem_floats: nf,
                                    in_verso: st.verso_slack_sp,
                                    is_last,
                                },
                            );
                            let nv = if cfg.verso_slack_balance_weight > 0 && (page & 1) == 0 {
                                Some(cfg.line_height_sp.0 * i64::from(slack))
                            } else {
                                None
                            };
                            let mut ne = ends.clone();
                            ne.push(global_off + st.block);
                            relax(
                                RefState {
                                    chapter: st.chapter,
                                    block: st.block,
                                    waiting_notes: st.waiting_notes,
                                    note_tail: st.note_tail,
                                    top: nf.top,
                                    bottom: nf.bottom,
                                    page_f: nf.page,
                                    margin: nf.margin,
                                    verso_slack_sp: nv,
                                },
                                cost + pc,
                                ne,
                            );
                        }
                    }
                }

                let mut body = 0_u32;
                let mut new_n = 0_u64;
                let mut new_top = 0_u64;
                let mut new_bot = 0_u64;
                let mut new_pf = 0_u64;
                let mut new_mar = 0_u64;

                for end_b in (st.block + 1)..=blocks.len() {
                    let blk = &blocks[end_b - 1];
                    if let Some(tid) = blk.target_id
                        && let Some(&ed) = digits.get(&tid)
                        && page_d != ed
                    {
                        break;
                    }
                    let bl = blk.effective_lines(digits);
                    if body + bl > raw_cap {
                        break;
                    }
                    body += bl;
                    new_n += u64::from(blk.note_lines);
                    new_top += blk.floats.top;
                    new_bot += blk.floats.bottom;
                    new_pf += blk.floats.page;
                    new_mar += blk.floats.margin;

                    let tot_n = st.waiting_notes + new_n;
                    let rem_extra = raw_cap - body;
                    let max_n = if cfg.max_note_lines_per_page > 0 {
                        tot_n
                            .min(u64::from(rem_extra))
                            .min(u64::from(cfg.max_note_lines_per_page))
                    } else {
                        0
                    };
                    let mut opts = Vec::new();
                    if tot_n == 0 {
                        opts.push(0);
                    } else {
                        if max_n == 0 || st.waiting_notes == 0 {
                            opts.push(0);
                        }
                        for p in 1..=max_n {
                            opts.push(p);
                        }
                    }
                    let bp = if end_b < blocks.len() {
                        blk.break_after_penalty
                    } else {
                        0
                    };

                    for placed_n in opts {
                        let rem_n = tot_n - placed_n;
                        let tail = if rem_n == 0 {
                            NoteTailState::None
                        } else if placed_n == 0 && st.waiting_notes == 0 {
                            NoteTailState::DeferredOverflow
                        } else {
                            NoteTailState::SplitContinued
                        };
                        let (ptb, nf) = ref_place_floats(
                            st.top + new_top,
                            st.bottom + new_bot,
                            st.page_f + new_pf,
                            st.margin + new_mar,
                            rem_extra - placed_n as u32,
                            cfg,
                        );
                        let used = body + placed_n as u32 + ptb * cfg.float_lines_per_item;
                        let slack = raw_cap - used;
                        let is_last = end_b == blocks.len() && rem_n == 0 && nf.is_empty();
                        let pc = ref_page_cost(
                            cfg,
                            &RefPageCostArgs {
                                page,
                                slack,
                                break_pen: bp,
                                rem_notes: rem_n,
                                placed_notes: placed_n,
                                total_avail_notes: tot_n,
                                next_tail: tail,
                                rem_floats: nf,
                                in_verso: st.verso_slack_sp,
                                is_last,
                            },
                        );
                        let nv = if cfg.verso_slack_balance_weight > 0 && (page & 1) == 0 {
                            Some(cfg.line_height_sp.0 * i64::from(slack))
                        } else {
                            None
                        };
                        let mut ne = ends.clone();
                        ne.push(global_off + end_b);
                        relax(
                            RefState {
                                chapter: st.chapter,
                                block: end_b,
                                waiting_notes: rem_n,
                                note_tail: tail,
                                top: nf.top,
                                bottom: nf.bottom,
                                page_f: nf.page,
                                margin: nf.margin,
                                verso_slack_sp: nv,
                            },
                            cost + pc,
                            ne,
                        );
                    }
                }
            }

            layer = next_layer;
            page += 1;
        }
        best
    }

    pub fn solve_book_exact(
        chapters: &[ChapterInput],
        cfg: &PageModelConfig,
    ) -> Option<(u128, Vec<usize>)> {
        let mut targets = Vec::new();
        for ch in chapters {
            for blk in &ch.blocks {
                if let Some(tid) = blk.target_id {
                    targets.push(tid);
                }
            }
        }
        if targets.is_empty() {
            return solve_book_fixed_digits(chapters, cfg, &BTreeMap::new());
        }
        let mut best: Option<(u128, Vec<usize>)> = None;
        let max_d = 3_u8;
        let mut tuples = vec![Vec::new()];
        for _ in 0..targets.len() {
            let mut next = Vec::new();
            for t in tuples {
                let start = t.last().copied().unwrap_or(1);
                for d in start..=max_d {
                    let mut nt = t.clone();
                    nt.push(d);
                    next.push(nt);
                }
            }
            tuples = next;
        }
        for tup in tuples {
            let mut map = BTreeMap::new();
            for (&tid, &d) in targets.iter().zip(tup.iter()) {
                map.insert(tid, d);
            }
            if let Some(cand) = solve_book_fixed_digits(chapters, cfg, &map) {
                let take = match &best {
                    None => true,
                    Some(cur) => cand < *cur,
                };
                if take {
                    best = Some(cand);
                }
            }
        }
        best
    }

    pub fn check_neighbor_boundaries(sol: &weavon_flow::PaginationSolution) -> usize {
        let mut bad = 0_usize;
        for w in sol.pages.windows(2) {
            if w[0].boundary_out != w[1].boundary_in {
                bad += 1;
            }
        }
        bad
    }
}

#[test]
fn repro_m01_chapter_move_near_digit_border() -> TestResult {
    let mut config = cfg(10);
    config.verso_capacity_lines = 9;
    config.slack_quadratic_weight = 100;
    config.page_number_extra_slots_by_digits = [0, 5, 5, 5, 5, 5];

    let chapters = vec![
        make_chapter("c0", &[10, 9, 10, 9, 10, 9], 0),
        make_chapter("c1", &[10, 4], 100),
        make_chapter("c2", &[4, 6], 200),
    ];

    let mut fuel = big_fuel();
    let mut book = IncrementalBook::new(chapters, config, 1, &mut fuel)?;
    assert_eq!(book.committed_solution().total_cost, 3400);

    let rep = book.move_chapter(1, 2, None, &mut fuel)?;
    assert_eq!(rep.freshness, Freshness::Exact);
    assert_eq!(rep.total_cost, 5500);
    assert_eq!(
        book.committed_solution().break_ends,
        vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10]
    );
    Ok(())
}

#[test]
fn repro_m02_verso_slack_carry_and_internal_flush() -> TestResult {
    let mut config = cfg(10);
    config.verso_slack_balance_weight = 20;
    let chapters = vec![
        make_chapter("c0", &[10, 10], 0),
        make_chapter("c1", &[1, 9, 1], 100),
    ];
    let mut fuel = big_fuel();
    let book = IncrementalBook::new(chapters, config, 1, &mut fuel)?;
    let sol = book.committed_solution();
    assert_eq!(sol.total_cost, 724);
    assert_eq!(sol.break_ends, vec![1, 2, 4, 5]);
    assert_eq!(independent_dp::check_neighbor_boundaries(sol), 0);
    assert_eq!(
        book.island_snapshots()[0].exit_boundary,
        sol.pages[1].boundary_out
    );
    assert_eq!(
        book.island_snapshots()[1].entry_boundary,
        sol.pages[2].boundary_in
    );

    let mut cfg_no_flush = cfg(10);
    cfg_no_flush.require_final_flush = false;
    let mut ch0 = make_chapter("f0", &[10], 0);
    ch0.blocks[0].note_lines = 2;
    let ch1 = make_chapter("f1", &[10], 100);
    let book2 = IncrementalBook::new(vec![ch0, ch1], cfg_no_flush, 1, &mut fuel)?;
    let sol2 = book2.committed_solution();
    assert_eq!(independent_dp::check_neighbor_boundaries(sol2), 0);
    assert_eq!(
        book2.island_snapshots()[0].exit_boundary.waiting_note_lines,
        0
    );
    Ok(())
}

#[test]
fn repro_m03_failed_edit_never_leaves_stale_exact() -> TestResult {
    let config = cfg(10);
    let chapters = vec![make_chapter("c0", &[1], 0)];
    let mut fuel = big_fuel();
    let mut book = IncrementalBook::new(chapters, config, 1, &mut fuel)?;

    let err = book.apply_local_edit(0, 0, FlowBlock::plain(0, 11), None, &mut fuel);
    assert!(err.is_err());
    assert_eq!(
        book.chapter_blocks(0).ok_or("missing ch 0")?[0].base_lines,
        1
    );
    assert_eq!(book.freshness(), Freshness::Exact);
    assert_eq!(book.committed_solution().pages[0].line_count, 1);

    let mut zero_fuel = Fuel::new(0, 0, 0);
    let err2 = book.apply_local_edit(0, 0, FlowBlock::plain(0, 2), None, &mut zero_fuel);
    assert!(err2.is_err());
    assert_eq!(
        book.chapter_blocks(0).ok_or("missing ch 0")?[0].base_lines,
        1
    );
    Ok(())
}

#[test]
fn repro_m04_small_step_budget_progress_and_bound() -> TestResult {
    let mut fuel = big_fuel();
    let mut book = IncrementalBook::new(
        vec![make_chapter("a", &[1], 0), make_chapter("b", &[1], 10)],
        cfg(10),
        1,
        &mut fuel,
    )?;
    let rep = book.apply_global_style_change(cfg(11), Some(1), &mut fuel)?;
    assert!(rep.steps_executed <= 1);
    let mut finished = rep.freshness == Freshness::Exact;
    for _ in 0..64 {
        if finished {
            break;
        }
        let r = book.continue_recompute(Some(1), &mut fuel)?;
        assert!(r.steps_executed <= 1);
        if r.freshness == Freshness::Exact {
            finished = true;
            break;
        }
    }
    assert!(finished, "M04: repeated budget-1 resumes must reach Exact");
    assert_eq!(book.generation(), 2);

    let mut book2 = IncrementalBook::new(
        vec![make_chapter("ten", &[1, 1, 1, 1, 1, 1, 1, 1, 1, 1], 0)],
        cfg(10),
        1,
        &mut fuel,
    )?;
    let rep2 = book2.apply_local_edit(0, 0, FlowBlock::plain(0, 2), Some(1), &mut fuel)?;
    assert!(
        rep2.steps_executed <= 1,
        "M04: budget 1 executed {} steps",
        rep2.steps_executed
    );

    let mut big_ch = make_chapter("m04_500", &[1; 500], 0);
    big_ch.blocks[1].target_id = Some(1);
    let mut f_big = big_fuel();
    let mut book_500 = IncrementalBook::new(vec![big_ch.clone()], cfg(10), 1, &mut f_big)?;
    let before_fuel_steps = f_big.steps_left();
    let r_b1 = book_500.apply_local_edit(0, 0, FlowBlock::plain(0, 2), Some(1), &mut f_big)?;
    let call1_fuel_steps = before_fuel_steps - f_big.steps_left();
    assert_eq!(r_b1.freshness, Freshness::Pending);
    assert_eq!(r_b1.steps_executed, 1);
    assert!(
        call1_fuel_steps < 2_500,
        "M04: budget Some(1) on 500 blocks burned {call1_fuel_steps} fuel steps (unbounded cursor expansion)"
    );

    let before_call2 = f_big.steps_left();
    let r_b2 = book_500.continue_recompute(Some(1), &mut f_big)?;
    let call2_fuel_steps = before_call2 - f_big.steps_left();
    assert_eq!(r_b2.steps_executed, 1);
    assert!(
        call2_fuel_steps < 2_500,
        "M04: second budget-1 call burned {call2_fuel_steps} fuel steps"
    );

    let mut converged = r_b2.freshness == Freshness::Exact;
    for _ in 0..4_096 {
        if converged {
            break;
        }
        let r = book_500.continue_recompute(Some(8), &mut f_big)?;
        assert!(r.steps_executed <= 8);
        if r.freshness == Freshness::Exact {
            converged = true;
            break;
        }
    }
    assert!(
        converged,
        "M04: repeated small budgets on 500 blocks must reach Exact"
    );

    let mut book_500_ref = IncrementalBook::new(vec![big_ch], cfg(10), 1, &mut f_big)?;
    let _ = book_500_ref.apply_local_edit(0, 0, FlowBlock::plain(0, 2), None, &mut f_big)?;
    assert_eq!(
        book_500.committed_solution().total_cost,
        book_500_ref.committed_solution().total_cost
    );
    assert_eq!(
        book_500.committed_solution().break_ends,
        book_500_ref.committed_solution().break_ends
    );

    let mut cfg_bal = cfg(10);
    cfg_bal.verso_slack_balance_weight = 9;
    let mut book_bal = IncrementalBook::new(
        vec![make_chapter("bal0", &[3; 30], 0)],
        cfg_bal,
        1,
        &mut f_big,
    )?;
    let rb = book_bal.apply_local_edit(0, 0, FlowBlock::plain(0, 4), Some(1), &mut f_big)?;
    assert_eq!(rb.freshness, Freshness::Pending);
    assert_eq!(rb.steps_executed, 1);
    let mut bal_done = false;
    for _ in 0..2_048 {
        let r = book_bal.continue_recompute(Some(4), &mut f_big)?;
        assert!(r.steps_executed <= 4);
        if r.freshness == Freshness::Exact {
            bal_done = true;
            break;
        }
    }
    assert!(
        bal_done,
        "M04: SideBoundCursor must converge under small budgets"
    );
    Ok(())
}

#[test]
fn repro_m05_window_fallback_flag_and_bound_honesty() -> TestResult {
    let mut fuel = big_fuel();
    let mut book = IncrementalBook::new(
        vec![make_chapter("c0", &[10], 0), make_chapter("c1", &[1], 10)],
        cfg(10),
        1,
        &mut fuel,
    )?;
    let mut blk = FlowBlock::plain(0, 10);
    blk.note_lines = 31;
    let rep = book.apply_local_edit(0, 0, blk, None, &mut fuel)?;
    assert_eq!(rep.window_fallbacks, 1);
    let flags: Vec<bool> = book
        .island_snapshots()
        .iter()
        .map(|s| s.state_row.fallback_triggered)
        .collect();
    assert!(
        flags.iter().any(|&f| f),
        "M05: fallback_triggered wiped to {flags:?}"
    );
    let lout0 = book.island_snapshots()[0].state_row.least_outside_sp;
    assert_ne!(
        lout0,
        book.island_snapshots()[0].state_row.window_max_sp + 1,
        "M05: least_outside_sp must not be fabricated as window_max_sp + line_height"
    );

    let c_m05 = PageModelConfig {
        verso_capacity_lines: 8,
        verso_slack_balance_weight: 9,
        page_number_extra_slots_by_digits: [0, 1, 1, 1, 1, 1],
        ..cfg(10)
    };
    let mut ch0 = make_chapter("m05_0", &[6, 4, 1, 4], 0);
    ch0.blocks[0].note_lines = 4;
    let mid = make_chapter("m05_1", &[2, 2, 6, 1], 100);
    let ch2 = make_chapter("m05_2", &[6, 2, 3, 3], 200);
    let mut book_m05 = IncrementalBook::new(vec![ch0, mid.clone(), ch2], c_m05, 1, &mut fuel)?;
    assert_eq!(book_m05.island_snapshots()[1].entry_boundary.page, 4);
    let mut e = FlowBlock::plain(0, 6);
    e.note_lines = 21;
    let rep_m05 = book_m05.apply_local_edit(0, 0, e, None, &mut fuel)?;
    assert_eq!(rep_m05.freshness, Freshness::Exact);
    let row_m05 = &book_m05.island_snapshots()[1].state_row;
    let out_p6 = OptimizeChooser::default().paginate_cold_exact(
        &mid.blocks,
        PageDpState::flushed(6),
        &c_m05,
        &mut fuel,
    )?;
    let excluded_max_slack = out_p6
        .pages
        .iter()
        .map(|p| i64::from(p.slack_lines))
        .max()
        .ok_or("missing page")?;
    assert_eq!(excluded_max_slack, 4);
    assert!(
        row_m05.least_outside_sp >= row_m05.window_max_sp,
        "M05: Exact row must satisfy RFC 13 least_outside_sp >= window_max_sp"
    );
    if row_m05.least_outside_cost.is_some() {
        assert!(
            row_m05.least_outside_sp <= excluded_max_slack,
            "M05: lower bound {} exceeds excluded maximum {excluded_max_slack}",
            row_m05.least_outside_sp
        );
    } else {
        assert!(
            row_m05.fallback_triggered && row_m05.least_outside_sp == i64::MAX,
            "M05: uncertifiable excluded slack must trigger fallback with exhausted i64::MAX bound"
        );
    }

    let cold_m05 = book_m05.solve_cold_reference(&mut fuel)?;
    assert_eq!(
        book_m05.committed_solution().total_cost,
        cold_m05.total_cost
    );
    assert_eq!(
        book_m05.committed_solution().break_ends,
        cold_m05.break_ends
    );
    for snap in book_m05.island_snapshots() {
        assert!(snap.state_row.window_min_sp >= 0);
        assert!(snap.state_row.window_min_sp <= snap.state_row.window_max_sp);
        assert!(snap.state_row.least_outside_sp >= snap.state_row.window_max_sp);
    }

    let mut rng = 0x0505_2026_u64;
    let mut next_r = |m: u64| -> u64 {
        rng = rng.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (rng >> 32) % m
    };
    let mut checked_nonempty_outside = 0_usize;
    for trial in 0..300_usize {
        let rc = 8 + next_r(4) as u32;
        let vc = 7 + next_r(4) as u32;
        let c_rand = PageModelConfig {
            recto_capacity_lines: rc,
            verso_capacity_lines: vc,
            line_height_sp: Sp(1),
            verso_slack_balance_weight: if (trial & 1) == 0 { 0 } else { 9 },
            page_number_extra_slots_by_digits: [0, 1, 1, 1, 1, 1],
            max_note_lines_per_page: 6,
            ..PageModelConfig::default()
        };
        let mut chs = Vec::with_capacity(3);
        for ci in 0..3_usize {
            let mut blks = Vec::with_capacity(4);
            for bi in 0..4_usize {
                let h = 1 + next_r(u64::from(rc.min(vc).saturating_sub(1).max(1))) as u32;
                let mut blk = FlowBlock::plain((ci * 100 + bi) as u64, h);
                if ci == 0 && bi == 0 && next_r(2) == 0 {
                    blk.note_lines = next_r(6) as u32;
                }
                blks.push(blk);
            }
            chs.push(ChapterInput {
                island_id: format!("isl_r{trial}_{ci}"),
                chapter_ref: format!("R {ci}"),
                blocks: blks,
            });
        }
        let Ok(mut bk) = IncrementalBook::new(chs.clone(), c_rand, 1, &mut fuel) else {
            continue;
        };
        let nom_before: Vec<u64> = bk
            .island_snapshots()
            .iter()
            .map(|s| s.entry_boundary.page)
            .collect();
        let mut ed = chs[0].blocks[0].clone();
        ed.note_lines = 8 + next_r(18) as u32;
        if bk.apply_local_edit(0, 0, ed, None, &mut fuel).is_err() {
            continue;
        }
        for (ci, snap) in bk.island_snapshots().iter().enumerate() {
            let sr = &snap.state_row;
            assert!(sr.window_min_sp >= 0);
            assert!(sr.window_min_sp <= sr.window_max_sp);
            assert!(
                sr.least_outside_sp >= sr.window_max_sp,
                "trial {trial} ch {ci}: RFC 13 Exact violation {} < {}",
                sr.least_outside_sp,
                sr.window_max_sp
            );
            if sr.least_outside_cost.is_some() {
                checked_nonempty_outside += 1;
                let nom = nom_before[ci];
                let w_lo = nom.saturating_sub(1).max(1);
                let w_hi = nom.saturating_add(1);
                for ep in (w_hi + 1)..=(w_hi + 6) {
                    if let Ok(out) = OptimizeChooser::default().paginate_cold_exact(
                        &chs[ci].blocks,
                        PageDpState::flushed(ep),
                        &c_rand,
                        &mut fuel,
                    ) && let Some(max_sl) =
                        out.pages.iter().map(|p| i64::from(p.slack_lines)).max()
                    {
                        assert!(
                            sr.least_outside_sp <= max_sl,
                            "trial {trial} ch {ci} ep {ep}: least_outside_sp {} > actual excluded max slack {max_sl}",
                            sr.least_outside_sp
                        );
                    }
                }
                for ep in 1..w_lo {
                    if let Ok(out) = OptimizeChooser::default().paginate_cold_exact(
                        &chs[ci].blocks,
                        PageDpState::flushed(ep),
                        &c_rand,
                        &mut fuel,
                    ) && let Some(max_sl) =
                        out.pages.iter().map(|p| i64::from(p.slack_lines)).max()
                    {
                        assert!(
                            sr.least_outside_sp <= max_sl,
                            "trial {trial} ch {ci} ep {ep}: least_outside_sp {} > actual excluded max slack {max_sl}",
                            sr.least_outside_sp
                        );
                    }
                }
            }
        }
    }
    let _ = checked_nonempty_outside;
    Ok(())
}

#[test]
fn repro_m06_incoming_float_queue_digit_assignment() -> TestResult {
    let mut config = cfg(10);
    config.float_defer_penalty = 200;
    config.max_note_lines_per_page = 1;
    let mut blk = FlowBlock::plain(0, 10);
    blk.target_id = Some(1);
    let blocks = vec![blk];

    let mut start = PageDpState::flushed(7);
    start.boundary.waiting_floats.page = 3;

    let chooser = OptimizeChooser::default();
    let mut fuel = big_fuel();
    let sol = chooser.paginate_cold_exact(&blocks, start, &config, &mut fuel)?;
    assert_eq!(sol.total_cost, 2200);
    assert_eq!(sol.break_ends, vec![0, 0, 0, 1]);
    assert_eq!(sol.target_digits.get(&1).copied(), Some(2));
    Ok(())
}

#[test]
fn repro_m07_interior_footnote_split_optimal() -> TestResult {
    let config = cfg(10);
    let mut blk = FlowBlock::plain(0, 1);
    blk.note_lines = 11;
    let chooser = OptimizeChooser::default();
    let mut fuel = big_fuel();
    let sol = chooser.paginate_cold_exact(&[blk], PageDpState::flushed(1), &config, &mut fuel)?;
    assert_eq!(sol.total_cost, 353);
    Ok(())
}

#[test]
fn repro_m08_word_replay_tall_line_terminates_and_charges_fuel() -> TestResult {
    let chooser = ReplayChooser::new(ReplayPolicy::default());
    let para = ReplayParagraph {
        id: 1,
        items: vec![
            StreamItem::Box(BoxItem::new(Sp(1), 1)),
            StreamItem::Penalty(PenaltyItem::forced_break()),
        ],
        line_height_sp: Sp(11),
        space_after_sp: Sp::ZERO,
    };
    let mut fuel = Fuel::new(4096, 100, 8);
    let out = chooser.word_single_pass_replay(&[para], &[], Sp(10), Sp(10), &mut fuel)?;
    assert_eq!(out.pages.len(), 1);
    assert_eq!(out.lines.len(), 1);
    assert!(out.lines[0].is_overfull);
    assert_eq!(out.pages[0].overflow_boxes, 1);
    Ok(())
}

#[test]
fn repro_m09_allow_overlap_sweep_and_wrap_none_occupied() -> TestResult {
    let chooser = ReplayChooser::new(ReplayPolicy::default());
    let para = ReplayParagraph {
        id: 1,
        items: vec![
            StreamItem::Box(BoxItem::new(Sp(10), 1)),
            StreamItem::Penalty(PenaltyItem::forced_break()),
        ],
        line_height_sp: Sp(10),
        space_after_sp: Sp::ZERO,
    };
    let anchors = vec![
        AnchoredDrawing {
            id: 1,
            anchor_block: 0,
            relative_y_offset_sp: Sp(10),
            x_left_sp: Sp(0),
            width_sp: Sp(10),
            height_sp: Sp(10),
            wrap_mode: AnchorWrapMode::Square,
            allow_overlap: false,
        },
        AnchoredDrawing {
            id: 2,
            anchor_block: 0,
            relative_y_offset_sp: Sp(0),
            x_left_sp: Sp(0),
            width_sp: Sp(10),
            height_sp: Sp(10),
            wrap_mode: AnchorWrapMode::Square,
            allow_overlap: false,
        },
        AnchoredDrawing {
            id: 3,
            anchor_block: 0,
            relative_y_offset_sp: Sp(0),
            x_left_sp: Sp(0),
            width_sp: Sp(10),
            height_sp: Sp(10),
            wrap_mode: AnchorWrapMode::Square,
            allow_overlap: false,
        },
    ];
    let mut fuel = big_fuel();
    let out = chooser.word_single_pass_replay(
        std::slice::from_ref(&para),
        &anchors,
        Sp(100),
        Sp(100),
        &mut fuel,
    )?;
    let ys: Vec<i64> = out.anchors.iter().map(|a| a.bbox.y.0).collect();
    assert_eq!(ys, vec![10, 0, 20]);

    let anchors2 = vec![
        AnchoredDrawing {
            id: 1,
            anchor_block: 0,
            relative_y_offset_sp: Sp(0),
            x_left_sp: Sp(0),
            width_sp: Sp(10),
            height_sp: Sp(10),
            wrap_mode: AnchorWrapMode::None,
            allow_overlap: false,
        },
        AnchoredDrawing {
            id: 2,
            anchor_block: 0,
            relative_y_offset_sp: Sp(0),
            x_left_sp: Sp(0),
            width_sp: Sp(10),
            height_sp: Sp(10),
            wrap_mode: AnchorWrapMode::Square,
            allow_overlap: false,
        },
    ];
    let out2 = chooser.word_single_pass_replay(&[para], &anchors2, Sp(100), Sp(100), &mut fuel)?;
    assert_ne!(out2.anchors[0].bbox.y, out2.anchors[1].bbox.y);
    Ok(())
}

#[test]
fn repro_m10_penalty_width_does_not_abort_later_fit() -> TestResult {
    let stream = vec![
        StreamItem::Box(BoxItem::new(Sp(4), 1)),
        StreamItem::Penalty(PenaltyItem::new(Sp(0), 0, false)),
        StreamItem::Box(BoxItem::new(Sp(3), 1)),
        StreamItem::Penalty(PenaltyItem::new(Sp(6), 0, false)),
        StreamItem::Box(BoxItem::new(Sp(3), 1)),
        StreamItem::Penalty(PenaltyItem::forced_break()),
    ];
    let mut fuel = big_fuel();
    let opt = OptimizeChooser::default().break_paragraph_optimal(&stream, &[Sp(10)], &mut fuel)?;
    assert_eq!(opt.break_indices, vec![5]);
    assert_eq!(opt.total_demerits, 100);

    let (rep_breaks, ov) =
        ReplayChooser::default().break_paragraph_greedy(&stream, &[Sp(10)], &mut fuel)?;
    assert_eq!(rep_breaks, vec![5]);
    assert_eq!(ov, 0);
    Ok(())
}

#[test]
fn repro_m11_unterminated_stream_preserves_final_box() -> TestResult {
    let stream = vec![
        StreamItem::Box(BoxItem::new(Sp(8), 1)),
        StreamItem::Glue(GlueItem::new(Sp(1), Sp(0), Sp(0))?),
        StreamItem::Box(BoxItem::new(Sp(8), 1)),
    ];
    let mut fuel = big_fuel();
    let opt = OptimizeChooser::default().break_paragraph_optimal(&stream, &[Sp(10)], &mut fuel)?;
    assert_eq!(opt.break_indices, vec![1, 3]);

    let (rep_breaks, _) =
        ReplayChooser::default().break_paragraph_greedy(&stream, &[Sp(10)], &mut fuel)?;
    assert_eq!(rep_breaks, vec![1, 3]);

    let para = ReplayParagraph {
        id: 1,
        items: vec![StreamItem::Box(BoxItem::new(Sp(1), 1))],
        line_height_sp: Sp(10),
        space_after_sp: Sp::ZERO,
    };
    let out = ReplayChooser::default().word_single_pass_replay(
        &[para],
        &[],
        Sp(10),
        Sp(100),
        &mut fuel,
    )?;
    assert_eq!(out.lines.len(), 1);
    Ok(())
}

#[test]
fn repro_m12_checked_arithmetic_and_large_valid_cost() -> TestResult {
    let mut fuel = big_fuel();

    let para = ReplayParagraph {
        id: 1,
        items: vec![
            StreamItem::Box(BoxItem::new(Sp(1), 1)),
            StreamItem::Penalty(PenaltyItem::forced_break()),
        ],
        line_height_sp: Sp(10),
        space_after_sp: Sp::ZERO,
    };
    let anchors = vec![
        AnchoredDrawing {
            id: 1,
            anchor_block: 0,
            relative_y_offset_sp: Sp(0),
            x_left_sp: Sp(0),
            width_sp: Sp(10),
            height_sp: Sp(i64::MAX),
            wrap_mode: AnchorWrapMode::Square,
            allow_overlap: false,
        },
        AnchoredDrawing {
            id: 2,
            anchor_block: 0,
            relative_y_offset_sp: Sp(i64::MAX - 1),
            x_left_sp: Sp(0),
            width_sp: Sp(10),
            height_sp: Sp(10),
            wrap_mode: AnchorWrapMode::Square,
            allow_overlap: false,
        },
    ];
    let res = ReplayChooser::default().word_single_pass_replay(
        &[para],
        &anchors,
        Sp(100),
        Sp(i64::MAX),
        &mut fuel,
    );
    assert!(matches!(res, Err(FlowError::ArithmeticOverflow)));

    let res_page_max = OptimizeChooser::default().paginate_cold_exact(
        &[FlowBlock::plain(0, 1)],
        PageDpState::flushed(u64::MAX),
        &cfg(10),
        &mut fuel,
    );
    assert!(res_page_max.is_err());

    let wire_page_max = FLOW_VERIFY_BASE
        .replace(
            r#""page_count": 1,"#,
            r#""page_count": 18446744073709551615,"#,
        )
        .replace(r#""page": 1,"#, r#""page": 18446744073709551615,"#);
    assert!(LayoutDocument::from_json_verified(&wire_page_max, &mut fuel).is_err());

    let one_box = vec![
        StreamItem::Box(BoxItem::new(Sp(1), 1)),
        StreamItem::Penalty(PenaltyItem::forced_break()),
    ];
    let sums = StreamPrefixSums::build(&one_box, &mut fuel)?;
    let _ = sums.line_start_index(Some(usize::MAX));

    let opt_huge_pen = OptimizeChooser::new(weavon_flow::ParagraphOptimizeConfig {
        line_penalty: u64::MAX,
        ..weavon_flow::ParagraphOptimizeConfig::default()
    })
    .break_paragraph_optimal(&one_box, &[Sp(2)], &mut fuel);
    assert!(matches!(opt_huge_pen, Err(FlowError::ArithmeticOverflow)));

    let mut huge_notes = FlowBlock::plain(0, 1);
    huge_notes.target_id = Some(1);
    huge_notes.note_lines = u32::MAX;
    let _ = OptimizeChooser::default().paginate_cold_exact(
        &[huge_notes],
        PageDpState::flushed(1),
        &cfg(10),
        &mut fuel,
    );

    let mut fit_big = default_fit_problem(&[1_i64 << 62, 1_i64 << 62], 1);
    fit_big.page_height_sp = Sp(i64::MAX);
    let fit_res = solve_fit_frontier(&fit_big, &mut fuel)?;
    assert!(matches!(fit_res.resolution, FitResolution::TooFull { .. }));

    let mut fit_tr = default_fit_problem(&[1], 1);
    fit_tr.blocks[0].char_count = u64::MAX;
    fit_tr.em_width_sp = Sp(i64::MAX);
    fit_tr.micro_bounds = ExactMicroTypographyBounds::new(10000, 10000, -50, 0, 10000, 10000)?;
    let fit_tr_res = solve_fit_frontier(&fit_tr, &mut fuel);
    assert!(matches!(fit_tr_res, Err(FlowError::ArithmeticOverflow)));

    let mut huge_cost_cfg = cfg(u32::MAX);
    huge_cost_cfg.slack_quadratic_weight = u64::MAX;
    let sol_huge = OptimizeChooser::default().paginate_cold_exact(
        &[FlowBlock::plain(0, 1)],
        PageDpState::flushed(1),
        &huge_cost_cfg,
        &mut fuel,
    )?;
    assert!(sol_huge.is_feasible());
    assert_eq!(
        sol_huge.total_cost,
        340_282_366_604_025_813_461_657_489_295_900_934_240
    );
    Ok(())
}

#[test]
fn repro_m13_fit_stream_overflow_never_feasible() {
    let mut prob = default_fit_problem(&[3], 1);
    prob.blocks[0].base_stream = Some(vec![
        StreamItem::Box(BoxItem::new(Sp(101), 1)),
        StreamItem::Penalty(PenaltyItem::forced_break()),
    ]);
    let mut fuel = big_fuel();
    let res = solve_fit_frontier(&prob, &mut fuel);
    assert!(
        !matches!(res, Ok(r) if matches!(r.resolution, FitResolution::Feasible { .. })),
        "M13: overflowing stream must never be Feasible with 0 overflow"
    );
}

#[test]
fn repro_m14_toofull_verify_validates_problem() -> TestResult {
    let prob = default_fit_problem(&[6, 6], 1);
    let mut fuel = big_fuel();
    let res = solve_fit_frontier(&prob, &mut fuel)?;
    let FitResolution::TooFull { witness, .. } = res.resolution else {
        return Err("expected TooFull".into());
    };

    let mut bad_hz = prob.clone();
    bad_hz.micro_bounds.hz_scale_min_bps = 10_000;
    bad_hz.micro_bounds.hz_scale_max_bps = 9_000;
    assert!(!matches!(witness.verify(&bad_hz, &mut fuel), Ok(true)));

    let mut bad_rtl = prob.clone();
    bad_rtl.script_direction = TextDirection::Rtl;
    bad_rtl.mirror_spreads = false;
    assert!(!matches!(witness.verify(&bad_rtl, &mut fuel), Ok(true)));

    let mut zero_w = prob.clone();
    zero_w.page_width_sp = Sp(0);
    assert!(!matches!(witness.verify(&zero_w, &mut fuel), Ok(true)));
    Ok(())
}

#[test]
fn repro_m15_toofull_required_reduction_exact() -> TestResult {
    let prob = default_fit_problem(&[6, 6], 1);
    let mut fuel = big_fuel();
    let res = solve_fit_frontier(&prob, &mut fuel)?;
    match res.resolution {
        FitResolution::TooFull { witness, .. } => {
            assert_eq!(witness.minimum_achievable_pages, 2);
            assert_eq!(witness.required_reduction_sp, 2);
            assert!(witness.verify(&prob, &mut fuel)?);
            Ok(())
        }
        FitResolution::Feasible { .. } => Err("expected TooFull".into()),
    }
}

#[test]
fn repro_m16_fit_feasible_matches_target_page_count() -> TestResult {
    let prob = default_fit_problem(&[3], 2);
    let mut fuel = big_fuel();
    let res = solve_fit_frontier(&prob, &mut fuel)?;
    match res.resolution {
        FitResolution::Feasible { selected, .. } => {
            assert_eq!(selected.page_count, 2);
            assert_eq!(selected.page_line_counts.len(), 2);
            Ok(())
        }
        FitResolution::TooFull { .. } => Err("expected Feasible".into()),
    }
}

const FLOW_VERIFY_BASE: &str = r#"{
  "schema": "weavon.layout",
  "schema_version": "1.0",
  "layout_id": "lay_5051525354555657",
  "producer": "weavon-flow 0.4.0",
  "engine_version": "0.4.0",
  "policy_id": "flow.verify_optimize_v1",
  "profile": "flow_verify",
  "chooser_kind": "optimize",
  "freshness": "exact",
  "revision_id": "flow-opt-06",
  "generation": 1,
  "source_digest_sha256": "5555555555555555555555555555555555555555555555555555555555555555",
  "frame_digest_sha256": "6666666666666666666666666666666666666666666666666666666666666666",
  "timing": {
    "edit_class": "chapter_move",
    "elapsed_ms": 18.0,
    "deadline_ms": 250.0
  },
  "page_count": 1,
  "pages": [
    {
      "page": 1,
      "width_sp": 40108032,
      "height_sp": 51904512,
      "line_count": 35,
      "overflow_boxes": 0,
      "boundary_in": {
        "page": 1,
        "waiting_note_lines": 0,
        "note_tail_state": "none",
        "waiting_floats": { "top": 0, "bottom": 0, "page": 0, "margin": 0 }
      },
      "boundary_out": {
        "page": 2,
        "waiting_note_lines": 0,
        "note_tail_state": "none",
        "waiting_floats": { "top": 0, "bottom": 0, "page": 0, "margin": 0 }
      }
    }
  ],
  "optimum_certificate_digest_sha256": "7777777777777777777777777777777777777777777777777777777777777777"
}"#;

const FIT_RTL_TOO_FULL_BASE: &str = r#"{
  "schema": "weavon.layout",
  "schema_version": "1.0",
  "layout_id": "lay_1122334455667788",
  "producer": "weavon-layout-fit 0.4.0",
  "engine_version": "0.4.0",
  "policy_id": "fit.joint_wording_rtl_v1",
  "profile": "multilingual_fit",
  "chooser_kind": "optimize",
  "freshness": "exact",
  "revision_id": "ar-brief-03",
  "generation": 3,
  "source_digest_sha256": "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd",
  "frame_digest_sha256": "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee",
  "timing": {
    "edit_class": "global_style",
    "elapsed_ms": 84.5,
    "deadline_ms": 250.0
  },
  "page_count": 5,
  "pages": [
    {
      "page": 1,
      "width_sp": 39011904,
      "height_sp": 55174848,
      "line_count": 44,
      "overflow_boxes": 0,
      "boundary_in": {
        "page": 1,
        "waiting_note_lines": 0,
        "note_tail_state": "none",
        "waiting_floats": { "top": 0, "bottom": 0, "page": 0, "margin": 0 }
      },
      "boundary_out": {
        "page": 2,
        "waiting_note_lines": 0,
        "note_tail_state": "none",
        "waiting_floats": { "top": 0, "bottom": 0, "page": 0, "margin": 0 }
      }
    }
  ],
  "fit_contract": {
    "target_page_count": 4,
    "script_direction": "rtl",
    "mirror_spreads": true,
    "cjk_kinsoku_mode": "none",
    "micro_typography_bounds": {
      "hz_scale_min_pct": 97.0,
      "hz_scale_max_pct": 103.0,
      "tracking_min_em": -0.02,
      "tracking_max_em": 0.02,
      "leading_min_pct": 94.0,
      "leading_max_pct": 106.0
    },
    "wording_candidates": [
      {
        "slot_id": "slot_exec_summary",
        "candidate_id": "cand_ar_concise",
        "chosen": true,
        "width_delta_sp": -4587520,
        "source_authority": "caller_supplied"
      }
    ],
    "fit_outcome": {
      "kind": "too_full",
      "minimum_achievable_pages": 5,
      "required_reduction_sp": 1966080,
      "infeasibility_certificate_digest_sha256": "ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff"
    }
  }
}"#;

const FIT_CJK_FEASIBLE_BASE: &str = r#"{
  "schema": "weavon.layout",
  "schema_version": "1.0",
  "layout_id": "lay_aabbccddeeff0011",
  "producer": "weavon-layout-fit 0.4.0",
  "engine_version": "0.4.0",
  "policy_id": "fit.joint_wording_cjk_v1",
  "profile": "multilingual_fit",
  "chooser_kind": "optimize",
  "freshness": "exact",
  "revision_id": "ja-spec-09",
  "generation": 9,
  "source_digest_sha256": "5555555555555555555555555555555555555555555555555555555555555555",
  "frame_digest_sha256": "6666666666666666666666666666666666666666666666666666666666666666",
  "timing": {
    "edit_class": "jump",
    "elapsed_ms": 9.2,
    "deadline_ms": 16.0
  },
  "page_count": 2,
  "pages": [
    {
      "page": 1,
      "width_sp": 39011904,
      "height_sp": 55174848,
      "line_count": 38,
      "overflow_boxes": 0,
      "boundary_in": {
        "page": 1,
        "waiting_note_lines": 0,
        "note_tail_state": "none",
        "waiting_floats": { "top": 0, "bottom": 0, "page": 0, "margin": 0 }
      },
      "boundary_out": {
        "page": 2,
        "waiting_note_lines": 0,
        "note_tail_state": "none",
        "waiting_floats": { "top": 0, "bottom": 0, "page": 0, "margin": 0 }
      }
    },
    {
      "page": 2,
      "width_sp": 39011904,
      "height_sp": 55174848,
      "line_count": 34,
      "overflow_boxes": 0,
      "boundary_in": {
        "page": 2,
        "waiting_note_lines": 0,
        "note_tail_state": "none",
        "waiting_floats": { "top": 0, "bottom": 0, "page": 0, "margin": 0 }
      },
      "boundary_out": {
        "page": 3,
        "waiting_note_lines": 0,
        "note_tail_state": "none",
        "waiting_floats": { "top": 0, "bottom": 0, "page": 0, "margin": 0 }
      }
    }
  ],
  "fit_contract": {
    "target_page_count": 2,
    "script_direction": "ltr",
    "mirror_spreads": false,
    "cjk_kinsoku_mode": "strict",
    "micro_typography_bounds": {
      "hz_scale_min_pct": 98.0,
      "hz_scale_max_pct": 102.0,
      "tracking_min_em": -0.01,
      "tracking_max_em": 0.01,
      "leading_min_pct": 95.0,
      "leading_max_pct": 105.0
    },
    "wording_candidates": [
      {
        "slot_id": "slot_caption_1",
        "candidate_id": "cand_ja_short",
        "chosen": true,
        "width_delta_sp": -1966080,
        "source_authority": "caller_supplied"
      }
    ],
    "fit_outcome": {
      "kind": "feasible",
      "achieved_pages": 2,
      "overflow_boxes": 0,
      "cost_certificate_digest_sha256": "7777777777777777777777777777777777777777777777777777777777777777"
    }
  },
  "optimum_certificate_digest_sha256": "7777777777777777777777777777777777777777777777777777777777777777"
}"#;

const BOOK_INC_BASE: &str = r#"{
  "schema": "weavon.layout",
  "schema_version": "1.0",
  "layout_id": "lay_0123456789abcdef0123456789abcdef",
  "producer": "weavon-book 0.4.0",
  "engine_version": "0.4.0",
  "policy_id": "book.two_table_exact_v1",
  "profile": "book_incremental",
  "chooser_kind": "optimize",
  "freshness": "exact",
  "revision_id": "book-rev-42",
  "generation": 42,
  "source_digest_sha256": "1111111111111111111111111111111111111111111111111111111111111111",
  "frame_digest_sha256": "2222222222222222222222222222222222222222222222222222222222222222",
  "timing": {
    "edit_class": "local_edit",
    "elapsed_ms": 6.4,
    "deadline_ms": 16.0
  },
  "page_count": 12,
  "pages": [
    {
      "page": 9,
      "width_sp": 40108032,
      "height_sp": 51904512,
      "line_count": 41,
      "overflow_boxes": 0,
      "boundary_in": {
        "page": 9,
        "waiting_note_lines": 0,
        "note_tail_state": "none",
        "waiting_floats": { "top": 0, "bottom": 0, "page": 0, "margin": 0 }
      },
      "boundary_out": {
        "page": 10,
        "waiting_note_lines": 0,
        "note_tail_state": "none",
        "waiting_floats": { "top": 0, "bottom": 0, "page": 0, "margin": 0 }
      }
    }
  ],
  "book_state": {
    "islands": [
      {
        "island_id": "isl_ch01",
        "chapter_ref": "Chapter 1",
        "forced_break_before": true,
        "page_key": { "kind": "class", "side": "recto", "digits": 1 },
        "entry_boundary": {
          "page": 1,
          "waiting_note_lines": 0,
          "note_tail_state": "none",
          "waiting_floats": { "top": 0, "bottom": 0, "page": 0, "margin": 0 }
        },
        "exit_boundary": {
          "page": 9,
          "waiting_note_lines": 0,
          "note_tail_state": "none",
          "waiting_floats": { "top": 0, "bottom": 0, "page": 0, "margin": 0 }
        },
        "state_rows": [
          {
            "row_id": "srow_ch01_main",
            "window_min_sp": 0,
            "window_max_sp": 262144,
            "least_outside_sp": 524288,
            "best_cost": { "num": "14", "den": "1" },
            "tie_break_offsets": [42, 85, 128]
          }
        ]
      },
      {
        "island_id": "isl_ch02",
        "chapter_ref": "Chapter 2",
        "forced_break_before": true,
        "page_key": { "kind": "exact", "page": 9 },
        "entry_boundary": {
          "page": 9,
          "waiting_note_lines": 0,
          "note_tail_state": "none",
          "waiting_floats": { "top": 0, "bottom": 0, "page": 0, "margin": 0 }
        },
        "exit_boundary": {
          "page": 13,
          "waiting_note_lines": 0,
          "note_tail_state": "none",
          "waiting_floats": { "top": 0, "bottom": 0, "page": 0, "margin": 0 }
        },
        "state_rows": [
          {
            "row_id": "srow_ch02_digit10",
            "cut_id": "wcut_p10",
            "window_min_sp": 65536,
            "window_max_sp": 393216,
            "least_outside_sp": 655360,
            "best_cost": { "num": "23", "den": "1" },
            "tie_break_offsets": [164, 205, 248]
          }
        ]
      }
    ],
    "width_cuts": [
      {
        "cut_id": "wcut_p10",
        "cut_page": 10,
        "digit_count_before": 1,
        "digit_count_after": 2,
        "affected_measure_sp": 327680,
        "reversible_on_undo": true
      }
    ]
  }
}"#;

#[test]
fn repro_m17_same_optimum_and_infeasibility_digest_rejected() -> TestResult {
    let mut fuel = big_fuel();
    let mutated = FIT_RTL_TOO_FULL_BASE.replace(
        r#""fit_contract": {"#,
        r#""optimum_certificate_digest_sha256": "ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff", "fit_contract": {"#,
    );
    let res = LayoutDocument::from_json_verified(&mutated, &mut fuel);
    assert!(
        res.is_err(),
        "M17: identical optimum and infeasibility digests must be rejected"
    );

    let rtl_cert = r#"{"certificate_id":"cert_1122334455667788","checker_version":"0.4.0","claim":"layout_too_full","coverage":{"applicability":"applicable","covered":4,"population_digest":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","population_source":"weavon-flow.fit","total":4,"unit":"page"},"evidence":{"available_budget":{"den":"1","num":"220699392"},"domain_cases":[{"min_height":{"den":"1","num":"222665472"},"variant_id":"slot_exec_summary:cand_ar_concise"}],"kind":"cost_table_replay","minimum_required_bound":{"den":"1","num":"222665472"},"mode":"height_bound_infeasible","table_digest_sha256":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"},"inputs":[{"artifact_id":"src_ar","byte_size":512,"digest_sha256":"dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd","role":"source_document"}],"output":{"artifact_id":"frame_ar","byte_size":1024,"digest_sha256":"eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee","role":"layout_frame"},"policy":{"policy_digest_sha256":"cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc","policy_id":"fit.joint_wording_rtl_v1","policy_version":"1.0.0"},"producer":"weavon-flow 0.4.0","revision":{"generation":3,"revision_id":"ar-brief-03","source_tree_digest_sha256":"dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd"},"schema":"weavon.certificate","schema_version":"1.0"}"#;
    let rtl_dig = format!("{}", Sha256::digest(rtl_cert.as_bytes()));
    let rtl_layout_json = FIT_RTL_TOO_FULL_BASE.replace(
        "ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff",
        &rtl_dig,
    );
    let rtl_doc = LayoutDocument::from_json_verified(&rtl_layout_json, &mut fuel)?;
    rtl_doc.verify_paired_certificate(
        rtl_cert.as_bytes(),
        CertificatePinRole::Infeasibility,
        &mut fuel,
    )?;

    let mut no_policy = rtl_doc.clone();
    no_policy.policy_id = None;
    assert!(
        no_policy
            .verify_paired_certificate(
                rtl_cert.as_bytes(),
                CertificatePinRole::Infeasibility,
                &mut fuel
            )
            .is_err(),
        "W14: missing policy_id must fail paired verification"
    );

    let mut wrong_policy = rtl_doc.clone();
    wrong_policy.policy_id = Some("fit.other_policy_v1".to_string());
    assert!(
        wrong_policy
            .verify_paired_certificate(
                rtl_cert.as_bytes(),
                CertificatePinRole::Infeasibility,
                &mut fuel
            )
            .is_err(),
        "W14: mismatched policy_id must fail paired verification"
    );

    let colon_slot = rtl_layout_json.replace("slot_exec_summary", "slot:exec");
    assert!(
        LayoutDocument::from_json_verified(&colon_slot, &mut fuel).is_err(),
        "W14: colon in WordingSlotId must be rejected"
    );

    let slotless_cert = rtl_cert.replace("slot_exec_summary:cand_ar_concise", "cand_ar_concise");
    let slotless_dig = format!("{}", Sha256::digest(slotless_cert.as_bytes()));
    let slotless_layout = LayoutDocument::from_json_verified(
        &FIT_RTL_TOO_FULL_BASE.replace(
            "ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff",
            &slotless_dig,
        ),
        &mut fuel,
    )?;
    assert!(
        slotless_layout
            .verify_paired_certificate(
                slotless_cert.as_bytes(),
                CertificatePinRole::Infeasibility,
                &mut fuel
            )
            .is_err(),
        "W14: slotless variant_id must be rejected"
    );

    let bad_budget_cert = rtl_cert.replace("222665472", "222665473");
    let bad_budget_dig = format!("{}", Sha256::digest(bad_budget_cert.as_bytes()));
    let bad_budget_layout = LayoutDocument::from_json_verified(
        &FIT_RTL_TOO_FULL_BASE.replace(
            "ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff",
            &bad_budget_dig,
        ),
        &mut fuel,
    )?;
    assert!(
        bad_budget_layout
            .verify_paired_certificate(
                bad_budget_cert.as_bytes(),
                CertificatePinRole::Infeasibility,
                &mut fuel
            )
            .is_err(),
        "M17: mismatched required_reduction_sp must fail paired verification"
    );

    let opt_cert = r#"{"certificate_id":"cert_5051525354555657","checker_version":"0.4.0","claim":"layout_optimum","coverage":{"applicability":"applicable","covered":1,"population_digest":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","population_source":"weavon-flow.pages","total":1,"unit":"page"},"evidence":{"candidates":[{"breaks":[1],"prefix_cost":{"den":"1","num":"0"},"span_cost":{"den":"1","num":"20"},"state_in":"st_in","state_out":"st_out","suffix_cost":{"den":"1","num":"0"},"total_cost":{"den":"1","num":"20"}}],"chosen_breaks":[1],"chosen_prefix_cost":{"den":"1","num":"0"},"chosen_span_cost":{"den":"1","num":"20"},"chosen_state_in":"st_in","chosen_state_out":"st_out","chosen_suffix_cost":{"den":"1","num":"0"},"chosen_total_cost":{"den":"1","num":"20"},"kind":"cost_table_replay","mode":"two_table_join","prefix_cut":0,"suffix_cut":1,"table_digest_sha256":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"},"inputs":[{"artifact_id":"src_opt","byte_size":256,"digest_sha256":"5555555555555555555555555555555555555555555555555555555555555555","role":"source_document"}],"output":{"artifact_id":"frame_opt","byte_size":512,"digest_sha256":"6666666666666666666666666666666666666666666666666666666666666666","role":"layout_frame"},"policy":{"policy_digest_sha256":"cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc","policy_id":"flow.verify_optimize_v1","policy_version":"1.0.0"},"producer":"weavon-flow 0.4.0","revision":{"generation":1,"revision_id":"flow-opt-06","source_tree_digest_sha256":"5555555555555555555555555555555555555555555555555555555555555555"},"schema":"weavon.certificate","schema_version":"1.0"}"#;
    let opt_dig = format!("{}", Sha256::digest(opt_cert.as_bytes()));
    let opt_doc = LayoutDocument::from_json_verified(
        &FLOW_VERIFY_BASE.replace(
            "7777777777777777777777777777777777777777777777777777777777777777",
            &opt_dig,
        ),
        &mut fuel,
    )?;
    opt_doc.verify_paired_certificate(
        opt_cert.as_bytes(),
        CertificatePinRole::Optimum,
        &mut fuel,
    )?;
    Ok(())
}

#[test]
fn repro_m17_grounded_wave0_proof_check_replay_all_four_certificates() -> TestResult {
    use weavon_base::fuel::BoundedBuf;
    use weavon_base::hash::Digest32;
    use weavon_flow::{
        BoundaryState, ChooserKind, EditClass, FitWordingCandidate, GroundedCertificate,
        LayoutProfile, OptimumCandidate, OptimumCertificateInput, SP_PER_PT, SourceAuthority,
        TimingTelemetry, TooFullCertificateInput, WireBookIncrementalState, WireChapterIsland,
        WireFitOutcome, WireMicroTypographyBounds, WireMultilingualFitContract, WirePageFrame,
        WireRational, WireStateRow, WireWidthCut, WireWordingCandidate, build_optimum_certificate,
        build_toofull_certificate, canonical_page_frames_bytes,
    };
    use weavon_proof_check::cost::{LayoutPin, verify_layout};
    use weavon_proof_check::coverage::{Pins, request as replay_request};
    use weavon_proof_check::wire::{CheckerResult, replay_certificate};

    struct GroundedHost {
        files: BTreeMap<(String, String), Vec<u8>>,
        expected_request_digest: Digest32,
        table_bytes: Vec<u8>,
        tamper_source: bool,
        tamper_frame: bool,
        tamper_policy: bool,
        tamper_population: bool,
        tamper_table: bool,
    }

    impl GroundedHost {
        fn new(
            rev_id: &str,
            cert: &GroundedCertificate,
            fuel: &mut Fuel,
        ) -> Result<Self, Box<dyn std::error::Error>> {
            let req_bytes = replay_request(cert.certificate_json.as_bytes(), fuel)
                .map_err(|e| format!("request failed: {e:?}"))?;
            let expected_request_digest = Sha256::digest(&req_bytes);
            let mut files = BTreeMap::new();
            files.insert(
                (
                    "source_document".to_string(),
                    cert.source_artifact_id.clone(),
                ),
                cert.source_bytes.clone(),
            );
            files.insert(
                ("layout_frame".to_string(), cert.frame_artifact_id.clone()),
                cert.frame_bytes.clone(),
            );
            files.insert(
                ("policy".to_string(), cert.policy_id.clone()),
                cert.policy_bytes.clone(),
            );
            files.insert(
                ("source_tree".to_string(), rev_id.to_string()),
                cert.source_bytes.clone(),
            );
            files.insert(
                ("population".to_string(), cert.population_source.clone()),
                cert.population_bytes.clone(),
            );
            Ok(Self {
                files,
                expected_request_digest,
                table_bytes: cert.table_bytes.clone(),
                tamper_source: false,
                tamper_frame: false,
                tamper_policy: false,
                tamper_population: false,
                tamper_table: false,
            })
        }
    }

    impl Pins for GroundedHost {
        fn load(
            &mut self,
            role: &str,
            id: &str,
            _digest: Digest32,
            f: &mut Fuel,
        ) -> weavon_proof_check::R<BoundedBuf> {
            let Some(orig) = self.files.get(&(role.to_string(), id.to_string())) else {
                return Err(weavon_proof_check::Error::Evidence);
            };
            let mut out = BoundedBuf::new();
            out.extend_from_slice(orig, f)?;
            if (self.tamper_source && role == "source_document")
                || (self.tamper_frame && role == "layout_frame")
                || (self.tamper_policy && role == "policy")
                || (self.tamper_population && role == "population")
            {
                out.push(b' ', f)?;
            }
            Ok(out)
        }

        fn observe(
            &mut self,
            profile: &str,
            req: Digest32,
            f: &mut Fuel,
        ) -> weavon_proof_check::R<BoundedBuf> {
            if profile != "replay.cost_table" || req != self.expected_request_digest {
                return Err(weavon_proof_check::Error::Evidence);
            }
            let mut out = BoundedBuf::new();
            out.extend_from_slice(&self.table_bytes, f)?;
            if self.tamper_table {
                out.push(b' ', f)?;
            }
            Ok(out)
        }
    }

    let mut fuel = big_fuel();

    let build_opt = |cert_id: &str,
                     policy_id: &str,
                     rev: &str,
                     generation: u64,
                     src: &[u8],
                     frm: &[u8],
                     pages: u64,
                     cost: u128,
                     breaks: &[u64],
                     f: &mut Fuel|
     -> Result<GroundedCertificate, WireError> {
        let mut alt_b = breaks.to_vec();
        if let Some(last) = alt_b.last_mut() {
            *last = last.saturating_add(1);
        }
        let chosen = OptimumCandidate {
            state_in: "st_entry_p1".to_string(),
            state_out: "st_exit_flushed".to_string(),
            prefix_cost: WireRational::from_int(0),
            span_cost: WireRational::from_int(cost as i128),
            suffix_cost: WireRational::from_int(0),
            total_cost: WireRational::from_int(cost as i128),
            breaks: breaks.to_vec(),
        };
        let alt = OptimumCandidate {
            state_in: "st_entry_p1".to_string(),
            state_out: "st_exit_alt".to_string(),
            prefix_cost: WireRational::from_int(0),
            span_cost: WireRational::from_int(cost.saturating_add(15) as i128),
            suffix_cost: WireRational::from_int(0),
            total_cost: WireRational::from_int(cost.saturating_add(15) as i128),
            breaks: alt_b,
        };
        build_optimum_certificate(
            &OptimumCertificateInput {
                cert_id,
                policy_id,
                policy_version: "1.0.0",
                revision_id: rev,
                generation,
                source_bytes: src,
                frame_bytes: frm,
                page_count: pages,
                prefix_cut: 0,
                suffix_cut: breaks.len() as u64,
                chosen: chosen.clone(),
                candidates: vec![chosen, alt],
                least_outside_window: Some(WireRational::from_int(cost.saturating_add(10) as i128)),
            },
            f,
        )
    };

    let book_cfg = PageModelConfig {
        recto_capacity_lines: 10,
        verso_capacity_lines: 10,
        base_page_cost: 20,
        slack_quadratic_weight: 2,
        ..PageModelConfig::default()
    };
    let book = IncrementalBook::new(
        vec![
            ChapterInput {
                island_id: "isl_ch01".to_string(),
                chapter_ref: "Chapter 1".to_string(),
                blocks: (0..16).map(|i| FlowBlock::plain(i, 5)).collect(),
            },
            ChapterInput {
                island_id: "isl_ch02".to_string(),
                chapter_ref: "Chapter 2".to_string(),
                blocks: (0..10).map(|i| FlowBlock::plain(100 + i, 5)).collect(),
            },
        ],
        book_cfg,
        2,
        &mut fuel,
    )?;
    let sol = book.committed_solution();
    let page_h = book_cfg.page_height_sp_for_page(1)?.0;
    let book_pages: Vec<WirePageFrame> = sol
        .pages
        .iter()
        .map(|p| WirePageFrame {
            page: p.page,
            width_sp: book_cfg.page_width_sp.0,
            height_sp: page_h,
            line_count: p.line_count,
            overflow_boxes: 0,
            boundary_in: p.boundary_in,
            boundary_out: p.boundary_out,
        })
        .collect();
    let book_breaks: Vec<u64> = sol.break_ends.iter().map(|&b| b as u64).collect();
    let book_src = br#"{"chapters":[{"blocks":16,"island_id":"isl_ch01","lines_per_block":5},{"blocks":10,"island_id":"isl_ch02","lines_per_block":5}],"profile":"book_incremental","recto_capacity_lines":10,"revision":"book-fixture-01","verso_capacity_lines":10}"#;
    let book_frm = canonical_page_frames_bytes(&book_pages, &mut fuel)?;
    let cert_01 = build_opt(
        "cert_0001020304050607",
        "book.two_table_exact_v1",
        "book-fixture-01",
        book.generation(),
        book_src,
        &book_frm,
        book_pages.len() as u64,
        sol.total_cost,
        &book_breaks,
        &mut fuel,
    )?;
    let doc_01 = LayoutDocument {
        layout_id: "lay_000102030405060708090a0b0c0d0e0f".to_string(),
        producer: "weavon-flow 0.4.0".to_string(),
        engine_version: "0.4.0".to_string(),
        policy_id: Some("book.two_table_exact_v1".to_string()),
        profile: LayoutProfile::BookIncremental,
        chooser_kind: ChooserKind::Optimize,
        freshness: Freshness::Exact,
        revision_id: "book-fixture-01".to_string(),
        generation: book.generation(),
        source_digest_sha256: cert_01.source_digest_sha256,
        frame_digest_sha256: cert_01.frame_digest_sha256,
        timing: TimingTelemetry {
            edit_class: EditClass::LocalEdit,
            elapsed_ms: 2.1,
            deadline_ms: Some(16.0),
        },
        page_count: book_pages.len() as u64,
        pages: book_pages,
        book_state: Some(WireBookIncrementalState {
            islands: book
                .island_snapshots()
                .iter()
                .map(|s| WireChapterIsland {
                    island_id: s.island_id.clone(),
                    chapter_ref: s.chapter_ref.clone(),
                    forced_break_before: s.forced_break_before,
                    page_key: s.page_key,
                    entry_boundary: s.entry_boundary,
                    exit_boundary: s.exit_boundary,
                    state_rows: vec![WireStateRow {
                        row_id: s.state_row.row_id.clone(),
                        cut_id: s.state_row.cut_id.clone(),
                        window_min_sp: s.state_row.window_min_sp,
                        window_max_sp: s.state_row.window_max_sp,
                        least_outside_sp: s.state_row.least_outside_sp,
                        best_cost: WireRational::from_int(s.state_row.best_cost as i128),
                        tie_break_offsets: s.state_row.tie_break_offsets.clone(),
                    }],
                })
                .collect(),
            width_cuts: book
                .width_cuts()
                .iter()
                .map(|wc| WireWidthCut {
                    cut_id: wc.cut_id.clone(),
                    cut_page: wc.cut_page,
                    digit_count_before: wc.digit_count_before,
                    digit_count_after: wc.digit_count_after,
                    affected_measure_sp: wc.affected_measure_sp.0,
                    reversible_on_undo: wc.reversible_on_undo,
                })
                .collect(),
            cold_parity_digest_sha256: Some(Sha256::digest(b"book_cold_parity")),
        }),
        word_replay_config: None,
        fit_contract: None,
        optimum_certificate_digest_sha256: Some(cert_01.certificate_digest_sha256),
    };

    let cjk_prob = FitProblem {
        target_page_count: 1,
        page_width_sp: Sp(300 * SP_PER_PT),
        page_height_sp: Sp(120 * SP_PER_PT),
        em_width_sp: Sp(10 * SP_PER_PT),
        script_direction: TextDirection::Ltr,
        mirror_spreads: false,
        cjk_kinsoku_mode: KinsokuMode::Strict,
        micro_bounds: ExactMicroTypographyBounds::new(9800, 10200, -10, 10, 9500, 10500)?,
        micro_penalty_weight: 1,
        blocks: vec![FitBlock {
            id: 1,
            base_advance_sp: Sp(3_300 * SP_PER_PT),
            char_count: 100,
            base_line_height_sp: Sp(12 * SP_PER_PT),
            space_after_sp: Sp::ZERO,
            slot_id: Some("slot_ja_lead".to_string()),
            base_stream: None,
        }],
        candidates: vec![
            FitWordingCandidate {
                slot_id: "slot_ja_lead".to_string(),
                candidate_id: "cand_ja_base".to_string(),
                width_delta_sp: 0,
                penalty: 0,
                source_authority: SourceAuthority::CallerSupplied,
                text_digest_sha256: Some(Sha256::digest(b"ja_base")),
                stream_override: None,
            },
            FitWordingCandidate {
                slot_id: "slot_ja_lead".to_string(),
                candidate_id: "cand_ja_short".to_string(),
                width_delta_sp: -600 * SP_PER_PT,
                penalty: 10,
                source_authority: SourceAuthority::CallerSupplied,
                text_digest_sha256: Some(Sha256::digest(b"ja_short")),
                stream_override: None,
            },
        ],
    };
    let FitResolution::Feasible {
        selected: cjk_sel, ..
    } = solve_fit_frontier(&cjk_prob, &mut fuel)?.resolution
    else {
        return Err("expected feasible CJK fit".into());
    };
    let cjk_pages = vec![WirePageFrame {
        page: 1,
        width_sp: cjk_prob.page_width_sp.0,
        height_sp: cjk_prob.page_height_sp.0,
        line_count: cjk_sel.page_line_counts[0],
        overflow_boxes: 0,
        boundary_in: BoundaryState::flushed(1),
        boundary_out: BoundaryState::flushed(2),
    }];
    let cjk_src = br#"{"cjk_kinsoku_mode":"strict","profile":"multilingual_fit","revision":"fit-cjk-fixture-04","slots":["slot_ja_lead:cand_ja_base","slot_ja_lead:cand_ja_short"],"target_page_count":1}"#;
    let cjk_frm = canonical_page_frames_bytes(&cjk_pages, &mut fuel)?;
    let cert_04 = build_opt(
        "cert_3031323334353637",
        "fit.joint_wording_cjk_v1",
        "fit-cjk-fixture-04",
        1,
        cjk_src,
        &cjk_frm,
        cjk_sel.page_count,
        cjk_sel.total_cost,
        &[1],
        &mut fuel,
    )?;
    let doc_04 = LayoutDocument {
        layout_id: "lay_3031323334353637".to_string(),
        producer: "weavon-flow 0.4.0".to_string(),
        engine_version: "0.4.0".to_string(),
        policy_id: Some("fit.joint_wording_cjk_v1".to_string()),
        profile: LayoutProfile::MultilingualFit,
        chooser_kind: ChooserKind::Optimize,
        freshness: Freshness::Exact,
        revision_id: "fit-cjk-fixture-04".to_string(),
        generation: 1,
        source_digest_sha256: cert_04.source_digest_sha256,
        frame_digest_sha256: cert_04.frame_digest_sha256,
        timing: TimingTelemetry {
            edit_class: EditClass::Jump,
            elapsed_ms: 4.2,
            deadline_ms: Some(16.0),
        },
        page_count: cjk_sel.page_count,
        pages: cjk_pages,
        book_state: None,
        word_replay_config: None,
        fit_contract: Some(WireMultilingualFitContract {
            target_page_count: 1,
            script_direction: TextDirection::Ltr,
            mirror_spreads: false,
            cjk_kinsoku_mode: KinsokuMode::Strict,
            micro_typography_bounds: WireMicroTypographyBounds {
                hz_scale_min_pct: 98.0,
                hz_scale_max_pct: 102.0,
                tracking_min_em: -0.01,
                tracking_max_em: 0.01,
                leading_min_pct: 95.0,
                leading_max_pct: 105.0,
            },
            wording_candidates: cjk_prob
                .candidates
                .iter()
                .enumerate()
                .map(|(idx, c)| WireWordingCandidate {
                    slot_id: c.slot_id.clone(),
                    candidate_id: c.candidate_id.clone(),
                    chosen: cjk_sel.chosen_candidates.get(&c.slot_id) == Some(&idx),
                    width_delta_sp: c.width_delta_sp,
                    source_authority: SourceAuthority::CallerSupplied,
                    text_digest_sha256: c.text_digest_sha256,
                })
                .collect(),
            fit_outcome: WireFitOutcome::Feasible {
                achieved_pages: cjk_sel.page_count,
                overflow_boxes: 0,
                cost_certificate_digest_sha256: Some(cert_04.certificate_digest_sha256),
            },
        }),
        optimum_certificate_digest_sha256: Some(cert_04.certificate_digest_sha256),
    };

    let rtl_prob = FitProblem {
        target_page_count: 1,
        page_width_sp: Sp(300 * SP_PER_PT),
        page_height_sp: Sp(120 * SP_PER_PT),
        em_width_sp: Sp(10 * SP_PER_PT),
        script_direction: TextDirection::Rtl,
        mirror_spreads: true,
        cjk_kinsoku_mode: KinsokuMode::None,
        micro_bounds: ExactMicroTypographyBounds::default(),
        micro_penalty_weight: 1,
        blocks: vec![
            FitBlock {
                id: 1,
                base_advance_sp: Sp(3_000 * SP_PER_PT),
                char_count: 100,
                base_line_height_sp: Sp(12 * SP_PER_PT),
                space_after_sp: Sp::ZERO,
                slot_id: Some("slot_ar_body".to_string()),
                base_stream: None,
            },
            FitBlock {
                id: 2,
                base_advance_sp: Sp(300 * SP_PER_PT),
                char_count: 20,
                base_line_height_sp: Sp(12 * SP_PER_PT),
                space_after_sp: Sp::ZERO,
                slot_id: None,
                base_stream: None,
            },
        ],
        candidates: vec![FitWordingCandidate {
            slot_id: "slot_ar_body".to_string(),
            candidate_id: "cand_ar_short".to_string(),
            width_delta_sp: 0,
            penalty: 0,
            source_authority: SourceAuthority::CallerSupplied,
            text_digest_sha256: Some(Sha256::digest(b"ar_short")),
            stream_override: None,
        }],
    };
    let FitResolution::TooFull { witness, .. } =
        solve_fit_frontier(&rtl_prob, &mut fuel)?.resolution
    else {
        return Err("expected too_full RTL fit".into());
    };
    let rtl_pages = vec![
        WirePageFrame {
            page: 1,
            width_sp: rtl_prob.page_width_sp.0,
            height_sp: rtl_prob.page_height_sp.0,
            line_count: 10,
            overflow_boxes: 0,
            boundary_in: BoundaryState::flushed(1),
            boundary_out: BoundaryState::flushed(2),
        },
        WirePageFrame {
            page: 2,
            width_sp: rtl_prob.page_width_sp.0,
            height_sp: rtl_prob.page_height_sp.0,
            line_count: 1,
            overflow_boxes: 0,
            boundary_in: BoundaryState::flushed(2),
            boundary_out: BoundaryState::flushed(3),
        },
    ];
    let rtl_src = br#"{"mirror_spreads":true,"profile":"multilingual_fit","revision":"fit-rtl-fixture-05","script_direction":"rtl","slots":["slot_ar_body:cand_ar_short"],"target_page_count":1}"#;
    let rtl_frm = canonical_page_frames_bytes(&rtl_pages, &mut fuel)?;
    let rtl_cases = vec![(
        "slot_ar_body:cand_ar_short".to_string(),
        witness.target_capacity_sp + i128::from(witness.required_reduction_sp),
    )];
    let cert_05 = build_toofull_certificate(
        &TooFullCertificateInput {
            cert_id: "cert_4041424344454647",
            policy_id: "fit.joint_wording_rtl_v1",
            policy_version: "1.0.0",
            revision_id: "fit-rtl-fixture-05",
            generation: 1,
            source_bytes: rtl_src,
            frame_bytes: &rtl_frm,
            target_page_count: 1,
            available_budget_sp: witness.target_capacity_sp,
            required_reduction_sp: witness.required_reduction_sp,
            domain_cases: &rtl_cases,
        },
        &mut fuel,
    )?;
    let doc_05 = LayoutDocument {
        layout_id: "lay_4041424344454647".to_string(),
        producer: "weavon-flow 0.4.0".to_string(),
        engine_version: "0.4.0".to_string(),
        policy_id: Some("fit.joint_wording_rtl_v1".to_string()),
        profile: LayoutProfile::MultilingualFit,
        chooser_kind: ChooserKind::Optimize,
        freshness: Freshness::Exact,
        revision_id: "fit-rtl-fixture-05".to_string(),
        generation: 1,
        source_digest_sha256: cert_05.source_digest_sha256,
        frame_digest_sha256: cert_05.frame_digest_sha256,
        timing: TimingTelemetry {
            edit_class: EditClass::GlobalStyle,
            elapsed_ms: 12.6,
            deadline_ms: Some(250.0),
        },
        page_count: witness.minimum_achievable_pages,
        pages: rtl_pages,
        book_state: None,
        word_replay_config: None,
        fit_contract: Some(WireMultilingualFitContract {
            target_page_count: 1,
            script_direction: TextDirection::Rtl,
            mirror_spreads: true,
            cjk_kinsoku_mode: KinsokuMode::None,
            micro_typography_bounds: WireMicroTypographyBounds {
                hz_scale_min_pct: 100.0,
                hz_scale_max_pct: 100.0,
                tracking_min_em: 0.0,
                tracking_max_em: 0.0,
                leading_min_pct: 100.0,
                leading_max_pct: 100.0,
            },
            wording_candidates: vec![WireWordingCandidate {
                slot_id: "slot_ar_body".to_string(),
                candidate_id: "cand_ar_short".to_string(),
                chosen: true,
                width_delta_sp: 0,
                source_authority: SourceAuthority::CallerSupplied,
                text_digest_sha256: Some(Sha256::digest(b"ar_short")),
            }],
            fit_outcome: WireFitOutcome::TooFull {
                minimum_achievable_pages: witness.minimum_achievable_pages,
                required_reduction_sp: witness.required_reduction_sp,
                infeasibility_certificate_digest_sha256: cert_05.certificate_digest_sha256,
            },
        }),
        optimum_certificate_digest_sha256: None,
    };

    let f06_pages = vec![WirePageFrame {
        page: 1,
        width_sp: 40_108_032,
        height_sp: 51_904_512,
        line_count: 35,
        overflow_boxes: 0,
        boundary_in: BoundaryState::flushed(1),
        boundary_out: BoundaryState::flushed(2),
    }];
    let f06_src = br#"{"chooser_kind":"optimize","line_count":35,"profile":"flow_verify","revision":"flow-opt-06"}"#;
    let f06_frm = canonical_page_frames_bytes(&f06_pages, &mut fuel)?;
    let cert_06 = build_opt(
        "cert_5051525354555657",
        "flow.verify_optimize_v1",
        "flow-opt-06",
        1,
        f06_src,
        &f06_frm,
        1,
        20,
        &[1],
        &mut fuel,
    )?;
    let doc_06 = LayoutDocument {
        layout_id: "lay_5051525354555657".to_string(),
        producer: "weavon-flow 0.4.0".to_string(),
        engine_version: "0.4.0".to_string(),
        policy_id: Some("flow.verify_optimize_v1".to_string()),
        profile: LayoutProfile::FlowVerify,
        chooser_kind: ChooserKind::Optimize,
        freshness: Freshness::Exact,
        revision_id: "flow-opt-06".to_string(),
        generation: 1,
        source_digest_sha256: cert_06.source_digest_sha256,
        frame_digest_sha256: cert_06.frame_digest_sha256,
        timing: TimingTelemetry {
            edit_class: EditClass::ChapterMove,
            elapsed_ms: 18.0,
            deadline_ms: Some(250.0),
        },
        page_count: 1,
        pages: f06_pages,
        book_state: None,
        word_replay_config: None,
        fit_contract: None,
        optimum_certificate_digest_sha256: Some(cert_06.certificate_digest_sha256),
    };

    let cases = [
        (
            "01_book_incremental_exact",
            doc_01,
            cert_01,
            CertificatePinRole::Optimum,
            LayoutPin::Optimum,
        ),
        (
            "04_multilingual_fit_cjk_feasible",
            doc_04,
            cert_04,
            CertificatePinRole::Optimum,
            LayoutPin::Optimum,
        ),
        (
            "05_multilingual_fit_rtl_too_full",
            doc_05,
            cert_05,
            CertificatePinRole::Infeasibility,
            LayoutPin::Infeasibility,
        ),
        (
            "06_flow_verify_optimize",
            doc_06,
            cert_06,
            CertificatePinRole::Optimum,
            LayoutPin::Optimum,
        ),
    ];

    for (name, doc, cert, flow_role, proof_pin) in &cases {
        let layout_json = doc.to_json(&mut fuel)?;
        let reparsed = LayoutDocument::from_json_verified(&layout_json, &mut fuel)?;
        reparsed.verify_paired_certificate(
            cert.certificate_json.as_bytes(),
            *flow_role,
            &mut fuel,
        )?;

        let standalone = replay_certificate(cert.certificate_json.as_bytes(), &mut fuel)
            .map_err(|e| format!("{name} standalone replay budget err: {e:?}"))?;
        assert_eq!(
            standalone,
            CheckerResult::Verified,
            "{name}: standalone Wave 0 replay must be Verified"
        );

        let mut host = GroundedHost::new(&doc.revision_id, cert, &mut fuel)?;
        verify_layout(
            layout_json.as_bytes(),
            cert.certificate_json.as_bytes(),
            *proof_pin,
            &mut host,
            &mut fuel,
        )
        .map_err(|e| format!("{name}: grounded Wave 0 verify_layout failed: {e:?}"))?;

        for tamper_idx in 0..5_usize {
            let mut bad_host = GroundedHost::new(&doc.revision_id, cert, &mut fuel)?;
            match tamper_idx {
                0 => bad_host.tamper_source = true,
                1 => bad_host.tamper_frame = true,
                2 => bad_host.tamper_policy = true,
                3 => bad_host.tamper_population = true,
                _ => bad_host.tamper_table = true,
            }
            let res = verify_layout(
                layout_json.as_bytes(),
                cert.certificate_json.as_bytes(),
                *proof_pin,
                &mut bad_host,
                &mut fuel,
            );
            assert!(
                matches!(res, Err(weavon_proof_check::Error::Mismatch)),
                "{name}: tamper {tamper_idx} must return Mismatch, got {res:?}"
            );
        }

        let mut bad_cert = cert.certificate_json.clone();
        bad_cert.push(' ');
        let mut clean_host = GroundedHost::new(&doc.revision_id, cert, &mut fuel)?;
        let res_cert = verify_layout(
            layout_json.as_bytes(),
            bad_cert.as_bytes(),
            *proof_pin,
            &mut clean_host,
            &mut fuel,
        );
        assert!(
            matches!(res_cert, Err(weavon_proof_check::Error::Mismatch)),
            "{name}: tampered certificate bytes must return Mismatch, got {res_cert:?}"
        );
    }

    Ok(())
}

#[test]
fn repro_m18_fuel_allocation_accounting_and_depth_unwind() -> TestResult {
    let big_prod = "a".repeat(65_536);
    let json = FLOW_VERIFY_BASE.replace("weavon-flow 0.4.0", &big_prod);
    let mut f_json = Fuel::new(1_000_000, 10_000_000, 128);
    let _ =
        weavon_base::json::JsonValue::parse(&json, &mut f_json).map_err(|e| format!("{e:?}"))?;
    let json_bytes = 1_000_000 - f_json.bytes_left();

    let mut f_full = Fuel::new(1_000_000, 10_000_000, 128);
    let _ = LayoutDocument::from_json_verified(&json, &mut f_full)?;
    let full_bytes = 1_000_000 - f_full.bytes_left();
    assert!(
        full_bytes >= json_bytes + 65_536,
        "M18: owned producer allocation was not metered (extra={})",
        full_bytes.saturating_sub(json_bytes)
    );

    let targets: Vec<FlowBlock> = (1..=6_u32)
        .map(|t| FlowBlock {
            target_id: Some(t),
            ..FlowBlock::plain(u64::from(t), 1)
        })
        .collect();
    let ordered = weavon_flow::optimize::collect_ordered_targets(&targets);
    let mut zero_bytes = Fuel::new(0, 10_000, 0);
    let assign_res = weavon_flow::optimize::enumerate_monotonic_digit_assignments(
        &targets,
        &ordered,
        9,
        &cfg(10),
        &mut zero_bytes,
    );
    assert!(matches!(
        assign_res,
        Err(FlowError::Budget(BudgetError::BytesExhausted))
    ));

    let nested_forbidden = FLOW_VERIFY_BASE.replace(
        r#""edit_class": "chapter_move","#,
        r#""edit_class": "chapter_move", "verdict": "ok","#,
    );
    let mut f_depth = Fuel::new(1_000_000, 1_000_000, 16);
    let err = LayoutDocument::from_json_verified(&nested_forbidden, &mut f_depth);
    assert!(matches!(err, Err(WireError::ForbiddenKey { .. })));
    assert_eq!(
        f_depth.depth(),
        0,
        "M18: leaked fuel depth after ForbiddenKey"
    );

    let mut f_cold = Fuel::new(1_000_000, 1_000_000, 1);
    let err_cold = OptimizeChooser::default().paginate_cold_exact(
        &[FlowBlock::plain(0, 1), FlowBlock::plain(1, 1)],
        PageDpState::flushed(1),
        &cfg(1),
        &mut f_cold,
    );
    assert!(matches!(
        err_cold,
        Err(FlowError::Budget(BudgetError::DepthExceeded))
    ));
    assert_eq!(
        f_cold.depth(),
        0,
        "M18: leaked fuel depth after DepthExceeded"
    );

    let mut ch_ref_big = make_chapter("m18", &[1], 0);
    ch_ref_big.chapter_ref = "a".repeat(65_536);
    let mut f_tight = Fuel::new(32_768, 100_000, 128);
    let res_tight = IncrementalBook::new(vec![ch_ref_big.clone()], cfg(10), 1, &mut f_tight);
    assert!(
        matches!(
            res_tight,
            Err(FlowError::Budget(BudgetError::BytesExhausted))
        ),
        "M18: 65,536-byte chapter_ref snapshot clone must fail with BytesExhausted under 32,768 B budget, got {res_tight:?}"
    );

    let mut f_ok = Fuel::new(262_144, 100_000, 128);
    let book_ok = IncrementalBook::new(vec![ch_ref_big], cfg(10), 1, &mut f_ok)?;
    let allocated = book_ok.island_snapshots()[0].chapter_ref.capacity();
    let charged = 262_144 - f_ok.bytes_left();
    assert!(
        charged >= allocated,
        "M18: charged {charged} for chapter_ref capacity {allocated}"
    );

    let mut ch_id_big = make_chapter("m18_id", &[1], 0);
    ch_id_big.island_id = format!("isl_{}", "b".repeat(65_536));
    let mut f_id_tight = Fuel::new(32_768, 100_000, 128);
    let res_id_tight = IncrementalBook::new(vec![ch_id_big], cfg(10), 1, &mut f_id_tight);
    assert!(
        matches!(
            res_id_tight,
            Err(FlowError::Budget(BudgetError::BytesExhausted))
        ),
        "M18: 65,540-byte island_id snapshot clone must fail with BytesExhausted under 32,768 B budget"
    );

    let big_slot = "s".repeat(65_536);
    let mut fit_prob = default_fit_problem(&[5], 1);
    fit_prob.blocks[0].slot_id = Some(big_slot.clone());
    fit_prob.candidates = vec![weavon_flow::FitWordingCandidate {
        slot_id: big_slot,
        candidate_id: "cand_m18".to_string(),
        width_delta_sp: 0,
        penalty: 0,
        source_authority: weavon_flow::SourceAuthority::CallerSupplied,
        text_digest_sha256: None,
        stream_override: None,
    }];
    let mut f_fit_tight = Fuel::new(32_768, 100_000, 128);
    let fit_res_tight = solve_fit_frontier(&fit_prob, &mut f_fit_tight);
    assert!(
        matches!(
            fit_res_tight,
            Err(FlowError::Budget(BudgetError::BytesExhausted))
        ),
        "M18: 65,536-byte fit slot_id must fail with BytesExhausted under 32,768 B budget"
    );
    Ok(())
}

#[test]
fn repro_m19_forbidden_reserved_values_rejected() -> TestResult {
    for val in [
        "VisibleExact",
        "visible_exact",
        "parity_only_cache",
        "rolling_window_exact",
    ] {
        let mut fuel = big_fuel();
        let mutated = BOOK_INC_BASE.replace(r#""Chapter 1""#, &format!(r#""{val}""#));
        assert!(
            LayoutDocument::from_json_verified(&mutated, &mut fuel).is_err(),
            "M19: reserved scalar value {val:?} must be rejected"
        );
    }
    let mut fuel = big_fuel();
    let mut doc = LayoutDocument::from_json_verified(FLOW_VERIFY_BASE, &mut fuel)?;
    doc.producer = "VisibleExact".to_string();
    assert!(
        doc.to_json(&mut fuel).is_err(),
        "M19: constructed doc with reserved value must fail to_json"
    );
    Ok(())
}

#[test]
fn repro_m20_million_page_width_cuts() {
    let mut fuel = big_fuel();
    let cuts_to_100k = r#"[
      { "cut_id": "wcut_p10", "cut_page": 10, "digit_count_before": 1, "digit_count_after": 2, "affected_measure_sp": 327680, "reversible_on_undo": true },
      { "cut_id": "wcut_p100", "cut_page": 100, "digit_count_before": 2, "digit_count_after": 3, "affected_measure_sp": 327680, "reversible_on_undo": true },
      { "cut_id": "wcut_p1000", "cut_page": 1000, "digit_count_before": 3, "digit_count_after": 4, "affected_measure_sp": 327680, "reversible_on_undo": true },
      { "cut_id": "wcut_p10000", "cut_page": 10000, "digit_count_before": 4, "digit_count_after": 5, "affected_measure_sp": 327680, "reversible_on_undo": true },
      { "cut_id": "wcut_p100000", "cut_page": 100000, "digit_count_before": 5, "digit_count_after": 6, "affected_measure_sp": 327680, "reversible_on_undo": true }
    ]"#;
    let missing_1m = BOOK_INC_BASE
        .replace(r#""page_count": 12"#, r#""page_count": 1000000"#)
        .replace(r#""page": 13"#, r#""page": 1000001"#)
        .replace(
            r#"[
      {
        "cut_id": "wcut_p10",
        "cut_page": 10,
        "digit_count_before": 1,
        "digit_count_after": 2,
        "affected_measure_sp": 327680,
        "reversible_on_undo": true
      }
    ]"#,
            cuts_to_100k,
        );
    assert!(
        LayoutDocument::from_json_verified(&missing_1m, &mut fuel).is_err(),
        "M20: page_count 1000000 missing 1000000 cut must be rejected"
    );

    let with_1m = missing_1m.replace(
        r#""reversible_on_undo": true }
    ]"#,
        r#""reversible_on_undo": true },
      { "cut_id": "wcut_p1000000", "cut_page": 1000000, "digit_count_before": 6, "digit_count_after": 7, "affected_measure_sp": 327680, "reversible_on_undo": true }
    ]"#,
    );
    assert!(
        LayoutDocument::from_json_verified(&with_1m, &mut fuel).is_ok(),
        "M20: page_count 1000000 with 1000000 cut must be accepted"
    );
}

#[test]
fn repro_m21_exact_decimal_tokens_before_f64() {
    let mut fuel = big_fuel();
    let bad_dl = BOOK_INC_BASE.replace(
        r#""deadline_ms": 16.0"#,
        r#""deadline_ms": 16.00000000000000001"#,
    );
    assert!(
        LayoutDocument::from_json_verified(&bad_dl, &mut fuel).is_err(),
        "M21: deadline 16.00000000000000001 must be rejected"
    );

    let neg_elapsed = FLOW_VERIFY_BASE.replace(r#""elapsed_ms": 18.0"#, r#""elapsed_ms": -1e-400"#);
    assert!(
        LayoutDocument::from_json_verified(&neg_elapsed, &mut fuel).is_err(),
        "M21: elapsed -1e-400 must be rejected"
    );

    let bad_hz = FIT_CJK_FEASIBLE_BASE.replace(
        r#""hz_scale_max_pct": 102.0"#,
        r#""hz_scale_max_pct": 105.00000000000000001"#,
    );
    assert!(
        LayoutDocument::from_json_verified(&bad_hz, &mut fuel).is_err(),
        "M21: hz_scale_max_pct 105.00000000000000001 must be rejected"
    );
}

#[test]
fn repro_d01_undefined_and_duplicate_targets_rejected() {
    let mut fuel = big_fuel();
    let mut b0 = FlowBlock::plain(0, 4);
    b0.cross_refs.push(CrossRefSpec {
        target_id: 7,
        extra_lines_by_digits: [0, 1, 1, 1, 1, 1],
    });
    let b1 = FlowBlock::plain(1, 5);
    let ch = ChapterInput {
        island_id: "isl_d01".to_string(),
        chapter_ref: "Ch".to_string(),
        blocks: vec![b0, b1],
    };
    assert!(IncrementalBook::new(vec![ch], cfg(10), 1, &mut fuel).is_err());

    let mut d0 = FlowBlock::plain(0, 1);
    d0.target_id = Some(2);
    let mut d1 = FlowBlock::plain(1, 2);
    d1.target_id = Some(2);
    let ch_dup = ChapterInput {
        island_id: "isl_dup".to_string(),
        chapter_ref: "Dup".to_string(),
        blocks: vec![d0, d1],
    };
    assert!(IncrementalBook::new(vec![ch_dup], cfg(10), 1, &mut fuel).is_err());
}

#[test]
fn repro_d02_interior_micro_typography_scale_9950() -> TestResult {
    let mut prob = default_fit_problem(&[4, 4], 1);
    prob.blocks[0].base_advance_sp = Sp(101);
    prob.blocks[1].base_advance_sp = Sp(50);
    prob.micro_bounds = ExactMicroTypographyBounds::new(9500, 10000, 0, 0, 10000, 10000)?;
    let mut fuel = big_fuel();
    let res = solve_fit_frontier(&prob, &mut fuel)?;
    let pairs: Vec<(u64, u128)> = res
        .frontier
        .iter()
        .map(|p| (p.page_count, p.total_cost))
        .collect();
    assert_eq!(pairs, vec![(1, 50), (2, 0)]);
    Ok(())
}

#[test]
fn repro_d03_one_sided_micro_typography_intervals_allowed() {
    let mut fuel = big_fuel();
    let one_sided = FIT_CJK_FEASIBLE_BASE
        .replace(
            r#""hz_scale_min_pct": 98.0"#,
            r#""hz_scale_min_pct": 101.0"#,
        )
        .replace(
            r#""hz_scale_max_pct": 102.0"#,
            r#""hz_scale_max_pct": 103.0"#,
        );
    assert!(
        LayoutDocument::from_json_verified(&one_sided, &mut fuel).is_ok(),
        "D03: one-sided Hz [101.0, 103.0] must be accepted"
    );
    let bounds = ExactMicroTypographyBounds::new(10100, 10300, 10, 20, 10500, 11000);
    assert!(
        bounds.is_ok(),
        "D03: ExactMicroTypographyBounds must accept one-sided ranges"
    );
}

#[test]
fn repro_d04_exact_integral_json_tokens() {
    for tok in ["1.0", "1e0", "-0", "9007199254740993.0"] {
        let mut fuel = big_fuel();
        let mutated =
            FLOW_VERIFY_BASE.replace(r#""generation": 1,"#, &format!(r#""generation": {tok},"#));
        assert!(
            LayoutDocument::from_json_verified(&mutated, &mut fuel).is_ok(),
            "D04: exact integral token {tok:?} must match Python/Draft-2020-12"
        );
    }
}

#[test]
fn repro_d05_pending_forbids_fit_cost_certificate() {
    let mut fuel = big_fuel();
    let mutated = FIT_CJK_FEASIBLE_BASE
        .replace(r#""freshness": "exact""#, r#""freshness": "pending""#)
        .replace(
            r#",
  "optimum_certificate_digest_sha256": "7777777777777777777777777777777777777777777777777777777777777777""#,
            "",
        );
    assert!(
        LayoutDocument::from_json_verified(&mutated, &mut fuel).is_err(),
        "D05: pending freshness must reject cost_certificate_digest_sha256"
    );
}

#[test]
fn repro_d06_exact_terminal_page_requires_flush() {
    let mut fuel = big_fuel();
    let mutated = FLOW_VERIFY_BASE.replace(
        r#""boundary_out": {
        "page": 2,
        "waiting_note_lines": 0,
        "note_tail_state": "none",
        "waiting_floats": { "top": 0, "bottom": 0, "page": 0, "margin": 0 }
      }"#,
        r#""boundary_out": {
        "page": 2,
        "waiting_note_lines": 1,
        "note_tail_state": "split_continued",
        "waiting_floats": { "top": 1, "bottom": 0, "page": 0, "margin": 0 }
      }"#,
    );
    assert!(
        LayoutDocument::from_json_verified(&mutated, &mut fuel).is_err(),
        "D06: exact terminal page with carry must be rejected"
    );
}

#[test]
fn repro_d07_single_line_rejects_nel_ls_ps() -> TestResult {
    for ch in ['\u{0085}', '\u{2028}', '\u{2029}'] {
        let mut fuel = big_fuel();
        let mutated = FLOW_VERIFY_BASE.replace("weavon-flow 0.4.0", &format!("a{ch}z"));
        assert!(
            LayoutDocument::from_json_verified(&mutated, &mut fuel).is_err(),
            "D07: SingleLineText must reject U+{:04X}",
            ch as u32
        );
    }

    let mut fuel = big_fuel();
    let one_line =
        LayoutDocument::from_json_verified(FLOW_VERIFY_BASE, &mut fuel)?.to_json(&mut fuel)?;
    let two_lines = format!("{one_line}\n{one_line}\n");
    let parsed_stream = LayoutDocument::from_jsonl_verified(&two_lines, &mut fuel)?;
    assert_eq!(parsed_stream.len(), 2);
    assert!(LayoutDocument::from_jsonl_verified("", &mut fuel).is_err());
    assert!(LayoutDocument::from_jsonl_verified(&format!("{one_line}\n\n"), &mut fuel).is_err());
    assert!(LayoutDocument::from_jsonl_verified(&format!("{one_line}\r"), &mut fuel).is_err());
    Ok(())
}

#[test]
fn repro_differential_dp_over_1000_comparisons() {
    let mut state = 19_u64;
    let mut next_u64 = |bound: u64| -> u64 {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        (state >> 32) % bound
    };

    struct DiffStats {
        total_comparisons: usize,
        mismatches: usize,
        neighbor_mismatches: usize,
        first_mismatch: Option<String>,
    }

    impl DiffStats {
        fn compare(
            &mut self,
            trial: usize,
            label: &str,
            bk: &IncrementalBook,
            chs: &[ChapterInput],
            c: &PageModelConfig,
        ) {
            self.total_comparisons += 1;
            let got = (
                bk.committed_solution().total_cost,
                bk.committed_solution().break_ends.clone(),
            );
            let expected = independent_dp::solve_book_exact(chs, c);
            self.neighbor_mismatches +=
                independent_dp::check_neighbor_boundaries(bk.committed_solution());
            if expected.as_ref() != Some(&got) {
                self.mismatches += 1;
                if self.first_mismatch.is_none() {
                    self.first_mismatch = Some(format!(
                        "trial={trial} {label}: got={got:?} expected={expected:?}"
                    ));
                }
            }
        }
    }

    let mut stats = DiffStats {
        total_comparisons: 0,
        mismatches: 0,
        neighbor_mismatches: 0,
        first_mismatch: None,
    };

    for trial in 0..120_usize {
        let config = PageModelConfig {
            recto_capacity_lines: 9,
            verso_capacity_lines: 8,
            line_height_sp: Sp(1),
            page_number_extra_slots_by_digits: [0, 1, 1, 2, 2, 2],
            max_note_lines_per_page: 4,
            float_lines_per_item: 2,
            verso_slack_balance_weight: if (trial & 1) == 0 { 0 } else { 9 },
            ..PageModelConfig::default()
        };

        let mut chapters = Vec::with_capacity(3);
        let mut bid = 0_u64;
        for c in 0..3_usize {
            let mut blocks = Vec::with_capacity(4);
            for b in 0..4_usize {
                let h = 1 + next_u64(5) as u32;
                let mut blk = FlowBlock::plain(bid, h);
                bid += 1;
                if next_u64(3) == 0 {
                    blk.note_lines = 1 + next_u64(9) as u32;
                }
                if next_u64(4) == 0 {
                    blk.floats.top = 1;
                }
                if next_u64(4) == 0 {
                    blk.floats.margin = 1;
                }
                if next_u64(5) == 0 {
                    blk.floats.page = 1;
                }
                blk.break_after_penalty = next_u64(5);
                if c == 0 && b == 0 {
                    blk.cross_refs.push(CrossRefSpec {
                        target_id: 7,
                        extra_lines_by_digits: [0, 1, 1, 1, 1, 1],
                    });
                }
                if c == 2 && b == 2 {
                    blk.target_id = Some(7);
                }
                blocks.push(blk);
            }
            chapters.push(ChapterInput {
                island_id: format!("isl_t{trial}_c{c}"),
                chapter_ref: format!("Ch {c}"),
                blocks,
            });
        }

        let mut fuel = big_fuel();
        let mut book = match IncrementalBook::new(chapters.clone(), config, 1, &mut fuel) {
            Ok(b) => b,
            Err(_) => {
                stats.total_comparisons += 1;
                if independent_dp::solve_book_exact(&chapters, &config).is_some() {
                    stats.mismatches += 1;
                    if stats.first_mismatch.is_none() {
                        stats.first_mismatch = Some(format!(
                            "trial={trial} init feasibility mismatch: book=Err ref=Some"
                        ));
                    }
                }
                continue;
            }
        };

        let mut cur_chapters = chapters;
        let mut cur_cfg = config;

        stats.compare(trial, "init", &book, &cur_chapters, &cur_cfg);

        let saved_edit_ch = next_u64(3) as usize;
        let saved_edit_blk = next_u64(4) as usize;
        let mut saved_blk = cur_chapters[saved_edit_ch].blocks[saved_edit_blk].clone();
        saved_blk.base_lines = 1 + next_u64(5) as u32;

        let mut hist_chapters = Vec::new();
        let mut hist_cfgs = Vec::new();

        for step in 0..11_usize {
            match step {
                0..=2 => {
                    let ch_i = next_u64(3) as usize;
                    let b_i = next_u64(4) as usize;
                    let mut nb = cur_chapters[ch_i].blocks[b_i].clone();
                    nb.base_lines = 1 + next_u64(5) as u32;
                    if next_u64(3) == 0 {
                        nb.note_lines = next_u64(6) as u32;
                    }
                    let res = book.apply_local_edit(ch_i, b_i, nb.clone(), None, &mut fuel);
                    let mut next_chs = cur_chapters.clone();
                    next_chs[ch_i].blocks[b_i] = nb;
                    let ref_sol = independent_dp::solve_book_exact(&next_chs, &cur_cfg);
                    match (res, ref_sol) {
                        (Ok(_), Some(_)) => {
                            hist_chapters.push(cur_chapters);
                            hist_cfgs.push(cur_cfg);
                            cur_chapters = next_chs;
                            stats.compare(
                                trial,
                                &format!("edit_{step}"),
                                &book,
                                &cur_chapters,
                                &cur_cfg,
                            );
                        }
                        (Err(_), None) => {
                            stats.compare(
                                trial,
                                &format!("edit_err_{step}"),
                                &book,
                                &cur_chapters,
                                &cur_cfg,
                            );
                        }
                        (r, e) => {
                            stats.total_comparisons += 1;
                            stats.mismatches += 1;
                            if stats.first_mismatch.is_none() {
                                stats.first_mismatch = Some(format!(
                                    "trial={trial} edit_{step} feasibility mismatch: res_ok={} ref_some={}",
                                    r.is_ok(),
                                    e.is_some()
                                ));
                            }
                            break;
                        }
                    }
                }
                3 => {
                    let mut nc = cur_cfg;
                    nc.recto_capacity_lines = 8;
                    let res = book.apply_global_style_change(nc, None, &mut fuel);
                    let ref_sol = independent_dp::solve_book_exact(&cur_chapters, &nc);
                    match (res, ref_sol) {
                        (Ok(_), Some(_)) => {
                            hist_chapters.push(cur_chapters.clone());
                            hist_cfgs.push(cur_cfg);
                            cur_cfg = nc;
                            stats.compare(trial, "style", &book, &cur_chapters, &cur_cfg);
                        }
                        (Err(_), None) => {
                            stats.compare(trial, "style_err", &book, &cur_chapters, &cur_cfg);
                        }
                        (r, e) => {
                            stats.total_comparisons += 1;
                            stats.mismatches += 1;
                            if stats.first_mismatch.is_none() {
                                stats.first_mismatch = Some(format!(
                                    "trial={trial} style feasibility mismatch: res_ok={} ref_some={}",
                                    r.is_ok(),
                                    e.is_some()
                                ));
                            }
                            break;
                        }
                    }
                }
                4 | 5 => {
                    let from = next_u64(3) as usize;
                    let to = next_u64(3) as usize;
                    let res = book.move_chapter(from, to, None, &mut fuel);
                    let mut next_chs = cur_chapters.clone();
                    if from != to {
                        let it = next_chs.remove(from);
                        next_chs.insert(to, it);
                    }
                    let ref_sol = independent_dp::solve_book_exact(&next_chs, &cur_cfg);
                    match (res, ref_sol) {
                        (Ok(_), Some(_)) => {
                            if from != to {
                                hist_chapters.push(cur_chapters);
                                hist_cfgs.push(cur_cfg);
                            }
                            cur_chapters = next_chs;
                            stats.compare(
                                trial,
                                &format!("move_{step}"),
                                &book,
                                &cur_chapters,
                                &cur_cfg,
                            );
                        }
                        (Err(_), None) => {
                            stats.compare(
                                trial,
                                &format!("move_err_{step}"),
                                &book,
                                &cur_chapters,
                                &cur_cfg,
                            );
                        }
                        (r, e) => {
                            stats.total_comparisons += 1;
                            stats.mismatches += 1;
                            if stats.first_mismatch.is_none() {
                                stats.first_mismatch = Some(format!(
                                    "trial={trial} move_{step} feasibility mismatch: res_ok={} ref_some={}",
                                    r.is_ok(),
                                    e.is_some()
                                ));
                            }
                            break;
                        }
                    }
                }
                6 | 7 => {
                    if let (Some(prev_chs), Some(prev_cfg)) = (hist_chapters.pop(), hist_cfgs.pop())
                    {
                        let res = book.undo(None, &mut fuel);
                        if res.is_ok() {
                            cur_chapters = prev_chs;
                            cur_cfg = prev_cfg;
                            stats.compare(
                                trial,
                                &format!("undo_{step}"),
                                &book,
                                &cur_chapters,
                                &cur_cfg,
                            );
                        } else {
                            stats.mismatches += 1;
                            break;
                        }
                    }
                }
                8 => {
                    let res = book.apply_local_edit(
                        saved_edit_ch,
                        saved_edit_blk,
                        saved_blk.clone(),
                        None,
                        &mut fuel,
                    );
                    let mut next_chs = cur_chapters.clone();
                    next_chs[saved_edit_ch].blocks[saved_edit_blk] = saved_blk.clone();
                    let ref_sol = independent_dp::solve_book_exact(&next_chs, &cur_cfg);
                    match (res, ref_sol) {
                        (Ok(_), Some(_)) => {
                            hist_chapters.push(cur_chapters);
                            hist_cfgs.push(cur_cfg);
                            cur_chapters = next_chs;
                            stats.compare(trial, "reapply", &book, &cur_chapters, &cur_cfg);
                        }
                        (Err(_), None) => {
                            stats.total_comparisons += 1;
                        }
                        (r, e) => {
                            stats.total_comparisons += 1;
                            stats.mismatches += 1;
                            if stats.first_mismatch.is_none() {
                                stats.first_mismatch = Some(format!(
                                    "trial={trial} reapply feasibility mismatch: res_ok={} ref_some={}",
                                    r.is_ok(),
                                    e.is_some()
                                ));
                            }
                            break;
                        }
                    }
                }
                9 => {
                    let ch_i = next_u64(3) as usize;
                    let b_i = next_u64(4) as usize;
                    let mut nb = cur_chapters[ch_i].blocks[b_i].clone();
                    nb.base_lines = 1 + next_u64(5) as u32;
                    let mut next_chs = cur_chapters.clone();
                    next_chs[ch_i].blocks[b_i] = nb.clone();
                    let ref_sol = independent_dp::solve_book_exact(&next_chs, &cur_cfg);
                    let res = book.apply_local_edit(ch_i, b_i, nb, Some(2), &mut fuel);
                    match res {
                        Ok(rep) => {
                            let is_pending = rep.freshness != Freshness::Exact;
                            let mut finish_res = Ok(rep);
                            if is_pending {
                                let dst = next_u64(3) as usize;
                                finish_res = book.jump_viewport(dst, Some(2), &mut fuel);
                                while let Ok(ref r) = finish_res {
                                    if r.freshness == Freshness::Exact {
                                        break;
                                    }
                                    finish_res = book.continue_recompute(Some(4), &mut fuel);
                                }
                            }
                            match (finish_res, ref_sol) {
                                (Ok(_), Some(_)) => {
                                    hist_chapters.push(cur_chapters);
                                    hist_cfgs.push(cur_cfg);
                                    cur_chapters = next_chs;
                                    stats.compare(
                                        trial,
                                        "budget_resume",
                                        &book,
                                        &cur_chapters,
                                        &cur_cfg,
                                    );
                                }
                                (Err(_), None) => {
                                    if book.freshness() != Freshness::Pending {
                                        stats.mismatches += 1;
                                        if stats.first_mismatch.is_none() {
                                            stats.first_mismatch = Some(format!(
                                                "trial={trial} budget_resume_err left freshness={:?}",
                                                book.freshness()
                                            ));
                                        }
                                        break;
                                    }
                                    let _ = book.undo(None, &mut fuel);
                                    stats.compare(
                                        trial,
                                        "budget_resume_err",
                                        &book,
                                        &cur_chapters,
                                        &cur_cfg,
                                    );
                                }
                                (r, e) => {
                                    stats.total_comparisons += 1;
                                    stats.mismatches += 1;
                                    if stats.first_mismatch.is_none() {
                                        stats.first_mismatch = Some(format!(
                                            "trial={trial} budget_resume feasibility mismatch: res_ok={} ref_some={}",
                                            r.is_ok(),
                                            e.is_some()
                                        ));
                                    }
                                    break;
                                }
                            }
                        }
                        Err(_) => {
                            if ref_sol.is_some() {
                                stats.total_comparisons += 1;
                                stats.mismatches += 1;
                                if stats.first_mismatch.is_none() {
                                    stats.first_mismatch = Some(format!(
                                        "trial={trial} budget_edit feasibility mismatch: res_ok=false ref_some=true"
                                    ));
                                }
                                break;
                            }
                            stats.compare(trial, "budget_edit_err", &book, &cur_chapters, &cur_cfg);
                        }
                    }
                }
                _ => {
                    let dst = next_u64(3) as usize;
                    let _ = book.jump_viewport(dst, None, &mut fuel);
                    stats.compare(
                        trial,
                        &format!("jump_{step}"),
                        &book,
                        &cur_chapters,
                        &cur_cfg,
                    );
                }
            }
        }
    }

    eprintln!(
        "differential_dp_summary: comparisons={} mismatches={} neighbor_mismatches={}",
        stats.total_comparisons, stats.mismatches, stats.neighbor_mismatches
    );
    assert!(
        stats.total_comparisons >= 1_000,
        "expected >= 1,000 differential DP comparisons, got {}",
        stats.total_comparisons
    );
    assert_eq!(
        stats.mismatches, 0,
        "differential DP mismatches={}/{}, neighbor_mismatches={}, first={:?}",
        stats.mismatches, stats.total_comparisons, stats.neighbor_mismatches, stats.first_mismatch
    );
    assert_eq!(
        stats.neighbor_mismatches, 0,
        "neighbor boundary mismatches={}/{}",
        stats.neighbor_mismatches, stats.total_comparisons
    );
}

#[test]
fn repro_m22_stock_ch23_infeasible_assignment_pruned() -> TestResult {
    use weavon_flow::{CrossRefSpec, FloatQueueCounts};

    let config = PageModelConfig {
        recto_capacity_lines: 42,
        verso_capacity_lines: 42,
        base_page_cost: 80,
        recto_page_cost: 0,
        verso_page_cost: 14,
        slack_quadratic_weight: 2,
        recto_slack_linear_weight: 1,
        verso_slack_linear_weight: 3,
        max_note_lines_per_page: 18,
        split_note_penalty: 20,
        deferred_note_penalty: 50,
        single_line_note_penalty: 35,
        float_lines_per_item: 6,
        max_floats_per_page: 2,
        max_margin_floats_per_page: 2,
        float_defer_penalty: 25,
        allow_float_only_pages: true,
        verso_slack_balance_weight: 0,
        charge_last_page_slack: true,
        require_final_flush: true,
        ..PageModelConfig::default()
    };

    let mut seed = 0xB00C_1000_u64;
    let mut next = || -> u64 {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        seed >> 16
    };
    let mut chapters = Vec::with_capacity(32);
    for ch in 0..32_usize {
        let mut blocks = Vec::with_capacity(172);
        for b in 0..172_usize {
            let base_lines = 5 + (next() as u32 % 5);
            let mut blk = FlowBlock::plain((ch * 1000 + b) as u64, base_lines);
            if b % 55 == 20 {
                blk.note_lines = 8 + (next() as u32 % 14);
            }
            if b % 60 == 35 {
                blk.floats = FloatQueueCounts {
                    top: 1,
                    bottom: 0,
                    page: 0,
                    margin: 1,
                };
            }
            if ch == 0 && b == 48 {
                blk.target_id = Some(1);
            } else if ch == 3 && b == 30 {
                blk.target_id = Some(2);
            } else if ch == 31 && b == 120 {
                blk.target_id = Some(3);
            }
            if ch == 0 && b == 5 {
                blk.cross_refs.push(CrossRefSpec {
                    target_id: 1,
                    extra_lines_by_digits: [0, 1, 2, 2, 2, 2],
                });
            }
            if ch == 2 && b == 12 {
                blk.cross_refs.push(CrossRefSpec {
                    target_id: 2,
                    extra_lines_by_digits: [0, 0, 1, 2, 2, 2],
                });
            }
            if ch == 30 && b == 18 {
                blk.cross_refs.push(CrossRefSpec {
                    target_id: 3,
                    extra_lines_by_digits: [0, 0, 0, 1, 2, 2],
                });
            }
            blocks.push(blk);
        }
        chapters.push(ChapterInput {
            island_id: format!("isl_ch{:02}", ch + 1),
            chapter_ref: format!("Chapter {}", ch + 1),
            blocks,
        });
    }

    let mut fuel = Fuel::new(256 << 20, 500_000_000, 4_096);
    let mut book = IncrementalBook::new(chapters, config, 1, &mut fuel)?;
    assert_eq!(book.committed_solution().pages.len(), 1012);

    let mut edited = book
        .chapter_blocks(23)
        .and_then(|s| s.get(10))
        .cloned()
        .ok_or("missing chapter 23 block 10")?;
    edited.base_lines = edited.base_lines.saturating_add(2);
    let rep = book.apply_local_edit(23, 10, edited, None, &mut fuel)?;
    assert_eq!(rep.freshness, Freshness::Exact);
    assert!(
        rep.steps_executed <= 1_000,
        "M22: Stock ch=23 local edit executed {} steps (expected <= 1000, infeasible 3-digit assignment must be pruned)",
        rep.steps_executed
    );
    assert!(
        rep.chapter_recomputes <= 32,
        "M22: Stock ch=23 local edit triggered {} chapter recomputes (expected <= 32)",
        rep.chapter_recomputes
    );
    let cold = book.solve_cold_reference(&mut fuel)?;
    assert_eq!(book.committed_solution().total_cost, cold.total_cost);
    assert_eq!(book.committed_solution().break_ends, cold.break_ends);
    assert_eq!(book.committed_solution().target_digits, cold.target_digits);
    Ok(())
}
