use std::env;
use std::fs;
use std::path::PathBuf;
use weavon_base::Fuel;
use weavon_page_diff::{
    AtomCoverAssignment, AtomId, Bbox, ClipRule, CoordOrigin, DEFAULT_MITER_LIMIT,
    DiffBuildRequest, DiffProfile, DocumentPin, ExactCoverPartition, LineCap, LineJoin,
    MatcherRules, Matrix2D, OwnerId, OwnerInventory, OwnerInventoryEntry, PageAtom,
    PageDiffDocument, PageInput, PageViewport, PathCmd, PathPaintOp, Point2D, RasterColorSpace,
    ResidualReason, RuleId, SceneOp, SemanticRole, Sha256Hex, SingleLineIdentifier, TolerancePt,
    VectorColorSpace, build_page_diff_document, compare_pages_raster, diff_tiles,
    from_json_verified, render_scene_plates, render_scene_rgb, to_json,
};

fn sha(ch: char) -> Result<Sha256Hex, Box<dyn std::error::Error>> {
    let s: String = core::iter::repeat_n(ch, 64).collect();
    Ok(Sha256Hex::parse(&s)?)
}

fn fixture_1_visual_parity_all_kinds(
    fuel: &mut Fuel,
) -> Result<PageDiffDocument, Box<dyn std::error::Error>> {
    let make_side = |prefix: &str| -> Result<Vec<PageAtom>, Box<dyn std::error::Error>> {
        Ok(vec![
            PageAtom::Clip {
                atom_id: AtomId::parse(&format!("a_{prefix}_0"))?,
                paint_order: 0,
                bbox_pt: Bbox::new(72.0, 72.0, 540.0, 720.0)?,
                clip_id: None,
                transform: None,
                clip_rule: ClipRule::NonZero,
                path_digest_sha256: sha('a')?,
            },
            PageAtom::GlyphRun {
                atom_id: AtomId::parse(&format!("a_{prefix}_1"))?,
                paint_order: 1,
                bbox_pt: Bbox::new(72.0, 680.0, 198.4, 692.0)?,
                clip_id: Some(AtomId::parse(&format!("a_{prefix}_0"))?),
                transform: None,
                text: "Quarterly Revenue".to_string(),
                font_id: SingleLineIdentifier::parse("Arimo-Bold")?,
                font_size_pt: 12.0,
                origin_pt: Point2D::new(72.0, 682.5)?,
                advance_pt: 126.4,
                outline_digest_sha256: sha('b')?,
                glyph_count: 17,
            },
            PageAtom::VectorPath {
                atom_id: AtomId::parse(&format!("a_{prefix}_2"))?,
                paint_order: 2,
                bbox_pt: Bbox::new(72.0, 675.0, 540.0, 676.0)?,
                clip_id: Some(AtomId::parse(&format!("a_{prefix}_0"))?),
                transform: None,
                paint_op: PathPaintOp::stroke(1.0)?,
                segment_count: 1,
                path_digest_sha256: sha('c')?,
                color_space: VectorColorSpace::DeviceGray,
            },
            PageAtom::RasterImage {
                atom_id: AtomId::parse(&format!("a_{prefix}_3"))?,
                paint_order: 3,
                bbox_pt: Bbox::new(72.0, 420.0, 312.0, 600.0)?,
                clip_id: Some(AtomId::parse(&format!("a_{prefix}_0"))?),
                transform: None,
                pixel_width: 1000,
                pixel_height: 750,
                pixel_digest_sha256: sha('d')?,
                color_space: RasterColorSpace::ICCBased,
                effective_dpi: 300.0,
            },
        ])
    };

    let vp = PageViewport::new(100.0, 100.0, 72, CoordOrigin::BottomLeft)?;
    let ops = vec![SceneOp::GlyphBox {
        bbox_pt: Bbox::new(10.0, 10.0, 60.0, 22.0)?,
        color: vec![0, 0, 0],
        alpha: 1.0,
        transform: Matrix2D::IDENTITY,
    }];
    let img_in = render_scene_rgb(vp, [255, 255, 255], &ops, fuel)?;
    let img_ref = render_scene_rgb(vp, [255, 255, 255], &ops, fuel)?;
    let plates_in = render_scene_plates(
        vp,
        vec![
            "C".to_string(),
            "M".to_string(),
            "Y".to_string(),
            "K".to_string(),
        ],
        &[0, 0, 0, 0],
        &[SceneOp::GlyphBox {
            bbox_pt: Bbox::new(10.0, 10.0, 60.0, 22.0)?,
            color: vec![0, 0, 0, 255],
            alpha: 1.0,
            transform: Matrix2D::IDENTITY,
        }],
        fuel,
    )?;
    let plates_ref = plates_in.clone();
    let cmp = compare_pages_raster(
        &img_in,
        &img_ref,
        Some((&plates_in, &plates_ref)),
        32,
        true,
        fuel,
    )?;

    let cover = ExactCoverPartition {
        input_assignments: vec![
            AtomCoverAssignment::Explained {
                atom_id: AtomId::parse("a_in_0")?,
                role: SemanticRole::ClipBoundary,
                owner_id: OwnerId::parse("p1/clip0")?,
            },
            AtomCoverAssignment::Explained {
                atom_id: AtomId::parse("a_in_1")?,
                role: SemanticRole::Heading,
                owner_id: OwnerId::parse("sec1/title")?,
            },
            AtomCoverAssignment::Explained {
                atom_id: AtomId::parse("a_in_2")?,
                role: SemanticRole::TableRule,
                owner_id: OwnerId::parse("sec1/rule0")?,
            },
            AtomCoverAssignment::Explained {
                atom_id: AtomId::parse("a_in_3")?,
                role: SemanticRole::Artifact,
                owner_id: OwnerId::parse("fig1/bitmap0")?,
            },
        ],
        reference_assignments: vec![
            AtomCoverAssignment::Explained {
                atom_id: AtomId::parse("a_ref_0")?,
                role: SemanticRole::ClipBoundary,
                owner_id: OwnerId::parse("p1/clip0")?,
            },
            AtomCoverAssignment::Explained {
                atom_id: AtomId::parse("a_ref_1")?,
                role: SemanticRole::Heading,
                owner_id: OwnerId::parse("sec1/title")?,
            },
            AtomCoverAssignment::Explained {
                atom_id: AtomId::parse("a_ref_2")?,
                role: SemanticRole::TableRule,
                owner_id: OwnerId::parse("sec1/rule0")?,
            },
            AtomCoverAssignment::Explained {
                atom_id: AtomId::parse("a_ref_3")?,
                role: SemanticRole::Artifact,
                owner_id: OwnerId::parse("fig1/bitmap0")?,
            },
        ],
    };

    let inv = OwnerInventory {
        inventory_digest_sha256: sha('9')?,
        inventory_source: SingleLineIdentifier::parse("weavon_page_diff_scene_v1")?,
        owners: vec![
            OwnerInventoryEntry::new(OwnerId::parse("p1/clip0")?, SemanticRole::ClipBoundary, 2)?,
            OwnerInventoryEntry::new(OwnerId::parse("sec1/title")?, SemanticRole::Heading, 2)?,
            OwnerInventoryEntry::new(OwnerId::parse("sec1/rule0")?, SemanticRole::TableRule, 2)?,
            OwnerInventoryEntry::new(OwnerId::parse("fig1/bitmap0")?, SemanticRole::Artifact, 2)?,
        ],
    };

    let doc = build_page_diff_document(
        DiffBuildRequest {
            profile: DiffProfile::VisualParity,
            input: DocumentPin::new(
                sha('1')?,
                1,
                Some(SingleLineIdentifier::parse("candidate.pdf")?),
                Some(sha('e')?),
            )?,
            reference: DocumentPin::new(
                sha('2')?,
                1,
                Some(SingleLineIdentifier::parse("reference.pdf")?),
                Some(sha('e')?),
            )?,
            tolerance_pt: TolerancePt::ZERO,
            coord_origin: CoordOrigin::BottomLeft,
            pages: vec![PageInput {
                page: 1,
                page_width_pt: 612.0,
                page_height_pt: 792.0,
                input_atoms: make_side("in")?,
                reference_atoms: make_side("ref")?,
                exact_cover: Some(cover),
                raster: Some(cmp.metrics),
            }],
            page_subset: None,
            owner_inventory: Some(inv),
            include_data_role_scores: false,
            rules: MatcherRules::default(),
        },
        fuel,
    )?;
    Ok(doc)
}

