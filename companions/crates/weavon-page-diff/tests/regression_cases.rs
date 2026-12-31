use std::sync::RwLock;
use weavon_base::{BudgetError, Fuel};
use weavon_page_diff::*;

#[path = "../../../tests/heap.rs"]
mod heap;
static ALLOC_ISOLATION: RwLock<()> = RwLock::new(());

const WHITE: [u8; 3] = [255; 3];

fn fuel() -> Fuel {
    Fuel::new(1 << 30, 1 << 40, 64)
}

fn sha(c: char) -> Result<Sha256Hex> {
    Sha256Hex::parse(&c.to_string().repeat(64))
}

fn p(x: f64, y: f64) -> Result<Point2D> {
    Point2D::new(x, y)
}

fn glyph(id: &str, order: u64, x: f64, y: f64, advance: f64) -> Result<PageAtom> {
    Ok(PageAtom::GlyphRun {
        atom_id: AtomId::parse(id)?,
        paint_order: order,
        bbox_pt: Bbox::new(x, y - 1.0, x + 2.0, y + 1.0)?,
        clip_id: None,
        transform: None,
        text: "e".into(),
        font_id: SingleLineIdentifier::parse("F")?,
        font_size_pt: 8.0,
        origin_pt: p(x, y)?,
        advance_pt: advance,
        outline_digest_sha256: sha('a')?,
        glyph_count: 1,
    })
}

fn mark(id: &str, order: u64, x: f64) -> Result<PageAtom> {
    Ok(PageAtom::VectorPath {
        atom_id: AtomId::parse(id)?,
        paint_order: order,
        bbox_pt: Bbox::new(x, 10.0, x + 3.0, 13.0)?,
        clip_id: None,
        transform: None,
        paint_op: PathPaintOp::FillNonZero,
        segment_count: 4,
        path_digest_sha256: sha('a')?,
        color_space: VectorColorSpace::DeviceRGB,
    })
}

fn req(tol: f64, i: Vec<PageAtom>, r: Vec<PageAtom>) -> Result<DiffBuildRequest> {
    Ok(DiffBuildRequest {
        profile: DiffProfile::VisualParity,
        input: DocumentPin::new(sha('1')?, 1, None, None)?,
        reference: DocumentPin::new(sha('2')?, 1, None, None)?,
        tolerance_pt: TolerancePt::new(tol)?,
        coord_origin: CoordOrigin::BottomLeft,
        pages: vec![PageInput {
            page: 1,
            page_width_pt: 612.0,
            page_height_pt: 792.0,
            input_atoms: i,
            reference_atoms: r,
            exact_cover: None,
            raster: None,
        }],
        page_subset: None,
        owner_inventory: None,
        include_data_role_scores: false,
        rules: MatcherRules::default(),
    })
}

fn poly(q: &[(f64, f64)], close: bool) -> Result<Vec<PathCmd>> {
    let mut v = vec![PathCmd::MoveTo(p(q[0].0, q[0].1)?)];
    for a in &q[1..] {
        v.push(PathCmd::LineTo(p(a.0, a.1)?));
    }
    if close {
        v.push(PathCmd::Close);
    }
    Ok(v)
}

fn fill(cmds: Vec<PathCmd>, rule: ClipRule) -> SceneOp {
    SceneOp::FillPath {
        cmds,
        rule,
        color: vec![0; 3],
        alpha: 1.0,
        transform: Matrix2D::IDENTITY,
    }
}

fn stroke(cmds: Vec<PathCmd>, w: f64, cap: LineCap, join: LineJoin) -> SceneOp {
    SceneOp::StrokePath {
        cmds,
        stroke_width_pt: w,
        line_cap: cap,
        line_join: join,
        miter_limit: DEFAULT_MITER_LIMIT,
        color: vec![0; 3],
        alpha: 1.0,
        transform: Matrix2D::IDENTITY,
    }
}

fn draw(w: f64, h: f64, op: SceneOp, f: &mut Fuel) -> Result<RgbSurface> {
    let v = PageViewport::new(w, h, 72, CoordOrigin::TopLeft)?;
    render_scene_rgb(v, WHITE, &[op], f)
}

fn ink(s: &RgbSurface) -> f64 {
    s.data()
        .chunks(3)
        .map(|c| f64::from(255 - c[0]) / 255.0)
        .sum()
}

#[test]
fn m01_json_scan_stays_inside_its_byte_budget() {
    let _guard = ALLOC_ISOLATION.write().unwrap_or_else(|e| e.into_inner());
    let json = format!("{{\"{}\":[{}0]}}", "k".repeat(32768), "0,".repeat(15999));
    let (_, peak) =
        heap::measure(|| from_json_verified(json.as_bytes(), &mut Fuel::new(8 << 20, 1 << 40, 64)));
    assert!(
        peak <= 8 << 20,
        "input {} bytes, budget 8388608, peak heap {peak}",
        json.len()
    );
}

#[test]
fn m02a_builder_output_passes_the_crate_verifier() -> Result<()> {
    let _guard = ALLOC_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
    let q = req(
        0.05,
        vec![glyph("a_0", 0, 10.05, 9.0, 2.0)?],
        vec![glyph("a_1", 0, 10.0, 9.0, 2.0)?],
    )?;
    let json = to_json(&build_page_diff_document(q, &mut fuel())?, &mut fuel())?;
    from_json_verified(json.as_bytes(), &mut fuel())?;
    Ok(())
}

#[test]
fn m02b_corner_delta_of_exactly_1e_6_still_pairs() -> Result<()> {
    let _guard = ALLOC_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
    let a = |id: &str, x0: f64, x1: f64| -> Result<PageAtom> {
        let mut g = mark(id, 0, 0.0)?;
        if let PageAtom::VectorPath { bbox_pt, .. } = &mut g {
            *bbox_pt = Bbox::new(x0, 1.0, x1, 2.0)?;
        }
        Ok(g)
    };
    let mut lost = 0;
    for k in 0..1000u32 {
        let x = f64::from(k) * 0.010001;
        let r6 = |v: f64| (v * 1e6).round() / 1e6;
        let q = req(
            0.05,
            vec![a("a_0", r6(x + 10.0), r6(x + 13.000001))?],
            vec![a("a_1", r6(x), r6(x + 3.0))?],
        )?;
        let d = build_page_diff_document(q, &mut fuel())?;
        lost += u32::from(d.pages[0].ledger.len() != 1);
    }
    assert_eq!(lost, 0, "pairs lost out of 1000");
    Ok(())
}

#[test]
fn m02c_coordinates_near_1e8_roundtrip_through_verifier() -> Result<()> {
    let _guard = ALLOC_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
    let mut rejected = 0u32;
    for k in 0..200u32 {
        let base = 1e8 + f64::from(k) * 0.03;
        let shifted = base + 0.05;
        let q = req(
            0.05,
            vec![glyph("a_0", 0, shifted, 9.0, 2.0)?],
            vec![glyph("a_1", 0, base, 9.0, 2.0)?],
        )?;
        let doc = build_page_diff_document(q, &mut fuel())?;
        let json = to_json(&doc, &mut fuel())?;
        if from_json_verified(json.as_bytes(), &mut fuel()).is_err() {
            rejected += 1;
        }
    }
    assert_eq!(rejected, 0, "1e8 coordinate documents rejected by verifier");
    Ok(())
}

#[test]
fn m03_matcher_steps_grow_like_n_log_n() -> Result<()> {
    let _guard = ALLOC_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
    let steps = |n: u64| -> Result<usize> {
        let side = |c: &str, adv: f64| -> Result<Vec<PageAtom>> {
            (0..n)
                .map(|k| {
                    glyph(
                        &format!("{c}_{k}"),
                        k,
                        (k % 90) as f64 * 6.0,
                        (k / 90) as f64 * 8.0,
                        adv,
                    )
                })
                .collect()
        };
        let mut f = Fuel::new(1 << 30, 1 << 40, 64);
        build_page_diff_document(req(0.05, side("a_i", 2.0)?, side("a_r", 2.1)?)?, &mut f)?;
        Ok((1usize << 40) - f.steps_left())
    };
    let (a, b) = (steps(1000)?, steps(4000)?);
    assert!(b < a * 6, "steps n=1000 {a}, n=4000 {b}");
    Ok(())
}

