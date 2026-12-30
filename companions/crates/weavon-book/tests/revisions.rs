use std::{
    cell::RefCell,
    rc::Rc,
    sync::{Mutex, OnceLock},
    time::Instant,
};
use weavon_base::{
    Fuel,
    hash::Sha256,
    json::{JsonKind, JsonValue},
};
use weavon_book::*;
use weavon_change_set::{self as g, Disk, Found, Managed, Source, Store};
use weavon_flow::{
    BoundaryState, ChapterInput, CrossRefSpec, EditClass, FloatQueueCounts, FlowBlock, Freshness,
    IncrementalBook, LayoutDocument, LayoutProfile, NoteTailState, OptimumCandidate,
    OptimumCertificateInput, PageModelConfig, TimingTelemetry, WireBookIncrementalState,
    WireChapterIsland, WirePageFrame, WireRational, WireStateRow, WireWidthCut,
    build_optimum_certificate,
};

#[path = "../../../tests/heap.rs"]
mod heap;
static ALLOC_LOCK: Mutex<()> = Mutex::new(());

fn fuel() -> Fuel {
    Fuel::new(2_000_000_000, 4_000_000_000, 8192)
}

fn clock() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_nanos() as u64
}

fn sample_book(chapters: usize, blocks: usize) -> BookInput {
    let chapters = (0..chapters)
        .map(|i| ChapterInput {
            island_id: format!("isl_{i}"),
            chapter_ref: format!("Part \"{i}\" · 語"),
            blocks: (0..blocks)
                .map(|j| FlowBlock::plain((i * blocks + j) as u64, 28))
                .collect(),
        })
        .collect();
    BookInput {
        chapters,
        style: PageModelConfig::default(),
        window_radius: 1,
    }
}

#[test]
fn mf1_fork_undercharges_fuel_and_leaks_flow_undo_stack() {
    let _guard = ALLOC_LOCK.lock().unwrap();
    let mut cfg = PageModelConfig {
        recto_capacity_lines: 400,
        verso_capacity_lines: 400,
        ..Default::default()
    };
    let blocks: Vec<FlowBlock> = (0..60).map(|i| FlowBlock::plain(i, 5)).collect();
    let input = BookInput {
        chapters: vec![ChapterInput {
            island_id: "isl_0".into(),
            chapter_ref: "Ch 0".into(),
            blocks,
        }],
        style: cfg,
        window_radius: 1,
    };
    let mut s = BookSession::create(MemDisk::default(), "grow", input, clock, &mut fuel()).unwrap();
    assert_eq!(s.book().committed_solution().pages.len(), 1);

    let mut target_blk = FlowBlock::plain(59, 5);
    target_blk.target_id = Some(1);
    s.edit_block(0, 59, target_blk, None, &mut fuel()).unwrap();

    cfg.recto_capacity_lines = 12;
    cfg.verso_capacity_lines = 12;
    cfg.max_note_lines_per_page = 6;
    s.set_style(cfg, None, &mut fuel()).unwrap();

    for step in 0..80u32 {
        let mut blk = FlowBlock::plain(0, 5 + (step % 2));
        blk.cross_refs = (0..500)
            .map(|_| CrossRefSpec {
                target_id: 1,
                extra_lines_by_digits: [0, 0, 0, 0, 0, 0],
            })
            .collect();
        s.edit_block(0, 0, blk, None, &mut fuel()).unwrap();
    }

    let mut next_blk = FlowBlock::plain(0, 6);
    next_blk.cross_refs = (0..500)
        .map(|_| CrossRefSpec {
            target_id: 1,
            extra_lines_by_digits: [0, 0, 0, 0, 0, 0],
        })
        .collect();

    let cap = 20_000_000usize;
    let mut f = Fuel::new(cap, cap, 256);
    let (p, peak_delta) = heap::measure(|| s.edit_block(0, 0, next_blk, Some(0), &mut f).unwrap());
    let charged = cap - f.bytes_left();
    assert_eq!(p.freshness, Freshness::Pending);
    assert!(
        peak_delta <= charged.saturating_mul(2),
        "Model::fork allocated {peak_delta} live bytes while charging only {charged} Fuel bytes ({:.2}x overcharge)",
        peak_delta as f64 / charged.max(1) as f64
    );
}

