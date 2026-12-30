use std::env;
use std::fs;
use std::path::PathBuf;

use weavon_base::fuel::Fuel;
use weavon_base::hash::{Digest32, Sha256};
use weavon_flow::{
    AnchorWrapMode, AnchoredDrawing, BoundaryState, BoxItem, CertificatePinRole, ChapterInput,
    ChooserKind, EditClass, ExactMicroTypographyBounds, FitBlock, FitProblem, FitResolution,
    FitWordingCandidate, FlowBlock, Freshness, GlueItem, GroundedCertificate, IncrementalBook,
    KinsokuMode, LayoutDocument, LayoutProfile, OptimumCandidate, OptimumCertificateInput,
    PageModelConfig, PenaltyItem, ReplayChooser, ReplayParagraph, ReplayPolicy, SP_PER_PT,
    SourceAuthority, Sp, StreamItem, TextDirection, TimingTelemetry, TooFullCertificateInput,
    WireBookIncrementalState, WireChapterIsland, WireFitOutcome, WireMicroTypographyBounds,
    WireMultilingualFitContract, WirePageFrame, WireRational, WireStateRow, WireWidthCut,
    WireWordReplayConfig, WireWordingCandidate, WordCompatVersion, build_optimum_certificate,
    build_toofull_certificate, canonical_page_frames_bytes, solve_fit_frontier,
};

fn fuel() -> Fuel {
    Fuel::new(64 * 1024 * 1024, 200_000_000, 4_096)
}

fn digest_of(tag: &[u8]) -> Digest32 {
    Sha256::digest(tag)
}

struct FixtureOptSpec<'a> {
    cert_id: &'a str,
    policy_id: &'a str,
    revision_id: &'a str,
    generation: u64,
    source_bytes: &'a [u8],
    frame_bytes: &'a [u8],
    page_count: u64,
    chosen_cost: u128,
    chosen_breaks: &'a [u64],
}

fn optimum_cert_for_fixture(spec: &FixtureOptSpec<'_>, f: &mut Fuel) -> GroundedCertificate {
    let alt_cost = spec.chosen_cost.saturating_add(15);
    let outside_cost = spec.chosen_cost.saturating_add(10);
    let mut alt_breaks = spec.chosen_breaks.to_vec();
    if let Some(last) = alt_breaks.last_mut() {
        *last = last.saturating_add(1);
    }
    let chosen = OptimumCandidate {
        state_in: "st_entry_p1".to_string(),
        state_out: "st_exit_flushed".to_string(),
        prefix_cost: WireRational::from_int(0),
        span_cost: WireRational::from_int(spec.chosen_cost as i128),
        suffix_cost: WireRational::from_int(0),
        total_cost: WireRational::from_int(spec.chosen_cost as i128),
        breaks: spec.chosen_breaks.to_vec(),
    };
    let alt = OptimumCandidate {
        state_in: "st_entry_p1".to_string(),
        state_out: "st_exit_alt".to_string(),
        prefix_cost: WireRational::from_int(0),
        span_cost: WireRational::from_int(alt_cost as i128),
        suffix_cost: WireRational::from_int(0),
        total_cost: WireRational::from_int(alt_cost as i128),
        breaks: alt_breaks,
    };
    match build_optimum_certificate(
        &OptimumCertificateInput {
            cert_id: spec.cert_id,
            policy_id: spec.policy_id,
            policy_version: "1.0.0",
            revision_id: spec.revision_id,
            generation: spec.generation,
            source_bytes: spec.source_bytes,
            frame_bytes: spec.frame_bytes,
            page_count: spec.page_count,
            prefix_cut: 0,
            suffix_cut: spec.chosen_breaks.len() as u64,
            chosen: chosen.clone(),
            candidates: vec![chosen, alt],
            least_outside_window: Some(WireRational::from_int(outside_cost as i128)),
        },
        f,
    ) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("failed building optimum certificate {}: {e}", spec.cert_id);
            std::process::exit(1);
        }
    }
}