#[test]
fn m03b_same_bucket_box_width_diff_2e_5_grows_like_n_log_n() -> Result<()> {
    let _guard = ALLOC_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
    let steps = |n: u64| -> Result<usize> {
        let side = |c: &str, width: f64| -> Result<Vec<PageAtom>> {
            (0..n)
                .map(|k| {
                    let x = (k % 90) as f64 * 6.0;
                    let y = (k / 90) as f64 * 8.0;
                    Ok(PageAtom::VectorPath {
                        atom_id: AtomId::parse(&format!("{c}_{k}"))?,
                        paint_order: k,
                        bbox_pt: Bbox::new(x, y, x + width, y + 3.0)?,
                        clip_id: None,
                        transform: None,
                        paint_op: PathPaintOp::FillNonZero,
                        segment_count: 4,
                        path_digest_sha256: sha('a')?,
                        color_space: VectorColorSpace::DeviceRGB,
                    })
                })
                .collect()
        };
        let mut f = Fuel::new(1 << 30, 1 << 40, 64);
        build_page_diff_document(req(0.05, side("a_i", 3.0)?, side("a_r", 3.00002)?)?, &mut f)?;
        Ok((1usize << 40) - f.steps_left())
    };
    let (a, b) = (steps(1000)?, steps(4000)?);
    assert!(b < a * 6, "box-width diff steps n=1000 {a}, n=4000 {b}");
    Ok(())
}

#[test]
fn m04_miter_and_bevel_joins_differ() -> Result<()> {
    let _guard = ALLOC_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
    let c = poly(&[(20.0, 80.0), (20.0, 20.0), (80.0, 20.0)], false)?;
    let r = |j: LineJoin| -> Result<f64> {
        Ok(ink(&draw(
            100.0,
            100.0,
            stroke(c.clone(), 20.0, LineCap::Butt, j),
            &mut fuel(),
        )?))
    };
    let (m, b, rnd) = (
        r(LineJoin::Miter)?,
        r(LineJoin::Bevel)?,
        r(LineJoin::Round)?,
    );
    assert!(
        (m - 2400.0).abs() < 2.0 && (b - 2350.0).abs() < 2.0 && (rnd - 2378.54).abs() < 2.0,
        "miter {m:.2} want 2400, bevel {b:.2} want 2350, round {rnd:.2} want 2378.54"
    );

    let clamped = ink(&draw(
        100.0,
        100.0,
        SceneOp::StrokePath {
            cmds: c,
            stroke_width_pt: 20.0,
            line_cap: LineCap::Butt,
            line_join: LineJoin::Miter,
            miter_limit: 1.2,
            color: vec![0; 3],
            alpha: 1.0,
            transform: Matrix2D::IDENTITY,
        },
        &mut fuel(),
    )?);
    assert!(
        (clamped - 2350.0).abs() < 2.0,
        "tight miter_limit=1.2 should fall back to bevel 2350, got {clamped:.2}"
    );

    let rect = poly(
        &[(20.0, 20.0), (80.0, 20.0), (80.0, 80.0), (20.0, 80.0)],
        true,
    )?;
    let rect_ink = ink(&draw(
        100.0,
        100.0,
        stroke(rect, 20.0, LineCap::Butt, LineJoin::Miter),
        &mut fuel(),
    )?);
    assert!(
        (rect_ink - 4800.0).abs() < 2.0,
        "closed miter rect ink {rect_ink:.2} want 4800"
    );
    Ok(())
}

#[test]
fn m05_opposite_direction_rects_cover_the_shared_pixel() -> Result<()> {
    let _guard = ALLOC_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
    let mut c = poly(&[(2.0, 2.0), (10.5, 2.0), (10.5, 18.0), (2.0, 18.0)], true)?;
    c.extend(poly(
        &[(18.0, 2.0), (10.5, 2.0), (10.5, 18.0), (18.0, 18.0)],
        true,
    )?);
    let s_nz = draw(20.0, 20.0, fill(c.clone(), ClipRule::NonZero), &mut fuel())?;
    let s_eo = draw(20.0, 20.0, fill(c, ClipRule::EvenOdd), &mut fuel())?;
    assert_eq!(s_nz.pixel(10, 10), Some([0; 3]));
    assert_eq!(s_eo.pixel(10, 10), Some([0; 3]));
    Ok(())
}

#[test]
fn m05b_double_rectangle_and_800_collinear_stroke_segments() -> Result<()> {
    let _guard = ALLOC_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
    let single = poly(&[(2.0, 2.0), (10.7, 2.0), (10.7, 18.0), (2.0, 18.0)], true)?;
    let mut doubled = single.clone();
    doubled.extend(single.clone());
    let s1 = draw(20.0, 20.0, fill(single, ClipRule::NonZero), &mut fuel())?;
    let s2 = draw(20.0, 20.0, fill(doubled, ClipRule::NonZero), &mut fuel())?;
    assert_eq!(s1.pixel(10, 10), Some([77, 77, 77]));
    assert_eq!(s2.pixel(10, 10), s1.pixel(10, 10));

    let seg_stroke = |segments: usize| -> Result<RgbSurface> {
        let mut pts = Vec::with_capacity(segments + 1);
        for k in 0..=segments {
            let t = k as f64 / segments as f64;
            pts.push((10.0 + t * 68.0, 20.3 + t * 0.0));
        }
        draw(
            100.0,
            40.0,
            stroke(poly(&pts, false)?, 4.0, LineCap::Butt, LineJoin::Miter),
            &mut fuel(),
        )
    };
    let r1 = seg_stroke(1)?;
    let r80 = seg_stroke(80)?;
    let r800 = seg_stroke(800)?;
    assert!((ink(&r1) - 272.0).abs() < 1.0, "1-seg ink {:.2}", ink(&r1));
    assert!(
        (ink(&r80) - 272.0).abs() < 1.0,
        "80-seg ink {:.2}",
        ink(&r80)
    );
    assert!(
        (ink(&r800) - 272.0).abs() < 1.0,
        "800-seg ink {:.2}",
        ink(&r800)
    );
    let diff = diff_tiles(&r800, &r1, 16, true, &mut fuel())?;
    assert_eq!(diff.metrics.max_channel_delta, 0);
    assert_eq!(diff.metrics.max_delta_e00, Some(0.0));
    Ok(())
}

#[test]
fn m06_segments_after_close_are_drawn() -> Result<()> {
    let _guard = ALLOC_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
    let mut c = poly(&[(5.0, 5.0), (15.0, 5.0), (15.0, 15.0)], true)?;
    c.extend([
        PathCmd::LineTo(p(50.0, 20.0)?),
        PathCmd::LineTo(p(20.0, 50.0)?),
    ]);
    let got = ink(&draw(60.0, 60.0, fill(c, ClipRule::NonZero), &mut fuel())?);
    assert!((got - 2750.0 / 3.0).abs() < 2.0, "ink {got:.2} want 916.67");

    let mut disjoint = poly(&[(5.0, 5.0), (5.0, 1.0), (30.0, 1.0)], true)?;
    disjoint.extend([
        PathCmd::LineTo(p(50.0, 20.0)?),
        PathCmd::LineTo(p(20.0, 50.0)?),
    ]);
    let got_disjoint = ink(&draw(
        60.0,
        60.0,
        fill(disjoint, ClipRule::NonZero),
        &mut fuel(),
    )?);
    assert!(
        (got_disjoint - 950.0).abs() < 2.0,
        "disjoint post-close ink {got_disjoint:.2} want 950"
    );
    Ok(())
}