fn fixture_2_inverse_typeset_shift_0_05pt(
    fuel: &mut Fuel,
) -> Result<PageDiffDocument, Box<dyn std::error::Error>> {
    let input_atoms = vec![
        PageAtom::GlyphRun {
            atom_id: AtomId::parse("a_in_0")?,
            paint_order: 0,
            bbox_pt: Bbox::new(72.0, 90.0, 140.0, 101.0)?,
            clip_id: None,
            transform: None,
            text: "Section 1".to_string(),
            font_id: SingleLineIdentifier::parse("Carlito-Regular")?,
            font_size_pt: 11.0,
            origin_pt: Point2D::new(72.0, 99.0)?,
            advance_pt: 68.0,
            outline_digest_sha256: sha('1')?,
            glyph_count: 9,
        },
        PageAtom::GlyphRun {
            atom_id: AtomId::parse("a_in_1")?,
            paint_order: 1,
            bbox_pt: Bbox::new(72.03, 108.04, 212.03, 119.04)?,
            clip_id: None,
            transform: None,
            text: "Wrapped paragraph line.".to_string(),
            font_id: SingleLineIdentifier::parse("Carlito-Regular")?,
            font_size_pt: 11.0,
            origin_pt: Point2D::new(72.03, 117.04)?,
            advance_pt: 140.0,
            outline_digest_sha256: sha('2')?,
            glyph_count: 23,
        },
    ];
    let reference_atoms = vec![
        PageAtom::GlyphRun {
            atom_id: AtomId::parse("a_ref_0")?,
            paint_order: 0,
            bbox_pt: Bbox::new(72.0, 90.0, 140.0, 101.0)?,
            clip_id: None,
            transform: None,
            text: "Section 1".to_string(),
            font_id: SingleLineIdentifier::parse("Carlito-Regular")?,
            font_size_pt: 11.0,
            origin_pt: Point2D::new(72.0, 99.0)?,
            advance_pt: 68.0,
            outline_digest_sha256: sha('1')?,
            glyph_count: 9,
        },
        PageAtom::GlyphRun {
            atom_id: AtomId::parse("a_ref_1")?,
            paint_order: 1,
            bbox_pt: Bbox::new(72.0, 108.0, 212.0, 119.0)?,
            clip_id: None,
            transform: None,
            text: "Wrapped paragraph line.".to_string(),
            font_id: SingleLineIdentifier::parse("Carlito-Regular")?,
            font_size_pt: 11.0,
            origin_pt: Point2D::new(72.0, 117.0)?,
            advance_pt: 140.0,
            outline_digest_sha256: sha('2')?,
            glyph_count: 23,
        },
        PageAtom::GlyphRun {
            atom_id: AtomId::parse("a_ref_2")?,
            paint_order: 2,
            bbox_pt: Bbox::new(213.0, 106.0, 218.0, 113.0)?,
            clip_id: None,
            transform: None,
            text: "1".to_string(),
            font_id: SingleLineIdentifier::parse("Carlito-Regular")?,
            font_size_pt: 7.0,
            origin_pt: Point2D::new(213.0, 112.0)?,
            advance_pt: 5.0,
            outline_digest_sha256: sha('5')?,
            glyph_count: 1,
        },
    ];

    let cover = ExactCoverPartition {
        input_assignments: vec![
            AtomCoverAssignment::Explained {
                atom_id: AtomId::parse("a_in_0")?,
                role: SemanticRole::Heading,
                owner_id: OwnerId::parse("doc/h1")?,
            },
            AtomCoverAssignment::Explained {
                atom_id: AtomId::parse("a_in_1")?,
                role: SemanticRole::BodyText,
                owner_id: OwnerId::parse("doc/p1")?,
            },
        ],
        reference_assignments: vec![
            AtomCoverAssignment::Explained {
                atom_id: AtomId::parse("a_ref_0")?,
                role: SemanticRole::Heading,
                owner_id: OwnerId::parse("doc/h1")?,
            },
            AtomCoverAssignment::Explained {
                atom_id: AtomId::parse("a_ref_1")?,
                role: SemanticRole::BodyText,
                owner_id: OwnerId::parse("doc/p1")?,
            },
            AtomCoverAssignment::Residual {
                atom_id: AtomId::parse("a_ref_2")?,
                residual_reason: ResidualReason::UnrecognizedMark,
            },
        ],
    };

    let inv = OwnerInventory {
        inventory_digest_sha256: sha('8')?,
        inventory_source: SingleLineIdentifier::parse("weavon_inverse_typeset_ir_v1")?,
        owners: vec![
            OwnerInventoryEntry::new(OwnerId::parse("doc/h1")?, SemanticRole::Heading, 2)?,
            OwnerInventoryEntry::new(OwnerId::parse("doc/p1")?, SemanticRole::BodyText, 2)?,
        ],
    };

    let doc = build_page_diff_document(
        DiffBuildRequest {
            profile: DiffProfile::InverseTypeset,
            input: DocumentPin::new(
                sha('3')?,
                1,
                Some(SingleLineIdentifier::parse("recomposed.pdf")?),
                None,
            )?,
            reference: DocumentPin::new(
                sha('4')?,
                1,
                Some(SingleLineIdentifier::parse("word-oracle.pdf")?),
                None,
            )?,
            tolerance_pt: TolerancePt::new(0.02)?,
            coord_origin: CoordOrigin::TopLeft,
            pages: vec![PageInput {
                page: 1,
                page_width_pt: 612.0,
                page_height_pt: 792.0,
                input_atoms,
                reference_atoms,
                exact_cover: Some(cover),
                raster: None,
            }],
            page_subset: None,
            owner_inventory: Some(inv),
            include_data_role_scores: false,
            rules: MatcherRules {
                moved_rule: Some(RuleId::parse("word_layout.anchor_wrap_shift")?),
                input_only_rule: None,
                reference_only_rule: Some(RuleId::parse("word_layout.dropped_footnote_mark")?),
            },
        },
        fuel,
    )?;
    Ok(doc)
}

