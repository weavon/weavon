use weavon_base::{BudgetError, Fuel};
use weavon_page_diff::{
    AtomCoverAssignment, AtomId, Bbox, ClipRule, CoordOrigin, DEFAULT_MITER_LIMIT,
    DiffBuildRequest, DiffProfile, DocumentPin, Error, ExactCoverPartition, LabColor, LedgerEntry,
    LineCap, LineJoin, MatcherRules, Matrix2D, OwnerId, OwnerInventory, OwnerInventoryEntry,
    OwnerRenderProvenance, OwnerRenderedAtoms, PageAtom, PageInput, PageViewport, PathCmd,
    PathPaintOp, PlateSurface, Point2D, ProvenanceSide, RecoveryTolerancePt, ResidualReason,
    RgbSurface, SceneOp, SemanticRole, Sha256Hex, SingleLineIdentifier, TolerancePt,
    VectorColorSpace, build_page_diff_document, build_visual_only_cover, ciede2000,
    compare_pages_raster, compare_plates, diff_page_atoms, diff_tiles, render_scene_plates,
    render_scene_rgb, srgb_delta_e00, verify_owner_recovery,
};

fn test_fuel() -> Fuel {
    Fuel::new(128 * 1024 * 1024, 100_000_000, 64)
}

fn sha(ch: char) -> Result<Sha256Hex, Error> {
    let s: String = core::iter::repeat_n(ch, 64).collect();
    Sha256Hex::parse(&s)
}

fn make_glyph(
    id: &str,
    order: u64,
    ox: f64,
    oy: f64,
    text: &str,
    font: &SingleLineIdentifier,
    outline: Sha256Hex,
) -> Result<PageAtom, Error> {
    Ok(PageAtom::GlyphRun {
        atom_id: AtomId::parse(id)?,
        paint_order: order,
        bbox_pt: Bbox::new(ox, oy - 1.0, ox + 2.0, oy + 0.4)?,
        clip_id: None,
        transform: None,
        text: text.to_string(),
        font_id: font.clone(),
        font_size_pt: 8.0,
        origin_pt: Point2D::new(ox, oy)?,
        advance_pt: 2.0,
        outline_digest_sha256: outline,
        glyph_count: text.chars().count() as u64,
    })
}