#[test]
fn m07_letter_at_300_dpi_has_8415000_pixels() -> Result<()> {
    let _guard = ALLOC_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
    let s = RgbSurface::from_page_pt(612.0, 792.0, 300, WHITE, &mut fuel())?;
    assert_eq!(s.data().len() / 3, 8_415_000);
    Ok(())
}

#[test]
fn m08_raster_column_work_is_charged() -> Result<()> {
    let _guard = ALLOC_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
    let (w, n) = (20_000.0, 2000);
    let c: Vec<_> = (0..=n)
        .map(|i| {
            (
                if i % 2 == 1 { w } else { 0.0 },
                f64::from(i) / f64::from(n),
            )
        })
        .collect();
    let mut f = fuel();
    let _ = draw(w, 1.0, fill(poly(&c, true)?, ClipRule::NonZero), &mut f)?;
    let steps = (1usize << 40) - f.steps_left();
    assert!(
        steps >= 40_000_000,
        "charged {steps} steps for 40000000 column visits"
    );
    Ok(())
}

#[test]
fn m09_degenerate_strokes_leave_ink() -> Result<()> {
    let _guard = ALLOC_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
    let r = |c: Vec<PathCmd>, w: f64, cap: LineCap| -> Result<f64> {
        Ok(ink(&draw(
            100.0,
            100.0,
            stroke(c, w, cap, LineJoin::Miter),
            &mut fuel(),
        )?))
    };
    let hair = r(
        poly(&[(10.0, 50.5), (90.0, 50.5)], false)?,
        0.0,
        LineCap::Butt,
    )?;
    let dot = r(
        poly(&[(50.0, 50.0), (50.0, 50.0)], false)?,
        10.0,
        LineCap::Round,
    )?;
    assert!(
        hair > 0.0 && (dot - 78.54).abs() < 2.0,
        "hairline ink {hair}, round dot ink {dot} (want 78.5)"
    );

    let repeated = r(
        poly(
            &[(20.0, 50.0), (20.0, 50.0), (50.0, 50.0), (50.0, 50.0)],
            false,
        )?,
        10.0,
        LineCap::Square,
    )?;
    assert!(
        (repeated - 400.0).abs() < 2.0,
        "repeated endpoint square cap ink {repeated:.2} want 400"
    );

    let collinear_cubic = vec![
        PathCmd::MoveTo(p(10.0, 50.0)?),
        PathCmd::CubicTo(p(120.0, 50.0)?, p(120.0, 50.0)?, p(19.0, 50.0)?),
    ];
    let surf = draw(
        100.0,
        100.0,
        stroke(collinear_cubic, 4.0, LineCap::Butt, LineJoin::Miter),
        &mut fuel(),
    )?;
    assert_eq!(
        surf.pixel(80, 50),
        Some([0, 0, 0]),
        "collinear cubic overshoot must draw past x=19 through x=80"
    );
    Ok(())
}

#[test]
fn m10_different_pixels_is_the_union_of_rgb_and_plates() -> Result<()> {
    let _guard = ALLOC_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
    let rgb = || RgbSurface::new(10, 1, 72, WHITE, &mut fuel());
    let k = || PlateSurface::new(10, 1, 72, vec!["K".into()], &[0], &mut fuel());
    let (mut a, b, pa, mut pb) = (rgb()?, rgb()?, k()?, k()?);
    for x in 0..3 {
        a.set_pixel(x, 0, [0; 3]);
        pb.set_plate_pixel(0, 5 + x, 0, 9);
    }
    let r = compare_pages_raster(&a, &b, Some((&pa, &pb)), 8, false, &mut fuel())?;
    assert_eq!(r.metrics.different_pixels, 6);
    Ok(())
}

fn recover(tol: f64, rendered: Vec<PageAtom>) -> Result<OwnerRecoveryReport> {
    let own = || OwnerId::parse("s");
    let role = SemanticRole::FigureDataSeries;
    let src = || SingleLineIdentifier::parse("ir");
    let inv_bytes = b"owner=s,role=figure_data_series,expected=1".to_vec();
    let inv_digest = Sha256Hex::of_bytes(&inv_bytes);
    let mut q = req(tol, vec![mark("a_0", 0, 10.0)?], vec![])?;
    q.profile = DiffProfile::FigureCover;
    q.include_data_role_scores = true;
    q.pages[0].exact_cover = Some(ExactCoverPartition {
        reference_assignments: vec![],
        input_assignments: vec![AtomCoverAssignment::Explained {
            atom_id: AtomId::parse("a_0")?,
            role,
            owner_id: own()?,
        }],
    });
    q.owner_inventory = Some(OwnerInventory {
        inventory_digest_sha256: inv_digest,
        inventory_source: src()?,
        owners: vec![OwnerInventoryEntry::new(own()?, role, 1)?],
    });
    let d = build_page_diff_document(q, &mut fuel())?;
    let rec_tol = RecoveryTolerancePt::new(tol.min(RecoveryTolerancePt::MAX_PT))?;
    verify_owner_recovery(
        &d,
        &OwnerRenderProvenance {
            inventory_bytes: inv_bytes,
            inventory_source: src()?,
            rendered_owners: vec![OwnerRenderedAtoms {
                owner_id: own()?,
                role,
                page: 1,
                side: ProvenanceSide::Input,
                atoms: rendered,
            }],
        },
        rec_tol,
        &mut fuel(),
    )
}

#[test]
fn m11a_data_point_wrong_by_70_pt_is_not_recovered() -> Result<()> {
    let _guard = ALLOC_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
    assert!(RecoveryTolerancePt::new(72.0).is_err());
    assert!(recover(72.0, vec![mark("a_0", 0, 80.0)?]).is_err());
    Ok(())
}

#[test]
fn m11b_owner_with_999_extra_marks_is_not_recovered() -> Result<()> {
    let _guard = ALLOC_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
    let rendered: Result<Vec<PageAtom>> = (0..1000)
        .map(|k| mark(&format!("a_{k}"), k, 10.0 + k as f64))
        .collect();
    assert!(recover(0.0, rendered?).is_err());
    Ok(())
}

#[test]
fn m12_shift_norm_does_not_depend_on_the_os_libm() -> Result<()> {
    let _guard = ALLOC_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
    let mut bad = 0;
    for k in 1..4000u32 {
        let (dx, dy) = (
            f64::from(k * 7 % 3989) / 1000.0,
            f64::from(k * 13 % 3967) / 1000.0,
        );
        let q = req(
            0.0,
            vec![glyph("a_0", 0, dx, dy, 2.0)?],
            vec![glyph("a_1", 0, 0.0, 0.0, 2.0)?],
        )?;
        let d = build_page_diff_document(q, &mut fuel())?;
        if let LedgerEntry::Moved { shift_norm_pt, .. } = &d.pages[0].ledger[0] {
            bad += u32::from(shift_norm_pt.to_bits() != (dx * dx + dy * dy).sqrt().to_bits());
        }
    }
    assert_eq!(
        bad, 0,
        "shift_norm_pt values that differ from the correctly rounded sqrt form"
    );
    Ok(())
}

