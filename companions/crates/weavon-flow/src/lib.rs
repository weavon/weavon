#![no_std]
#![forbid(unsafe_code)]

//! Wave 1 shared layout kernel (`weavon-flow`) for Weavon v0.4.
//!
//! Owns exact integer scaled-point geometry (`Sp`), shared Knuth-Plass stream items, CJK
//! `kinsoku`, RTL geometric mirroring, shared legal move enumeration, strictly separated
//! `OptimizeChooser` vs `ReplayChooser` engines with compile-time profile locks, the GC11
//! exact incremental chapter-island and `WidthCut` pagination engine, the GC07 joint
//! wording plus micro-typography Pareto frontier solver with checked `TooFull` witnesses,
//! and the RFC 13 (`weavon.layout` `1.0`) canonical JSON codec and untrusted-JSON verifier.
//!
//! All library APIs operate purely in memory under caller-supplied `weavon_base::Fuel`
//! budgets with zero filesystem IO and `#![no_std]` + `alloc` portability (including
//! `wasm32-unknown-unknown`).

extern crate alloc;

/// Shared layout and RFC 13 wire verification errors.
pub mod error;
/// GC07 joint wording + bounded micro-typography Pareto frontier solver and `TooFull` witnesses.
pub mod frontier;
/// GC11 exact incremental chapter-island, `WidthCut`, and windowed `StateRow` typesetter.
pub mod incremental;
/// Shared exact integer scaled-point geometry, wrap intervals, CJK `kinsoku`, and RTL mirroring.
pub mod measure;
/// Shared legal line-break and page-break move enumeration and `BoundaryState` types.
pub mod moves;
/// Strictly separated global `OptimizeChooser` and compile-time `Book`/`Fit` profile locks.
pub mod optimize;
/// Strictly separated deterministic single-pass `ReplayChooser` and compile-time `WordReplay` lock.
pub mod replay;
/// RFC 13 (`weavon.layout` `1.0`) canonical JSON serializer and full untrusted-JSON verifier.
pub mod wire;

pub use error::{FlowError, WireError};
pub use frontier::{
    FitBlock, FitBlockMeasure, FitFrontierResult, FitProblem, FitResolution, FitWordingCandidate,
    FrontierPoint, MicroTypographyChoice, SourceAuthority, TooFullWitness, measure_fit_block,
    measure_fit_block_detailed, solve_fit_frontier,
};
pub use incremental::{
    ChapterInput, ChapterIslandSnapshot, CompletionBounds, Freshness, IncrementalBook,
    IncrementalCommitReport, IncrementalEditClass, PageKey, WidthCutRecord, WindowedStateRow,
    join_front_and_back_exact,
};
pub use measure::{
    BboxSp, BoxItem, ExactMicroTypographyBounds, GlueItem, KinsokuClass, KinsokuMode, PENALTY_INF,
    PENALTY_NEG_INF, PageMarginsSp, PenaltyItem, SP_PER_PT, Sp, SpreadLayout, StreamItem,
    TextDirection, WrapInterval, available_wrap_intervals, build_cjk_stream, can_break_between,
    classify_kinsoku, digits_base10, mirror_bbox, mirror_spread, mirror_table_columns, pow10_u64,
};
pub use moves::{
    BoundaryState, FloatQueueCounts, LegalLineBreak, LegalPageTransition, LineFitMetrics,
    NoteTailState, PageSide, RawLineMeasure, StreamPrefixSums, enumerate_legal_line_breaks,
    evaluate_line_fit,
};
pub use optimize::{
    BookIncrementalProfile, COST_INF, CrossRefSpec, FlowBlock, MultilingualFitProfile,
    OptimizeChooser, PageDpState, PageModelConfig, PageStep, PaginationSolution,
    ParagraphBreakSolution, ParagraphOptimizeConfig,
};
pub use replay::{
    AnchorWrapMode, AnchoredDrawing, PlacedAnchor, PlacedReplayLine, ReplayChooser,
    ReplayPageSummary, ReplayParagraph, ReplayPolicy, WordCompatVersion, WordReplayOutput,
    WordReplayProfile,
};
pub use wire::{
    CertificatePinRole, ChooserKind, EditClass, FORBIDDEN_CERTIFICATE_KEYS, FORBIDDEN_LAYOUT_KEYS,
    FORBIDDEN_LAYOUT_VALUES, GroundedCertificate, LayoutDocument, LayoutProfile, OptimumCandidate,
    OptimumCertificateInput, RFC13_SCHEMA, RFC13_SCHEMA_VERSION, TimingTelemetry,
    TooFullCertificateInput, WireBookIncrementalState, WireChapterIsland, WireFitOutcome,
    WireMicroTypographyBounds, WireMultilingualFitContract, WirePageFrame, WireRational,
    WireStateRow, WireWidthCut, WireWordReplayConfig, WireWordingCandidate,
    build_optimum_certificate, build_toofull_certificate, canonical_page_frames_bytes,
    canonical_page_population_bytes, canonical_policy_bytes,
};
