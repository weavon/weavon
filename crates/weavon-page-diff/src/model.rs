use crate::error::{Error, Result, escape_control_chars};
use crate::ids::{
    AtomId, Bbox, Matrix2D, OwnerId, Point2D, RuleId, Sha256Hex, SingleLineIdentifier, TolerancePt,
    normalize_zero,
};

/// RFC 6 schema identifier constant.
pub const SCHEMA_NAME: &str = "weavon.page_diff";
/// RFC 6 schema version constant.
pub const SCHEMA_VERSION: &str = "1.0";

/// RFC 6 comparison profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DiffProfile {
    VisualParity,
    InverseTypeset,
    FigureCover,
    DisarmPreservation,
    PrintSeparation,
}

impl DiffProfile {
    /// Wire string representation.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::VisualParity => "visual_parity",
            Self::InverseTypeset => "inverse_typeset",
            Self::FigureCover => "figure_cover",
            Self::DisarmPreservation => "disarm_preservation",
            Self::PrintSeparation => "print_separation",
        }
    }

    /// Parse wire profile name.
    pub fn from_wire(s: &str) -> Option<Self> {
        match s {
            "visual_parity" => Some(Self::VisualParity),
            "inverse_typeset" => Some(Self::InverseTypeset),
            "figure_cover" => Some(Self::FigureCover),
            "disarm_preservation" => Some(Self::DisarmPreservation),
            "print_separation" => Some(Self::PrintSeparation),
            _ => None,
        }
    }
}

/// Canonical coordinate origin for page positions and bounding boxes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CoordOrigin {
    BottomLeft,
    TopLeft,
}

impl CoordOrigin {
    /// Wire string representation.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::BottomLeft => "bottom-left",
            Self::TopLeft => "top-left",
        }
    }

    /// Parse wire coordinate origin name.
    pub fn from_wire(s: &str) -> Option<Self> {
        match s {
            "bottom-left" => Some(Self::BottomLeft),
            "top-left" => Some(Self::TopLeft),
            _ => None,
        }
    }
}

/// Pinned input or reference document identity.
///
/// Redaction boundary: never emit `weavon.page_diff` for a redacted document, because
/// `DocumentPin` carries `digest_sha256` of the full source bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentPin {
    pub digest_sha256: Sha256Hex,
    pub page_count: u64,
    pub source_id: Option<SingleLineIdentifier>,
    pub icc_profile_sha256: Option<Sha256Hex>,
}

impl DocumentPin {
    /// Validate `page_count >= 1` and construct a `DocumentPin`.
    pub fn new(
        digest_sha256: Sha256Hex,
        page_count: u64,
        source_id: Option<SingleLineIdentifier>,
        icc_profile_sha256: Option<Sha256Hex>,
    ) -> Result<Self> {
        if page_count == 0 {
            return Err(Error::InvalidNumber {
                path: "DocumentPin.page_count".to_string(),
                detail: "page_count must be >= 1".to_string(),
            });
        }
        Ok(Self {
            digest_sha256,
            page_count,
            source_id,
            icc_profile_sha256,
        })
    }
}

/// Paint operation for a `VectorPath` atom, encoding `stroke_width_pt` strictly iff stroked.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PathPaintOp {
    Stroke { stroke_width_pt: f64 },
    FillNonZero,
    FillEvenOdd,
    FillAndStrokeNonZero { stroke_width_pt: f64 },
    FillAndStrokeEvenOdd { stroke_width_pt: f64 },
}

impl PathPaintOp {
    /// Construct a `Stroke` op after checking `stroke_width_pt` is finite and `>= 0.0`.
    pub fn stroke(stroke_width_pt: f64) -> Result<Self> {
        let w = check_non_neg_finite(stroke_width_pt, "stroke_width_pt")?;
        Ok(Self::Stroke { stroke_width_pt: w })
    }