#[test]
fn d01_inventory_bytes_hash_and_callback_reject_forged_digest() -> Result<()> {
    let _guard = ALLOC_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
    let own = OwnerId::parse("series_0")?;
    let src = SingleLineIdentifier::parse("chart_ir_v1")?;
    let real_bytes = b"{\"series\":\"series_0\",\"points\":[10.0]}".to_vec();
    let real_digest = Sha256Hex::of_bytes(&real_bytes);

    let mut q_forged = req(0.05, vec![mark("a_0", 0, 10.0)?], vec![])?;
    q_forged.profile = DiffProfile::FigureCover;
    q_forged.include_data_role_scores = true;
    q_forged.pages[0].exact_cover = Some(ExactCoverPartition {
        reference_assignments: vec![],
        input_assignments: vec![AtomCoverAssignment::Explained {
            atom_id: AtomId::parse("a_0")?,
            role: SemanticRole::FigureDataSeries,
            owner_id: own.clone(),
        }],
    });
    q_forged.owner_inventory = Some(OwnerInventory {
        inventory_digest_sha256: sha('9')?,
        inventory_source: src.clone(),
        owners: vec![OwnerInventoryEntry::new(
            own.clone(),
            SemanticRole::FigureDataSeries,
            1,
        )?],
    });
    let forged_doc = build_page_diff_document(q_forged, &mut fuel())?;
    let bad_hash = verify_owner_recovery_from_inventory(
        &forged_doc,
        &real_bytes,
        &src,
        RecoveryTolerancePt::DEFAULT,
        |_req, _f| Ok(vec![mark("a_ren_0", 0, 10.0)?]),
        &mut fuel(),
    );
    assert!(matches!(bad_hash, Err(Error::SemanticViolation { .. })));

    let mut q_real = req(0.05, vec![mark("a_0", 0, 10.0)?], vec![])?;
    q_real.profile = DiffProfile::FigureCover;
    q_real.include_data_role_scores = true;
    q_real.pages[0].exact_cover = Some(ExactCoverPartition {
        reference_assignments: vec![],
        input_assignments: vec![AtomCoverAssignment::Explained {
            atom_id: AtomId::parse("a_0")?,
            role: SemanticRole::FigureDataSeries,
            owner_id: own.clone(),
        }],
    });
    q_real.owner_inventory = Some(OwnerInventory {
        inventory_digest_sha256: real_digest,
        inventory_source: src.clone(),
        owners: vec![OwnerInventoryEntry::new(
            own,
            SemanticRole::FigureDataSeries,
            1,
        )?],
    });
    let real_doc = build_page_diff_document(q_real, &mut fuel())?;

    let empty_err = verify_owner_recovery_from_inventory(
        &real_doc,
        b"",
        &src,
        RecoveryTolerancePt::DEFAULT,
        |_req, _f| Ok(vec![mark("a_ren_0", 0, 10.0)?]),
        &mut fuel(),
    );
    assert!(empty_err.is_err());

    let report = verify_owner_recovery_from_inventory(
        &real_doc,
        &real_bytes,
        &src,
        RecoveryTolerancePt::DEFAULT,
        |_req, _f| Ok(vec![mark("a_ren_0", 0, 10.0)?]),
        &mut fuel(),
    )?;
    assert_eq!(report.verified_explained_input, 1);
    assert_eq!(report.verified_data_role_atoms, 1);
    Ok(())
}

#[test]
fn d02_in_memory_triple_covered_atom_rejected_by_recovery_and_to_json() -> Result<()> {
    let _guard = ALLOC_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
    let own = OwnerId::parse("s")?;
    let src = SingleLineIdentifier::parse("ir")?;
    let inv_bytes = b"owner=s,expected=3".to_vec();
    let inv_digest = Sha256Hex::of_bytes(&inv_bytes);

    let mut q = req(
        0.05,
        vec![
            mark("a_0", 0, 10.0)?,
            mark("a_1", 1, 20.0)?,
            mark("a_2", 2, 30.0)?,
        ],
        vec![],
    )?;
    q.profile = DiffProfile::FigureCover;
    q.include_data_role_scores = true;
    q.pages[0].exact_cover = Some(ExactCoverPartition {
        reference_assignments: vec![],
        input_assignments: vec![
            AtomCoverAssignment::Explained {
                atom_id: AtomId::parse("a_0")?,
                role: SemanticRole::FigureDataSeries,
                owner_id: own.clone(),
            },
            AtomCoverAssignment::Explained {
                atom_id: AtomId::parse("a_1")?,
                role: SemanticRole::FigureDataSeries,
                owner_id: own.clone(),
            },
            AtomCoverAssignment::Explained {
                atom_id: AtomId::parse("a_2")?,
                role: SemanticRole::FigureDataSeries,
                owner_id: own.clone(),
            },
        ],
    });
    q.owner_inventory = Some(OwnerInventory {
        inventory_digest_sha256: inv_digest,
        inventory_source: src.clone(),
        owners: vec![OwnerInventoryEntry::new(
            own.clone(),
            SemanticRole::FigureDataSeries,
            3,
        )?],
    });
    let mut doc = build_page_diff_document(q, &mut fuel())?;
    let dup = AtomCoverAssignment::Explained {
        atom_id: AtomId::parse("a_0")?,
        role: SemanticRole::FigureDataSeries,
        owner_id: own.clone(),
    };
    doc.pages[0].exact_cover.input_assignments = vec![dup.clone(), dup.clone(), dup];

    let prov = OwnerRenderProvenance {
        inventory_bytes: inv_bytes,
        inventory_source: src,
        rendered_owners: vec![OwnerRenderedAtoms {
            owner_id: own,
            role: SemanticRole::FigureDataSeries,
            page: 1,
            side: ProvenanceSide::Input,
            atoms: vec![
                mark("a_r0", 0, 10.0)?,
                mark("a_r1", 1, 10.0)?,
                mark("a_r2", 2, 10.0)?,
            ],
        }],
    };
    assert!(matches!(
        verify_owner_recovery(&doc, &prov, RecoveryTolerancePt::DEFAULT, &mut fuel()),
        Err(Error::SemanticViolation { .. })
    ));
    assert!(matches!(
        to_json(&doc, &mut fuel()),
        Err(Error::SemanticViolation { .. })
    ));
    Ok(())
}

#[test]
fn d03_clipped_and_occluded_not_drops_matched_share_and_flags_visibility() -> Result<()> {
    let _guard = ALLOC_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
    let word = |id: &str, order: u64, x: f64, text: &str, clip: Option<&str>| -> Result<PageAtom> {
        let clip_id = match clip {
            Some(c) => Some(AtomId::parse(c)?),
            None => None,
        };
        Ok(PageAtom::GlyphRun {
            atom_id: AtomId::parse(id)?,
            paint_order: order,
            bbox_pt: Bbox::new(x, 20.0, x + 20.0, 32.0)?,
            clip_id,
            transform: None,
            text: text.to_string(),
            font_id: SingleLineIdentifier::parse("F")?,
            font_size_pt: 12.0,
            origin_pt: p(x, 22.0)?,
            advance_pt: 20.0,
            outline_digest_sha256: sha('b')?,
            glyph_count: text.len() as u64,
        })
    };

    let hide_clip = PageAtom::Clip {
        atom_id: AtomId::parse("a_in_0")?,
        paint_order: 0,
        bbox_pt: Bbox::new(0.0, 0.0, 5.0, 5.0)?,
        clip_id: None,
        transform: None,
        clip_rule: ClipRule::NonZero,
        path_digest_sha256: sha('c')?,
    };
    let in_clipped = vec![
        hide_clip,
        word("a_in_1", 1, 10.0, "Do", None)?,
        word("a_in_2", 2, 40.0, "not", Some("a_in_0"))?,
        word("a_in_3", 3, 70.0, "pay", None)?,
    ];
    let ref_visible = vec![
        word("a_ref_0", 0, 10.0, "Do", None)?,
        word("a_ref_1", 1, 40.0, "not", None)?,
        word("a_ref_2", 2, 70.0, "pay", None)?,
    ];
    let res_clip = diff_page_atoms(
        &in_clipped,
        &ref_visible,
        TolerancePt::ZERO,
        &MatcherRules::default(),
        &mut fuel(),
    )?;
    assert_eq!(res_clip.summary.same_count, 2);
    assert_eq!(res_clip.summary.reference_only_count, 1);
    assert!(res_clip.visibility.clip_mismatches >= 1);
    assert!(res_clip.visibility.clipped_out_atoms >= 1);

    let opaque_box = |id: &str, order: u64| -> Result<PageAtom> {
        Ok(PageAtom::VectorPath {
            atom_id: AtomId::parse(id)?,
            paint_order: order,
            bbox_pt: Bbox::new(38.0, 18.0, 65.0, 35.0)?,
            clip_id: None,
            transform: None,
            paint_op: PathPaintOp::FillNonZero,
            segment_count: 4,
            path_digest_sha256: sha('d')?,
            color_space: VectorColorSpace::DeviceRGB,
        })
    };
    let in_occluded = vec![
        word("a_in_0", 0, 10.0, "Do", None)?,
        word("a_in_1", 1, 40.0, "not", None)?,
        opaque_box("a_in_2", 2)?,
        word("a_in_3", 3, 70.0, "pay", None)?,
    ];
    let ref_under = vec![
        word("a_ref_0", 0, 10.0, "Do", None)?,
        opaque_box("a_ref_1", 1)?,
        word("a_ref_2", 2, 40.0, "not", None)?,
        word("a_ref_3", 3, 70.0, "pay", None)?,
    ];
    let doc_occ = build_page_diff_document(
        req(0.0, in_occluded.clone(), ref_under.clone())?,
        &mut fuel(),
    )?;
    assert!(
        doc_occ.redraw_metrics.matched_atom_share < 1.0,
        "occluded 'not' must not produce matched_atom_share == 1.0"
    );
    let res_occ = diff_page_atoms(
        &in_occluded,
        &ref_under,
        TolerancePt::ZERO,
        &MatcherRules::default(),
        &mut fuel(),
    )?;
    assert!(res_occ.visibility.paint_order_inversions >= 1);
    assert!(res_occ.visibility.occluded_text_atoms >= 1);
    let audited = audit_page_visibility(&doc_occ.pages[0], &mut fuel())?;
    assert!(audited.hazards.iter().any(|h| matches!(
        h.kind,
        VisibilityHazardKind::PaintOrderOcclusion | VisibilityHazardKind::AddedOccluder
    )));
    Ok(())
}