fn write_grounded_artifacts(dir: &std::path::Path, rev: &str, cert: &GroundedCertificate) {
    let files: [(&str, &[u8]); 5] = [
        ("source_document", &cert.source_bytes),
        ("layout_frame", &cert.frame_bytes),
        ("policy", &cert.policy_bytes),
        ("population", &cert.population_bytes),
        ("cost_table", &cert.table_bytes),
    ];
    for (suffix, bytes) in files {
        let p = dir.join(format!("{rev}.{suffix}.bin"));
        if let Err(e) = fs::write(&p, bytes) {
            eprintln!("failed writing artifact {}: {e}", p.display());
            std::process::exit(1);
        }
    }
}

fn main() {
    let mut args = env::args().skip(1);
    let mut out_dir = PathBuf::from(".");
    let mut artifacts_dir: Option<PathBuf> = None;
    let mut positional_set = false;
    while let Some(arg) = args.next() {
        if arg == "--artifacts-dir" {
            let Some(p) = args.next() else {
                eprintln!("--artifacts-dir requires a path argument");
                std::process::exit(1);
            };
            artifacts_dir = Some(PathBuf::from(p));
        } else if !positional_set {
            out_dir = PathBuf::from(arg);
            positional_set = true;
        }
    }
    if let Err(e) = fs::create_dir_all(&out_dir) {
        eprintln!("failed to create output directory: {e}");
        std::process::exit(1);
    }
    if let Some(ref adir) = artifacts_dir
        && let Err(e) = fs::create_dir_all(adir)
    {
        eprintln!("failed to create artifacts directory: {e}");
        std::process::exit(1);
    }

    type FixtureSpec<'a> = (
        &'a str,
        LayoutDocument,
        Option<(&'a str, GroundedCertificate, CertificatePinRole)>,
    );
    let mut f = fuel();
    let mut fixtures: Vec<FixtureSpec<'_>> = Vec::new();

    let book_cfg = PageModelConfig {
        recto_capacity_lines: 10,
        verso_capacity_lines: 10,
        base_page_cost: 20,
        slack_quadratic_weight: 2,
        ..PageModelConfig::default()
    };
    let book_chapters = vec![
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
    ];
    let book = match IncrementalBook::new(book_chapters, book_cfg, 2, &mut f) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("book error: {e}");
            std::process::exit(1);
        }
    };
    let sol = book.committed_solution();
    let page_h = book_cfg
        .page_height_sp_for_page(1)
        .unwrap_or(Sp(51_904_512))
        .0;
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
    let book_islands: Vec<WireChapterIsland> = book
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
        .collect();
    let book_cuts: Vec<WireWidthCut> = book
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
        .collect();

    let book_breaks: Vec<u64> = sol.break_ends.iter().map(|&b| b as u64).collect();
    let book_source_bytes = br#"{"chapters":[{"blocks":16,"island_id":"isl_ch01","lines_per_block":5},{"blocks":10,"island_id":"isl_ch02","lines_per_block":5}],"profile":"book_incremental","recto_capacity_lines":10,"revision":"book-fixture-01","verso_capacity_lines":10}"#;
    let book_frame_bytes = match canonical_page_frames_bytes(&book_pages, &mut f) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("book frame bytes error: {e}");
            std::process::exit(1);
        }
    };
    let book_cert = optimum_cert_for_fixture(
        &FixtureOptSpec {
            cert_id: "cert_0001020304050607",
            policy_id: "book.two_table_exact_v1",
            revision_id: "book-fixture-01",
            generation: book.generation(),
            source_bytes: book_source_bytes,
            frame_bytes: &book_frame_bytes,
            page_count: book_pages.len() as u64,
            chosen_cost: sol.total_cost,
            chosen_breaks: &book_breaks,
        },
        &mut f,
    );

    let doc_book_exact = LayoutDocument {
        layout_id: "lay_000102030405060708090a0b0c0d0e0f".to_string(),
        producer: "weavon-flow 0.4.0".to_string(),
        engine_version: "0.4.0".to_string(),
        policy_id: Some("book.two_table_exact_v1".to_string()),
        profile: LayoutProfile::BookIncremental,
        chooser_kind: ChooserKind::Optimize,
        freshness: Freshness::Exact,
        revision_id: "book-fixture-01".to_string(),
        generation: book.generation(),
        source_digest_sha256: book_cert.source_digest_sha256,
        frame_digest_sha256: book_cert.frame_digest_sha256,
        timing: TimingTelemetry {
            edit_class: EditClass::LocalEdit,
            elapsed_ms: 2.1,
            deadline_ms: Some(16.0),
        },
        page_count: book_pages.len() as u64,
        pages: book_pages.clone(),
        book_state: Some(WireBookIncrementalState {
            islands: book_islands.clone(),
            width_cuts: book_cuts.clone(),
            cold_parity_digest_sha256: Some(digest_of(b"book_cold_parity")),
        }),
        word_replay_config: None,
        fit_contract: None,
        optimum_certificate_digest_sha256: Some(book_cert.certificate_digest_sha256),
    };
    fixtures.push((
        "01_book_incremental_exact.json",
        doc_book_exact,
        Some((
            "01_book_incremental_exact.cert.json",
            book_cert,
            CertificatePinRole::Optimum,
        )),
    ));

    let mut pending_islands = book_islands;
    for isl in &mut pending_islands {
        for r in &mut isl.state_rows {
            r.window_min_sp = 65_536;
            r.window_max_sp = 262_144;
            r.least_outside_sp = 32_768;
        }
    }
    let doc_book_pending = LayoutDocument {
        layout_id: "lay_101112131415161718191a1b1c1d1e1f".to_string(),
        producer: "weavon-flow 0.4.0".to_string(),
        engine_version: "0.4.0".to_string(),
        policy_id: Some("book.two_table_exact_v1".to_string()),
        profile: LayoutProfile::BookIncremental,
        chooser_kind: ChooserKind::Optimize,
        freshness: Freshness::Pending,
        revision_id: "book-fixture-02-pending".to_string(),
        generation: 2,
        source_digest_sha256: digest_of(b"book_pending_src"),
        frame_digest_sha256: digest_of(b"book_pending_frame"),
        timing: TimingTelemetry {
            edit_class: EditClass::GlobalStyle,
            elapsed_ms: 42.5,
            deadline_ms: Some(250.0),
        },
        page_count: book_pages.len() as u64,
        pages: book_pages,
        book_state: Some(WireBookIncrementalState {
            islands: pending_islands,
            width_cuts: book_cuts,
            cold_parity_digest_sha256: None,
        }),
        word_replay_config: None,
        fit_contract: None,
        optimum_certificate_digest_sha256: None,
    };
    fixtures.push(("02_book_incremental_pending.json", doc_book_pending, None));

    let replay = ReplayChooser::new(ReplayPolicy {
        compat_version: WordCompatVersion::Word365,
        compat_flags: vec![
            "w.use_printer_metrics".to_string(),
            "w.do_not_break_wrapped_tables".to_string(),
        ],
        font_metrics_digest_sha256: digest_of(b"word_font_metrics"),
    });
    let replay_para = ReplayParagraph {
        id: 1,
        items: vec![
            StreamItem::Box(BoxItem::new(Sp(100 * SP_PER_PT), 12)),
            StreamItem::Glue(GlueItem {
                width: Sp(4 * SP_PER_PT),
                stretch: Sp(2 * SP_PER_PT),
                shrink: Sp(SP_PER_PT),
            }),
            StreamItem::Box(BoxItem::new(Sp(120 * SP_PER_PT), 14)),
            StreamItem::Glue(GlueItem {
                width: Sp::ZERO,
                stretch: Sp(10_000 * SP_PER_PT),
                shrink: Sp::ZERO,
            }),
            StreamItem::Penalty(PenaltyItem::forced_break()),
        ],
        line_height_sp: Sp(14 * SP_PER_PT),
        space_after_sp: Sp(6 * SP_PER_PT),
    };
    let replay_anchor = AnchoredDrawing {
        id: 1,
        anchor_block: 0,
        relative_y_offset_sp: Sp(-14 * SP_PER_PT),
        x_left_sp: Sp(180 * SP_PER_PT),
        width_sp: Sp(120 * SP_PER_PT),
        height_sp: Sp(40 * SP_PER_PT),
        wrap_mode: AnchorWrapMode::Square,
        allow_overlap: false,
    };
    let replay_out = match replay.word_single_pass_replay(
        &[replay_para],
        &[replay_anchor],
        Sp(40_108_032),
        Sp(51_904_512),
        &mut f,
    ) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("replay error: {e}");
            std::process::exit(1);
        }
    };
    let replay_pages: Vec<WirePageFrame> = replay_out
        .pages
        .iter()
        .map(|p| WirePageFrame {
            page: p.page,
            width_sp: p.width_sp.0,
            height_sp: p.height_sp.0,
            line_count: p.line_count,
            overflow_boxes: p.overflow_boxes,
            boundary_in: p.boundary_in,
            boundary_out: p.boundary_out,
        })
        .collect();
    let doc_word_replay = LayoutDocument {
        layout_id: "lay_2021222324252627".to_string(),
        producer: "weavon-flow 0.4.0".to_string(),
        engine_version: "0.4.0".to_string(),
        policy_id: Some("word.compat_replay_365_v1".to_string()),
        profile: LayoutProfile::WordReplay,
        chooser_kind: ChooserKind::Replay,
        freshness: Freshness::Exact,
        revision_id: "word-fixture-03".to_string(),
        generation: 1,
        source_digest_sha256: digest_of(b"word_src"),
        frame_digest_sha256: digest_of(b"word_frame"),
        timing: TimingTelemetry {
            edit_class: EditClass::ColdFull,
            elapsed_ms: 1.4,
            deadline_ms: None,
        },
        page_count: replay_pages.len() as u64,
        pages: replay_pages,
        book_state: None,
        word_replay_config: Some(WireWordReplayConfig {
            compat_version: WordCompatVersion::Word365,
            compat_flags: replay.policy.compat_flags.clone(),
            anchor_resolution_policy: "word_single_pass_replay".to_string(),
            font_metrics_digest_sha256: replay.policy.font_metrics_digest_sha256,
            anchored_drawing_count: Some(replay_out.anchors.len() as u64),
        }),
        fit_contract: None,
        optimum_certificate_digest_sha256: None,
    };
    fixtures.push(("03_word_replay.json", doc_word_replay, None));

    let cjk_bounds =
        ExactMicroTypographyBounds::new(9800, 10200, -10, 10, 9500, 10500).unwrap_or_default();
    let cjk_prob = FitProblem {
        target_page_count: 1,
        page_width_sp: Sp(300 * SP_PER_PT),
        page_height_sp: Sp(120 * SP_PER_PT),
        em_width_sp: Sp(10 * SP_PER_PT),
        script_direction: TextDirection::Ltr,
        mirror_spreads: false,
        cjk_kinsoku_mode: KinsokuMode::Strict,
        micro_bounds: cjk_bounds,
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
                text_digest_sha256: Some(digest_of(b"ja_base")),
                stream_override: None,
            },
            FitWordingCandidate {
                slot_id: "slot_ja_lead".to_string(),
                candidate_id: "cand_ja_short".to_string(),
                width_delta_sp: -600 * SP_PER_PT,
                penalty: 10,
                source_authority: SourceAuthority::CallerSupplied,
                text_digest_sha256: Some(digest_of(b"ja_short")),
                stream_override: None,
            },
        ],
    };
    let cjk_res = match solve_fit_frontier(&cjk_prob, &mut f) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("cjk fit error: {e}");
            std::process::exit(1);
        }
    };
    let cjk_selected = match cjk_res.resolution {
        FitResolution::Feasible { selected, .. } => selected,
        FitResolution::TooFull { .. } => {
            eprintln!("expected feasible cjk fixture");
            std::process::exit(1);
        }
    };
    let cjk_pages = vec![WirePageFrame {
        page: 1,
        width_sp: cjk_prob.page_width_sp.0,
        height_sp: cjk_prob.page_height_sp.0,
        line_count: cjk_selected.page_line_counts[0],
        overflow_boxes: 0,
        boundary_in: BoundaryState::flushed(1),
        boundary_out: BoundaryState::flushed(2),
    }];
    let cjk_source_bytes = br#"{"cjk_kinsoku_mode":"strict","profile":"multilingual_fit","revision":"fit-cjk-fixture-04","slots":["slot_ja_lead:cand_ja_base","slot_ja_lead:cand_ja_short"],"target_page_count":1}"#;
    let cjk_frame_bytes = match canonical_page_frames_bytes(&cjk_pages, &mut f) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("cjk frame bytes error: {e}");
            std::process::exit(1);
        }
    };
    let cjk_cert = optimum_cert_for_fixture(
        &FixtureOptSpec {
            cert_id: "cert_3031323334353637",
            policy_id: "fit.joint_wording_cjk_v1",
            revision_id: "fit-cjk-fixture-04",
            generation: 1,
            source_bytes: cjk_source_bytes,
            frame_bytes: &cjk_frame_bytes,
            page_count: cjk_selected.page_count,
            chosen_cost: cjk_selected.total_cost,
            chosen_breaks: &[1],
        },
        &mut f,
    );
    let doc_fit_feasible = LayoutDocument {
        layout_id: "lay_3031323334353637".to_string(),
        producer: "weavon-flow 0.4.0".to_string(),
        engine_version: "0.4.0".to_string(),
        policy_id: Some("fit.joint_wording_cjk_v1".to_string()),
        profile: LayoutProfile::MultilingualFit,
        chooser_kind: ChooserKind::Optimize,
        freshness: Freshness::Exact,
        revision_id: "fit-cjk-fixture-04".to_string(),
        generation: 1,
        source_digest_sha256: cjk_cert.source_digest_sha256,
        frame_digest_sha256: cjk_cert.frame_digest_sha256,
        timing: TimingTelemetry {
            edit_class: EditClass::Jump,
            elapsed_ms: 4.2,
            deadline_ms: Some(16.0),
        },
        page_count: cjk_selected.page_count,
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
                    chosen: cjk_selected.chosen_candidates.get(&c.slot_id) == Some(&idx),
                    width_delta_sp: c.width_delta_sp,
                    source_authority: SourceAuthority::CallerSupplied,
                    text_digest_sha256: c.text_digest_sha256,
                })
                .collect(),
            fit_outcome: WireFitOutcome::Feasible {
                achieved_pages: cjk_selected.page_count,
                overflow_boxes: 0,
                cost_certificate_digest_sha256: Some(cjk_cert.certificate_digest_sha256),
            },
        }),
        optimum_certificate_digest_sha256: Some(cjk_cert.certificate_digest_sha256),
    };
    fixtures.push((
        "04_multilingual_fit_cjk_feasible.json",
        doc_fit_feasible,
        Some((
            "04_multilingual_fit_cjk_feasible.cert.json",
            cjk_cert,
            CertificatePinRole::Optimum,
        )),
    ));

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
            text_digest_sha256: Some(digest_of(b"ar_short")),
            stream_override: None,
        }],
    };
    let rtl_res = match solve_fit_frontier(&rtl_prob, &mut f) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("rtl fit error: {e}");
            std::process::exit(1);
        }
    };
    let witness = match rtl_res.resolution {
        FitResolution::TooFull { witness, .. } => witness,
        FitResolution::Feasible { .. } => {
            eprintln!("expected too_full rtl fixture");
            std::process::exit(1);
        }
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
    let rtl_source_bytes = br#"{"mirror_spreads":true,"profile":"multilingual_fit","revision":"fit-rtl-fixture-05","script_direction":"rtl","slots":["slot_ar_body:cand_ar_short"],"target_page_count":1}"#;
    let rtl_frame_bytes = match canonical_page_frames_bytes(&rtl_pages, &mut f) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("rtl frame bytes error: {e}");
            std::process::exit(1);
        }
    };
    let rtl_min_req = witness.target_capacity_sp + i128::from(witness.required_reduction_sp);
    let rtl_cases = vec![("slot_ar_body:cand_ar_short".to_string(), rtl_min_req)];
    let rtl_cert = match build_toofull_certificate(
        &TooFullCertificateInput {
            cert_id: "cert_4041424344454647",
            policy_id: "fit.joint_wording_rtl_v1",
            policy_version: "1.0.0",
            revision_id: "fit-rtl-fixture-05",
            generation: 1,
            source_bytes: rtl_source_bytes,
            frame_bytes: &rtl_frame_bytes,
            target_page_count: 1,
            available_budget_sp: witness.target_capacity_sp,
            required_reduction_sp: witness.required_reduction_sp,
            domain_cases: &rtl_cases,
        },
        &mut f,
    ) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("rtl cert build error: {e}");
            std::process::exit(1);
        }
    };
    let doc_fit_toofull = LayoutDocument {
        layout_id: "lay_4041424344454647".to_string(),
        producer: "weavon-flow 0.4.0".to_string(),
        engine_version: "0.4.0".to_string(),
        policy_id: Some("fit.joint_wording_rtl_v1".to_string()),
        profile: LayoutProfile::MultilingualFit,
        chooser_kind: ChooserKind::Optimize,
        freshness: Freshness::Exact,
        revision_id: "fit-rtl-fixture-05".to_string(),
        generation: 1,
        source_digest_sha256: rtl_cert.source_digest_sha256,
        frame_digest_sha256: rtl_cert.frame_digest_sha256,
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
                text_digest_sha256: Some(digest_of(b"ar_short")),
            }],
            fit_outcome: WireFitOutcome::TooFull {
                minimum_achievable_pages: witness.minimum_achievable_pages,
                required_reduction_sp: witness.required_reduction_sp,
                infeasibility_certificate_digest_sha256: rtl_cert.certificate_digest_sha256,
            },
        }),
        optimum_certificate_digest_sha256: None,
    };
    fixtures.push((
        "05_multilingual_fit_rtl_too_full.json",
        doc_fit_toofull,
        Some((
            "05_multilingual_fit_rtl_too_full.cert.json",
            rtl_cert,
            CertificatePinRole::Infeasibility,
        )),
    ));

    let flow_opt_pages = vec![WirePageFrame {
        page: 1,
        width_sp: 40_108_032,
        height_sp: 51_904_512,
        line_count: 35,
        overflow_boxes: 0,
        boundary_in: BoundaryState::flushed(1),
        boundary_out: BoundaryState::flushed(2),
    }];
    let flow_opt_source_bytes = br#"{"chooser_kind":"optimize","line_count":35,"profile":"flow_verify","revision":"flow-opt-06"}"#;
    let flow_opt_frame_bytes = match canonical_page_frames_bytes(&flow_opt_pages, &mut f) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("flow opt frame bytes error: {e}");
            std::process::exit(1);
        }
    };
    let flow_opt_cert = optimum_cert_for_fixture(
        &FixtureOptSpec {
            cert_id: "cert_5051525354555657",
            policy_id: "flow.verify_optimize_v1",
            revision_id: "flow-opt-06",
            generation: 1,
            source_bytes: flow_opt_source_bytes,
            frame_bytes: &flow_opt_frame_bytes,
            page_count: 1,
            chosen_cost: 20,
            chosen_breaks: &[1],
        },
        &mut f,
    );
    let doc_flow_opt = LayoutDocument {
        layout_id: "lay_5051525354555657".to_string(),
        producer: "weavon-flow 0.4.0".to_string(),
        engine_version: "0.4.0".to_string(),
        policy_id: Some("flow.verify_optimize_v1".to_string()),
        profile: LayoutProfile::FlowVerify,
        chooser_kind: ChooserKind::Optimize,
        freshness: Freshness::Exact,
        revision_id: "flow-opt-06".to_string(),
        generation: 1,
        source_digest_sha256: flow_opt_cert.source_digest_sha256,
        frame_digest_sha256: flow_opt_cert.frame_digest_sha256,
        timing: TimingTelemetry {
            edit_class: EditClass::ChapterMove,
            elapsed_ms: 18.0,
            deadline_ms: Some(250.0),
        },
        page_count: 1,
        pages: flow_opt_pages,
        book_state: None,
        word_replay_config: None,
        fit_contract: None,
        optimum_certificate_digest_sha256: Some(flow_opt_cert.certificate_digest_sha256),
    };
    fixtures.push((
        "06_flow_verify_optimize.json",
        doc_flow_opt,
        Some((
            "06_flow_verify_optimize.cert.json",
            flow_opt_cert,
            CertificatePinRole::Optimum,
        )),
    ));

    let doc_flow_replay = LayoutDocument {
        layout_id: "lay_6061626364656667".to_string(),
        producer: "weavon-flow 0.4.0".to_string(),
        engine_version: "0.4.0".to_string(),
        policy_id: Some("flow.verify_replay_v1".to_string()),
        profile: LayoutProfile::FlowVerify,
        chooser_kind: ChooserKind::Replay,
        freshness: Freshness::Exact,
        revision_id: "flow-replay-07".to_string(),
        generation: 1,
        source_digest_sha256: digest_of(b"flow_replay_src"),
        frame_digest_sha256: digest_of(b"flow_replay_frame"),
        timing: TimingTelemetry {
            edit_class: EditClass::ColdFull,
            elapsed_ms: 3.5,
            deadline_ms: None,
        },
        page_count: 1,
        pages: vec![WirePageFrame {
            page: 1,
            width_sp: 40_108_032,
            height_sp: 51_904_512,
            line_count: 30,
            overflow_boxes: 0,
            boundary_in: BoundaryState::flushed(1),
            boundary_out: BoundaryState::flushed(2),
        }],
        book_state: None,
        word_replay_config: None,
        fit_contract: None,
        optimum_certificate_digest_sha256: None,
    };
    fixtures.push(("07_flow_verify_replay.json", doc_flow_replay, None));

    for (filename, doc, cert_opt) in fixtures {
        let json = match doc.to_json(&mut f) {
            Ok(j) => j,
            Err(e) => {
                eprintln!("failed serializing {filename}: {e}");
                std::process::exit(1);
            }
        };
        let reparsed = match LayoutDocument::from_json_verified(&json, &mut f) {
            Ok(d) => d,
            Err(e) => {
                eprintln!("round-trip verification failed for {filename}: {e}");
                std::process::exit(1);
            }
        };
        if let Some((cert_name, cert, role)) = cert_opt {
            if let Err(e) =
                reparsed.verify_paired_certificate(cert.certificate_json.as_bytes(), role, &mut f)
            {
                eprintln!("paired certificate verification failed for {filename}/{cert_name}: {e}");
                std::process::exit(1);
            }
            let cert_path = out_dir.join(cert_name);
            if let Err(e) = fs::write(&cert_path, &cert.certificate_json) {
                eprintln!("failed writing {}: {e}", cert_path.display());
                std::process::exit(1);
            }
            println!("wrote {}", cert_path.display());
            if let Some(ref adir) = artifacts_dir {
                write_grounded_artifacts(adir, &doc.revision_id, &cert);
            }
        }
        let path = out_dir.join(filename);
        if let Err(e) = fs::write(&path, format!("{json}\n")) {
            eprintln!("failed writing {}: {e}", path.display());
            std::process::exit(1);
        }
        println!("wrote {}", path.display());
    }
}