    /// Construct a `FillAndStrokeNonZero` op after validating `stroke_width_pt`.
    pub fn fill_and_stroke_nonzero(stroke_width_pt: f64) -> Result<Self> {
        let w = check_non_neg_finite(stroke_width_pt, "stroke_width_pt")?;
        Ok(Self::FillAndStrokeNonZero { stroke_width_pt: w })
    }

    /// Construct a `FillAndStrokeEvenOdd` op after validating `stroke_width_pt`.
    pub fn fill_and_stroke_evenodd(stroke_width_pt: f64) -> Result<Self> {
        let w = check_non_neg_finite(stroke_width_pt, "stroke_width_pt")?;
        Ok(Self::FillAndStrokeEvenOdd { stroke_width_pt: w })
    }

    /// Wire name of the paint operation.
    pub const fn wire_name(self) -> &'static str {
        match self {
            Self::Stroke { .. } => "stroke",
            Self::FillNonZero => "fill_nonzero",
            Self::FillEvenOdd => "fill_evenodd",
            Self::FillAndStrokeNonZero { .. } => "fill_and_stroke_nonzero",
            Self::FillAndStrokeEvenOdd { .. } => "fill_and_stroke_evenodd",
        }
    }

    /// Discrete tag index ignoring stroke width.
    pub const fn tag(self) -> u8 {
        match self {
            Self::Stroke { .. } => 0,
            Self::FillNonZero => 1,
            Self::FillEvenOdd => 2,
            Self::FillAndStrokeNonZero { .. } => 3,
            Self::FillAndStrokeEvenOdd { .. } => 4,
        }
    }

    /// Stroke width in points when stroked, or `None` for fill-only ops.
    pub const fn stroke_width_pt(self) -> Option<f64> {
        match self {
            Self::Stroke { stroke_width_pt }
            | Self::FillAndStrokeNonZero { stroke_width_pt }
            | Self::FillAndStrokeEvenOdd { stroke_width_pt } => Some(stroke_width_pt),
            Self::FillNonZero | Self::FillEvenOdd => None,
        }
    }

    /// Construct from wire paint-op string and optional `stroke_width_pt`.
    pub fn from_wire(op: &str, stroke_width_pt: Option<f64>, path: &str) -> Result<Self> {
        match op {
            "stroke" => {
                let w = stroke_width_pt.ok_or_else(|| Error::SchemaViolation {
                    path: format!("{path}.stroke_width_pt"),
                    detail: "missing required property 'stroke_width_pt' for 'stroke'".to_string(),
                })?;
                Self::stroke(w)
            }
            "fill_and_stroke_nonzero" => {
                let w = stroke_width_pt.ok_or_else(|| Error::SchemaViolation {
                    path: format!("{path}.stroke_width_pt"),
                    detail:
                        "missing required property 'stroke_width_pt' for 'fill_and_stroke_nonzero'"
                            .to_string(),
                })?;
                Self::fill_and_stroke_nonzero(w)
            }
            "fill_and_stroke_evenodd" => {
                let w = stroke_width_pt.ok_or_else(|| Error::SchemaViolation {
                    path: format!("{path}.stroke_width_pt"),
                    detail:
                        "missing required property 'stroke_width_pt' for 'fill_and_stroke_evenodd'"
                            .to_string(),
                })?;
                Self::fill_and_stroke_evenodd(w)
            }
            "fill_nonzero" => {
                if stroke_width_pt.is_some() {
                    return Err(Error::SchemaViolation {
                        path: format!("{path}.stroke_width_pt"),
                        detail: "stroke_width_pt is forbidden for 'fill_nonzero'".to_string(),
                    });
                }
                Ok(Self::FillNonZero)
            }
            "fill_evenodd" => {
                if stroke_width_pt.is_some() {
                    return Err(Error::SchemaViolation {
                        path: format!("{path}.stroke_width_pt"),
                        detail: "stroke_width_pt is forbidden for 'fill_evenodd'".to_string(),
                    });
                }
                Ok(Self::FillEvenOdd)
            }
            other => Err(Error::SchemaViolation {
                path: format!("{path}.paint_op"),
                detail: format!("unknown paint_op '{}'", escape_control_chars(other)),
            }),
        }
    }
}