fn fixture_3_figure_cover_data_roles(
    fuel: &mut Fuel,
) -> Result<PageDiffDocument, Box<dyn std::error::Error>> {
    let make_side = |prefix: &str| -> Result<Vec<PageAtom>, Box<dyn std::error::Error>> {
        Ok(vec![
            PageAtom::VectorPath {
                atom_id: AtomId::parse(&format!("a_{prefix}_0"))?,
                paint_order: 0,
                bbox_pt: Bbox::new(40.0, 80.0, 360.0, 80.5)?,
                clip_id: None,
                transform: None,
                paint_op: PathPaintOp::stroke(0.5)?,
                segment_count: 1,
                path_digest_sha256: sha('a')?,
                color_space: VectorColorSpace::DeviceGray,
            },
            PageAtom::VectorPath {
                atom_id: AtomId::parse(&format!("a_{prefix}_1"))?,
                paint_order: 1,
                bbox_pt: Bbox::new(80.0, 41.0, 120.0, 180.0)?,
                clip_id: None,
                transform: None,
                paint_op: PathPaintOp::FillNonZero,
                segment_count: 4,
                path_digest_sha256: sha('b')?,
                color_space: VectorColorSpace::DeviceRGB,
            },
            PageAtom::VectorPath {
                atom_id: AtomId::parse(&format!("a_{prefix}_2"))?,
                paint_order: 2,
                bbox_pt: Bbox::new(160.0, 41.0, 200.0, 210.0)?,
                clip_id: None,
                transform: None,
                paint_op: PathPaintOp::FillEvenOdd,
                segment_count: 4,
                path_digest_sha256: sha('c')?,
                color_space: VectorColorSpace::DeviceRGB,
            },
            PageAtom::VectorPath {
                atom_id: AtomId::parse(&format!("a_{prefix}_3"))?,
                paint_order: 3,
                bbox_pt: Bbox::new(220.0, 120.0, 280.0, 122.0)?,
                clip_id: None,
                transform: None,
                paint_op: PathPaintOp::fill_and_stroke_nonzero(1.0)?,
                segment_count: 2,
                path_digest_sha256: sha('d')?,
                color_space: VectorColorSpace::DeviceRGB,
            },
        ])
    };

    let cover = ExactCoverPartition {
        input_assignments: vec![
            AtomCoverAssignment::Explained {
                atom_id: AtomId::parse("a_in_0")?,
                role: SemanticRole::FigureGridline,
                owner_id: OwnerId::parse("chart1/grid_y1")?,
            },
            AtomCoverAssignment::Explained {
                atom_id: AtomId::parse("a_in_1")?,
                role: SemanticRole::FigureDataSeries,
                owner_id: OwnerId::parse("chart1/series_q1")?,
            },
            AtomCoverAssignment::Residual {
                atom_id: AtomId::parse("a_in_2")?,
                residual_reason: ResidualReason::UnrecognizedMark,
            },
            AtomCoverAssignment::Explained {
                atom_id: AtomId::parse("a_in_3")?,
                role: SemanticRole::DiagramConnector,
                owner_id: OwnerId::parse("chart1/edge_1")?,
            },
        ],
        reference_assignments: vec![
            AtomCoverAssignment::Explained {
                atom_id: AtomId::parse("a_ref_0")?,
                role: SemanticRole::FigureGridline,
                owner_id: OwnerId::parse("chart1/grid_y1")?,
            },
            AtomCoverAssignment::Explained {
                atom_id: AtomId::parse("a_ref_1")?,
                role: SemanticRole::FigureDataSeries,
                owner_id: OwnerId::parse("chart1/series_q1")?,
            },
            AtomCoverAssignment::Residual {
                atom_id: AtomId::parse("a_ref_2")?,
                residual_reason: ResidualReason::UnownedLabel,
            },
            AtomCoverAssignment::Explained {
                atom_id: AtomId::parse("a_ref_3")?,
                role: SemanticRole::DiagramConnector,
                owner_id: OwnerId::parse("chart1/edge_1")?,
            },
        ],
    };

    let inv = OwnerInventory {
        inventory_digest_sha256: sha('7')?,
        inventory_source: SingleLineIdentifier::parse("weavon_refigure_scene_v1")?,
        owners: vec![
            OwnerInventoryEntry::new(
                OwnerId::parse("chart1/grid_y1")?,
                SemanticRole::FigureGridline,
                2,
            )?,
            OwnerInventoryEntry::new(
                OwnerId::parse("chart1/series_q1")?,
                SemanticRole::FigureDataSeries,
                2,
            )?,
            OwnerInventoryEntry::new(
                OwnerId::parse("chart1/series_q2")?,
                SemanticRole::FigureDataSeries,
                2,
            )?,
            OwnerInventoryEntry::new(
                OwnerId::parse("chart1/edge_1")?,
                SemanticRole::DiagramConnector,
                2,
            )?,
        ],
    };

    let doc = build_page_diff_document(
        DiffBuildRequest {
            profile: DiffProfile::FigureCover,
            input: DocumentPin::new(
                sha('6')?,
                1,
                Some(SingleLineIdentifier::parse("rebuilt-chart.pdf")?),
                None,
            )?,
            reference: DocumentPin::new(
                sha('7')?,
                1,
                Some(SingleLineIdentifier::parse("source-chart.pdf")?),
                None,
            )?,
            tolerance_pt: TolerancePt::new(0.05)?,
            coord_origin: CoordOrigin::BottomLeft,
            pages: vec![PageInput {
                page: 1,
                page_width_pt: 400.0,
                page_height_pt: 300.0,
                input_atoms: make_side("in")?,
                reference_atoms: make_side("ref")?,
                exact_cover: Some(cover),
                raster: None,
            }],
            page_subset: None,
            owner_inventory: Some(inv),
            include_data_role_scores: true,
            rules: MatcherRules::default(),
        },
        fuel,
    )?;
    Ok(doc)
}

