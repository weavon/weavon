use std::time::Instant;

use weavon_base::fuel::Fuel;
use weavon_flow::{
    ChapterInput, CrossRefSpec, FloatQueueCounts, FlowBlock, Freshness, IncrementalBook,
    PageModelConfig,
};

const FUEL_BYTES: usize = 512 * 1024 * 1024;
const FUEL_STEPS: usize = 2_000_000_000;

fn bench_fuel() -> Fuel {
    Fuel::new(FUEL_BYTES, FUEL_STEPS, 8_192)
}

fn lcg(seed: &mut u64) -> u64 {
    *seed = seed
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    *seed >> 16
}

fn build_stock_1000p_book() -> (Vec<ChapterInput>, PageModelConfig) {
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
    let mut chapters = Vec::with_capacity(32);

    for ch in 0..32_usize {
        let n_blocks = 172_usize;
        let mut blocks = Vec::with_capacity(n_blocks);
        for b in 0..n_blocks {
            let base_lines = 5 + (lcg(&mut seed) as u32 % 5);
            let mut blk = FlowBlock::plain((ch * 1000 + b) as u64, base_lines);

            if b % 55 == 20 {
                blk.note_lines = 8 + (lcg(&mut seed) as u32 % 14);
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

    (chapters, config)
}

fn build_dense_1015p_book() -> (Vec<ChapterInput>, PageModelConfig) {
    let (stock_ch, config) = build_stock_1000p_book();
    let mut chapters = Vec::with_capacity(57);
    let mut chunk_idx = 0_usize;

    for ch in stock_ch {
        for chunk in ch.blocks.chunks(86) {
            if chunk_idx >= 57 {
                break;
            }
            let mut blocks: Vec<FlowBlock> = chunk.to_vec();
            for (i, blk) in blocks.iter_mut().enumerate() {
                blk.target_id = None;
                blk.cross_refs.clear();
                if i % 18 == 5 {
                    blk.note_lines = 12;
                }
                if i % 17 == 12 {
                    blk.floats.top = 1;
                    blk.floats.margin = 1;
                }
            }
            if chunk_idx == 0 {
                blocks[35].target_id = Some(1);
                blocks[4].cross_refs.push(CrossRefSpec {
                    target_id: 1,
                    extra_lines_by_digits: [0, 1, 2, 3, 3, 3],
                });
            } else if chunk_idx == 5 {
                blocks[35].target_id = Some(2);
                blocks[4].cross_refs.push(CrossRefSpec {
                    target_id: 2,
                    extra_lines_by_digits: [0, 1, 2, 3, 3, 3],
                });
            } else if chunk_idx == 56 {
                blocks[35].target_id = Some(3);
                blocks[4].cross_refs.push(CrossRefSpec {
                    target_id: 3,
                    extra_lines_by_digits: [0, 1, 2, 3, 3, 3],
                });
            }
            chapters.push(ChapterInput {
                island_id: format!("isl_d{:02}", chunk_idx + 1),
                chapter_ref: format!("Dense Chapter {}", chunk_idx + 1),
                blocks,
            });
            chunk_idx += 1;
        }
    }

    (chapters, config)
}

fn build_digit_sensitive_1000p_book() -> (Vec<ChapterInput>, PageModelConfig) {
    let config = PageModelConfig {
        recto_capacity_lines: 42,
        verso_capacity_lines: 42,
        page_number_extra_slots_by_digits: [0, 1, 2, 3, 3, 3],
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

    let mut chapters = Vec::with_capacity(50);
    for ch in 0..50_usize {
        let mut blocks = Vec::with_capacity(20);
        for i in 0..20_usize {
            let mut blk = FlowBlock::plain((ch * 100 + i) as u64, 26);
            blk.floats.margin = 1;
            if i % 3 == 1 {
                blk.floats.top = 1;
            }
            if i == 5 || i == 13 {
                blk.note_lines = 3;
            }
            if ch == 0 && i == 9 {
                blk.target_id = Some(1);
            } else if ch == 4 && i == 19 {
                blk.target_id = Some(2);
            } else if ch == 49 && i == 19 {
                blk.target_id = Some(3);
            }
            if ch == 0 && i == 1 {
                blk.cross_refs.push(CrossRefSpec {
                    target_id: 1,
                    extra_lines_by_digits: [0, 1, 2, 3, 3, 3],
                });
            } else if ch == 4 && i == 1 {
                blk.cross_refs.push(CrossRefSpec {
                    target_id: 2,
                    extra_lines_by_digits: [0, 1, 2, 3, 3, 3],
                });
            } else if ch == 49 && i == 1 {
                blk.cross_refs.push(CrossRefSpec {
                    target_id: 3,
                    extra_lines_by_digits: [0, 1, 2, 3, 3, 3],
                });
            }
            blocks.push(blk);
        }
        chapters.push(ChapterInput {
            island_id: format!("isl_w{:02}", ch + 1),
            chapter_ref: format!("Width Chapter {}", ch + 1),
            blocks,
        });
    }

    (chapters, config)
}

fn summarize_ms(label: &str, samples: &[f64], deadline_ms: f64, strict_lt: bool) -> usize {
    let mut sorted = samples.to_vec();
    sorted.sort_by(f64::total_cmp);
    let n = sorted.len();
    let min = sorted[0];
    let max = sorted[n - 1];
    let median = if n % 2 == 1 {
        sorted[n / 2]
    } else {
        (sorted[n / 2 - 1] + sorted[n / 2]) / 2.0
    };
    let p95_idx = ((n * 95).div_ceil(100)).saturating_sub(1).min(n - 1);
    let p95 = sorted[p95_idx];
    let misses = sorted
        .iter()
        .filter(|&&v| {
            if strict_lt {
                v >= deadline_ms
            } else {
                v > deadline_ms
            }
        })
        .count();
    let op = if strict_lt { "< " } else { "<=" };
    println!(
        "{label:20} n={n:2} median={median:7.3} ms  p95={p95:7.3} ms  range=[{min:7.3}, {max:7.3}] ms  bar{op}{deadline_ms:5.1} ms  misses={misses}"
    );
    misses
}

fn check_cold_parity(name: &str, label: &str, book: &IncrementalBook) {
    let mut cf = bench_fuel();
    let cold = match book.solve_cold_reference(&mut cf) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("{name} {label} cold check failed: {e}");
            std::process::exit(1);
        }
    };
    assert_eq!(
        book.committed_solution().total_cost,
        cold.total_cost,
        "{name} {label} total_cost mismatch"
    );
    assert_eq!(
        book.committed_solution().break_ends,
        cold.break_ends,
        "{name} {label} break_ends mismatch"
    );
}

fn run_workload(
    name: &str,
    chapters: Vec<ChapterInput>,
    base_config: PageModelConfig,
    rounds: usize,
) {
    println!("=== Workload: {name} ===");
    let mut init_fuel = bench_fuel();
    let t_cold0 = Instant::now();
    let base_book = match IncrementalBook::new(chapters, base_config, 2, &mut init_fuel) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("{name} init error: {e}");
            std::process::exit(1);
        }
    };
    let init_ms = t_cold0.elapsed().as_secs_f64() * 1_000.0;
    let init_bytes = FUEL_BYTES.saturating_sub(init_fuel.bytes_left());
    let init_steps = FUEL_STEPS.saturating_sub(init_fuel.steps_left());

    let t_ref0 = Instant::now();
    check_cold_parity(name, "init", &base_book);
    let cold_ref_ms = t_ref0.elapsed().as_secs_f64() * 1_000.0;

    let ch_count = base_book.chapter_count();
    println!(
        "Initialized: chapters={ch_count} pages={} width_cuts={} init={init_ms:.2} ms cold_ref={cold_ref_ms:.2} ms init_steps={init_steps} init_bytes={init_bytes} parity=EXACT",
        base_book.committed_solution().pages.len(),
        base_book.width_cuts().len(),
    );

    let mut exact_hit_jumps = Vec::with_capacity(rounds);
    let mut pending_local_jumps = Vec::with_capacity(rounds);
    let mut jump_plus_edits = Vec::with_capacity(rounds);
    let mut local_edits = Vec::with_capacity(rounds);
    let mut global_styles = Vec::with_capacity(rounds);
    let mut pending_style_jumps = Vec::with_capacity(rounds);
    let mut chapter_moves = Vec::with_capacity(rounds);
    let mut undos = Vec::with_capacity(rounds);

    let mut parity_checks = 1_usize;
    let mut total_steps = 0_usize;
    let mut total_bytes = 0_usize;

    for r in 0..rounds {
        let dst = (7 * r + 3) % ch_count;
        let edit_blk_idx = 10.min(base_book.chapter_blocks(dst).map_or(0, |s| s.len() - 1));

        {
            let mut b = base_book.clone();
            let mut f = bench_fuel();
            let t0 = Instant::now();
            let rep = match b.jump_viewport(dst, None, &mut f) {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("{name} exact_hit_jump failed: {e}");
                    std::process::exit(1);
                }
            };
            exact_hit_jumps.push(t0.elapsed().as_secs_f64() * 1_000.0);
            assert_eq!(rep.freshness, Freshness::Exact);
            assert_eq!(rep.steps_executed, 0);
        }

        {
            let mut b = base_book.clone();
            let mut f = bench_fuel();
            let mut edited = match b
                .chapter_blocks(dst)
                .and_then(|s| s.get(edit_blk_idx))
                .cloned()
            {
                Some(blk) => blk,
                None => std::process::exit(2),
            };
            edited.base_lines = edited.base_lines.saturating_add(2);
            let t0 = Instant::now();
            let rep = match b.apply_local_edit(dst, edit_blk_idx, edited, None, &mut f) {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("{name} local_edit failed: {e}");
                    std::process::exit(1);
                }
            };
            local_edits.push(t0.elapsed().as_secs_f64() * 1_000.0);
            assert_eq!(rep.freshness, Freshness::Exact);
            total_steps += FUEL_STEPS.saturating_sub(f.steps_left());
            total_bytes += FUEL_BYTES.saturating_sub(f.bytes_left());
            check_cold_parity(name, "local_edit", &b);
            parity_checks += 1;
        }

        {
            let mut b = base_book.clone();
            let mut f = bench_fuel();
            let mut edited = match b
                .chapter_blocks(dst)
                .and_then(|s| s.get(edit_blk_idx))
                .cloned()
            {
                Some(blk) => blk,
                None => std::process::exit(2),
            };
            edited.base_lines = edited.base_lines.saturating_add(2);
            let prep = match b.apply_local_edit(dst, edit_blk_idx, edited, Some(0), &mut f) {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("{name} pending_local setup failed: {e}");
                    std::process::exit(1);
                }
            };
            assert_eq!(prep.freshness, Freshness::Pending);
            let t0 = Instant::now();
            let rep = match b.jump_viewport(dst, None, &mut f) {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("{name} pending_local_jump failed: {e}");
                    std::process::exit(1);
                }
            };
            pending_local_jumps.push(t0.elapsed().as_secs_f64() * 1_000.0);
            assert_eq!(rep.freshness, Freshness::Exact);
            check_cold_parity(name, "pending_local_jump", &b);
            parity_checks += 1;
        }

        {
            let mut b = base_book.clone();
            let mut f = bench_fuel();
            let mut edited = match b
                .chapter_blocks(dst)
                .and_then(|s| s.get(edit_blk_idx))
                .cloned()
            {
                Some(blk) => blk,
                None => std::process::exit(2),
            };
            edited.base_lines = edited.base_lines.saturating_add(2);
            let t0 = Instant::now();
            let j = match b.jump_viewport(dst, None, &mut f) {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("{name} jump_plus_edit jump failed: {e}");
                    std::process::exit(1);
                }
            };
            assert_eq!(j.freshness, Freshness::Exact);
            let rep = match b.apply_local_edit(dst, edit_blk_idx, edited, None, &mut f) {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("{name} jump_plus_edit edit failed: {e}");
                    std::process::exit(1);
                }
            };
            jump_plus_edits.push(t0.elapsed().as_secs_f64() * 1_000.0);
            assert_eq!(rep.freshness, Freshness::Exact);
            check_cold_parity(name, "jump_plus_edit", &b);
            parity_checks += 1;
        }

        {
            let mut b = base_book.clone();
            let mut f = bench_fuel();
            let mut cfg = base_config;
            cfg.recto_capacity_lines = 40;
            cfg.verso_capacity_lines = 40;
            let t0 = Instant::now();
            let rep = match b.apply_global_style_change(cfg, None, &mut f) {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("{name} global_style failed: {e}");
                    std::process::exit(1);
                }
            };
            global_styles.push(t0.elapsed().as_secs_f64() * 1_000.0);
            assert_eq!(rep.freshness, Freshness::Exact);
            check_cold_parity(name, "global_style", &b);
            parity_checks += 1;
        }

        {
            let mut b = base_book.clone();
            let mut f = bench_fuel();
            let mut cfg = base_config;
            cfg.recto_capacity_lines = 40;
            cfg.verso_capacity_lines = 40;
            let prep = match b.apply_global_style_change(cfg, Some(0), &mut f) {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("{name} pending_style setup failed: {e}");
                    std::process::exit(1);
                }
            };
            assert_eq!(prep.freshness, Freshness::Pending);
            let t0 = Instant::now();
            let rep = match b.jump_viewport(dst, None, &mut f) {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("{name} pending_style_jump failed: {e}");
                    std::process::exit(1);
                }
            };
            pending_style_jumps.push(t0.elapsed().as_secs_f64() * 1_000.0);
            assert_eq!(rep.freshness, Freshness::Exact);
            check_cold_parity(name, "pending_style_jump", &b);
            parity_checks += 1;
        }

        {
            let mut b = base_book.clone();
            let mut f = bench_fuel();
            let t0 = Instant::now();
            let rep = match b.move_chapter(5, 12, None, &mut f) {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("{name} chapter_move failed: {e}");
                    std::process::exit(1);
                }
            };
            chapter_moves.push(t0.elapsed().as_secs_f64() * 1_000.0);
            assert_eq!(rep.freshness, Freshness::Exact);
            check_cold_parity(name, "chapter_move", &b);
            parity_checks += 1;

            let tu = Instant::now();
            let urep = match b.undo(None, &mut f) {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("{name} undo failed: {e}");
                    std::process::exit(1);
                }
            };
            undos.push(tu.elapsed().as_secs_f64() * 1_000.0);
            assert_eq!(urep.freshness, Freshness::Exact);
            check_cold_parity(name, "undo", &b);
            parity_checks += 1;
        }
    }

    let _ = summarize_ms("exact_hit_jump", &exact_hit_jumps, 16.0, true);
    let _ = summarize_ms("local_edit", &local_edits, 16.0, true);
    let _ = summarize_ms("pending_local_jump", &pending_local_jumps, 16.0, true);
    let _ = summarize_ms("jump_plus_edit", &jump_plus_edits, 16.0, true);
    let _ = summarize_ms("global_style", &global_styles, 250.0, false);
    let _ = summarize_ms("pending_style_jump", &pending_style_jumps, 250.0, false);
    let _ = summarize_ms("chapter_move", &chapter_moves, 250.0, false);
    let _ = summarize_ms("undo", &undos, 250.0, false);
    println!(
        "Counters: parity_checks={parity_checks} (0 mismatches) local_fuel_steps={total_steps} local_fuel_bytes={total_bytes}"
    );
}

fn main() {
    let rounds = std::env::args()
        .nth(1)
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(5);
    let (stock_ch, stock_cfg) = build_stock_1000p_book();
    run_workload("stock_1015p", stock_ch, stock_cfg, rounds);
    let (dense_ch, dense_cfg) = build_dense_1015p_book();
    run_workload("dense_1015p", dense_ch, dense_cfg, rounds);
    let (width_ch, width_cfg) = build_digit_sensitive_1000p_book();
    run_workload("digit_sensitive_1015p", width_ch, width_cfg, rounds);
}