/// Color space of a `VectorPath` atom.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum VectorColorSpace {
    DeviceGray,
    DeviceRGB,
    DeviceCMYK,
    ICCBased,
    Separation,
    DeviceN,
}

impl VectorColorSpace {
    /// Wire string representation.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DeviceGray => "DeviceGray",
            Self::DeviceRGB => "DeviceRGB",
            Self::DeviceCMYK => "DeviceCMYK",
            Self::ICCBased => "ICCBased",
            Self::Separation => "Separation",
            Self::DeviceN => "DeviceN",
        }
    }

    /// Parse wire color space name.
    pub fn from_wire(s: &str) -> Option<Self> {
        match s {
            "DeviceGray" => Some(Self::DeviceGray),
            "DeviceRGB" => Some(Self::DeviceRGB),
            "DeviceCMYK" => Some(Self::DeviceCMYK),
            "ICCBased" => Some(Self::ICCBased),
            "Separation" => Some(Self::Separation),
            "DeviceN" => Some(Self::DeviceN),
            _ => None,
        }
    }
}

/// Color space of a `RasterImage` atom.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum RasterColorSpace {
    DeviceGray,
    DeviceRGB,
    DeviceCMYK,
    ICCBased,
    Indexed,
}

impl RasterColorSpace {
    /// Wire string representation.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DeviceGray => "DeviceGray",
            Self::DeviceRGB => "DeviceRGB",
            Self::DeviceCMYK => "DeviceCMYK",
            Self::ICCBased => "ICCBased",
            Self::Indexed => "Indexed",
        }
    }

    /// Parse wire color space name.
    pub fn from_wire(s: &str) -> Option<Self> {
        match s {
            "DeviceGray" => Some(Self::DeviceGray),
            "DeviceRGB" => Some(Self::DeviceRGB),
            "DeviceCMYK" => Some(Self::DeviceCMYK),
            "ICCBased" => Some(Self::ICCBased),
            "Indexed" => Some(Self::Indexed),
            _ => None,
        }
    }
}

/// Winding fill or clip rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ClipRule {
    NonZero,
    EvenOdd,
}

impl ClipRule {
    /// Wire string representation.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NonZero => "nonzero",
            Self::EvenOdd => "evenodd",
        }
    }

    /// Parse wire clip rule name.
    pub fn from_wire(s: &str) -> Option<Self> {
        match s {
            "nonzero" => Some(Self::NonZero),
            "evenodd" => Some(Self::EvenOdd),
            _ => None,
        }
    }
}

/// Discriminant for the four canonical RFC 6 `PageAtom` kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum AtomKind {
    GlyphRun,
    VectorPath,
    RasterImage,
    Clip,
}

impl AtomKind {
    /// Wire string representation.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::GlyphRun => "glyph_run",
            Self::VectorPath => "vector_path",
            Self::RasterImage => "raster_image",
            Self::Clip => "clip",
        }
    }

    /// Parse wire atom kind name.
    pub fn from_wire(s: &str) -> Option<Self> {
        match s {
            "glyph_run" => Some(Self::GlyphRun),
            "vector_path" => Some(Self::VectorPath),
            "raster_image" => Some(Self::RasterImage),
            "clip" => Some(Self::Clip),
            _ => None,
        }
    }
}