fn fixture_4_disarm_preservation_dropped_not(
    fuel: &mut Fuel,
) -> Result<PageDiffDocument, Box<dyn std::error::Error>> {
    let vp = PageViewport::new(200.0, 100.0, 72, CoordOrigin::TopLeft)?;
    let box_do = Bbox::new(10.0, 20.0, 40.0, 32.0)?;
    let box_not = Bbox::new(44.0, 20.0, 74.0, 32.0)?;
    let box_pay = Bbox::new(78.0, 20.0, 120.0, 32.0)?;

    let ref_ops = vec![
        SceneOp::GlyphBox {
            bbox_pt: box_do,
            color: vec![0, 0, 0],
            alpha: 1.0,
            transform: Matrix2D::IDENTITY,
        },
        SceneOp::GlyphBox {
            bbox_pt: box_not,
            color: vec![0, 0, 0],
            alpha: 1.0,
            transform: Matrix2D::IDENTITY,
        },
        SceneOp::GlyphBox {
            bbox_pt: box_pay,
            color: vec![0, 0, 0],
            alpha: 1.0,
            transform: Matrix2D::IDENTITY,
        },
    ];
    let in_ops = vec![ref_ops[0].clone(), ref_ops[2].clone()];
    let surf_in = render_scene_rgb(vp, [255, 255, 255], &in_ops, fuel)?;
    let surf_ref = render_scene_rgb(vp, [255, 255, 255], &ref_ops, fuel)?;
    let tile_report = diff_tiles(&surf_in, &surf_ref, 32, true, fuel)?;

    let input_atoms = vec![
        PageAtom::GlyphRun {
            atom_id: AtomId::parse("a_in_0")?,
            paint_order: 0,
            bbox_pt: box_do,
            clip_id: None,
            transform: None,
            text: "Do".to_string(),
            font_id: SingleLineIdentifier::parse("LiberationSerif-Regular")?,
            font_size_pt: 12.0,
            origin_pt: Point2D::new(10.0, 30.0)?,
            advance_pt: 30.0,
            outline_digest_sha256: sha('1')?,
            glyph_count: 2,
        },
        PageAtom::GlyphRun {
            atom_id: AtomId::parse("a_in_1")?,
            paint_order: 1,
            bbox_pt: box_pay,
            clip_id: None,
            transform: None,
            text: "pay.".to_string(),
            font_id: SingleLineIdentifier::parse("LiberationSerif-Regular")?,
            font_size_pt: 12.0,
            origin_pt: Point2D::new(78.0, 30.0)?,
            advance_pt: 42.0,
            outline_digest_sha256: sha('3')?,
            glyph_count: 4,
        },
    ];
    let reference_atoms = vec![
        PageAtom::GlyphRun {
            atom_id: AtomId::parse("a_ref_0")?,
            paint_order: 0,
            bbox_pt: box_do,
            clip_id: None,
            transform: None,
            text: "Do".to_string(),
            font_id: SingleLineIdentifier::parse("LiberationSerif-Regular")?,
            font_size_pt: 12.0,
            origin_pt: Point2D::new(10.0, 30.0)?,
            advance_pt: 30.0,
            outline_digest_sha256: sha('1')?,
            glyph_count: 2,
        },
        PageAtom::GlyphRun {
            atom_id: AtomId::parse("a_ref_1")?,
            paint_order: 1,
            bbox_pt: box_not,
            clip_id: None,
            transform: None,
            text: "not".to_string(),
            font_id: SingleLineIdentifier::parse("LiberationSerif-Regular")?,
            font_size_pt: 12.0,
            origin_pt: Point2D::new(44.0, 30.0)?,
            advance_pt: 30.0,
            outline_digest_sha256: sha('2')?,
            glyph_count: 3,
        },
        PageAtom::GlyphRun {
            atom_id: AtomId::parse("a_ref_2")?,
            paint_order: 2,
            bbox_pt: box_pay,
            clip_id: None,
            transform: None,
            text: "pay.".to_string(),
            font_id: SingleLineIdentifier::parse("LiberationSerif-Regular")?,
            font_size_pt: 12.0,
            origin_pt: Point2D::new(78.0, 30.0)?,
            advance_pt: 42.0,
            outline_digest_sha256: sha('3')?,
            glyph_count: 4,
        },
    ];

    let doc = build_page_diff_document(
        DiffBuildRequest {
            profile: DiffProfile::DisarmPreservation,
            input: DocumentPin::new(
                sha('4')?,
                1,
                Some(SingleLineIdentifier::parse("disarmed.pdf")?),
                None,
            )?,
            reference: DocumentPin::new(
                sha('5')?,
                1,
                Some(SingleLineIdentifier::parse("source.pdf")?),
                None,
            )?,
            tolerance_pt: TolerancePt::ZERO,
            coord_origin: CoordOrigin::TopLeft,
            pages: vec![PageInput {
                page: 1,
                page_width_pt: 200.0,
                page_height_pt: 100.0,
                input_atoms,
                reference_atoms,
                exact_cover: None,
                raster: Some(tile_report.metrics),
            }],
            page_subset: None,
            owner_inventory: None,
            include_data_role_scores: false,
            rules: MatcherRules {
                moved_rule: None,
                input_only_rule: None,
                reference_only_rule: Some(RuleId::parse("disarm.dropped_glyph_run")?),
            },
        },
        fuel,
    )?;
    Ok(doc)
}