#[test]
fn mf2a_continue_job_budget_error_destroys_pending_job() {
    let mut s = BookSession::create(
        MemDisk::default(),
        "book",
        sample_book(3, 6),
        clock,
        &mut fuel(),
    )
    .unwrap();
    let p = s
        .edit_block(1, 0, FlowBlock::plain(6, 30), Some(0), &mut fuel())
        .unwrap();
    assert_eq!(p.freshness, Freshness::Pending);

    let err = s
        .continue_job(p.id, 100, &mut Fuel::new(0, 1, 32))
        .unwrap_err();
    assert!(matches!(err, Error::Flow(_) | Error::Budget(_)));
    assert_eq!(
        s.pending(),
        Some(p),
        "BudgetError in continue_job must preserve pending job"
    );
    let resumed = s.continue_job(p.id, 100_000, &mut fuel()).unwrap();
    assert_eq!(resumed.freshness, Freshness::Exact);
}

#[test]
fn mf2b_jump_to_page_out_of_range_destroys_pending_style_job() {
    let mut s = BookSession::create(
        MemDisk::default(),
        "book",
        sample_book(3, 6),
        clock,
        &mut fuel(),
    )
    .unwrap();
    let p = s
        .set_style(
            PageModelConfig {
                recto_capacity_lines: 60,
                verso_capacity_lines: 60,
                ..Default::default()
            },
            Some(1),
            &mut fuel(),
        )
        .unwrap();
    assert_eq!(p.freshness, Freshness::Pending);

    let err = s.jump_to_page(15, &mut fuel()).err().unwrap();
    assert_eq!(err, Error::Invalid);
    assert!(
        s.pending().is_some(),
        "out-of-range jump_to_page must not silently drop an uncommitted pending style edit"
    );
}

#[test]
fn mf2c_jump_and_edit_invalid_offset_destroys_pending_job() {
    let mut s = BookSession::create(
        MemDisk::default(),
        "book",
        sample_book(3, 6),
        clock,
        &mut fuel(),
    )
    .unwrap();
    let p = s
        .edit_block(0, 0, FlowBlock::plain(0, 30), Some(1), &mut fuel())
        .unwrap();
    assert_eq!(p.freshness, Freshness::Pending);

    let err = s
        .jump_and_edit(1, 99, FlowBlock::plain(0, 31), &mut fuel())
        .unwrap_err();
    assert_eq!(err, Error::Invalid);
    assert_eq!(
        s.pending(),
        Some(p),
        "invalid offset in jump_and_edit must not destroy the active pending job"
    );
}

#[test]
fn mf3a_emitted_optimum_certificate_lacks_competing_candidates_and_outside_bound() {
    let mut input = sample_book(1, 2);
    input.chapters[0].blocks[0].base_lines = 20;
    input.chapters[0].blocks[1].base_lines = 20;
    let s = BookSession::create(MemDisk::default(), "opt", input, clock, &mut fuel()).unwrap();
    let cert_bytes = s.snapshot().bytes(CERTIFICATE).unwrap();
    let parsed = JsonValue::parse_bytes(cert_bytes, &mut fuel()).unwrap();
    let ev = parsed.root().get("evidence").unwrap();
    let JsonKind::Array(candidate_count) = ev.get("candidates").unwrap().kind() else {
        panic!("missing evidence.candidates array");
    };
    let has_outside = ev.get("least_outside_window").is_some();
    assert!(
        candidate_count >= 2 || has_outside,
        "RFC 7 layout_optimum certificate has only {candidate_count} candidate and least_outside_window={has_outside}, proving only chosen <= chosen"
    );
}

#[test]
fn mf3b_verify_rejects_valid_prior_generation_snapshot_and_full_layout() {
    let mut s = BookSession::create(
        MemDisk::default(),
        "hist",
        sample_book(2, 4),
        clock,
        &mut fuel(),
    )
    .unwrap();
    let g1 = s.snapshot().clone();
    s.edit_block(0, 0, FlowBlock::plain(0, 30), None, &mut fuel())
        .unwrap();

    let res = s.verify(
        g1.bytes(LAYOUT).unwrap(),
        g1.bytes(CERTIFICATE).unwrap(),
        g1.bytes(SOURCE).unwrap(),
        g1.bytes(FRAME).unwrap(),
        &mut fuel(),
    );
    assert_eq!(
        res,
        Ok(()),
        "verify must validate a genuine committed generation-1 snapshot independently of current session generation"
    );
}

fn push_nat(mut n: u128, out: &mut Vec<u8>) {
    while n >= 128 {
        out.push((n as u8) | 128);
        n >>= 7;
    }
    out.push(n as u8);
}

