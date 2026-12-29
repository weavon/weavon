#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![forbid(unsafe_code)]

//! Canonical RFC 6 (`weavon.page_diff`) page atom model, deterministic matching,
//! bounded exact-cover partitioning with independent semantic owner-recovery verification,
//! a rasterizer with analytic coverage and winding samples, tile preservation
//! diffing, deterministic CIEDE2000 color difference, and multi-plate separation comparison.
//!
//! All parsing, matching, rasterization, and JSON encoding operate strictly on in-memory slices
//! and types under explicit [`weavon_base::Fuel`] budgets, with zero filesystem IO and zero
//! system `libm` calls.
//!
//! # Redaction boundary
//!
//! Never emit `weavon.page_diff` for a redacted document. Every `weavon.page_diff` payload pins
//! `input.digest_sha256`, which exposes the full original document digest. No verdict or combined
//! score field is permitted anywhere on the wire or in the domain types.

/// Exact-cover partitioning, owner-inventory binding, and independent owner-recovery verification.
pub mod cover;
/// Deterministic page atom matching and validated RFC 6 document construction.
pub mod diff;
/// Typed error hierarchy covering fuel exhaustion, JSON syntax, schema, semantics, and recovery.
pub mod error;
mod exact_dec;
/// Branded validated RFC 6 identifiers and geometric primitives.
pub mod ids;
/// Complete RFC 6 domain model (`PageDiffDocument`, `PageAtom`, `LedgerEntry`, scores, and pins).
pub mod model;
/// Pure-Rust analytic rasterizer, tile diffing, deterministic CIEDE2000, and separation plates.
pub mod raster;
/// Deterministic RFC 6 canonical JSON serializer and complete untrusted-JSON verifier.
pub mod wire;

pub use cover::{
    OwnerRecoveryReport, OwnerRenderProvenance, OwnerRenderRequest, OwnerRenderedAtoms,
    ProvenanceSide, build_visual_only_cover, verify_owner_recovery,
    verify_owner_recovery_from_inventory,
};
pub use diff::{
    DiffBuildRequest, MatcherRules, PageInput, PageMatchResult, PageVisibilityReport,
    VisibilityHazard, VisibilityHazardKind, audit_page_visibility, build_page_diff_document,
    diff_page_atoms, rollup_page_rasters, validate_atom_stream,
};
pub use error::{Error, Result};
pub use ids::{
    AtomId, Bbox, Matrix2D, OwnerId, Point2D, RecoveryTolerancePt, RuleId, Sha256Hex,
    SingleLineIdentifier, TolerancePt,
};
pub use model::{
    AtomCoverAssignment, AtomKind, ClipRule, CoordOrigin, DataRoleCounts, DiffProfile, DocumentPin,
    ExactCoverPartition, LedgerEntry, OwnerInventory, OwnerInventoryEntry, PageAtom, PageDiff,
    PageDiffDocument, PageRasterMetrics, PageSummary, PathPaintOp, RasterColorSpace, RedrawMetrics,
    ResidualReason, SCHEMA_NAME, SCHEMA_VERSION, SemanticRole, SemanticScores, VectorColorSpace,
};
pub use raster::{
    DEFAULT_MITER_LIMIT, LabColor, LineCap, LineJoin, MAX_RASTER_COORD, PageRasterComparison,
    PageViewport, PathCmd, PlateChannelDiff, PlateDiffReport, PlateSurface, RgbSurface, SceneOp,
    TileDiff, TileDiffReport, ciede2000, compare_pages_raster, compare_plates, diff_tiles,
    render_scene_plates, render_scene_rgb, srgb_delta_e00, srgb_u8_to_lab,
};
pub use wire::{from_json_verified, to_json, validate_json};