/// Canonical page atom occurring in paint order on one page side.
#[derive(Debug, Clone, PartialEq)]
pub enum PageAtom {
    GlyphRun {
        atom_id: AtomId,
        paint_order: u64,
        bbox_pt: Bbox,
        clip_id: Option<AtomId>,
        transform: Option<Matrix2D>,
        text: String,
        font_id: SingleLineIdentifier,
        font_size_pt: f64,
        origin_pt: Point2D,
        advance_pt: f64,
        outline_digest_sha256: Sha256Hex,
        glyph_count: u64,
    },
    VectorPath {
        atom_id: AtomId,
        paint_order: u64,
        bbox_pt: Bbox,
        clip_id: Option<AtomId>,
        transform: Option<Matrix2D>,
        paint_op: PathPaintOp,
        segment_count: u64,
        path_digest_sha256: Sha256Hex,
        color_space: VectorColorSpace,
    },
    RasterImage {
        atom_id: AtomId,
        paint_order: u64,
        bbox_pt: Bbox,
        clip_id: Option<AtomId>,
        transform: Option<Matrix2D>,
        pixel_width: u64,
        pixel_height: u64,
        pixel_digest_sha256: Sha256Hex,
        color_space: RasterColorSpace,
        effective_dpi: f64,
    },
    Clip {
        atom_id: AtomId,
        paint_order: u64,
        bbox_pt: Bbox,
        clip_id: Option<AtomId>,
        transform: Option<Matrix2D>,
        clip_rule: ClipRule,
        path_digest_sha256: Sha256Hex,
    },
}

impl PageAtom {
    /// Atom identifier.
    pub fn atom_id(&self) -> &AtomId {
        match self {
            Self::GlyphRun { atom_id, .. }
            | Self::VectorPath { atom_id, .. }
            | Self::RasterImage { atom_id, .. }
            | Self::Clip { atom_id, .. } => atom_id,
        }
    }

    /// Atom kind discriminant.
    pub const fn kind(&self) -> AtomKind {
        match self {
            Self::GlyphRun { .. } => AtomKind::GlyphRun,
            Self::VectorPath { .. } => AtomKind::VectorPath,
            Self::RasterImage { .. } => AtomKind::RasterImage,
            Self::Clip { .. } => AtomKind::Clip,
        }
    }

    /// Zero-based paint order index on this page side.
    pub const fn paint_order(&self) -> u64 {
        match self {
            Self::GlyphRun { paint_order, .. }
            | Self::VectorPath { paint_order, .. }
            | Self::RasterImage { paint_order, .. }
            | Self::Clip { paint_order, .. } => *paint_order,
        }
    }

    /// Bounding box in canonical page points.
    pub const fn bbox_pt(&self) -> Bbox {
        match self {
            Self::GlyphRun { bbox_pt, .. }
            | Self::VectorPath { bbox_pt, .. }
            | Self::RasterImage { bbox_pt, .. }
            | Self::Clip { bbox_pt, .. } => *bbox_pt,
        }
    }

    /// Optional earlier `clip` atom reference on the same page side.
    pub fn clip_id(&self) -> Option<&AtomId> {
        match self {
            Self::GlyphRun { clip_id, .. }
            | Self::VectorPath { clip_id, .. }
            | Self::RasterImage { clip_id, .. }
            | Self::Clip { clip_id, .. } => clip_id.as_ref(),
        }
    }

    /// Optional 2D affine transform (`None` denotes identity).
    pub const fn transform(&self) -> Option<Matrix2D> {
        match self {
            Self::GlyphRun { transform, .. }
            | Self::VectorPath { transform, .. }
            | Self::RasterImage { transform, .. }
            | Self::Clip { transform, .. } => *transform,
        }
    }

    /// Effective 2x2 linear transform `[a, b, c, d]`, defaulting to identity `[1, 0, 0, 1]`.
    pub const fn linear_transform(&self) -> [f64; 4] {
        match self.transform() {
            Some(m) => m.linear(),
            None => Matrix2D::IDENTITY.linear(),
        }
    }