fn push_queues(q: FloatQueueCounts, out: &mut Vec<u8>) {
    for v in [q.top, q.bottom, q.page, q.margin] {
        push_nat(u128::from(v), out);
    }
}

fn push_boundary(b: BoundaryState, out: &mut Vec<u8>) {
    push_nat(u128::from(b.page), out);
    push_nat(u128::from(b.waiting_note_lines), out);
    out.push(match b.note_tail_state {
        NoteTailState::None => 0,
        NoteTailState::SplitContinued => 1,
        NoteTailState::DeferredOverflow => 2,
    });
    push_queues(b.waiting_floats, out);
    out.push(u8::from(b.verso_slack_sp.is_some()));
    if let Some(sl) = b.verso_slack_sp {
        out.extend_from_slice(&sl.to_le_bytes());
    }
}

fn build_v1_store(input: &BookInput) -> MemStore {
    let model = IncrementalBook::new(input.chapters.clone(), input.style, 1, &mut fuel()).unwrap();
    let sol = model.committed_solution();

    let mut src = String::from("{\"chapters\":[");
    for (ci, ch) in input.chapters.iter().enumerate() {
        if ci > 0 {
            src.push(',');
        }
        src.push_str(&format!("[{:?},{:?},[", ch.island_id, ch.chapter_ref));
        for (bi, b) in ch.blocks.iter().enumerate() {
            if bi > 0 {
                src.push(',');
            }
            if *b == FlowBlock::plain(b.id, b.base_lines) {
                src.push_str(&format!("[{},{}]", b.id, b.base_lines));
            } else {
                src.push_str(&format!(
                    "[{},{},{},{},{},{},{},null,{},{},[]]",
                    b.id,
                    b.base_lines,
                    b.note_lines,
                    b.floats.top,
                    b.floats.bottom,
                    b.floats.page,
                    b.floats.margin,
                    b.continuation_lines_on_next,
                    b.break_after_penalty
                ));
            }
        }
        src.push_str("]]");
    }
    let st = input.style;
    src.push_str(&format!(
        "],\"radius\":1,\"style\":[{},{},{},{},[{},{},{},{},{},{}],{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}]}}",
        st.page_width_sp.0,
        st.line_height_sp.0,
        st.recto_capacity_lines,
        st.verso_capacity_lines,
        st.page_number_extra_slots_by_digits[0],
        st.page_number_extra_slots_by_digits[1],
        st.page_number_extra_slots_by_digits[2],
        st.page_number_extra_slots_by_digits[3],
        st.page_number_extra_slots_by_digits[4],
        st.page_number_extra_slots_by_digits[5],
        st.base_page_cost,
        st.recto_page_cost,
        st.verso_page_cost,
        st.slack_quadratic_weight,
        st.recto_slack_linear_weight,
        st.verso_slack_linear_weight,
        st.max_note_lines_per_page,
        st.split_note_penalty,
        st.deferred_note_penalty,
        st.single_line_note_penalty,
        st.float_lines_per_item,
        st.max_floats_per_page,
        st.max_margin_floats_per_page,
        st.float_defer_penalty,
        st.allow_float_only_pages,
        st.verso_slack_balance_weight,
        st.charge_last_page_slack,
        st.require_final_flush
    ));
    let history = b"{\"redo\":[],\"ticket\":1,\"undo\":[]}";

    let mut frame_bytes = Vec::new();
    frame_bytes.extend_from_slice(b"WBK\x01");
    frame_bytes.extend_from_slice(&(sol.pages.len() as u64).to_le_bytes());
    frame_bytes.extend_from_slice(&(sol.target_digits.len() as u64).to_le_bytes());
    for (t, d) in &sol.target_digits {
        frame_bytes.extend_from_slice(&t.to_le_bytes());
        frame_bytes.push(*d);
    }
    let all_blocks: Vec<&FlowBlock> = input.chapters.iter().flat_map(|c| &c.blocks).collect();
    let mut ends = Vec::new();
    let mut wire_pages = Vec::new();
    for p in &sol.pages {
        push_nat(0, &mut frame_bytes);
        let h = st.page_height_sp_for_page(p.page).unwrap().0;
        frame_bytes.extend_from_slice(&st.page_width_sp.0.to_le_bytes());
        frame_bytes.extend_from_slice(&h.to_le_bytes());
        frame_bytes.extend_from_slice(&st.line_height_sp.0.to_le_bytes());
        push_nat(p.start_block as u128, &mut frame_bytes);
        push_nat(p.end_block as u128, &mut frame_bytes);
        push_nat(u128::from(p.line_count), &mut frame_bytes);
        push_nat(u128::from(p.slack_lines), &mut frame_bytes);
        frame_bytes.extend_from_slice(&p.page_cost.to_le_bytes());
        push_boundary(p.boundary_in, &mut frame_bytes);
        push_boundary(p.boundary_out, &mut frame_bytes);
        for b in &all_blocks[p.start_block..p.end_block] {
            push_nat(u128::from(b.id), &mut frame_bytes);
            push_nat(
                u128::from(b.effective_lines(&sol.target_digits)),
                &mut frame_bytes,
            );
            push_nat(u128::from(b.note_lines), &mut frame_bytes);
            push_nat(u128::from(b.continuation_lines_on_next), &mut frame_bytes);
            push_queues(b.floats, &mut frame_bytes);
        }
        ends.push(p.end_block as u64 + p.page);
        wire_pages.push(WirePageFrame {
            page: p.page,
            width_sp: st.page_width_sp.0,
            height_sp: h,
            line_count: p.line_count,
            overflow_boxes: 0,
            boundary_in: p.boundary_in,
            boundary_out: p.boundary_out,
        });
    }
    let mut exit_buf = Vec::new();
    push_boundary(sol.exit_state.boundary, &mut exit_buf);
    let total = WireRational::from_int(sol.total_cost as i128);
    let chosen = OptimumCandidate {
        state_in: "start.flushed.1".into(),
        state_out: format!("end.{}", Sha256::digest(&exit_buf)),
        prefix_cost: WireRational::from_int(0),
        span_cost: total,
        suffix_cost: WireRational::from_int(0),
        total_cost: total,
        breaks: ends.clone(),
    };
    let cert = build_optimum_certificate(
        &OptimumCertificateInput {
            cert_id: "cert_00000000000000010000000000000001",
            policy_id: "book.frame_v1",
            policy_version: "1.0.0",
            revision_id: "book.1.1",
            generation: 1,
            source_bytes: src.as_bytes(),
            frame_bytes: &frame_bytes,
            page_count: sol.pages.len() as u64,
            prefix_cut: 0,
            suffix_cut: *ends.last().unwrap(),
            chosen: chosen.clone(),
            candidates: vec![chosen],
            least_outside_window: None,
        },
        &mut fuel(),
    )
    .unwrap();
    let islands: Vec<WireChapterIsland> = model
        .island_snapshots()
        .iter()
        .enumerate()
        .map(|(i, ch)| {
            let start = (ch.entry_boundary.page - 1) as usize;
            let end = (ch.exit_boundary.page - 1) as usize;
            let r = &ch.state_row;
            WireChapterIsland {
                island_id: ch.island_id.clone(),
                chapter_ref: ch.chapter_ref.clone(),
                forced_break_before: i > 0,
                page_key: ch.page_key,
                entry_boundary: ch.entry_boundary,
                exit_boundary: ch.exit_boundary,
                state_rows: vec![WireStateRow {
                    row_id: format!("srow_c{i}_g1"),
                    cut_id: r.cut_id.clone(),
                    window_min_sp: r.window_min_sp,
                    window_max_sp: r.window_max_sp,
                    least_outside_sp: if r.least_outside_cost.is_none() {
                        r.window_max_sp
                    } else {
                        r.least_outside_sp
                    },
                    best_cost: WireRational::from_int(r.best_cost as i128),
                    tie_break_offsets: ends[start..end].to_vec(),
                }],
            }
        })
        .collect();
    let cuts: Vec<WireWidthCut> = model
        .width_cuts()
        .iter()
        .map(|c| WireWidthCut {
            cut_id: c.cut_id.clone(),
            cut_page: c.cut_page,
            digit_count_before: c.digit_count_before,
            digit_count_after: c.digit_count_after,
            affected_measure_sp: c.affected_measure_sp.0,
            reversible_on_undo: c.reversible_on_undo,
        })
        .collect();
    let doc = LayoutDocument {
        layout_id: "lay_00000000000000010000000000000001".into(),
        producer: "weavon-book".into(),
        engine_version: "0.4.0".into(),
        policy_id: Some("book.frame_v1".into()),
        profile: LayoutProfile::BookIncremental,
        chooser_kind: weavon_flow::ChooserKind::Optimize,
        freshness: Freshness::Exact,
        revision_id: "book.1.1".into(),
        generation: 1,
        source_digest_sha256: cert.source_digest_sha256,
        frame_digest_sha256: cert.frame_digest_sha256,
        timing: TimingTelemetry {
            edit_class: EditClass::ColdFull,
            elapsed_ms: 1.0,
            deadline_ms: None,
        },
        page_count: sol.pages.len() as u64,
        pages: wire_pages,
        book_state: Some(WireBookIncrementalState {
            islands,
            width_cuts: cuts,
            cold_parity_digest_sha256: None,
        }),
        word_replay_config: None,
        fit_contract: None,
        optimum_certificate_digest_sha256: Some(cert.certificate_digest_sha256),
    };
    let layout_json = doc.to_json(&mut fuel()).unwrap();

    let empty_files = [CERTIFICATE, FRAME, HISTORY, LAYOUT, SOURCE].map(|source_id| Source {
        source_id,
        bytes: &[],
        segmentation_version: "book.1",
        fingerprint: None,
    });
    let mut store = Managed::create(
        MemDisk::default(),
        "v1book",
        "empty",
        0,
        &empty_files,
        &mut fuel(),
    )
    .unwrap();
    let base = store
        .pin("v1book", &["references.json", "style.json"], &mut fuel())
        .unwrap();
    let rs_json = format!(
        "{{\"absent\":[\"references.json\",\"style.json\"],\"project_id\":\"v1book\",\"revisions\":[{}]}}",
        base.present()
            .iter()
            .map(|id| {
                let r = base.revision(id).unwrap();
                format!(
                    "{{\"analysis\":{{\"segmentation_version\":\"{}\"}},\"digest\":\"{}\",\"source_id\":\"{}\"}}",
                    r.segmentation_version, r.digest, id
                )
            })
            .collect::<Vec<_>>()
            .join(",")
    );
    let rs = base.bind(rs_json.as_bytes(), &mut fuel()).unwrap();
    let writes = [
        (CERTIFICATE, cert.certificate_json.as_bytes()),
        (FRAME, frame_bytes.as_slice()),
        (HISTORY, history.as_slice()),
        (LAYOUT, layout_json.as_bytes()),
        (SOURCE, src.as_bytes()),
    ]
    .map(|(source_id, bytes)| g::Write {
        source_id,
        before: base.revision(source_id).unwrap().digest,
        bytes,
        receipt: cert.certificate_digest_sha256,
    });
    struct Accept;
    impl g::Readback for Accept {
        fn validate(&mut self, _: &g::Snapshot, _: &[g::Stage], _: &mut Fuel) -> g::R<()> {
            Ok(())
        }
        fn reanalyze(&mut self, _: &g::Snapshot, _: &mut Fuel) -> g::R<String> {
            Err(g::Error::Reanalyze)
        }
    }
    let commit = store
        .commit(
            g::Attempt {
                base: &rs,
                writes: &writes,
                gate: g::Gate::Ready,
                plan_digest: Sha256::digest(history),
            },
            &mut Accept,
            &mut fuel(),
        )
        .unwrap();
    assert_eq!(commit.outcome, g::Outcome::Published);
    store
}