fn fixture_5_multipage_print_separation(
    fuel: &mut Fuel,
) -> Result<PageDiffDocument, Box<dyn std::error::Error>> {
    let vp = PageViewport::new(100.0, 100.0, 144, CoordOrigin::BottomLeft)?;
    let bar_cmds = vec![
        PathCmd::MoveTo(Point2D::new(20.0, 20.0)?),
        PathCmd::LineTo(Point2D::new(80.0, 20.0)?),
        PathCmd::LineTo(Point2D::new(80.0, 60.0)?),
        PathCmd::LineTo(Point2D::new(20.0, 60.0)?),
        PathCmd::Close,
    ];
    let plates = vec![
        "C".to_string(),
        "M".to_string(),
        "Y".to_string(),
        "K".to_string(),
    ];

    let rgb_p1 = render_scene_rgb(
        vp,
        [255, 255, 255],
        &[SceneOp::FillPath {
            cmds: bar_cmds.clone(),
            rule: ClipRule::NonZero,
            color: vec![20, 40, 180],
            alpha: 1.0,
            transform: Matrix2D::IDENTITY,
        }],
        fuel,
    )?;
    let pl_p1 = render_scene_plates(
        vp,
        plates.clone(),
        &[0, 0, 0, 0],
        &[SceneOp::FillPath {
            cmds: bar_cmds.clone(),
            rule: ClipRule::NonZero,
            color: vec![220, 180, 0, 0],
            alpha: 1.0,
            transform: Matrix2D::IDENTITY,
        }],
        fuel,
    )?;
    let cmp_p1 = compare_pages_raster(&rgb_p1, &rgb_p1, Some((&pl_p1, &pl_p1)), 32, true, fuel)?;

    let rgb_p2_in = render_scene_rgb(
        vp,
        [255, 255, 255],
        &[SceneOp::StrokePath {
            cmds: bar_cmds.clone(),
            stroke_width_pt: 2.0,
            line_cap: LineCap::Butt,
            line_join: LineJoin::Miter,
            miter_limit: DEFAULT_MITER_LIMIT,
            color: vec![20, 45, 180],
            alpha: 1.0,
            transform: Matrix2D::IDENTITY,
        }],
        fuel,
    )?;
    let rgb_p2_ref = render_scene_rgb(
        vp,
        [255, 255, 255],
        &[SceneOp::StrokePath {
            cmds: bar_cmds.clone(),
            stroke_width_pt: 2.0,
            line_cap: LineCap::Butt,
            line_join: LineJoin::Miter,
            miter_limit: DEFAULT_MITER_LIMIT,
            color: vec![20, 40, 180],
            alpha: 1.0,
            transform: Matrix2D::IDENTITY,
        }],
        fuel,
    )?;
    let pl_p2_in = render_scene_plates(
        vp,
        plates.clone(),
        &[0, 0, 0, 0],
        &[SceneOp::FillPath {
            cmds: bar_cmds.clone(),
            rule: ClipRule::NonZero,
            color: vec![220, 185, 0, 0],
            alpha: 1.0,
            transform: Matrix2D::IDENTITY,
        }],
        fuel,
    )?;
    let cmp_p2 = compare_pages_raster(
        &rgb_p2_in,
        &rgb_p2_ref,
        Some((&pl_p2_in, &pl_p1)),
        32,
        true,
        fuel,
    )?;

    let make_bar_atom = |id: &str| -> Result<PageAtom, Box<dyn std::error::Error>> {
        Ok(PageAtom::VectorPath {
            atom_id: AtomId::parse(id)?,
            paint_order: 0,
            bbox_pt: Bbox::new(20.0, 20.0, 80.0, 60.0)?,
            clip_id: None,
            transform: None,
            paint_op: PathPaintOp::fill_and_stroke_evenodd(2.0)?,
            segment_count: 4,
            path_digest_sha256: sha('c')?,
            color_space: VectorColorSpace::DeviceCMYK,
        })
    };

    let doc = build_page_diff_document(
        DiffBuildRequest {
            profile: DiffProfile::PrintSeparation,
            input: DocumentPin::new(
                sha('1')?,
                2,
                Some(SingleLineIdentifier::parse("press-candidate.pdf")?),
                Some(sha('f')?),
            )?,
            reference: DocumentPin::new(
                sha('2')?,
                2,
                Some(SingleLineIdentifier::parse("press-proof.pdf")?),
                Some(sha('f')?),
            )?,
            tolerance_pt: TolerancePt::ZERO,
            coord_origin: CoordOrigin::BottomLeft,
            pages: vec![
                PageInput {
                    page: 1,
                    page_width_pt: 100.0,
                    page_height_pt: 100.0,
                    input_atoms: vec![make_bar_atom("a_in_0")?],
                    reference_atoms: vec![make_bar_atom("a_ref_0")?],
                    exact_cover: Some(ExactCoverPartition {
                        input_assignments: vec![AtomCoverAssignment::Explained {
                            atom_id: AtomId::parse("a_in_0")?,
                            role: SemanticRole::Artifact,
                            owner_id: OwnerId::parse("plate/p1_bar")?,
                        }],
                        reference_assignments: vec![AtomCoverAssignment::Explained {
                            atom_id: AtomId::parse("a_ref_0")?,
                            role: SemanticRole::Artifact,
                            owner_id: OwnerId::parse("plate/p1_bar")?,
                        }],
                    }),
                    raster: Some(cmp_p1.metrics),
                },
                PageInput {
                    page: 2,
                    page_width_pt: 100.0,
                    page_height_pt: 100.0,
                    input_atoms: vec![make_bar_atom("a_in_0")?],
                    reference_atoms: vec![make_bar_atom("a_ref_0")?],
                    exact_cover: Some(ExactCoverPartition {
                        input_assignments: vec![AtomCoverAssignment::Explained {
                            atom_id: AtomId::parse("a_in_0")?,
                            role: SemanticRole::Artifact,
                            owner_id: OwnerId::parse("plate/p2_bar")?,
                        }],
                        reference_assignments: vec![AtomCoverAssignment::Explained {
                            atom_id: AtomId::parse("a_ref_0")?,
                            role: SemanticRole::Artifact,
                            owner_id: OwnerId::parse("plate/p2_bar")?,
                        }],
                    }),
                    raster: Some(cmp_p2.metrics),
                },
            ],
            page_subset: None,
            owner_inventory: Some(OwnerInventory {
                inventory_digest_sha256: sha('a')?,
                inventory_source: SingleLineIdentifier::parse("weavon_print_separation_v1")?,
                owners: vec![
                    OwnerInventoryEntry::new(
                        OwnerId::parse("plate/p1_bar")?,
                        SemanticRole::Artifact,
                        2,
                    )?,
                    OwnerInventoryEntry::new(
                        OwnerId::parse("plate/p2_bar")?,
                        SemanticRole::Artifact,
                        2,
                    )?,
                ],
            }),
            include_data_role_scores: false,
            rules: MatcherRules::default(),
        },
        fuel,
    )?;
    Ok(doc)
}