    /// Canonical RFC 6 comparison point (`origin_pt` for `GlyphRun`, lower-left `bbox_pt` otherwise).
    pub const fn canonical_point(&self) -> Point2D {
        match self {
            Self::GlyphRun { origin_pt, .. } => *origin_pt,
            Self::VectorPath { bbox_pt, .. }
            | Self::RasterImage { bbox_pt, .. }
            | Self::Clip { bbox_pt, .. } => bbox_pt.lower_left(),
        }
    }

    /// Validate variant-specific scalar invariants on an in-memory `PageAtom`.
    pub fn validate_fields(&self, path: &str) -> Result<()> {
        self.validate_fields_at(path, None)
    }

    pub(crate) fn validate_fields_at(&self, path: &str, idx: Option<usize>) -> Result<()> {
        let fmt_field = |field: &str| match idx {
            Some(i) => format!("{path}[{i}].{field}"),
            None => format!("{path}.{field}"),
        };
        match self {
            Self::GlyphRun {
                text,
                font_size_pt,
                advance_pt,
                glyph_count,
                ..
            } => {
                if text.is_empty() {
                    return Err(Error::SchemaViolation {
                        path: fmt_field("text"),
                        detail: "glyph_run text must be non-empty".to_string(),
                    });
                }
                if !font_size_pt.is_finite() || *font_size_pt <= 0.0 {
                    return Err(Error::InvalidNumber {
                        path: fmt_field("font_size_pt"),
                        detail: format!("must be finite and > 0.0, got {font_size_pt}"),
                    });
                }
                if !advance_pt.is_finite() || *advance_pt < 0.0 {
                    return Err(Error::InvalidNumber {
                        path: fmt_field("advance_pt"),
                        detail: format!("must be finite and >= 0.0, got {advance_pt}"),
                    });
                }
                if *glyph_count == 0 {
                    return Err(Error::InvalidNumber {
                        path: fmt_field("glyph_count"),
                        detail: "glyph_count must be >= 1".to_string(),
                    });
                }
            }
            Self::VectorPath {
                paint_op,
                segment_count,
                ..
            } => {
                if let Some(w) = paint_op.stroke_width_pt()
                    && (!w.is_finite() || w < 0.0)
                {
                    return Err(Error::InvalidNumber {
                        path: fmt_field("stroke_width_pt"),
                        detail: format!("must be finite and >= 0.0, got {w}"),
                    });
                }
                if *segment_count == 0 {
                    return Err(Error::InvalidNumber {
                        path: fmt_field("segment_count"),
                        detail: "segment_count must be >= 1".to_string(),
                    });
                }
            }
            Self::RasterImage {
                pixel_width,
                pixel_height,
                effective_dpi,
                ..
            } => {
                if *pixel_width == 0 {
                    return Err(Error::InvalidNumber {
                        path: fmt_field("pixel_width"),
                        detail: "pixel_width must be >= 1".to_string(),
                    });
                }
                if *pixel_height == 0 {
                    return Err(Error::InvalidNumber {
                        path: fmt_field("pixel_height"),
                        detail: "pixel_height must be >= 1".to_string(),
                    });
                }
                if !effective_dpi.is_finite() || *effective_dpi <= 0.0 {
                    return Err(Error::InvalidNumber {
                        path: fmt_field("effective_dpi"),
                        detail: format!("must be finite and > 0.0, got {effective_dpi}"),
                    });
                }
            }
            Self::Clip { .. } => {}
        }
        Ok(())
    }
}

/// Deterministic page diff ledger entry.
#[derive(Debug, Clone, PartialEq)]
pub enum LedgerEntry {
    Same {
        atom_kind: AtomKind,
        input_atom_id: AtomId,
        reference_atom_id: AtomId,
        shift_pt: Point2D,
        shift_norm_pt: f64,
    },
    Moved {
        atom_kind: AtomKind,
        input_atom_id: AtomId,
        reference_atom_id: AtomId,
        shift_pt: Point2D,
        shift_norm_pt: f64,
        rule: Option<RuleId>,
    },
    InputOnly {
        atom_kind: AtomKind,
        input_atom_id: AtomId,
        bbox_pt: Bbox,
        rule: Option<RuleId>,
    },
    ReferenceOnly {
        atom_kind: AtomKind,
        reference_atom_id: AtomId,
        bbox_pt: Bbox,
        rule: Option<RuleId>,
    },
}