#[test]
fn d04_maximum_matching_eliminates_greedy_false_moves_and_order_dependence() -> Result<()> {
    let _guard = ALLOC_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
    let d = build_page_diff_document(
        req(
            0.05,
            vec![mark("a_i0", 0, 0.00)?, mark("a_i1", 1, 0.02)?],
            vec![mark("a_r0", 0, 0.01)?, mark("a_r1", 1, -0.04)?],
        )?,
        &mut fuel(),
    )?;
    assert_eq!(d.pages[0].summary.same_count, 2);
    assert_eq!(d.pages[0].summary.moved_count, 0);

    let chain_in = vec![
        mark("a_ci0", 0, 0.00)?,
        mark("a_ci1", 1, 0.06)?,
        mark("a_ci2", 2, 0.12)?,
        mark("a_ci3", 3, 0.18)?,
        mark("a_ci4", 4, 0.24)?,
        mark("a_ci5", 5, 0.30)?,
    ];
    let chain_ref = vec![
        mark("a_cr0", 0, 0.04)?,
        mark("a_cr1", 1, 0.10)?,
        mark("a_cr2", 2, 0.16)?,
        mark("a_cr3", 3, 0.22)?,
        mark("a_cr4", 4, 0.28)?,
        mark("a_cr5", 5, 0.34)?,
    ];
    let chain_doc = build_page_diff_document(req(0.05, chain_in, chain_ref)?, &mut fuel())?;
    assert_eq!(chain_doc.pages[0].summary.same_count, 6);
    assert_eq!(chain_doc.pages[0].summary.moved_count, 0);

    let mut seed = 0x1234_5678_9abc_def0u64;
    let mut next_x = || -> f64 {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        let v = ((seed >> 33) % 200) as i64 - 100;
        v as f64 / 1000.0
    };
    let perms: [[usize; 4]; 24] = [
        [0, 1, 2, 3],
        [0, 1, 3, 2],
        [0, 2, 1, 3],
        [0, 2, 3, 1],
        [0, 3, 1, 2],
        [0, 3, 2, 1],
        [1, 0, 2, 3],
        [1, 0, 3, 2],
        [1, 2, 0, 3],
        [1, 2, 3, 0],
        [1, 3, 0, 2],
        [1, 3, 2, 0],
        [2, 0, 1, 3],
        [2, 0, 3, 1],
        [2, 1, 0, 3],
        [2, 1, 3, 0],
        [2, 3, 0, 1],
        [2, 3, 1, 0],
        [3, 0, 1, 2],
        [3, 0, 2, 1],
        [3, 1, 0, 2],
        [3, 1, 2, 0],
        [3, 2, 0, 1],
        [3, 2, 1, 0],
    ];
    let mut suboptimal = 0u32;
    let mut order_diff = 0u32;
    for _ in 0..500u32 {
        let ix = [next_x(), next_x(), next_x(), next_x()];
        let rx = [next_x(), next_x(), next_x(), next_x()];
        let mut opt_same = 0u64;
        for perm in perms {
            let mut c = 0u64;
            for i in 0..4 {
                if ((ix[i] - rx[perm[i]]).abs() * 1000.0).round() <= 50.0 {
                    c += 1;
                }
            }
            if c > opt_same {
                opt_same = c;
            }
        }
        let in_fwd: Result<Vec<_>> = (0..4)
            .map(|i| mark(&format!("a_i{i}"), i as u64, ix[i]))
            .collect();
        let ref_fwd: Result<Vec<_>> = (0..4)
            .map(|i| mark(&format!("a_r{i}"), i as u64, rx[i]))
            .collect();
        let in_rev: Result<Vec<_>> = (0..4)
            .map(|i| mark(&format!("a_i{i}"), i as u64, ix[3 - i]))
            .collect();
        let ref_rev: Result<Vec<_>> = (0..4)
            .map(|i| mark(&format!("a_r{i}"), i as u64, rx[3 - i]))
            .collect();
        let r1 = diff_page_atoms(
            &in_fwd?,
            &ref_fwd?,
            TolerancePt::new(0.05)?,
            &MatcherRules::default(),
            &mut fuel(),
        )?;
        let r2 = diff_page_atoms(
            &in_rev?,
            &ref_rev?,
            TolerancePt::new(0.05)?,
            &MatcherRules::default(),
            &mut fuel(),
        )?;
        if r1.summary.same_count < opt_same {
            suboptimal += 1;
        }
        if r1.summary.same_count != r2.summary.same_count {
            order_diff += 1;
        }
    }
    assert_eq!(suboptimal, 0, "suboptimal same_count groups");
    assert_eq!(order_diff, 0, "paint-order-dependent groups");
    Ok(())
}

#[test]
fn d05_stroke_width_under_non_uniform_scale_is_exact() -> Result<()> {
    let _guard = ALLOC_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
    let op = SceneOp::StrokePath {
        cmds: poly(&[(1.0, 500.0), (9.0, 500.0)], false)?,
        stroke_width_pt: 4.0,
        line_cap: LineCap::Butt,
        line_join: LineJoin::Miter,
        miter_limit: DEFAULT_MITER_LIMIT,
        color: vec![0; 3],
        alpha: 1.0,
        transform: Matrix2D::new([10.0, 0.0, 0.0, 0.1, 0.0, 0.0])?,
    };
    let got = ink(&draw(100.0, 100.0, op, &mut fuel())?);
    assert!(
        (got - 32.0).abs() < 1.0,
        "non-uniform scale stroke ink {got:.2} want 32.0"
    );
    Ok(())
}