#[test]
fn wave0_kill_test_100k_atoms_0_05pt_and_1e_6pt_shifts() -> Result<(), Error> {
    let font = SingleLineIdentifier::parse("Carlito-Regular")?;
    let outline = Sha256Hex::of_bytes(b"outline-x");
    let shift_idx = 73_421usize;

    let mut ref_atoms = Vec::with_capacity(100_000);
    let mut in_005 = Vec::with_capacity(100_000);
    let mut in_1e6 = Vec::with_capacity(100_000);
    for i in 0..100_000usize {
        let ox = 36.0 + (i % 200) as f64 * 2.5;
        let oy = 36.0 + (i / 200) as f64 * 1.5;
        ref_atoms.push(make_glyph(
            &format!("a_ref_{i}"),
            i as u64,
            ox,
            oy,
            "X",
            &font,
            outline,
        )?);
        let (dx1, dy1) = if i == shift_idx {
            (0.03, 0.04)
        } else {
            (0.0, 0.0)
        };
        in_005.push(make_glyph(
            &format!("a_in_{i}"),
            i as u64,
            ox + dx1,
            oy + dy1,
            "X",
            &font,
            outline,
        )?);
        let dx2 = if i == shift_idx { 1e-6 } else { 0.0 };
        in_1e6.push(make_glyph(
            &format!("a_in_{i}"),
            i as u64,
            ox + dx2,
            oy,
            "X",
            &font,
            outline,
        )?);
    }

    let rules = MatcherRules::default();

    let mut fuel1 = test_fuel();
    let res1 = diff_page_atoms(
        &in_005,
        &ref_atoms,
        TolerancePt::new(0.02)?,
        &rules,
        &mut fuel1,
    )?;
    assert_eq!(res1.summary.same_count, 99_999);
    assert_eq!(res1.summary.moved_count, 1);
    assert_eq!(res1.summary.input_only_count, 0);
    assert_eq!(res1.summary.reference_only_count, 0);
    assert!((res1.summary.max_shift_pt - 0.05).abs() < 1e-11);
    let moved1: Vec<&str> = res1
        .ledger
        .iter()
        .filter_map(|e| match e {
            LedgerEntry::Moved { input_atom_id, .. } => Some(input_atom_id.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(moved1, vec!["a_in_73421"]);

    let mut fuel2 = test_fuel();
    let res2 = diff_page_atoms(&in_1e6, &ref_atoms, TolerancePt::ZERO, &rules, &mut fuel2)?;
    assert_eq!(res2.summary.same_count, 99_999);
    assert_eq!(res2.summary.moved_count, 1);
    assert_eq!(res2.summary.input_only_count, 0);
    assert_eq!(res2.summary.reference_only_count, 0);
    assert!((res2.summary.max_shift_pt - 1e-6).abs() < 1e-13);
    let moved2: Vec<&str> = res2
        .ledger
        .iter()
        .filter_map(|e| match e {
            LedgerEntry::Moved { input_atom_id, .. } => Some(input_atom_id.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(moved2, vec!["a_in_73421"]);

    Ok(())
}

#[test]
fn stage2_kdtree_handles_20k_all_shifted_identical_glyphs_without_quadratic_blowup()
-> Result<(), Error> {
    let font = SingleLineIdentifier::parse("Carlito-Regular")?;
    let outline = Sha256Hex::of_bytes(b"outline-k");
    let count = 20_000usize;
    let mut ref_atoms = Vec::with_capacity(count);
    let mut in_atoms = Vec::with_capacity(count);
    for i in 0..count {
        let ox = 20.0 + (i % 200) as f64 * 2.5;
        let oy = 20.0 + (i / 200) as f64 * 2.5;
        ref_atoms.push(make_glyph(
            &format!("a_ref_{i}"),
            i as u64,
            ox,
            oy,
            "A",
            &font,
            outline,
        )?);
        in_atoms.push(make_glyph(
            &format!("a_in_{i}"),
            i as u64,
            ox + 0.03,
            oy + 0.04,
            "A",
            &font,
            outline,
        )?);
    }

    let mut fuel = Fuel::new(64 * 1024 * 1024, 25_000_000, 64);
    let res = diff_page_atoms(
        &in_atoms,
        &ref_atoms,
        TolerancePt::new(0.02)?,
        &MatcherRules::default(),
        &mut fuel,
    )?;
    assert_eq!(res.summary.same_count, 0);
    assert_eq!(res.summary.moved_count, count as u64);
    assert_eq!(res.summary.input_only_count, 0);
    assert_eq!(res.summary.reference_only_count, 0);
    assert!((res.summary.max_shift_pt - 0.05).abs() < 1e-11);
    Ok(())
}

#[test]
fn zero_boundary_slop_and_content_or_transform_mismatch_never_pair() -> Result<(), Error> {
    let font = SingleLineIdentifier::parse("Arimo-Regular")?;
    let outline = sha('1')?;
    let mut fuel = test_fuel();

    let ref_atom = make_glyph("a_ref_0", 0, 0.0, 0.0, "Hi", &font, outline)?;
    let over_tol = make_glyph("a_in_0", 0, 0.0500000000005, 0.0, "Hi", &font, outline)?;
    let res_over = diff_page_atoms(
        &[over_tol],
        core::slice::from_ref(&ref_atom),
        TolerancePt::new(0.05)?,
        &MatcherRules::default(),
        &mut fuel,
    )?;
    assert_eq!(res_over.summary.same_count, 0);
    assert_eq!(res_over.summary.moved_count, 1);

    let at_tol = make_glyph("a_in_0", 0, 0.03, 0.04, "Hi", &font, outline)?;
    let res_at = diff_page_atoms(
        &[at_tol],
        core::slice::from_ref(&ref_atom),
        TolerancePt::new(0.05)?,
        &MatcherRules::default(),
        &mut fuel,
    )?;
    assert_eq!(res_at.summary.same_count, 1);
    assert_eq!(res_at.summary.moved_count, 0);

    let rotated = PageAtom::GlyphRun {
        atom_id: AtomId::parse("a_in_0")?,
        paint_order: 0,
        bbox_pt: Bbox::new(0.0, -1.0, 2.0, 0.4)?,
        clip_id: None,
        transform: Some(Matrix2D::new([0.0, 1.0, -1.0, 0.0, 0.0, 0.0])?),
        text: "Hi".to_string(),
        font_id: font.clone(),
        font_size_pt: 8.0,
        origin_pt: Point2D::new(0.0, 0.0)?,
        advance_pt: 2.0,
        outline_digest_sha256: outline,
        glyph_count: 2,
    };
    let res_rot = diff_page_atoms(
        &[rotated],
        core::slice::from_ref(&ref_atom),
        TolerancePt::new(1.0)?,
        &MatcherRules::default(),
        &mut fuel,
    )?;
    assert_eq!(res_rot.summary.same_count, 0);
    assert_eq!(res_rot.summary.moved_count, 0);
    assert_eq!(res_rot.summary.input_only_count, 1);
    assert_eq!(res_rot.summary.reference_only_count, 1);

    let stretched = PageAtom::GlyphRun {
        atom_id: AtomId::parse("a_in_0")?,
        paint_order: 0,
        bbox_pt: Bbox::new(0.0, -1.0, 3.0, 0.4)?,
        clip_id: None,
        transform: None,
        text: "Hi".to_string(),
        font_id: font,
        font_size_pt: 8.0,
        origin_pt: Point2D::new(0.0, 0.0)?,
        advance_pt: 2.0,
        outline_digest_sha256: outline,
        glyph_count: 2,
    };
    let res_stretch = diff_page_atoms(
        &[stretched],
        &[ref_atom],
        TolerancePt::new(1.0)?,
        &MatcherRules::default(),
        &mut fuel,
    )?;
    assert_eq!(res_stretch.summary.input_only_count, 1);
    assert_eq!(res_stretch.summary.reference_only_count, 1);

    Ok(())
}

#[test]
fn analytic_rasterizer_catches_0_05pt_subpixel_shift_and_distinguishes_winding_rules()
-> Result<(), Error> {
    let mut fuel = test_fuel();

    for dpi in [72u32, 300u32] {
        let vp = PageViewport::new(40.0, 40.0, dpi, CoordOrigin::TopLeft)?;
        let make_bar = |x0: f64| -> Result<Vec<SceneOp>, Error> {
            Ok(vec![SceneOp::FillPath {
                cmds: vec![
                    PathCmd::MoveTo(Point2D::new(x0, 10.0)?),
                    PathCmd::LineTo(Point2D::new(x0 + 12.0, 10.0)?),
                    PathCmd::LineTo(Point2D::new(x0 + 12.0, 30.0)?),
                    PathCmd::LineTo(Point2D::new(x0, 30.0)?),
                    PathCmd::Close,
                ],
                rule: ClipRule::NonZero,
                color: vec![0, 0, 0],
                alpha: 1.0,
                transform: Matrix2D::IDENTITY,
            }])
        };

        let ref_surf = render_scene_rgb(vp, [255, 255, 255], &make_bar(10.0)?, &mut fuel)?;
        let identical = render_scene_rgb(vp, [255, 255, 255], &make_bar(10.0)?, &mut fuel)?;
        let shifted = render_scene_rgb(vp, [255, 255, 255], &make_bar(10.05)?, &mut fuel)?;

        let id_diff = diff_tiles(&identical, &ref_surf, 16, true, &mut fuel)?;
        assert_eq!(id_diff.metrics.different_pixels, 0);
        assert_eq!(id_diff.metrics.max_channel_delta, 0);
        assert_eq!(id_diff.metrics.max_delta_e00, Some(0.0));
        assert!(id_diff.differing_tiles.is_empty());

        let sh_diff = diff_tiles(&shifted, &ref_surf, 16, true, &mut fuel)?;
        assert!(sh_diff.metrics.different_pixels > 0);
        assert!(sh_diff.metrics.max_channel_delta > 0);
        assert!(sh_diff.metrics.max_delta_e00.unwrap_or(0.0) > 0.0);
    }

    let vp = PageViewport::new(20.0, 20.0, 72, CoordOrigin::TopLeft)?;
    let concentric = vec![
        PathCmd::MoveTo(Point2D::new(2.0, 2.0)?),
        PathCmd::LineTo(Point2D::new(18.0, 2.0)?),
        PathCmd::LineTo(Point2D::new(18.0, 18.0)?),
        PathCmd::LineTo(Point2D::new(2.0, 18.0)?),
        PathCmd::Close,
        PathCmd::MoveTo(Point2D::new(6.0, 6.0)?),
        PathCmd::LineTo(Point2D::new(14.0, 6.0)?),
        PathCmd::LineTo(Point2D::new(14.0, 14.0)?),
        PathCmd::LineTo(Point2D::new(6.0, 14.0)?),
        PathCmd::Close,
    ];
    let nz = render_scene_rgb(
        vp,
        [255, 255, 255],
        &[SceneOp::FillPath {
            cmds: concentric.clone(),
            rule: ClipRule::NonZero,
            color: vec![0, 0, 0],
            alpha: 1.0,
            transform: Matrix2D::IDENTITY,
        }],
        &mut fuel,
    )?;
    let eo = render_scene_rgb(
        vp,
        [255, 255, 255],
        &[SceneOp::FillPath {
            cmds: concentric,
            rule: ClipRule::EvenOdd,
            color: vec![0, 0, 0],
            alpha: 1.0,
            transform: Matrix2D::IDENTITY,
        }],
        &mut fuel,
    )?;
    assert_eq!(nz.pixel(10, 10), Some([0, 0, 0]));
    assert_eq!(eo.pixel(10, 10), Some([255, 255, 255]));
    assert_eq!(eo.pixel(4, 10), Some([0, 0, 0]));

    let complex_ops = vec![
        SceneOp::PushClip {
            cmds: vec![
                PathCmd::MoveTo(Point2D::new(2.0, 2.0)?),
                PathCmd::LineTo(Point2D::new(18.0, 2.0)?),
                PathCmd::LineTo(Point2D::new(18.0, 18.0)?),
                PathCmd::LineTo(Point2D::new(2.0, 18.0)?),
                PathCmd::Close,
            ],
            rule: ClipRule::NonZero,
            transform: Matrix2D::IDENTITY,
        },
        SceneOp::FillPath {
            cmds: vec![
                PathCmd::MoveTo(Point2D::new(0.0, 10.0)?),
                PathCmd::CubicTo(
                    Point2D::new(6.0, 0.0)?,
                    Point2D::new(14.0, 20.0)?,
                    Point2D::new(20.0, 10.0)?,
                ),
                PathCmd::QuadTo(Point2D::new(10.0, 20.0)?, Point2D::new(0.0, 10.0)?),
                PathCmd::Close,
            ],
            rule: ClipRule::NonZero,
            color: vec![40, 120, 200],
            alpha: 1.0,
            transform: Matrix2D::IDENTITY,
        },
        SceneOp::StrokePath {
            cmds: vec![
                PathCmd::MoveTo(Point2D::new(3.0, 16.0)?),
                PathCmd::LineTo(Point2D::new(17.0, 16.0)?),
            ],
            stroke_width_pt: 1.5,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            miter_limit: DEFAULT_MITER_LIMIT,
            color: vec![200, 30, 30],
            alpha: 1.0,
            transform: Matrix2D::IDENTITY,
        },
        SceneOp::RasterBlit {
            bbox_pt: Bbox::new(12.0, 3.0, 16.0, 7.0)?,
            transform: Matrix2D::IDENTITY,
            src_width: 2,
            src_height: 2,
            src_channels: 3,
            pixels: vec![10, 20, 30, 40, 50, 60, 70, 80, 90, 100, 110, 120],
        },
        SceneOp::PopClip,
    ];
    let complex = render_scene_rgb(vp, [255, 255, 255], &complex_ops, &mut fuel)?;
    assert_eq!(complex.pixel(0, 10), Some([255, 255, 255]));
    assert_ne!(complex.pixel(13, 4), Some([255, 255, 255]));

    Ok(())
}

#[test]
fn tile_preservation_catches_single_dropped_not_on_full_page() -> Result<(), Error> {
    let mut fuel = test_fuel();
    let vp = PageViewport::new(612.0, 792.0, 72, CoordOrigin::TopLeft)?;
    let mut ref_ops = Vec::new();
    let mut in_ops = Vec::new();

    for line in 0..35usize {
        let y = 72.0 + line as f64 * 18.0;
        for word in 0..8usize {
            let x = 72.0 + word as f64 * 56.0;
            let op = SceneOp::GlyphBox {
                bbox_pt: Bbox::new(x, y, x + 42.0, y + 10.0)?,
                color: vec![15, 15, 15],
                alpha: 1.0,
                transform: Matrix2D::IDENTITY,
            };
            ref_ops.push(op.clone());
            if !(line == 17 && word == 3) {
                in_ops.push(op);
            }
        }
    }

    let ref_surf = render_scene_rgb(vp, [255, 255, 255], &ref_ops, &mut fuel)?;
    let in_surf = render_scene_rgb(vp, [255, 255, 255], &in_ops, &mut fuel)?;
    let report = diff_tiles(&in_surf, &ref_surf, 64, true, &mut fuel)?;

    assert!(report.metrics.different_pixels >= 400);
    assert_eq!(report.metrics.max_channel_delta, 240);
    assert!(!report.differing_tiles.is_empty());
    assert!(
        report
            .differing_tiles
            .iter()
            .all(|t| t.y0 <= 388 && t.y1 >= 378)
    );
    Ok(())
}

#[test]
fn ciede2000_matches_sharma_wu_dalal_reference_pairs_and_plate_diff_catches_single_channel()
-> Result<(), Error> {
    assert_eq!(srgb_delta_e00([128, 64, 32], [128, 64, 32]), 0.0);

    let pairs = [
        (
            LabColor {
                l: 50.0,
                a: 2.6772,
                b: -79.7751,
            },
            LabColor {
                l: 50.0,
                a: 0.0,
                b: -82.7485,
            },
            2.0425,
        ),
        (
            LabColor {
                l: 50.0,
                a: 3.1571,
                b: -77.2803,
            },
            LabColor {
                l: 50.0,
                a: 0.0,
                b: -82.7485,
            },
            2.8615,
        ),
        (
            LabColor {
                l: 50.0,
                a: -1.3802,
                b: -84.2814,
            },
            LabColor {
                l: 50.0,
                a: 0.0,
                b: -82.7485,
            },
            1.0000,
        ),
        (
            LabColor {
                l: 60.2574,
                a: -34.0099,
                b: 36.2677,
            },
            LabColor {
                l: 60.4626,
                a: -34.1751,
                b: 39.4387,
            },
            1.2644,
        ),
        (
            LabColor {
                l: 2.0776,
                a: 0.0795,
                b: -1.1350,
            },
            LabColor {
                l: 0.9033,
                a: -0.0636,
                b: -0.5514,
            },
            0.9082,
        ),
    ];

    for (c1, c2, expected) in pairs {
        let got = ciede2000(c1, c2);
        assert!(
            (got - expected).abs() < 1e-4,
            "ciede2000({c1:?}, {c2:?}) = {got}, expected {expected}"
        );
    }

    let mut fuel = test_fuel();
    let vp = PageViewport::new(40.0, 40.0, 72, CoordOrigin::TopLeft)?;
    let rgb = RgbSurface::new(40, 40, 72, [255, 255, 255], &mut fuel)?;
    let names = vec![
        "C".to_string(),
        "M".to_string(),
        "Y".to_string(),
        "K".to_string(),
        "Pantone_185_C".to_string(),
    ];
    let p_ref = render_scene_plates(
        vp,
        names.clone(),
        &[0, 0, 0, 0, 0],
        &[SceneOp::GlyphBox {
            bbox_pt: Bbox::new(5.0, 5.0, 20.0, 20.0)?,
            color: vec![0, 200, 180, 0, 120],
            alpha: 1.0,
            transform: Matrix2D::IDENTITY,
        }],
        &mut fuel,
    )?;
    let mut p_in = p_ref.clone();
    p_in.set_plate_pixel(4, 10, 10, 145);

    let plate_rep = compare_plates(&p_in, &p_ref, &mut fuel)?;
    assert_eq!(plate_rep.plate_mismatches, 1);
    assert_eq!(plate_rep.union_different_pixels, 1);
    assert_eq!(plate_rep.max_channel_delta, 25);
    assert_eq!(plate_rep.per_plate[4].plate_name, "Pantone_185_C");
    assert_eq!(plate_rep.per_plate[4].different_pixels, 1);

    let combined = compare_pages_raster(&rgb, &rgb, Some((&p_in, &p_ref)), 16, true, &mut fuel)?;
    assert_eq!(combined.metrics.plate_mismatches, Some(1));
    assert_eq!(combined.metrics.different_pixels, 1);
    assert_eq!(combined.metrics.max_channel_delta, 25);
    Ok(())
}

#[test]
fn fuel_exhaustion_cleanly_rejects_oversized_rasters_and_atom_counts() -> Result<(), Error> {
    let mut tiny_bytes = Fuel::new(1024, 100_000, 16);
    let err = RgbSurface::new(100_000, 100_000, 300, [255, 255, 255], &mut tiny_bytes);
    assert!(matches!(
        err,
        Err(Error::Budget(
            BudgetError::BytesExhausted | BudgetError::Overflow
        ))
    ));

    let mut tiny_plate = Fuel::new(512, 100_000, 16);
    let p_err = PlateSurface::new(
        10_000,
        10_000,
        300,
        vec!["C".to_string(), "M".to_string()],
        &[0, 0],
        &mut tiny_plate,
    );
    assert!(matches!(
        p_err,
        Err(Error::Budget(BudgetError::BytesExhausted))
    ));

    let font = SingleLineIdentifier::parse("Arimo-Regular")?;
    let outline = sha('1')?;
    let mut atoms = Vec::new();
    for i in 0..500usize {
        atoms.push(make_glyph(
            &format!("a_in_{i}"),
            i as u64,
            i as f64,
            0.0,
            "x",
            &font,
            outline,
        )?);
    }
    let mut tiny_steps = Fuel::new(64 * 1024 * 1024, 100, 16);
    let step_err = diff_page_atoms(
        &atoms,
        &atoms,
        TolerancePt::ZERO,
        &MatcherRules::default(),
        &mut tiny_steps,
    );
    assert!(matches!(
        step_err,
        Err(Error::Budget(BudgetError::StepsExhausted))
    ));
    Ok(())
}

#[test]
fn anti_cheat_semantic_recovery_and_owner_provenance() -> Result<(), Error> {
    let mut fuel = test_fuel();
    let make_bar =
        |id: &str, order: u64, x0: f64, h: f64, digest: char| -> Result<PageAtom, Error> {
            Ok(PageAtom::VectorPath {
                atom_id: AtomId::parse(id)?,
                paint_order: order,
                bbox_pt: Bbox::new(x0, 40.0, x0 + 30.0, 40.0 + h)?,
                clip_id: None,
                transform: None,
                paint_op: PathPaintOp::FillNonZero,
                segment_count: 4,
                path_digest_sha256: sha(digest)?,
                color_space: VectorColorSpace::DeviceRGB,
            })
        };

    let in_bars = vec![
        make_bar("a_in_0", 0, 50.0, 100.0, 'a')?,
        make_bar("a_in_1", 1, 100.0, 140.0, 'b')?,
    ];
    let ref_bars = vec![
        make_bar("a_ref_0", 0, 50.0, 100.0, 'a')?,
        make_bar("a_ref_1", 1, 100.0, 140.0, 'b')?,
    ];

    let vp = PageViewport::new(200.0, 200.0, 72, CoordOrigin::BottomLeft)?;
    let ops = vec![SceneOp::GlyphBox {
        bbox_pt: Bbox::new(50.0, 40.0, 80.0, 140.0)?,
        color: vec![30, 80, 180],
        alpha: 1.0,
        transform: Matrix2D::IDENTITY,
    }];
    let s1 = render_scene_rgb(vp, [255, 255, 255], &ops, &mut fuel)?;
    let td = diff_tiles(&s1, &s1, 32, false, &mut fuel)?;

    let raw_copy_doc = build_page_diff_document(
        DiffBuildRequest {
            profile: DiffProfile::FigureCover,
            input: DocumentPin::new(sha('1')?, 1, None, None)?,
            reference: DocumentPin::new(sha('2')?, 1, None, None)?,
            tolerance_pt: TolerancePt::ZERO,
            coord_origin: CoordOrigin::BottomLeft,
            pages: vec![PageInput {
                page: 1,
                page_width_pt: 200.0,
                page_height_pt: 200.0,
                input_atoms: in_bars.clone(),
                reference_atoms: ref_bars.clone(),
                exact_cover: Some(build_visual_only_cover(&in_bars, &ref_bars, &mut fuel)?),
                raster: Some(td.metrics),
            }],
            page_subset: None,
            owner_inventory: Some(OwnerInventory {
                inventory_digest_sha256: sha('9')?,
                inventory_source: SingleLineIdentifier::parse("independent_chart_ir_v1")?,
                owners: vec![OwnerInventoryEntry::new(
                    OwnerId::parse("chart1/series_0")?,
                    SemanticRole::FigureDataSeries,
                    4,
                )?],
            }),
            include_data_role_scores: true,
            rules: MatcherRules::default(),
        },
        &mut fuel,
    )?;
    assert_eq!(raw_copy_doc.redraw_metrics.matched_atom_share, 1.0);
    assert_eq!(
        raw_copy_doc
            .redraw_metrics
            .raster_summary
            .map(|r| r.different_pixels),
        Some(0)
    );
    assert_eq!(raw_copy_doc.semantic_scores.explained_share_input, 0.0);
    assert_eq!(raw_copy_doc.semantic_scores.explained_share_reference, 0.0);
    assert_eq!(
        raw_copy_doc.semantic_scores.data_role_explained_atoms(),
        Some(0)
    );
    assert_eq!(
        raw_copy_doc.semantic_scores.data_role_total_atoms(),
        Some(4)
    );

    let artifact_cheat = build_page_diff_document(
        DiffBuildRequest {
            profile: DiffProfile::FigureCover,
            input: DocumentPin::new(sha('1')?, 1, None, None)?,
            reference: DocumentPin::new(sha('2')?, 1, None, None)?,
            tolerance_pt: TolerancePt::ZERO,
            coord_origin: CoordOrigin::BottomLeft,
            pages: vec![PageInput {
                page: 1,
                page_width_pt: 200.0,
                page_height_pt: 200.0,
                input_atoms: in_bars.clone(),
                reference_atoms: ref_bars.clone(),
                exact_cover: Some(ExactCoverPartition {
                    input_assignments: vec![
                        AtomCoverAssignment::Explained {
                            atom_id: AtomId::parse("a_in_0")?,
                            role: SemanticRole::Artifact,
                            owner_id: OwnerId::parse("copy")?,
                        },
                        AtomCoverAssignment::Explained {
                            atom_id: AtomId::parse("a_in_1")?,
                            role: SemanticRole::Artifact,
                            owner_id: OwnerId::parse("copy")?,
                        },
                    ],
                    reference_assignments: vec![
                        AtomCoverAssignment::Explained {
                            atom_id: AtomId::parse("a_ref_0")?,
                            role: SemanticRole::Artifact,
                            owner_id: OwnerId::parse("copy")?,
                        },
                        AtomCoverAssignment::Explained {
                            atom_id: AtomId::parse("a_ref_1")?,
                            role: SemanticRole::Artifact,
                            owner_id: OwnerId::parse("copy")?,
                        },
                    ],
                }),
                raster: None,
            }],
            page_subset: None,
            owner_inventory: Some(OwnerInventory {
                inventory_digest_sha256: sha('9')?,
                inventory_source: SingleLineIdentifier::parse("fake_artifact_inv")?,
                owners: vec![OwnerInventoryEntry::new(
                    OwnerId::parse("copy")?,
                    SemanticRole::Artifact,
                    4,
                )?],
            }),
            include_data_role_scores: true,
            rules: MatcherRules::default(),
        },
        &mut fuel,
    );
    assert!(matches!(
        artifact_cheat,
        Err(Error::SemanticViolation { .. })
    ));

    let series_owner = OwnerId::parse("chart1/series_0")?;
    let inv_bytes = b"chart1/series_0:figure_data_series:expected=4".to_vec();
    let inv_digest = Sha256Hex::of_bytes(&inv_bytes);
    let explained_doc = build_page_diff_document(
        DiffBuildRequest {
            profile: DiffProfile::FigureCover,
            input: DocumentPin::new(sha('1')?, 1, None, None)?,
            reference: DocumentPin::new(sha('2')?, 1, None, None)?,
            tolerance_pt: TolerancePt::new(0.05)?,
            coord_origin: CoordOrigin::BottomLeft,
            pages: vec![PageInput {
                page: 1,
                page_width_pt: 200.0,
                page_height_pt: 200.0,
                input_atoms: in_bars.clone(),
                reference_atoms: ref_bars.clone(),
                exact_cover: Some(ExactCoverPartition {
                    input_assignments: vec![
                        AtomCoverAssignment::Explained {
                            atom_id: AtomId::parse("a_in_0")?,
                            role: SemanticRole::FigureDataSeries,
                            owner_id: series_owner.clone(),
                        },
                        AtomCoverAssignment::Explained {
                            atom_id: AtomId::parse("a_in_1")?,
                            role: SemanticRole::FigureDataSeries,
                            owner_id: series_owner.clone(),
                        },
                    ],
                    reference_assignments: vec![
                        AtomCoverAssignment::Explained {
                            atom_id: AtomId::parse("a_ref_0")?,
                            role: SemanticRole::FigureDataSeries,
                            owner_id: series_owner.clone(),
                        },
                        AtomCoverAssignment::Residual {
                            atom_id: AtomId::parse("a_ref_1")?,
                            residual_reason: ResidualReason::UnrecognizedMark,
                        },
                    ],
                }),
                raster: None,
            }],
            page_subset: None,
            owner_inventory: Some(OwnerInventory {
                inventory_digest_sha256: inv_digest,
                inventory_source: SingleLineIdentifier::parse("independent_chart_ir_v1")?,
                owners: vec![OwnerInventoryEntry::new(
                    series_owner.clone(),
                    SemanticRole::FigureDataSeries,
                    4,
                )?],
            }),
            include_data_role_scores: true,
            rules: MatcherRules::default(),
        },
        &mut fuel,
    )?;

    let good_prov = OwnerRenderProvenance {
        inventory_bytes: inv_bytes.clone(),
        inventory_source: SingleLineIdentifier::parse("independent_chart_ir_v1")?,
        rendered_owners: vec![
            OwnerRenderedAtoms {
                owner_id: series_owner.clone(),
                role: SemanticRole::FigureDataSeries,
                page: 1,
                side: ProvenanceSide::Input,
                atoms: in_bars.clone(),
            },
            OwnerRenderedAtoms {
                owner_id: series_owner.clone(),
                role: SemanticRole::FigureDataSeries,
                page: 1,
                side: ProvenanceSide::Reference,
                atoms: vec![ref_bars[0].clone()],
            },
        ],
    };
    let report = verify_owner_recovery(
        &explained_doc,
        &good_prov,
        RecoveryTolerancePt::new(0.05)?,
        &mut fuel,
    )?;
    assert_eq!(report.verified_explained_input, 2);
    assert_eq!(report.verified_explained_reference, 1);
    assert_eq!(report.verified_data_role_atoms, 3);
    assert_eq!(report.residual_reference, 1);

    let forged_prov = OwnerRenderProvenance {
        inventory_bytes: inv_bytes,
        inventory_source: SingleLineIdentifier::parse("independent_chart_ir_v1")?,
        rendered_owners: vec![
            OwnerRenderedAtoms {
                owner_id: series_owner.clone(),
                role: SemanticRole::FigureDataSeries,
                page: 1,
                side: ProvenanceSide::Input,
                atoms: vec![
                    make_bar("a_ren_0", 0, 50.0, 100.0, 'a')?,
                    make_bar("a_ren_1", 1, 100.0, 140.0, 'f')?,
                ],
            },
            OwnerRenderedAtoms {
                owner_id: series_owner,
                role: SemanticRole::FigureDataSeries,
                page: 1,
                side: ProvenanceSide::Reference,
                atoms: vec![make_bar("a_ren_0", 0, 50.0, 100.0, 'a')?],
            },
        ],
    };
    let bad = verify_owner_recovery(
        &explained_doc,
        &forged_prov,
        RecoveryTolerancePt::new(0.05)?,
        &mut fuel,
    );
    assert!(matches!(bad, Err(Error::RecoveryMismatch { .. })));

    Ok(())
}