#[test]
fn dr1_v1_recovered_pending_view_mismatches_policy_and_source_encoding() {
    let mut input = sample_book(2, 4);
    input.chapters[0].blocks[2].note_lines = 4;
    let store = build_v1_store(&input);
    let mut s = BookSession::recover(store, "v1book", clock, &mut fuel()).unwrap();
    s.edit_block(0, 0, FlowBlock::plain(0, 30), Some(0), &mut fuel())
        .unwrap();
    let pv = s.pending_view(&mut fuel()).unwrap();
    let pdoc = LayoutDocument::from_json_verified(&pv.layout, &mut fuel()).unwrap();
    let src_text = std::str::from_utf8(&pv.source).unwrap();
    assert!(
        src_text.contains("[28,4,0,0,0,0]"),
        "pending_view encoded source in V2 format"
    );
    assert_eq!(
        pdoc.policy_id.as_deref(),
        Some("book.frame_v2"),
        "pending_view declared policy_id {:?} while encoding V2 source bytes",
        pdoc.policy_id
    );
}

struct SharedMemDisk(Rc<RefCell<MemDisk>>);

impl Disk for SharedMemDisk {
    fn read(&mut self, path: &str, f: &mut Fuel) -> g::R<Option<Found>> {
        self.0.borrow_mut().read(path, f)
    }
    fn list(&mut self, path: &str, limit: usize, f: &mut Fuel) -> g::R<g::V<String>> {
        self.0.borrow_mut().list(path, limit, f)
    }
    fn make_dir(&mut self, path: &str, f: &mut Fuel) -> g::R<bool> {
        self.0.borrow_mut().make_dir(path, f)
    }
    fn create(&mut self, path: &str, bytes: &[u8], f: &mut Fuel) -> g::R<bool> {
        self.0.borrow_mut().create(path, bytes, f)
    }
    fn link(&mut self, from: &str, to: &str, f: &mut Fuel) -> g::R<bool> {
        self.0.borrow_mut().link(from, to, f)
    }
    fn rename(&mut self, from: &str, to: &str, f: &mut Fuel) -> g::R<()> {
        self.0.borrow_mut().rename(from, to, f)
    }
    fn flush(&mut self, path: &str) -> g::R<()> {
        self.0.borrow_mut().flush(path)
    }
    fn lock(&mut self) -> g::R<()> {
        self.0.borrow_mut().lock()
    }
    fn unlock(&mut self) {
        self.0.borrow_mut().unlock()
    }
}