/// Closed set of 17 RFC 6 semantic roles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SemanticRole {
    BodyText,
    Heading,
    TableCell,
    TableRule,
    MathSymbol,
    Footnote,
    HeaderFooter,
    Caption,
    FigureDataSeries,
    FigureAxis,
    FigureGridline,
    FigureLegend,
    FigureAnnotation,
    DiagramNode,
    DiagramConnector,
    ClipBoundary,
    Artifact,
}

impl SemanticRole {
    /// Wire string representation.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::BodyText => "body_text",
            Self::Heading => "heading",
            Self::TableCell => "table_cell",
            Self::TableRule => "table_rule",
            Self::MathSymbol => "math_symbol",
            Self::Footnote => "footnote",
            Self::HeaderFooter => "header_footer",
            Self::Caption => "caption",
            Self::FigureDataSeries => "figure_data_series",
            Self::FigureAxis => "figure_axis",
            Self::FigureGridline => "figure_gridline",
            Self::FigureLegend => "figure_legend",
            Self::FigureAnnotation => "figure_annotation",
            Self::DiagramNode => "diagram_node",
            Self::DiagramConnector => "diagram_connector",
            Self::ClipBoundary => "clip_boundary",
            Self::Artifact => "artifact",
        }
    }

    /// Parse wire semantic role string.
    pub fn from_wire(s: &str) -> Option<Self> {
        match s {
            "body_text" => Some(Self::BodyText),
            "heading" => Some(Self::Heading),
            "table_cell" => Some(Self::TableCell),
            "table_rule" => Some(Self::TableRule),
            "math_symbol" => Some(Self::MathSymbol),
            "footnote" => Some(Self::Footnote),
            "header_footer" => Some(Self::HeaderFooter),
            "caption" => Some(Self::Caption),
            "figure_data_series" => Some(Self::FigureDataSeries),
            "figure_axis" => Some(Self::FigureAxis),
            "figure_gridline" => Some(Self::FigureGridline),
            "figure_legend" => Some(Self::FigureLegend),
            "figure_annotation" => Some(Self::FigureAnnotation),
            "diagram_node" => Some(Self::DiagramNode),
            "diagram_connector" => Some(Self::DiagramConnector),
            "clip_boundary" => Some(Self::ClipBoundary),
            "artifact" => Some(Self::Artifact),
            _ => None,
        }
    }

    /// Return `true` iff this role counts toward `data_role_explained_atoms` and `data_role_total_atoms`.
    pub const fn is_data_role(self) -> bool {
        matches!(
            self,
            Self::FigureDataSeries | Self::DiagramNode | Self::DiagramConnector
        )
    }
}

/// Closed set of 5 RFC 6 residual reasons.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ResidualReason {
    UnrecognizedMark,
    UnownedLabel,
    AmbiguousOverlap,
    UnsupportedOperator,
    UnassignedVisualOnly,
}

impl ResidualReason {
    /// Wire string representation.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::UnrecognizedMark => "unrecognized_mark",
            Self::UnownedLabel => "unowned_label",
            Self::AmbiguousOverlap => "ambiguous_overlap",
            Self::UnsupportedOperator => "unsupported_operator",
            Self::UnassignedVisualOnly => "unassigned_visual_only",
        }
    }

    /// Parse wire residual reason string.
    pub fn from_wire(s: &str) -> Option<Self> {
        match s {
            "unrecognized_mark" => Some(Self::UnrecognizedMark),
            "unowned_label" => Some(Self::UnownedLabel),
            "ambiguous_overlap" => Some(Self::AmbiguousOverlap),
            "unsupported_operator" => Some(Self::UnsupportedOperator),
            "unassigned_visual_only" => Some(Self::UnassignedVisualOnly),
            _ => None,
        }
    }
}