#[test]
fn d06_huge_coordinates_fail_cleanly_and_1e6_draws_full_page() -> Result<()> {
    let _guard = ALLOC_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
    let big_ok = poly(&[(-1e6, -1e6), (1e6, -1e6), (1e6, 1e6), (-1e6, 1e6)], true)?;
    let ok_ink = ink(&draw(
        20.0,
        20.0,
        fill(big_ok, ClipRule::NonZero),
        &mut fuel(),
    )?);
    assert!(
        (ok_ink - 400.0).abs() < 0.5,
        "1e6 covering rect ink {ok_ink:.2} want 400"
    );

    for extreme in [1e15, 1e30] {
        let huge = poly(
            &[
                (-extreme, -extreme),
                (extreme, -extreme),
                (extreme, extreme),
                (-extreme, extreme),
            ],
            true,
        )?;
        let res = draw(20.0, 20.0, fill(huge, ClipRule::NonZero), &mut fuel());
        assert!(
            matches!(res, Err(Error::RasterError { .. })),
            "coordinate {extreme:e} must return RasterError, not draw empty page"
        );
    }
    Ok(())
}

#[test]
fn d07_downscaled_image_preserves_every_source_pixel() -> Result<()> {
    let _guard = ALLOC_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
    let base_pixels = vec![255u8; 64 * 64 * 3];
    let render_img = |pixels: Vec<u8>| -> Result<RgbSurface> {
        draw(
            8.0,
            8.0,
            SceneOp::RasterBlit {
                bbox_pt: Bbox::new(0.0, 0.0, 8.0, 8.0)?,
                transform: Matrix2D::IDENTITY,
                src_width: 64,
                src_height: 64,
                src_channels: 3,
                pixels,
            },
            &mut fuel(),
        )
    };
    let base_surf = render_img(base_pixels.clone())?;
    let mut invisible = 0u32;
    for sy in 0..8usize {
        for sx in 0..8usize {
            let mut mutated = base_pixels.clone();
            let off = ((16 + sy) * 64 + (24 + sx)) * 3;
            mutated[off] = 0;
            mutated[off + 1] = 0;
            mutated[off + 2] = 0;
            let s = render_img(mutated)?;
            if s == base_surf {
                invisible += 1;
            }
        }
    }
    assert_eq!(invisible, 0, "invisible source pixel positions out of 64");
    Ok(())
}

#[test]
fn d08_owner_recovery_scales_n_log_n_for_many_owners() -> Result<()> {
    let _guard = ALLOC_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
    let run_owners = |n: u64| -> Result<usize> {
        let src = SingleLineIdentifier::parse("scatter_ir")?;
        let inv_bytes = format!("owners={n}").into_bytes();
        let inv_digest = Sha256Hex::of_bytes(&inv_bytes);
        let mut atoms = Vec::with_capacity(n as usize);
        let mut assigns = Vec::with_capacity(n as usize);
        let mut inv_entries = Vec::with_capacity(n as usize);
        let mut rendered_groups = Vec::with_capacity(n as usize);
        for k in 0..n {
            let a = mark(&format!("a_{k}"), k, k as f64 * 4.0)?;
            let oid = OwnerId::parse(&format!("pt/{k}"))?;
            assigns.push(AtomCoverAssignment::Explained {
                atom_id: AtomId::parse(&format!("a_{k}"))?,
                role: SemanticRole::FigureDataSeries,
                owner_id: oid.clone(),
            });
            inv_entries.push(OwnerInventoryEntry::new(
                oid.clone(),
                SemanticRole::FigureDataSeries,
                1,
            )?);
            rendered_groups.push(OwnerRenderedAtoms {
                owner_id: oid,
                role: SemanticRole::FigureDataSeries,
                page: 1,
                side: ProvenanceSide::Input,
                atoms: vec![a.clone()],
            });
            atoms.push(a);
        }
        let mut q = req(0.05, atoms, vec![])?;
        q.profile = DiffProfile::FigureCover;
        q.include_data_role_scores = true;
        q.pages[0].exact_cover = Some(ExactCoverPartition {
            input_assignments: assigns,
            reference_assignments: vec![],
        });
        q.owner_inventory = Some(OwnerInventory {
            inventory_digest_sha256: inv_digest,
            inventory_source: src.clone(),
            owners: inv_entries,
        });
        let doc = build_page_diff_document(q, &mut fuel())?;
        let prov = OwnerRenderProvenance {
            inventory_bytes: inv_bytes,
            inventory_source: src,
            rendered_owners: rendered_groups,
        };
        let mut f = Fuel::new(1 << 30, 1 << 40, 64);
        let rep = verify_owner_recovery(&doc, &prov, RecoveryTolerancePt::DEFAULT, &mut f)?;
        assert_eq!(rep.verified_explained_input, n);
        Ok((1usize << 40) - f.steps_left())
    };
    let (s1, s4) = (run_owners(1000)?, run_owners(4000)?);
    assert!(s4 < s1 * 6, "owner recovery steps n=1000 {s1}, n=4000 {s4}");
    Ok(())
}

#[test]
fn minor1_ciede2000_handles_nan_inf_and_1e60_without_returning_zero() {
    let _guard = ALLOC_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
    let zero = LabColor {
        l: 0.0,
        a: 0.0,
        b: 0.0,
    };
    assert!(
        ciede2000(
            LabColor {
                l: f64::NAN,
                a: 0.0,
                b: 0.0
            },
            zero
        )
        .is_nan()
    );
    assert!(
        ciede2000(
            LabColor {
                l: f64::INFINITY,
                a: 0.0,
                b: 0.0
            },
            zero
        )
        .is_nan()
    );
    let huge = ciede2000(
        LabColor {
            l: 0.0,
            a: 1e60,
            b: 0.0,
        },
        zero,
    );
    assert!(
        huge.is_finite() && huge > 10.0,
        "1e60 color difference must not return 0.0, got {huge}"
    );
}

#[test]
fn minor2_plate_surface_charges_fuel_before_scanning_names() {
    let _guard = ALLOC_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
    let names: Vec<String> = (0..8000).map(|i| format!("P{i}")).collect();
    let bg = vec![0u8; 8000];
    let mut tiny = Fuel::new(1 << 20, 3, 16);
    let err = PlateSurface::new(1, 1, 72, names, &bg, &mut tiny);
    assert!(matches!(
        err,
        Err(Error::Budget(BudgetError::StepsExhausted))
    ));
}

#[test]
fn minor4_json_integer_form_and_underflow_parity() -> Result<()> {
    let _guard = ALLOC_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
    let q = req(0.0, vec![], vec![])?;
    let base = to_json(&build_page_diff_document(q, &mut fuel())?, &mut fuel())?;

    let with_int_forms = base
        .replacen("\"page_count\":1", "\"page_count\":1.0", 1)
        .replacen("\"same_count\":0", "\"same_count\":-0", 1)
        .replacen("\"page\":1", "\"page\":1e0", 1);
    from_json_verified(with_int_forms.as_bytes(), &mut fuel())?;

    let with_underflow = base.replacen("\"tolerance_pt\":0.0", "\"tolerance_pt\":1e-401", 1);
    from_json_verified(with_underflow.as_bytes(), &mut fuel())?;

    let bad_frac = base.replacen("\"page_count\":1", "\"page_count\":1.5", 1);
    assert!(from_json_verified(bad_frac.as_bytes(), &mut fuel()).is_err());
    let bad_tiny_int = base.replacen("\"same_count\":0", "\"same_count\":1e-401", 1);
    assert!(from_json_verified(bad_tiny_int.as_bytes(), &mut fuel()).is_err());
    Ok(())
}

#[test]
fn minor5_error_messages_escape_control_characters() {
    let _guard = ALLOC_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
    let payloads = [
        "{\"bad\\nkey\\r\\u0000\\u001b\": 1}",
        "{\"schema\":\"bad\\nschema\"}",
        "{\"schema\":\"weavon.page_diff\",\"schema_version\":\"1.0\",\"profile\":\"bad\\nprofile\"}",
    ];
    for payload in payloads {
        let err = from_json_verified(payload.as_bytes(), &mut fuel());
        assert!(err.is_err());
        if let Err(e) = err {
            let msg = e.to_string();
            assert!(
                !msg.chars().any(|c| c.is_control()),
                "raw control character leaked into error message: {msg:?}"
            );
        }
    }
}