fn fixture_6_page_subset_nested_clip_and_absent_side(
    fuel: &mut Fuel,
) -> Result<PageDiffDocument, Box<dyn std::error::Error>> {
    let make_p2 = |prefix: &str| -> Result<Vec<PageAtom>, Box<dyn std::error::Error>> {
        Ok(vec![
            PageAtom::Clip {
                atom_id: AtomId::parse(&format!("a_{prefix}_0"))?,
                paint_order: 0,
                bbox_pt: Bbox::new(36.0, 36.0, 576.0, 756.0)?,
                clip_id: None,
                transform: None,
                clip_rule: ClipRule::NonZero,
                path_digest_sha256: sha('1')?,
            },
            PageAtom::Clip {
                atom_id: AtomId::parse(&format!("a_{prefix}_1"))?,
                paint_order: 1,
                bbox_pt: Bbox::new(72.0, 72.0, 540.0, 720.0)?,
                clip_id: Some(AtomId::parse(&format!("a_{prefix}_0"))?),
                transform: Some(Matrix2D::new([1.0, 0.0, 0.0, 1.0, 0.0, 0.0])?),
                clip_rule: ClipRule::EvenOdd,
                path_digest_sha256: sha('2')?,
            },
            PageAtom::GlyphRun {
                atom_id: AtomId::parse(&format!("a_{prefix}_2"))?,
                paint_order: 2,
                bbox_pt: Bbox::new(100.0, 500.0, 220.0, 514.0)?,
                clip_id: Some(AtomId::parse(&format!("a_{prefix}_1"))?),
                transform: Some(Matrix2D::new([0.0, 1.0, -1.0, 0.0, 10.0, 20.0])?),
                text: "Rotated Label".to_string(),
                font_id: SingleLineIdentifier::parse("DejaVuSans")?,
                font_size_pt: 10.0,
                origin_pt: Point2D::new(100.0, 502.0)?,
                advance_pt: 120.0,
                outline_digest_sha256: sha('3')?,
                glyph_count: 13,
            },
        ])
    };

    let p3_ref = vec![PageAtom::GlyphRun {
        atom_id: AtomId::parse("a_ref_0")?,
        paint_order: 0,
        bbox_pt: Bbox::new(72.0, 700.0, 180.0, 712.0)?,
        clip_id: None,
        transform: None,
        text: "Appendix A".to_string(),
        font_id: SingleLineIdentifier::parse("DejaVuSans-Bold")?,
        font_size_pt: 12.0,
        origin_pt: Point2D::new(72.0, 702.0)?,
        advance_pt: 108.0,
        outline_digest_sha256: sha('4')?,
        glyph_count: 10,
    }];

    let doc = build_page_diff_document(
        DiffBuildRequest {
            profile: DiffProfile::VisualParity,
            input: DocumentPin::new(
                sha('a')?,
                2,
                Some(SingleLineIdentifier::parse("short-candidate.pdf")?),
                None,
            )?,
            reference: DocumentPin::new(
                sha('b')?,
                3,
                Some(SingleLineIdentifier::parse("full-reference.pdf")?),
                None,
            )?,
            tolerance_pt: TolerancePt::ZERO,
            coord_origin: CoordOrigin::BottomLeft,
            pages: vec![
                PageInput {
                    page: 2,
                    page_width_pt: 612.0,
                    page_height_pt: 792.0,
                    input_atoms: make_p2("in")?,
                    reference_atoms: make_p2("ref")?,
                    exact_cover: Some(ExactCoverPartition {
                        input_assignments: vec![
                            AtomCoverAssignment::Explained {
                                atom_id: AtomId::parse("a_in_0")?,
                                role: SemanticRole::ClipBoundary,
                                owner_id: OwnerId::parse("p2/clip0")?,
                            },
                            AtomCoverAssignment::Explained {
                                atom_id: AtomId::parse("a_in_1")?,
                                role: SemanticRole::ClipBoundary,
                                owner_id: OwnerId::parse("p2/clip1")?,
                            },
                            AtomCoverAssignment::Explained {
                                atom_id: AtomId::parse("a_in_2")?,
                                role: SemanticRole::FigureAnnotation,
                                owner_id: OwnerId::parse("p2/rot_lbl")?,
                            },
                        ],
                        reference_assignments: vec![
                            AtomCoverAssignment::Explained {
                                atom_id: AtomId::parse("a_ref_0")?,
                                role: SemanticRole::ClipBoundary,
                                owner_id: OwnerId::parse("p2/clip0")?,
                            },
                            AtomCoverAssignment::Explained {
                                atom_id: AtomId::parse("a_ref_1")?,
                                role: SemanticRole::ClipBoundary,
                                owner_id: OwnerId::parse("p2/clip1")?,
                            },
                            AtomCoverAssignment::Explained {
                                atom_id: AtomId::parse("a_ref_2")?,
                                role: SemanticRole::FigureAnnotation,
                                owner_id: OwnerId::parse("p2/rot_lbl")?,
                            },
                        ],
                    }),
                    raster: None,
                },
                PageInput {
                    page: 3,
                    page_width_pt: 612.0,
                    page_height_pt: 792.0,
                    input_atoms: Vec::new(),
                    reference_atoms: p3_ref,
                    exact_cover: Some(ExactCoverPartition {
                        input_assignments: Vec::new(),
                        reference_assignments: vec![AtomCoverAssignment::Explained {
                            atom_id: AtomId::parse("a_ref_0")?,
                            role: SemanticRole::Heading,
                            owner_id: OwnerId::parse("p3/appendix")?,
                        }],
                    }),
                    raster: None,
                },
            ],
            page_subset: Some(vec![2, 3]),
            owner_inventory: Some(OwnerInventory {
                inventory_digest_sha256: sha('c')?,
                inventory_source: SingleLineIdentifier::parse("weavon_subset_scene_v1")?,
                owners: vec![
                    OwnerInventoryEntry::new(
                        OwnerId::parse("p2/clip0")?,
                        SemanticRole::ClipBoundary,
                        2,
                    )?,
                    OwnerInventoryEntry::new(
                        OwnerId::parse("p2/clip1")?,
                        SemanticRole::ClipBoundary,
                        2,
                    )?,
                    OwnerInventoryEntry::new(
                        OwnerId::parse("p2/rot_lbl")?,
                        SemanticRole::FigureAnnotation,
                        2,
                    )?,
                    OwnerInventoryEntry::new(
                        OwnerId::parse("p3/appendix")?,
                        SemanticRole::Heading,
                        1,
                    )?,
                ],
            }),
            include_data_role_scores: false,
            rules: MatcherRules {
                moved_rule: None,
                input_only_rule: None,
                reference_only_rule: Some(RuleId::parse("page_diff.missing_page")?),
            },
        },
        fuel,
    )?;
    Ok(doc)
}