/// Exact-cover assignment for one atom on one page side.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AtomCoverAssignment {
    Explained {
        atom_id: AtomId,
        role: SemanticRole,
        owner_id: OwnerId,
    },
    Residual {
        atom_id: AtomId,
        residual_reason: ResidualReason,
    },
}

impl AtomCoverAssignment {
    /// Target atom identifier.
    pub fn atom_id(&self) -> &AtomId {
        match self {
            Self::Explained { atom_id, .. } | Self::Residual { atom_id, .. } => atom_id,
        }
    }
}

/// Complete exact-cover partition covering every atom on both sides of a page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExactCoverPartition {
    pub input_assignments: Vec<AtomCoverAssignment>,
    pub reference_assignments: Vec<AtomCoverAssignment>,
}

/// Declared semantic owner entry inside `OwnerInventory`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnerInventoryEntry {
    pub owner_id: OwnerId,
    pub role: SemanticRole,
    pub expected_atoms: u64,
}

impl OwnerInventoryEntry {
    /// Validate `expected_atoms >= 1` and construct an entry.
    pub fn new(owner_id: OwnerId, role: SemanticRole, expected_atoms: u64) -> Result<Self> {
        if expected_atoms == 0 {
            return Err(Error::InvalidNumber {
                path: "OwnerInventoryEntry.expected_atoms".to_string(),
                detail: "expected_atoms must be >= 1".to_string(),
            });
        }
        Ok(Self {
            owner_id,
            role,
            expected_atoms,
        })
    }
}

/// Independent semantic owner inventory pinned by digest and source identifier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnerInventory {
    pub inventory_digest_sha256: Sha256Hex,
    pub inventory_source: SingleLineIdentifier,
    pub owners: Vec<OwnerInventoryEntry>,
}

/// Per-page atom and shift ledger counts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageSummary {
    pub input_atom_count: u64,
    pub reference_atom_count: u64,
    pub same_count: u64,
    pub moved_count: u64,
    pub input_only_count: u64,
    pub reference_only_count: u64,
    pub max_shift_pt: f64,
}

/// Per-page or document-wide raster comparison metrics.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageRasterMetrics {
    pub dpi: u32,
    pub total_pixels: u64,
    pub different_pixels: u64,
    pub max_channel_delta: u8,
    pub max_delta_e00: Option<f64>,
    pub plate_mismatches: Option<u64>,
}

impl PageRasterMetrics {
    /// Validate all RFC 6 raster metric invariants.
    pub fn validate(&self, path: &str) -> Result<()> {
        if !(36..=2400).contains(&self.dpi) {
            return Err(Error::InvalidNumber {
                path: format!("{path}.dpi"),
                detail: format!("dpi must be in 36..=2400, got {}", self.dpi),
            });
        }
        if self.total_pixels == 0 {
            return Err(Error::InvalidNumber {
                path: format!("{path}.total_pixels"),
                detail: "total_pixels must be >= 1".to_string(),
            });
        }
        if self.different_pixels > self.total_pixels {
            return Err(Error::SemanticViolation {
                path: format!("{path}.different_pixels"),
                detail: format!(
                    "{} exceeds total_pixels {}",
                    self.different_pixels, self.total_pixels
                ),
            });
        }
        if self.different_pixels == 0 && self.max_channel_delta != 0 {
            return Err(Error::SemanticViolation {
                path: format!("{path}.max_channel_delta"),
                detail: "must be 0 when different_pixels is 0".to_string(),
            });
        }
        if self.different_pixels > 0 && self.max_channel_delta == 0 {
            return Err(Error::SemanticViolation {
                path: format!("{path}.max_channel_delta"),
                detail: "must be > 0 when different_pixels > 0".to_string(),
            });
        }
        if let Some(de) = self.max_delta_e00 {
            check_non_neg_finite(de, &format!("{path}.max_delta_e00"))?;
        }
        Ok(())
    }
}