#[test]
fn moving_inside_a_page_clip_preserves_ink_until_the_edge() -> Result<()> {
    let _guard = ALLOC_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
    let page = |x| -> Result<Vec<PageAtom>> {
        let mut atoms = vec![PageAtom::Clip {
            atom_id: AtomId::parse("a_clip")?,
            paint_order: 0,
            bbox_pt: Bbox::new(0., 0., 612., 792.)?,
            clip_id: None,
            transform: None,
            clip_rule: ClipRule::NonZero,
            path_digest_sha256: sha('c')?,
        }];
        for i in 1..=5 {
            let mut word = glyph(&format!("a_{i}"), i, x, 10. * i as f64, 2.)?;
            if let PageAtom::GlyphRun { clip_id, .. } = &mut word {
                *clip_id = Some(AtomId::parse("a_clip")?);
            }
            atoms.push(word);
        }
        Ok(atoms)
    };
    for (x, tol, same, moved, lost) in [
        (73., 0.05, 1, 5, 0),
        (73., 0., 1, 5, 0),
        (72.03, 0.05, 6, 0, 0),
        (611., 0.05, 1, 0, 5),
        (613., 0.05, 1, 0, 5),
    ] {
        let m = diff_page_atoms(
            &page(x)?,
            &page(72.)?,
            TolerancePt::new(tol)?,
            &MatcherRules::default(),
            &mut fuel(),
        )?;
        let s = m.summary;
        assert_eq!(
            (
                s.same_count,
                s.moved_count,
                s.input_only_count,
                s.reference_only_count
            ),
            (same, moved, lost, lost)
        );
    }
    let result = diff_page_atoms(
        &page(-0.0000005)?,
        &page(0.)?,
        TolerancePt::new(0.05)?,
        &MatcherRules::default(),
        &mut fuel(),
    )?;
    assert_eq!(result.summary.input_only_count, 5);
    Ok(())
}

#[test]
fn changed_fill_only_obscures_text_below_it_with_positive_overlap() -> Result<()> {
    let _guard = ALLOC_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
    for (above, x, lost) in [(true, 0., 1), (false, 0., 0), (true, 2., 0)] {
        let page = |color| -> Result<Vec<PageAtom>> {
            let text = glyph("a_word", u64::from(!above), 0., 11., 2.)?;
            let mut fill = mark("a_fill", u64::from(above), x)?;
            if let PageAtom::VectorPath {
                path_digest_sha256, ..
            } = &mut fill
            {
                *path_digest_sha256 = sha(color)?;
            }
            Ok(if above {
                vec![text, fill]
            } else {
                vec![fill, text]
            })
        };
        for (left, right) in [('a', 'b'), ('b', 'a')] {
            let m = diff_page_atoms(
                &page(left)?,
                &page(right)?,
                TolerancePt::ZERO,
                &MatcherRules::default(),
                &mut fuel(),
            )?;
            assert_eq!(m.summary.same_count, 1 - lost);
            assert_eq!(m.summary.input_only_count, 1 + lost);
            assert_eq!(m.summary.reference_only_count, 1 + lost);
        }
    }
    Ok(())
}

#[test]
fn changed_fill_skips_disjoint_lines_and_columns() -> Result<()> {
    let _guard = ALLOC_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
    for (n, columns) in [(8000, 1), (100_000, 100)] {
        let mut a = (0..n)
            .map(|i| {
                glyph(
                    &format!("a_{i}"),
                    i,
                    (i % columns) as f64 * 4.,
                    20. + (i / columns) as f64 * 12.,
                    2.,
                )
            })
            .collect::<Result<Vec<_>>>()?;
        a.push(mark("a_fill", n, 0.)?);
        let mut b = a.clone();
        if let PageAtom::VectorPath {
            path_digest_sha256, ..
        } = &mut b[n as usize]
        {
            *path_digest_sha256 = sha('b')?;
        }
        let mut f = Fuel::new(64 * 1024 * 1024, 50_000_000, 64);
        let m = diff_page_atoms(
            &a,
            &b,
            TolerancePt::new(0.05)?,
            &MatcherRules::default(),
            &mut f,
        )?;
        println!(
            "{n} glyphs and one changed fill used {} steps",
            50_000_000 - f.steps_left()
        );
        assert_eq!(
            (
                m.summary.same_count,
                m.summary.input_only_count,
                m.summary.reference_only_count
            ),
            (n, 1, 1)
        );
    }
    Ok(())
}

#[test]
fn exact_pairs_can_be_reassigned_across_a_large_page() -> Result<()> {
    let _guard = ALLOC_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
    let side = |sign: i64| {
        (0..258)
            .map(|i| {
                let x = ((i / 2) * 200 + sign * (i % 2)) as f64 / 20.;
                mark(&format!("a_{i}"), i as u64, x)
            })
            .collect::<Result<Vec<_>>>()
    };
    let m = diff_page_atoms(
        &side(1)?,
        &side(-1)?,
        TolerancePt::new(0.05)?,
        &MatcherRules::default(),
        &mut fuel(),
    )?;
    assert_eq!((m.summary.same_count, m.summary.moved_count), (258, 0));
    Ok(())
}

#[test]
fn owner_recovery_can_reassign_the_whole_series() -> Result<()> {
    let _guard = ALLOC_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
    let series = |start| {
        (0..300)
            .map(|i| mark(&format!("a_{i}"), i, (i + start) as f64 / 20.))
            .collect::<Result<Vec<_>>>()
    };
    let mut q = req(0.05, series(1u64)?, vec![])?;
    let role = SemanticRole::FigureDataSeries;
    let owner_id = OwnerId::parse("s")?;
    let inventory_source = SingleLineIdentifier::parse("series")?;
    let inventory_bytes = b"series".to_vec();
    q.profile = DiffProfile::FigureCover;
    q.pages[0].exact_cover = Some(ExactCoverPartition {
        input_assignments: q.pages[0]
            .input_atoms
            .iter()
            .map(|a| AtomCoverAssignment::Explained {
                atom_id: a.atom_id().clone(),
                role,
                owner_id: owner_id.clone(),
            })
            .collect(),
        reference_assignments: vec![],
    });
    q.owner_inventory = Some(OwnerInventory {
        inventory_digest_sha256: Sha256Hex::of_bytes(&inventory_bytes),
        inventory_source: inventory_source.clone(),
        owners: vec![OwnerInventoryEntry::new(owner_id.clone(), role, 300)?],
    });
    let doc = build_page_diff_document(q, &mut fuel())?;
    let prov = OwnerRenderProvenance {
        inventory_bytes,
        inventory_source,
        rendered_owners: vec![OwnerRenderedAtoms {
            owner_id,
            role,
            page: 1,
            side: ProvenanceSide::Input,
            atoms: series(0)?,
        }],
    };
    let report = verify_owner_recovery(&doc, &prov, RecoveryTolerancePt::DEFAULT, &mut fuel())?;
    assert_eq!(report.verified_explained_input, 300);
    Ok(())
}