fn fixture_7_empty_zero_atoms(
    fuel: &mut Fuel,
) -> Result<PageDiffDocument, Box<dyn std::error::Error>> {
    let doc = build_page_diff_document(
        DiffBuildRequest {
            profile: DiffProfile::DisarmPreservation,
            input: DocumentPin::new(sha('e')?, 1, None, None)?,
            reference: DocumentPin::new(sha('f')?, 1, None, None)?,
            tolerance_pt: TolerancePt::ZERO,
            coord_origin: CoordOrigin::TopLeft,
            pages: vec![PageInput {
                page: 1,
                page_width_pt: 612.0,
                page_height_pt: 792.0,
                input_atoms: Vec::new(),
                reference_atoms: Vec::new(),
                exact_cover: None,
                raster: None,
            }],
            page_subset: None,
            owner_inventory: None,
            include_data_role_scores: false,
            rules: MatcherRules::default(),
        },
        fuel,
    )?;
    Ok(doc)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let arg = env::args()
        .nth(1)
        .ok_or("usage: emit_rfc6_fixtures <output_dir> | --check-stdin | --validate-lines")?;
    if arg == "--validate-lines" {
        use std::io::BufRead;
        for line in std::io::stdin().lock().lines() {
            let mut fuel = Fuel::new(64 * 1024 * 1024, 50_000_000, 64);
            let valid = weavon_page_diff::validate_json(line?.as_bytes(), &mut fuel).is_ok();
            println!("{}", u8::from(valid));
        }
        return Ok(());
    }
    if arg == "--check-stdin" {
        use std::io::Read;
        let mut buf = Vec::new();
        std::io::stdin().read_to_end(&mut buf)?;
        let mut fuel = Fuel::new(64 * 1024 * 1024, 50_000_000, 64);
        let doc = from_json_verified(&buf, &mut fuel)?;
        let encoded = to_json(&doc, &mut fuel)?;
        let _reparsed = from_json_verified(encoded.as_bytes(), &mut fuel)?;
        return Ok(());
    }
    let out_dir = PathBuf::from(arg);
    fs::create_dir_all(&out_dir)?;

    let mut fuel = Fuel::new(64 * 1024 * 1024, 50_000_000, 64);
    let fixtures: Vec<(&str, PageDiffDocument)> = vec![
        (
            "01_visual_parity_all_kinds.json",
            fixture_1_visual_parity_all_kinds(&mut fuel)?,
        ),
        (
            "02_inverse_typeset_shift_0_05pt.json",
            fixture_2_inverse_typeset_shift_0_05pt(&mut fuel)?,
        ),
        (
            "03_figure_cover_data_roles.json",
            fixture_3_figure_cover_data_roles(&mut fuel)?,
        ),
        (
            "04_disarm_preservation_dropped_not.json",
            fixture_4_disarm_preservation_dropped_not(&mut fuel)?,
        ),
        (
            "05_print_separation_multipage_raster.json",
            fixture_5_multipage_print_separation(&mut fuel)?,
        ),
        (
            "06_page_subset_nested_clip_absent_side.json",
            fixture_6_page_subset_nested_clip_and_absent_side(&mut fuel)?,
        ),
        (
            "07_empty_zero_atoms.json",
            fixture_7_empty_zero_atoms(&mut fuel)?,
        ),
    ];

    for (name, doc) in fixtures {
        let json = to_json(&doc, &mut fuel)?;
        let reparsed = from_json_verified(json.as_bytes(), &mut fuel)?;
        assert_eq!(reparsed.pages.len(), doc.pages.len());
        let path = out_dir.join(name);
        fs::write(&path, json)?;
        println!("wrote {}", path.display());
    }
    Ok(())
}