#[test]
fn dr2_rival_admit_triggers_reanalyze_instead_of_stale_read() {
    let raw = Rc::new(RefCell::new(MemDisk::default()));
    let mut s = BookSession::create(
        SharedMemDisk(raw.clone()),
        "p",
        sample_book(2, 3),
        clock,
        &mut fuel(),
    )
    .unwrap();
    let base = s.snapshot().clone();

    let mut rival = Managed::open(SharedMemDisk(raw), &mut fuel()).unwrap();
    let files: Vec<Source<'_>> = base
        .present()
        .iter()
        .map(|id| Source {
            source_id: id,
            bytes: if id == SOURCE {
                b"{\"external_update\":true}"
            } else {
                base.bytes(id).unwrap()
            },
            segmentation_version: "book.1",
            fingerprint: None,
        })
        .collect();
    rival
        .admit(&base, "external-edit", &files, &mut fuel())
        .unwrap();

    let res = s.edit_block(0, 0, FlowBlock::plain(0, 30), None, &mut fuel());
    assert_eq!(
        res,
        Err(Error::StaleRead),
        "rival Managed::admit must surface Error::StaleRead, not Error::Store(Reanalyze)"
    );
}

#[test]
fn mi1_undo_and_redo_emit_cold_full_instead_of_local_edit_deadline() {
    let mut s = BookSession::create(
        MemDisk::default(),
        "timing",
        sample_book(2, 4),
        clock,
        &mut fuel(),
    )
    .unwrap();
    s.edit_block(0, 0, FlowBlock::plain(0, 30), None, &mut fuel())
        .unwrap();
    s.undo(&mut fuel()).unwrap();
    let undo_doc = LayoutDocument::from_json_verified(
        std::str::from_utf8(s.snapshot().bytes(LAYOUT).unwrap()).unwrap(),
        &mut fuel(),
    )
    .unwrap();
    assert_eq!(
        (undo_doc.timing.edit_class, undo_doc.timing.deadline_ms),
        (EditClass::LocalEdit, Some(16.0)),
        "undo of a local edit must report LocalEdit with a 16.0 ms RFC 13 deadline"
    );
}

#[test]
fn mi2_failed_edit_drifts_ticket_counter_across_recovery() {
    let mut s = BookSession::create(
        MemDisk::default(),
        "tkt",
        sample_book(2, 4),
        clock,
        &mut fuel(),
    )
    .unwrap();
    let p = s
        .edit_block(0, 0, FlowBlock::plain(0, 30), Some(0), &mut fuel())
        .unwrap();
    assert!(
        s.edit_block(99, 0, FlowBlock::plain(0, 30), None, &mut fuel())
            .is_err()
    );
    s.continue_job(p.id, 100_000, &mut fuel()).unwrap();

    let live_next = s
        .edit_block(0, 0, FlowBlock::plain(0, 31), Some(0), &mut fuel())
        .unwrap()
        .id
        .ticket;
    let mut recovered = BookSession::recover(s.into_store(), "tkt", clock, &mut fuel()).unwrap();
    let recovered_next = recovered
        .edit_block(0, 0, FlowBlock::plain(0, 31), Some(0), &mut fuel())
        .unwrap()
        .id
        .ticket;
    assert_eq!(
        live_next, recovered_next,
        "failed invalid edit drifted in-memory ticket counter ({live_next}) away from recovered history ticket ({recovered_next})"
    );
}