#[test]
fn decimal_schema_bounds_precede_binary_rounding() -> Result<()> {
    let _guard = ALLOC_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
    let doc = build_page_diff_document(req(0., vec![], vec![])?, &mut fuel())?;
    let json = to_json(&doc, &mut fuel())?;
    let tiny = json.replace("\"page_width_pt\":612.0", "\"page_width_pt\":1e-401");
    assert_ne!(json, tiny);
    let parsed = from_json_verified(tiny.as_bytes(), &mut fuel())?;
    from_json_verified(to_json(&parsed, &mut fuel())?.as_bytes(), &mut fuel())?;
    for bad in ["72.00000000000000000001", "-1e-401"] {
        let changed = json.replace("\"tolerance_pt\":0.0", &format!("\"tolerance_pt\":{bad}"));
        assert!(from_json_verified(changed.as_bytes(), &mut fuel()).is_err());
    }
    let page = req(
        0.,
        vec![glyph("a_i", 0, 0., 0., 2.)?],
        vec![glyph("a_r", 0, 0., 0., 2.)?],
    )?;
    let canonical = to_json(&build_page_diff_document(page, &mut fuel())?, &mut fuel())?;
    let tiny_tol = canonical.replace("\"tolerance_pt\":0.0", "\"tolerance_pt\":1e-401");
    assert_ne!(canonical, tiny_tol);
    validate_json(tiny_tol.as_bytes(), &mut fuel())?;
    let changed = tiny_tol.replacen("\"advance_pt\":2.0", "\"advance_pt\":2.0000001", 1);
    assert_ne!(tiny_tol, changed);
    assert!(validate_json(changed.as_bytes(), &mut fuel()).is_err());
    Ok(())
}

#[test]
fn encoder_rejects_inconsistent_metrics_and_paired_geometry() -> Result<()> {
    let _guard = ALLOC_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
    let doc = build_page_diff_document(
        req(0.05, vec![mark("a_i", 0, 40.)?], vec![mark("a_r", 0, 0.)?])?,
        &mut fuel(),
    )?;
    for k in 0..4 {
        let mut bad = doc.clone();
        match k {
            0 => bad.redraw_metrics.matched_atom_share = 1.,
            1 => bad.semantic_scores.explained_share_input = 1.,
            2 => bad.redraw_metrics.max_shift_pt = 0.,
            _ => {
                bad.pages[0].ledger[0] = LedgerEntry::Same {
                    atom_kind: AtomKind::VectorPath,
                    input_atom_id: AtomId::parse("a_i")?,
                    reference_atom_id: AtomId::parse("a_r")?,
                    shift_pt: p(0., 0.)?,
                    shift_norm_pt: 0.,
                };
                bad.pages[0].summary.moved_count = 0;
                bad.pages[0].summary.same_count = 1;
                bad.pages[0].summary.max_shift_pt = 0.;
                bad.redraw_metrics.moved_atoms = 0;
                bad.redraw_metrics.same_atoms = 1;
                bad.redraw_metrics.matched_atom_share = 1.;
                bad.redraw_metrics.max_shift_pt = 0.;
            }
        }
        assert!(to_json(&bad, &mut fuel()).is_err(), "case {k}");
    }
    Ok(())
}

#[test]
fn raster_summary_round_trips_within_wire_tolerance() -> Result<()> {
    let _guard = ALLOC_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
    let mut q = req(0., vec![], vec![])?;
    q.pages[0].raster = Some(PageRasterMetrics {
        dpi: 72,
        total_pixels: 1,
        different_pixels: 0,
        max_channel_delta: 0,
        max_delta_e00: Some(0.),
        plate_mismatches: None,
    });
    let raw = to_json(&build_page_diff_document(q, &mut fuel())?, &mut fuel())?;
    let changed = raw.replacen("\"max_delta_e00\":0.0", "\"max_delta_e00\":1e-9", 1);
    assert_ne!(raw, changed);
    let parsed = from_json_verified(changed.as_bytes(), &mut fuel())?;
    from_json_verified(to_json(&parsed, &mut fuel())?.as_bytes(), &mut fuel())?;
    Ok(())
}

#[test]
fn thin_black_strokes_leave_a_visible_channel_step() -> Result<()> {
    let _guard = ALLOC_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
    for w in [0.000001, 0.0019] {
        let cmds = poly(&[(2., 5.5), (18., 5.5)], false)?;
        let s = draw(
            20.,
            10.,
            stroke(cmds, w, LineCap::Butt, LineJoin::Bevel),
            &mut fuel(),
        )?;
        assert!(ink(&s) > 0.);
    }
    Ok(())
}

#[test]
fn deep_page_clips_share_their_resolved_bounds() -> Result<()> {
    let _guard = ALLOC_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
    let mut side = vec![];
    let mut parent = None;
    for i in 0..1000 {
        let id = AtomId::parse(&format!("a_{i}"))?;
        side.push(PageAtom::Clip {
            atom_id: id.clone(),
            paint_order: i,
            bbox_pt: Bbox::new(0., 0., 600., 800.)?,
            clip_id: parent,
            transform: None,
            clip_rule: ClipRule::NonZero,
            path_digest_sha256: sha('a')?,
        });
        parent = Some(id);
    }
    for i in 1000..2000 {
        let mut g = glyph(&format!("a_{i}"), i, 30., 40., 2.)?;
        if let PageAtom::GlyphRun { clip_id, .. } = &mut g {
            *clip_id = parent.clone();
        }
        side.push(g);
    }
    let mut f = Fuel::new(64 << 20, 500_000, 64);
    let result = diff_page_atoms(
        &side,
        &side,
        TolerancePt::ZERO,
        &MatcherRules::default(),
        &mut f,
    )?;
    assert_eq!(result.summary.same_count, 2000);
    println!("nested clips used {} steps", 500_000 - f.steps_left());
    Ok(())
}

#[test]
fn shifted_coincident_marks_and_near_boundary_advances_fit_the_budget() -> Result<()> {
    let _guard = ALLOC_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
    for (n, coincident) in [(8000, true), (2000, false)] {
        let page = |b: bool| {
            (0..n)
                .map(|i| {
                    let id = format!("a_{i}");
                    if coincident {
                        mark(&id, i, if b { 0.01 } else { 0. })
                    } else {
                        glyph(&id, i, i as f64 * 4., 10., if b { 2.000001005 } else { 2. })
                    }
                })
                .collect::<Result<Vec<_>>>()
        };
        let mut f = Fuel::new(64 << 20, 2_000_000, 64);
        let result = diff_page_atoms(
            &page(false)?,
            &page(true)?,
            TolerancePt::new(0.05)?,
            &MatcherRules::default(),
            &mut f,
        )?;
        assert_eq!(result.summary.same_count, if coincident { n } else { 0 });
        assert_eq!(
            result.summary.input_only_count,
            if coincident { 0 } else { n }
        );
        println!(
            "n={n} coincident={coincident} steps={}",
            2_000_000 - f.steps_left()
        );
    }
    Ok(())
}

#[test]
fn wire_counts_preserve_order_and_equality_beyond_u64() -> Result<()> {
    let _guard = ALLOC_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
    let q = req(
        0.,
        vec![glyph("a_i", 0, 0., 0., 2.)?],
        vec![glyph("a_r", 0, 0., 0., 2.)?],
    )?;
    let raw = to_json(&build_page_diff_document(q, &mut fuel())?, &mut fuel())?;
    let wider = raw.replace("\"glyph_count\":1", "\"glyph_count\":100000000000000000000");
    assert_ne!(raw, wider);
    validate_json(wider.as_bytes(), &mut fuel())?;
    assert!(from_json_verified(wider.as_bytes(), &mut fuel()).is_err());
    let unequal = wider.replacen("100000000000000000000", "100000000000000000001", 1);
    assert!(validate_json(unequal.as_bytes(), &mut fuel()).is_err());
    let subset = wider
        .replace("\"page_count\":1", "\"page_count\":1e20")
        .replace("\"pages\":[", "\"page_subset\":[1e20],\"pages\":[")
        .replace("\"page\":1,", "\"page\":1e20,");
    validate_json(subset.as_bytes(), &mut fuel())?;
    assert!(
        validate_json(
            subset
                .replace("\"page_count\":1e20", "\"page_count\":99999999999999999999")
                .as_bytes(),
            &mut fuel()
        )
        .is_err()
    );
    Ok(())
}