/// Single page comparison record.
#[derive(Debug, Clone, PartialEq)]
pub struct PageDiff {
    pub page: u64,
    pub page_width_pt: f64,
    pub page_height_pt: f64,
    pub input_atoms: Vec<PageAtom>,
    pub reference_atoms: Vec<PageAtom>,
    pub ledger: Vec<LedgerEntry>,
    pub exact_cover: ExactCoverPartition,
    pub summary: PageSummary,
    pub raster: Option<PageRasterMetrics>,
}

/// Document-wide redraw aggregation metrics (kept strictly separate from semantic scores).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RedrawMetrics {
    pub total_input_atoms: u64,
    pub total_reference_atoms: u64,
    pub same_atoms: u64,
    pub moved_atoms: u64,
    pub input_only_atoms: u64,
    pub reference_only_atoms: u64,
    pub max_shift_pt: f64,
    pub matched_atom_share: f64,
    pub raster_summary: Option<PageRasterMetrics>,
}

/// Paired data-role coverage counts (both present together or both absent, per RFC 6 `dependentRequired`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DataRoleCounts {
    pub explained_atoms: u64,
    pub total_atoms: u64,
}

/// Document-wide semantic explanation metrics (kept strictly separate from redraw metrics).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SemanticScores {
    pub explained_input_atoms: u64,
    pub residual_input_atoms: u64,
    pub explained_reference_atoms: u64,
    pub residual_reference_atoms: u64,
    pub explained_share_input: f64,
    pub explained_share_reference: f64,
    pub data_role: Option<DataRoleCounts>,
}

impl SemanticScores {
    /// Explained atoms in `{FigureDataSeries, DiagramNode, DiagramConnector}`.
    pub const fn data_role_explained_atoms(&self) -> Option<u64> {
        match self.data_role {
            Some(c) => Some(c.explained_atoms),
            None => None,
        }
    }

    /// Total expected data-role atoms declared in `owner_inventory`.
    pub const fn data_role_total_atoms(&self) -> Option<u64> {
        match self.data_role {
            Some(c) => Some(c.total_atoms),
            None => None,
        }
    }
}

/// Complete RFC 6 `weavon.page_diff` document.
///
/// Redaction boundary: never emit this document for a redacted PDF because `input` pins
/// the original document SHA-256. No verdict or combined-score fields exist on this type.
#[derive(Debug, Clone, PartialEq)]
pub struct PageDiffDocument {
    pub profile: DiffProfile,
    pub input: DocumentPin,
    pub reference: DocumentPin,
    pub tolerance_pt: TolerancePt,
    pub coord_origin: CoordOrigin,
    pub pages: Vec<PageDiff>,
    pub page_subset: Option<Vec<u64>>,
    pub owner_inventory: Option<OwnerInventory>,
    pub redraw_metrics: RedrawMetrics,
    pub semantic_scores: SemanticScores,
}

pub(crate) fn check_pos_finite(v: f64, path: &str) -> Result<f64> {
    if !v.is_finite() || v <= 0.0 {
        return Err(Error::InvalidNumber {
            path: path.to_string(),
            detail: format!("must be finite and > 0.0, got {v}"),
        });
    }
    Ok(v)
}

pub(crate) fn check_non_neg_finite(v: f64, path: &str) -> Result<f64> {
    if !v.is_finite() || v < 0.0 {
        return Err(Error::InvalidNumber {
            path: path.to_string(),
            detail: format!("must be finite and >= 0.0, got {v}"),
        });
    }
    Ok(normalize_zero(v))
}
