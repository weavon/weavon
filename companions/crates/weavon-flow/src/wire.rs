//! RFC 13 (`weavon.layout` `1.0`) canonical JSON codec, full untrusted-JSON verifier,
//! and paired RFC 7 (`weavon.certificate` `1.0`) replay verifier.
//!
//! Built strictly on `weavon_base::json::JsonValue`, `weavon_base::hash::Sha256`, and `Fuel`
//! with zero external crates and zero filesystem IO. Enforces every structural and semantic
//! invariant of `layout.schema.json`, `rfc-013-layout.md`, and paired `certificate.schema.json`
//! cost-table certificates.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::cmp::Ordering;
use weavon_base::fuel::{BoundedBuf, BoundedVec, Fuel};
use weavon_base::hash::{Digest32, Sha256};
use weavon_base::json::{JsonKind, JsonRef, JsonValue};

use crate::error::{WireError, reserve_map_entry, reserve_string};
use crate::frontier::SourceAuthority;
use crate::incremental::{Freshness, PageKey};
use crate::measure::{KinsokuMode, TextDirection, digits_base10, pow10_u64};
use crate::moves::{BoundaryState, FloatQueueCounts, NoteTailState, PageSide};
use crate::replay::WordCompatVersion;

/// Canonical RFC 13 schema name.
pub const RFC13_SCHEMA: &str = "weavon.layout";

/// Canonical RFC 13 schema version.
pub const RFC13_SCHEMA_VERSION: &str = "1.0";

const RFC7_SCHEMA: &str = "weavon.certificate";
const RFC7_SCHEMA_VERSION: &str = "1.0";
const MAX_JSON_NUMBER_CHARS: usize = 4_300;
const MAX_FINITE_EXP10: i64 = 308;
const MAX_FINITE_MANTISSA: &[u8] = b"17976931348623157";

/// Forbidden keys rejected at every nesting depth in RFC 13 payloads.
pub const FORBIDDEN_LAYOUT_KEYS: &[&str] = &[
    "verdict",
    "passed",
    "valid",
    "status",
    "visible_exact",
    "VisibleExact",
    "parity_only_cache",
    "rolling_window_exact",
    "is_valid",
    "checked",
    "accepted",
    "ok",
];

/// Forbidden reserved scalar string values rejected at every depth in RFC 13 payloads.
pub const FORBIDDEN_LAYOUT_VALUES: &[&str] = &[
    "visible_exact",
    "VisibleExact",
    "parity_only_cache",
    "rolling_window_exact",
];

/// Forbidden keys rejected at every nesting depth in paired RFC 7 certificate payloads.
pub const FORBIDDEN_CERTIFICATE_KEYS: &[&str] = &[
    "verdict",
    "passed",
    "valid",
    "status",
    "is_valid",
    "checked",
    "accepted",
    "ok",
    "pass",
    "outcome",
    "decision",
    "verified",
    "proof_status",
    "checker_verdict",
];

/// Pin role when verifying a paired RFC 7 certificate against a `LayoutDocument`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CertificatePinRole {
    /// Verifies `optimum_certificate_digest_sha256` (or `fit_outcome.cost_certificate_digest_sha256`)
    /// against a `layout_optimum` / `two_table_join` certificate.
    Optimum,
    /// Verifies `fit_outcome.infeasibility_certificate_digest_sha256` against a
    /// `layout_too_full` / `height_bound_infeasible` certificate.
    Infeasibility,
}

/// RFC 13 layout profile selector.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LayoutProfile {
    /// GC02 Word compatibility single-pass replay profile.
    WordReplay,
    /// GC11 incremental global book pagination profile.
    BookIncremental,
    /// GC07 multilingual joint wording + micro-typography fit profile.
    MultilingualFit,
    /// Shared `weavon-flow` verification profile.
    FlowVerify,
}

impl LayoutProfile {
    /// Canonical RFC 13 wire string.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::WordReplay => "word_replay",
            Self::BookIncremental => "book_incremental",
            Self::MultilingualFit => "multilingual_fit",
            Self::FlowVerify => "flow_verify",
        }
    }

    fn parse(s: &str, path: &str) -> Result<Self, WireError> {
        match s {
            "word_replay" => Ok(Self::WordReplay),
            "book_incremental" => Ok(Self::BookIncremental),
            "multilingual_fit" => Ok(Self::MultilingualFit),
            "flow_verify" => Ok(Self::FlowVerify),
            _ => Err(WireError::InvalidValue {
                path: path.to_string(),
                reason: format!("unknown layout profile {s:?}"),
            }),
        }
    }
}

/// RFC 13 strictly separated chooser kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChooserKind {
    /// Global Knuth-Plass, incremental book DP, or joint fit optimization.
    Optimize,
    /// Deterministic single-pass Microsoft Word compatibility replay.
    Replay,
}

impl ChooserKind {
    /// Canonical RFC 13 wire string.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Optimize => "optimize",
            Self::Replay => "replay",
        }
    }

    fn parse(s: &str, path: &str) -> Result<Self, WireError> {
        match s {
            "optimize" => Ok(Self::Optimize),
            "replay" => Ok(Self::Replay),
            _ => Err(WireError::InvalidValue {
                path: path.to_string(),
                reason: format!("unknown chooser_kind {s:?}"),
            }),
        }
    }
}

/// RFC 13 edit class for timing telemetry and pinned deadlines.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EditClass {
    /// Keystroke or paragraph edit inside a chapter (`deadline_ms == 16.0`).
    LocalEdit,
    /// Cursor jump to another chapter (`deadline_ms == 16.0`).
    Jump,
    /// Global font, leading, margin, or page-size change (`deadline_ms == 250.0`).
    GlobalStyle,
    /// Moving or reordering a whole chapter island (`deadline_ms == 250.0`).
    ChapterMove,
    /// Cold whole-document reference layout (`deadline_ms` optional).
    ColdFull,
}

impl EditClass {
    /// Canonical RFC 13 wire string.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::LocalEdit => "local_edit",
            Self::Jump => "jump",
            Self::GlobalStyle => "global_style",
            Self::ChapterMove => "chapter_move",
            Self::ColdFull => "cold_full",
        }
    }

    fn parse(s: &str, path: &str) -> Result<Self, WireError> {
        match s {
            "local_edit" => Ok(Self::LocalEdit),
            "jump" => Ok(Self::Jump),
            "global_style" => Ok(Self::GlobalStyle),
            "chapter_move" => Ok(Self::ChapterMove),
            "cold_full" => Ok(Self::ColdFull),
            _ => Err(WireError::InvalidValue {
                path: path.to_string(),
                reason: format!("unknown edit_class {s:?}"),
            }),
        }
    }
}

/// RFC 13 factual timing telemetry with pinned deadline constant.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimingTelemetry {
    /// Edit classification.
    pub edit_class: EditClass,
    /// Measured elapsed wall-clock milliseconds (`>= 0.0`, finite).
    pub elapsed_ms: f64,
    /// Pinned deadline constant (`16.0` for `local_edit`/`jump`, `250.0` for `global_style`/`chapter_move`).
    pub deadline_ms: Option<f64>,
}

/// Exact reduced rational (`num / den`, `den >= 1`, `gcd(|num|, den) == 1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WireRational {
    /// Signed integer numerator.
    pub num: i128,
    /// Strictly positive denominator.
    pub den: i128,
}

impl WireRational {
    /// Creates a reduced canonical rational from `num` and `den >= 1`.
    pub fn reduced(num: i128, den: i128) -> Result<Self, WireError> {
        if den < 1 {
            return Err(WireError::InvalidValue {
                path: "rational.den".to_string(),
                reason: "denominator must be >= 1".to_string(),
            });
        }
        let g = gcd_u128(num.unsigned_abs(), den as u128) as i128;
        Ok(Self {
            num: num / g,
            den: den / g,
        })
    }

    /// Creates an integer rational `value / 1`.
    pub const fn from_int(value: i128) -> Self {
        Self { num: value, den: 1 }
    }
}

/// RFC 13 single page frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WirePageFrame {
    /// 1-based page number (`1 <= page <= page_count <= u64::MAX - 1`).
    pub page: u64,
    /// Positive page width in scaled points.
    pub width_sp: i64,
    /// Positive page height in scaled points.
    pub height_sp: i64,
    /// Placed line count (`>= 0`).
    pub line_count: u64,
    /// Overflowing box count (`>= 0`).
    pub overflow_boxes: u64,
    /// Boundary state entering `page`.
    pub boundary_in: BoundaryState,
    /// Boundary state exiting `page` (entering `page + 1`).
    pub boundary_out: BoundaryState,
}

/// RFC 13 reversible power-of-ten width cut.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WireWidthCut {
    /// Unique `CutId` (`^wcut_[A-Za-z0-9_.:/-]{1,60}$`).
    pub cut_id: String,
    /// Power-of-ten border page (`10^digit_count_before`, `<= u64::MAX - 1`).
    pub cut_page: u64,
    /// Digits before the cut (`1..=19`).
    pub digit_count_before: u8,
    /// Digits after the cut (`digit_count_before + 1`, `2..=20`).
    pub digit_count_after: u8,
    /// Affected measure in scaled points (`>= 1`).
    pub affected_measure_sp: i64,
    /// Must be `true`.
    pub reversible_on_undo: bool,
}

/// RFC 13 windowed state row inside a chapter island.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WireStateRow {
    /// Unique `RowId` (`^srow_[A-Za-z0-9_.:/-]{1,60}$`).
    pub row_id: String,
    /// Optional `CutId` referencing an entry in `WireBookIncrementalState::width_cuts`.
    pub cut_id: Option<String>,
    /// Minimum slack in window (`>= 0`, `<= window_max_sp`).
    pub window_min_sp: i64,
    /// Maximum slack in window (`>= window_min_sp`).
    pub window_max_sp: i64,
    /// Lower-bound slack outside window (never strictly inside `(window_min_sp, window_max_sp)`,
    /// and `>= window_max_sp` when `freshness == Exact`).
    pub least_outside_sp: i64,
    /// Non-negative canonical reduced rational best cost.
    pub best_cost: WireRational,
    /// Strictly ascending positive tie-break offsets.
    pub tie_break_offsets: Vec<u64>,
}

/// RFC 13 chapter island entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WireChapterIsland {
    /// Unique `IslandId` (`^isl_[A-Za-z0-9_.:/-]{1,60}$`).
    pub island_id: String,
    /// Single-line non-blank chapter reference.
    pub chapter_ref: String,
    /// True for all islands after index `0`.
    pub forced_break_before: bool,
    /// Width-aware `PageKey`.
    pub page_key: PageKey,
    /// Entry boundary state.
    pub entry_boundary: BoundaryState,
    /// Exit boundary state (`exit_boundary.page > entry_boundary.page`).
    pub exit_boundary: BoundaryState,
    /// Non-empty list of windowed state rows.
    pub state_rows: Vec<WireStateRow>,
}

/// RFC 13 incremental book state (`GC11`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WireBookIncrementalState {
    /// Contiguous partition of islands from page `1` to `page_count + 1`.
    pub islands: Vec<WireChapterIsland>,
    /// All crossed power-of-ten digit borders up to `page_count`.
    pub width_cuts: Vec<WireWidthCut>,
    /// Optional SHA-256 digest proving parity with cold full-book layout.
    pub cold_parity_digest_sha256: Option<Digest32>,
}

/// RFC 13 deterministic Word compatibility replay configuration (`GC02`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WireWordReplayConfig {
    /// Word compatibility version.
    pub compat_version: WordCompatVersion,
    /// Unique valid `RuleId` compatibility flags.
    pub compat_flags: Vec<String>,
    /// Pinned constant `"word_single_pass_replay"`.
    pub anchor_resolution_policy: String,
    /// SHA-256 digest of font metrics snapshot.
    pub font_metrics_digest_sha256: Digest32,
    /// Optional count of anchored drawings replayed.
    pub anchored_drawing_count: Option<u64>,
}

/// RFC 13 micro-typography bounds (`GC07`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WireMicroTypographyBounds {
    /// Minimum horizontal scale in `[95.0, 105.0]` (`<= hz_scale_max_pct`).
    pub hz_scale_min_pct: f64,
    /// Maximum horizontal scale in `[95.0, 105.0]` (`>= hz_scale_min_pct`).
    pub hz_scale_max_pct: f64,
    /// Minimum tracking in `[-0.05, 0.05]` em (`<= tracking_max_em`).
    pub tracking_min_em: f64,
    /// Maximum tracking in `[-0.05, 0.05]` em (`>= tracking_min_em`).
    pub tracking_max_em: f64,
    /// Minimum leading in `[85.0, 120.0]` percent (`<= leading_max_pct`).
    pub leading_min_pct: f64,
    /// Maximum leading in `[85.0, 120.0]` percent (`>= leading_min_pct`).
    pub leading_max_pct: f64,
}

/// RFC 13 caller-supplied wording candidate (`GC07`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WireWordingCandidate {
    /// `WordingSlotId` (`^[A-Za-z0-9][A-Za-z0-9_./-]{0,62}$`, colon-free).
    pub slot_id: String,
    /// `CandidateId` (`^cand_[A-Za-z0-9_.:/-]{1,59}$`).
    pub candidate_id: String,
    /// Whether this candidate was selected (at most one per `slot_id`).
    pub chosen: bool,
    /// Signed width delta in scaled points.
    pub width_delta_sp: i64,
    /// Authority (`CallerSupplied` only).
    pub source_authority: SourceAuthority,
    /// Optional SHA-256 digest of candidate wording text.
    pub text_digest_sha256: Option<Digest32>,
}

/// RFC 13 fit outcome (`feasible` or `too_full`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WireFitOutcome {
    /// Feasible layout matching `target_page_count` with zero overflow boxes.
    Feasible {
        /// Achieved page count (`== target_page_count == page_count`).
        achieved_pages: u64,
        /// Must be `0`.
        overflow_boxes: u64,
        /// Optional RFC 7 cost certificate digest (forbidden when `freshness == Pending`).
        cost_certificate_digest_sha256: Option<Digest32>,
    },
    /// Proven infeasible under all caller-supplied candidates and micro-typography bounds.
    TooFull {
        /// Tight minimum achievable page count (`> target_page_count`, `== page_count`).
        minimum_achievable_pages: u64,
        /// Strictly positive required vertical reduction in scaled points.
        required_reduction_sp: i64,
        /// Mandatory RFC 7 `layout_too_full` certificate digest.
        infeasibility_certificate_digest_sha256: Digest32,
    },
}

/// RFC 13 multilingual joint fit contract (`GC07`).
#[derive(Debug, Clone, PartialEq)]
pub struct WireMultilingualFitContract {
    /// Desired target page count (`1..=u64::MAX - 1`).
    pub target_page_count: u64,
    /// Script direction (`rtl` requires `mirror_spreads == true`).
    pub script_direction: TextDirection,
    /// Spread mirroring toggle.
    pub mirror_spreads: bool,
    /// CJK kinsoku mode.
    pub cjk_kinsoku_mode: KinsokuMode,
    /// Bounded micro-typography limits.
    pub micro_typography_bounds: WireMicroTypographyBounds,
    /// Caller-supplied wording candidates.
    pub wording_candidates: Vec<WireWordingCandidate>,
    /// Feasible or `too_full` fit outcome.
    pub fit_outcome: WireFitOutcome,
}

/// Complete RFC 13 (`weavon.layout` `1.0`) wire document.
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutDocument {
    /// `LayoutId` (`^lay_[0-9a-f]{16,32}$`).
    pub layout_id: String,
    /// Non-blank single-line producer identifier.
    pub producer: String,
    /// Semver engine version string.
    pub engine_version: String,
    /// Optional `RuleId` policy identifier (mandatory for paired RFC 7 certificate verification).
    pub policy_id: Option<String>,
    /// Layout profile.
    pub profile: LayoutProfile,
    /// Strictly separated chooser kind (`optimize` or `replay`).
    pub chooser_kind: ChooserKind,
    /// Strict binary freshness (`exact` or `pending`).
    pub freshness: Freshness,
    /// `RevisionId` (`^[A-Za-z0-9][A-Za-z0-9_.:/-]{0,127}$`).
    pub revision_id: String,
    /// Non-negative monotonic generation counter.
    pub generation: u64,
    /// SHA-256 digest of source input.
    pub source_digest_sha256: Digest32,
    /// SHA-256 digest of rendered frame output.
    pub frame_digest_sha256: Digest32,
    /// Timing telemetry and pinned deadline.
    pub timing: TimingTelemetry,
    /// Total page count (`1..=u64::MAX - 1`).
    pub page_count: u64,
    /// Reported page frames (non-empty, strictly ascending `page <= page_count`).
    pub pages: Vec<WirePageFrame>,
    /// Optional `book_incremental` state (`GC11`).
    pub book_state: Option<WireBookIncrementalState>,
    /// Optional `word_replay` configuration (`GC02`).
    pub word_replay_config: Option<WireWordReplayConfig>,
    /// Optional `multilingual_fit` contract (`GC07`).
    pub fit_contract: Option<WireMultilingualFitContract>,
    /// Optional RFC 7 optimum certificate digest (forbidden on `replay` or `pending`).
    pub optimum_certificate_digest_sha256: Option<Digest32>,
}

impl LayoutDocument {
    /// Parses untrusted JSON text via `weavon_base::json::JsonValue`, enforcing ALL RFC 13
    /// schema, pattern, exact-decimal, forbidden-key, forbidden-value, allocation-budget,
    /// and cross-field semantic invariants.
    pub fn from_json_verified(input: &str, fuel: &mut Fuel) -> Result<Self, WireError> {
        let parsed = JsonValue::parse(input, fuel)?;
        let root = parsed.root();
        scan_forbidden_tree(root, FORBIDDEN_LAYOUT_KEYS, FORBIDDEN_LAYOUT_VALUES, fuel)?;

        let JsonKind::Object(_) = root.kind() else {
            return Err(WireError::InvalidValue {
                path: "$".to_string(),
                reason: "root must be a JSON object".to_string(),
            });
        };

        check_allowed_fields(
            root,
            "$",
            &[
                "schema",
                "schema_version",
                "layout_id",
                "producer",
                "engine_version",
                "policy_id",
                "profile",
                "chooser_kind",
                "freshness",
                "revision_id",
                "generation",
                "source_digest_sha256",
                "frame_digest_sha256",
                "timing",
                "page_count",
                "pages",
                "book_state",
                "word_replay_config",
                "fit_contract",
                "optimum_certificate_digest_sha256",
            ],
            fuel,
        )?;

        let schema = require_str(root, "schema", "$")?;
        if schema != RFC13_SCHEMA {
            return Err(WireError::InvalidValue {
                path: "$.schema".to_string(),
                reason: format!("expected {RFC13_SCHEMA:?}, got {schema:?}"),
            });
        }
        let schema_version = require_str(root, "schema_version", "$")?;
        if schema_version != RFC13_SCHEMA_VERSION {
            return Err(WireError::InvalidValue {
                path: "$.schema_version".to_string(),
                reason: format!("expected {RFC13_SCHEMA_VERSION:?}, got {schema_version:?}"),
            });
        }

        let layout_id = reserve_string(require_str(root, "layout_id", "$")?, fuel)?;
        let producer = reserve_string(require_str(root, "producer", "$")?, fuel)?;
        let engine_version = reserve_string(require_str(root, "engine_version", "$")?, fuel)?;
        let policy_id = match optional_str(root, "policy_id", "$")? {
            Some(s) => Some(reserve_string(s, fuel)?),
            None => None,
        };
        let profile = LayoutProfile::parse(require_str(root, "profile", "$")?, "$.profile")?;
        let chooser_kind =
            ChooserKind::parse(require_str(root, "chooser_kind", "$")?, "$.chooser_kind")?;
        let freshness = parse_freshness(require_str(root, "freshness", "$")?, "$.freshness")?;
        let revision_id = reserve_string(require_str(root, "revision_id", "$")?, fuel)?;
        let generation = require_u64(root, "generation", "$", fuel)?;
        let source_digest_sha256 = parse_sha256(
            require_str(root, "source_digest_sha256", "$")?,
            "$.source_digest_sha256",
        )?;
        let frame_digest_sha256 = parse_sha256(
            require_str(root, "frame_digest_sha256", "$")?,
            "$.frame_digest_sha256",
        )?;
        let timing = parse_timing(require_field(root, "timing", "$")?, "$.timing", fuel)?;
        let page_count = require_u64(root, "page_count", "$", fuel)?;

        let pages_val = require_field(root, "pages", "$")?;
        let JsonKind::Array(pages_len) = pages_val.kind() else {
            return Err(WireError::InvalidValue {
                path: "$.pages".to_string(),
                reason: "expected JSON array".to_string(),
            });
        };
        let mut pages = BoundedVec::new();
        pages.try_reserve_exact(pages_len, fuel)?;
        for i in 0..pages_len {
            let item = pages_val
                .element(i)
                .ok_or_else(|| WireError::InvalidValue {
                    path: format!("$.pages[{i}]"),
                    reason: "missing array element".to_string(),
                })?;
            pages.push(
                parse_page_frame(item, &format!("$.pages[{i}]"), fuel)?,
                fuel,
            )?;
        }
        let pages = pages.into_vec();

        let book_state = match root.get("book_state") {
            Some(v) => Some(parse_book_state(v, "$.book_state", fuel)?),
            None => None,
        };
        let word_replay_config = match root.get("word_replay_config") {
            Some(v) => Some(parse_word_replay_config(v, "$.word_replay_config", fuel)?),
            None => None,
        };
        let fit_contract = match root.get("fit_contract") {
            Some(v) => Some(parse_fit_contract(v, "$.fit_contract", fuel)?),
            None => None,
        };
        let optimum_certificate_digest_sha256 =
            match optional_str(root, "optimum_certificate_digest_sha256", "$")? {
                Some(s) => Some(parse_sha256(s, "$.optimum_certificate_digest_sha256")?),
                None => None,
            };

        let doc = Self {
            layout_id,
            producer,
            engine_version,
            policy_id,
            profile,
            chooser_kind,
            freshness,
            revision_id,
            generation,
            source_digest_sha256,
            frame_digest_sha256,
            timing,
            page_count,
            pages,
            book_state,
            word_replay_config,
            fit_contract,
            optimum_certificate_digest_sha256,
        };
        doc.verify_semantics()?;
        Ok(doc)
    }

    /// Parses and verifies a strict JSONL stream (`\n`-delimited, no bare `\r`, no blank lines)
    /// of RFC 13 `LayoutDocument` records under caller-supplied `Fuel`.
    pub fn from_jsonl_verified(input: &str, fuel: &mut Fuel) -> Result<Vec<Self>, WireError> {
        if input.is_empty() {
            return Err(WireError::InvalidValue {
                path: "$".to_string(),
                reason: "empty JSONL input; expected at least one record".to_string(),
            });
        }
        let bytes = input.as_bytes();
        for i in 0..bytes.len() {
            if bytes[i] == b'\r' && bytes.get(i + 1) != Some(&b'\n') {
                return Err(WireError::InvalidValue {
                    path: "$".to_string(),
                    reason: "unexpected CR without LF in JSONL stream".to_string(),
                });
            }
        }
        let mut docs = BoundedVec::new();
        let trimmed = input.strip_suffix('\n').unwrap_or(input);
        for (idx, raw_line) in trimmed.split('\n').enumerate() {
            fuel.step(1)?;
            let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
            if line.trim().is_empty() {
                return Err(WireError::InvalidValue {
                    path: format!("record[{}]", idx + 1),
                    reason: "blank line is forbidden in RFC 13 JSONL stream".to_string(),
                });
            }
            let doc = Self::from_json_verified(line, fuel)?;
            docs.push(doc, fuel)?;
        }
        if docs.is_empty() {
            return Err(WireError::InvalidValue {
                path: "$".to_string(),
                reason: "JSONL stream contains zero records".to_string(),
            });
        }
        Ok(docs.into_vec())
    }

    /// Verifies all RFC 13 identifier patterns, forbidden values, numeric bounds, profile locks,
    /// and cross-field semantic invariants on an in-memory `LayoutDocument`.
    pub fn verify_semantics(&self) -> Result<(), WireError> {
        self.check_forbidden_struct_values()?;
        validate_layout_id(&self.layout_id, "$.layout_id")?;
        validate_single_line_text(&self.producer, "$.producer")?;
        validate_semver(&self.engine_version, "$.engine_version")?;
        if let Some(pid) = &self.policy_id {
            validate_rule_id(pid, "$.policy_id")?;
        }
        validate_revision_id(&self.revision_id, "$.revision_id")?;

        match self.profile {
            LayoutProfile::WordReplay => {
                if self.chooser_kind != ChooserKind::Replay {
                    return Err(WireError::SemanticViolation {
                        path: "$.chooser_kind".to_string(),
                        reason: "profile 'word_replay' requires chooser_kind 'replay'".to_string(),
                    });
                }
                if self.word_replay_config.is_none() {
                    return Err(WireError::MissingField {
                        path: "$".to_string(),
                        field: "word_replay_config".to_string(),
                    });
                }
                if self.book_state.is_some()
                    || self.fit_contract.is_some()
                    || self.optimum_certificate_digest_sha256.is_some()
                {
                    return Err(WireError::SemanticViolation {
                        path: "$".to_string(),
                        reason: "profile 'word_replay' forbids book_state, fit_contract, and optimum_certificate_digest_sha256".to_string(),
                    });
                }
            }
            LayoutProfile::BookIncremental => {
                if self.chooser_kind != ChooserKind::Optimize {
                    return Err(WireError::SemanticViolation {
                        path: "$.chooser_kind".to_string(),
                        reason: "profile 'book_incremental' requires chooser_kind 'optimize'"
                            .to_string(),
                    });
                }
                if self.book_state.is_none() {
                    return Err(WireError::MissingField {
                        path: "$".to_string(),
                        field: "book_state".to_string(),
                    });
                }
                if self.word_replay_config.is_some() || self.fit_contract.is_some() {
                    return Err(WireError::SemanticViolation {
                        path: "$".to_string(),
                        reason:
                            "profile 'book_incremental' forbids word_replay_config and fit_contract"
                                .to_string(),
                    });
                }
            }
            LayoutProfile::MultilingualFit => {
                if self.chooser_kind != ChooserKind::Optimize {
                    return Err(WireError::SemanticViolation {
                        path: "$.chooser_kind".to_string(),
                        reason: "profile 'multilingual_fit' requires chooser_kind 'optimize'"
                            .to_string(),
                    });
                }
                if self.fit_contract.is_none() {
                    return Err(WireError::MissingField {
                        path: "$".to_string(),
                        field: "fit_contract".to_string(),
                    });
                }
                if self.word_replay_config.is_some() || self.book_state.is_some() {
                    return Err(WireError::SemanticViolation {
                        path: "$".to_string(),
                        reason:
                            "profile 'multilingual_fit' forbids word_replay_config and book_state"
                                .to_string(),
                    });
                }
            }
            LayoutProfile::FlowVerify => {}
        }

        match self.chooser_kind {
            ChooserKind::Replay => {
                if self.book_state.is_some()
                    || self.fit_contract.is_some()
                    || self.optimum_certificate_digest_sha256.is_some()
                {
                    return Err(WireError::SemanticViolation {
                        path: "$".to_string(),
                        reason: "chooser_kind 'replay' forbids book_state, fit_contract, and optimum_certificate_digest_sha256".to_string(),
                    });
                }
            }
            ChooserKind::Optimize => {
                if self.word_replay_config.is_some() {
                    return Err(WireError::SemanticViolation {
                        path: "$".to_string(),
                        reason: "chooser_kind 'optimize' forbids word_replay_config".to_string(),
                    });
                }
            }
        }

        if self.freshness == Freshness::Pending && self.optimum_certificate_digest_sha256.is_some()
        {
            return Err(WireError::SemanticViolation {
                path: "$.optimum_certificate_digest_sha256".to_string(),
                reason: "freshness 'pending' forbids optimum_certificate_digest_sha256".to_string(),
            });
        }

        if !self.timing.elapsed_ms.is_finite() || self.timing.elapsed_ms < 0.0 {
            return Err(WireError::InvalidValue {
                path: "$.timing.elapsed_ms".to_string(),
                reason: "elapsed_ms must be finite and >= 0.0".to_string(),
            });
        }
        if let Some(dl) = self.timing.deadline_ms
            && (!dl.is_finite() || dl <= 0.0)
        {
            return Err(WireError::InvalidValue {
                path: "$.timing.deadline_ms".to_string(),
                reason: "deadline_ms must be finite and > 0.0".to_string(),
            });
        }
        match self.timing.edit_class {
            EditClass::LocalEdit | EditClass::Jump => {
                if self.timing.deadline_ms != Some(16.0) {
                    return Err(WireError::SemanticViolation {
                        path: "$.timing.deadline_ms".to_string(),
                        reason: "local_edit and jump require deadline_ms == 16.0".to_string(),
                    });
                }
            }
            EditClass::GlobalStyle | EditClass::ChapterMove => {
                if self.timing.deadline_ms != Some(250.0) {
                    return Err(WireError::SemanticViolation {
                        path: "$.timing.deadline_ms".to_string(),
                        reason: "global_style and chapter_move require deadline_ms == 250.0"
                            .to_string(),
                    });
                }
            }
            EditClass::ColdFull => {}
        }

        if !(1..u64::MAX).contains(&self.page_count) {
            return Err(WireError::InvalidValue {
                path: "$.page_count".to_string(),
                reason: "page_count must be in 1..=u64::MAX - 1".to_string(),
            });
        }
        let page_count_plus_one =
            self.page_count
                .checked_add(1)
                .ok_or_else(|| WireError::InvalidValue {
                    path: "$.page_count".to_string(),
                    reason: "page_count + 1 overflow".to_string(),
                })?;
        if self.pages.is_empty() {
            return Err(WireError::InvalidValue {
                path: "$.pages".to_string(),
                reason: "pages array must contain at least one page frame".to_string(),
            });
        }
        let mut prev_page = 0_u64;
        let mut prev_out: Option<&BoundaryState> = None;
        let mut any_page_overflow = false;
        let mut pages_by_num: BTreeMap<u64, &WirePageFrame> = BTreeMap::new();

        for (idx, pf) in self.pages.iter().enumerate() {
            let pp = format!("$.pages[{idx}]");
            if pf.page == 0 || pf.page <= prev_page || pf.page == u64::MAX {
                return Err(WireError::SemanticViolation {
                    path: format!("{pp}.page"),
                    reason: format!(
                        "pages must be strictly ascending in 1..=u64::MAX - 1 (got {} after {prev_page})",
                        pf.page
                    ),
                });
            }
            if pf.page > self.page_count {
                return Err(WireError::SemanticViolation {
                    path: format!("{pp}.page"),
                    reason: format!(
                        "page {} exceeds declared page_count {}",
                        pf.page, self.page_count
                    ),
                });
            }
            if pf.width_sp < 1 || pf.height_sp < 1 {
                return Err(WireError::InvalidValue {
                    path: pp.clone(),
                    reason: "width_sp and height_sp must be >= 1".to_string(),
                });
            }
            let next_page = pf
                .page
                .checked_add(1)
                .ok_or_else(|| WireError::InvalidValue {
                    path: format!("{pp}.page"),
                    reason: "page + 1 overflow".to_string(),
                })?;
            validate_boundary_state(
                &pf.boundary_in,
                pf.page,
                pf.page == 1,
                &format!("{pp}.boundary_in"),
            )?;
            let terminal_flush = self.freshness == Freshness::Exact && pf.page == self.page_count;
            validate_boundary_state(
                &pf.boundary_out,
                next_page,
                terminal_flush,
                &format!("{pp}.boundary_out"),
            )?;
            if let Some(po) = prev_out
                && prev_page.checked_add(1) == Some(pf.page)
                && *po != pf.boundary_in
            {
                return Err(WireError::SemanticViolation {
                    path: format!("{pp}.boundary_in"),
                    reason: format!("disagrees with previous page {prev_page} boundary_out"),
                });
            }
            if pf.overflow_boxes > 0 {
                any_page_overflow = true;
            }
            pages_by_num.insert(pf.page, pf);
            prev_page = pf.page;
            prev_out = Some(&pf.boundary_out);
        }

        if let Some(bs) = &self.book_state {
            let mut cut_ids: BTreeSet<&str> = BTreeSet::new();
            let mut cut_pages: BTreeSet<u64> = BTreeSet::new();
            let mut prev_cut_page = 0_u64;

            for (idx, cut) in bs.width_cuts.iter().enumerate() {
                let cp = format!("$.book_state.width_cuts[{idx}]");
                validate_cut_id(&cut.cut_id, &format!("{cp}.cut_id"))?;
                if !cut_ids.insert(cut.cut_id.as_str()) {
                    return Err(WireError::SemanticViolation {
                        path: format!("{cp}.cut_id"),
                        reason: format!("duplicate cut_id {:?}", cut.cut_id),
                    });
                }
                if !(1..=19).contains(&cut.digit_count_before) {
                    return Err(WireError::InvalidValue {
                        path: format!("{cp}.digit_count_before"),
                        reason: "digit_count_before must be in 1..=19".to_string(),
                    });
                }
                if cut.digit_count_after != cut.digit_count_before + 1 {
                    return Err(WireError::SemanticViolation {
                        path: format!("{cp}.digit_count_after"),
                        reason: "digit_count_after must equal digit_count_before + 1".to_string(),
                    });
                }
                let expected_border = pow10_u64(cut.digit_count_before).unwrap_or(0);
                if cut.cut_page != expected_border || cut.cut_page == u64::MAX {
                    return Err(WireError::SemanticViolation {
                        path: format!("{cp}.cut_page"),
                        reason: format!(
                            "expected power-of-10 border {expected_border}, got {}",
                            cut.cut_page
                        ),
                    });
                }
                if cut.cut_page <= prev_cut_page {
                    return Err(WireError::SemanticViolation {
                        path: format!("{cp}.cut_page"),
                        reason: "width_cuts must be strictly ascending".to_string(),
                    });
                }
                if cut.cut_page > self.page_count {
                    return Err(WireError::SemanticViolation {
                        path: format!("{cp}.cut_page"),
                        reason: "cut_page exceeds page_count".to_string(),
                    });
                }
                if cut.affected_measure_sp < 1 {
                    return Err(WireError::InvalidValue {
                        path: format!("{cp}.affected_measure_sp"),
                        reason: "affected_measure_sp must be >= 1".to_string(),
                    });
                }
                if !cut.reversible_on_undo {
                    return Err(WireError::SemanticViolation {
                        path: format!("{cp}.reversible_on_undo"),
                        reason: "reversible_on_undo must be true".to_string(),
                    });
                }
                prev_cut_page = cut.cut_page;
                cut_pages.insert(cut.cut_page);
            }

            for d_before in 1_u8..=19_u8 {
                let Some(border) = pow10_u64(d_before) else {
                    break;
                };
                if border > self.page_count {
                    break;
                }
                if !cut_pages.contains(&border) {
                    return Err(WireError::SemanticViolation {
                        path: "$.book_state.width_cuts".to_string(),
                        reason: format!(
                            "missing crossed power-of-10 digit border {border} for page_count {}",
                            self.page_count
                        ),
                    });
                }
            }

            if bs.islands.is_empty() {
                return Err(WireError::InvalidValue {
                    path: "$.book_state.islands".to_string(),
                    reason: "islands must be non-empty".to_string(),
                });
            }
            let mut seen_islands: BTreeSet<&str> = BTreeSet::new();
            let mut seen_rows: BTreeSet<&str> = BTreeSet::new();
            let mut prev_exit: Option<u64> = None;
            let mut prev_exit_b: Option<&BoundaryState> = None;
            let last_island_idx = bs.islands.len() - 1;

            for (idx, isl) in bs.islands.iter().enumerate() {
                let ip = format!("$.book_state.islands[{idx}]");
                validate_island_id(&isl.island_id, &format!("{ip}.island_id"))?;
                if !seen_islands.insert(isl.island_id.as_str()) {
                    return Err(WireError::SemanticViolation {
                        path: format!("{ip}.island_id"),
                        reason: format!("duplicate island_id {:?}", isl.island_id),
                    });
                }
                validate_single_line_text(&isl.chapter_ref, &format!("{ip}.chapter_ref"))?;

                let entry_p = isl.entry_boundary.page;
                let exit_p = isl.exit_boundary.page;
                if idx == 0 && entry_p != 1 {
                    return Err(WireError::SemanticViolation {
                        path: format!("{ip}.entry_boundary.page"),
                        reason: format!("first island must start at page 1, got {entry_p}"),
                    });
                }
                if idx > 0 {
                    if !isl.forced_break_before {
                        return Err(WireError::SemanticViolation {
                            path: format!("{ip}.forced_break_before"),
                            reason: "islands after index 0 must set forced_break_before == true"
                                .to_string(),
                        });
                    }
                    if let Some(pe) = prev_exit
                        && entry_p != pe
                    {
                        return Err(WireError::SemanticViolation {
                            path: format!("{ip}.entry_boundary.page"),
                            reason: format!("expected contiguous start {pe}, got {entry_p}"),
                        });
                    }
                    if let Some(peb) = prev_exit_b
                        && *peb != isl.entry_boundary
                    {
                        return Err(WireError::SemanticViolation {
                            path: format!("{ip}.entry_boundary"),
                            reason: "disagrees with previous island exit_boundary".to_string(),
                        });
                    }
                }
                if exit_p <= entry_p {
                    return Err(WireError::SemanticViolation {
                        path: format!("{ip}.exit_boundary.page"),
                        reason: "exit_boundary.page must exceed entry_boundary.page".to_string(),
                    });
                }
                validate_boundary_state(
                    &isl.entry_boundary,
                    entry_p,
                    idx == 0 || isl.forced_break_before,
                    &format!("{ip}.entry_boundary"),
                )?;
                let final_island_flush =
                    self.freshness == Freshness::Exact && idx == last_island_idx;
                validate_boundary_state(
                    &isl.exit_boundary,
                    exit_p,
                    final_island_flush,
                    &format!("{ip}.exit_boundary"),
                )?;

                if let Some(pf) = pages_by_num.get(&entry_p)
                    && pf.boundary_in != isl.entry_boundary
                {
                    return Err(WireError::SemanticViolation {
                        path: format!("{ip}.entry_boundary"),
                        reason: format!("disagrees with pages[{entry_p}] boundary_in"),
                    });
                }
                if let Some(pf) = pages_by_num.get(&(exit_p - 1))
                    && pf.boundary_out != isl.exit_boundary
                {
                    return Err(WireError::SemanticViolation {
                        path: format!("{ip}.exit_boundary"),
                        reason: format!("disagrees with pages[{}] boundary_out", exit_p - 1),
                    });
                }

                match isl.page_key {
                    PageKey::Exact { page } => {
                        if !(1..u64::MAX).contains(&page) {
                            return Err(WireError::InvalidValue {
                                path: format!("{ip}.page_key.page"),
                                reason: "exact page must be in 1..=u64::MAX - 1".to_string(),
                            });
                        }
                        if page != entry_p {
                            return Err(WireError::SemanticViolation {
                                path: format!("{ip}.page_key.page"),
                                reason: format!(
                                    "exact key {page} disagrees with entry_boundary.page {entry_p}"
                                ),
                            });
                        }
                    }
                    PageKey::Class { side, digits } => {
                        if !(1..=6).contains(&digits) {
                            return Err(WireError::InvalidValue {
                                path: format!("{ip}.page_key.digits"),
                                reason: "digits must be in 1..=6".to_string(),
                            });
                        }
                        let expected_side = PageSide::from_page(entry_p);
                        if side != expected_side {
                            return Err(WireError::SemanticViolation {
                                path: format!("{ip}.page_key.side"),
                                reason: "page_key.side disagrees with entry_boundary.page parity"
                                    .to_string(),
                            });
                        }
                        let entry_digits = digits_base10(entry_p);
                        if digits != entry_digits {
                            return Err(WireError::SemanticViolation {
                                path: format!("{ip}.page_key.digits"),
                                reason: format!(
                                    "page {entry_p} has {entry_digits} digits, got {digits}"
                                ),
                            });
                        }
                        let end_p = (exit_p - 1).max(entry_p);
                        if digits_base10(end_p) != entry_digits {
                            return Err(WireError::SemanticViolation {
                                path: format!("{ip}.page_key"),
                                reason: format!(
                                    "island pages {entry_p}..{end_p} cross a digit border and must use PageKey::Exact"
                                ),
                            });
                        }
                    }
                }

                if isl.state_rows.is_empty() {
                    return Err(WireError::InvalidValue {
                        path: format!("{ip}.state_rows"),
                        reason: "state_rows must be non-empty".to_string(),
                    });
                }
                for (r_idx, row) in isl.state_rows.iter().enumerate() {
                    let rp = format!("{ip}.state_rows[{r_idx}]");
                    validate_row_id(&row.row_id, &format!("{rp}.row_id"))?;
                    if !seen_rows.insert(row.row_id.as_str()) {
                        return Err(WireError::SemanticViolation {
                            path: format!("{rp}.row_id"),
                            reason: format!("duplicate row_id {:?}", row.row_id),
                        });
                    }
                    if let Some(cid) = &row.cut_id {
                        validate_cut_id(cid, &format!("{rp}.cut_id"))?;
                        if !cut_ids.contains(cid.as_str()) {
                            return Err(WireError::SemanticViolation {
                                path: format!("{rp}.cut_id"),
                                reason: format!("unknown cut_id {cid:?}"),
                            });
                        }
                    }
                    if row.window_min_sp < 0 || row.window_max_sp < 0 || row.least_outside_sp < 0 {
                        return Err(WireError::InvalidValue {
                            path: rp.clone(),
                            reason: "window bounds and least_outside_sp must be >= 0".to_string(),
                        });
                    }
                    if row.window_min_sp > row.window_max_sp {
                        return Err(WireError::SemanticViolation {
                            path: rp.clone(),
                            reason: "window_min_sp exceeds window_max_sp".to_string(),
                        });
                    }
                    if row.least_outside_sp > row.window_min_sp
                        && row.least_outside_sp < row.window_max_sp
                    {
                        return Err(WireError::SemanticViolation {
                            path: format!("{rp}.least_outside_sp"),
                            reason: "least_outside_sp lies strictly inside (window_min_sp, window_max_sp)".to_string(),
                        });
                    }
                    if self.freshness == Freshness::Exact
                        && row.least_outside_sp < row.window_max_sp
                    {
                        return Err(WireError::SemanticViolation {
                            path: format!("{rp}.least_outside_sp"),
                            reason: "freshness 'exact' requires least_outside_sp >= window_max_sp"
                                .to_string(),
                        });
                    }
                    if row.best_cost.den < 1
                        || row.best_cost.num < 0
                        || gcd_u128(row.best_cost.num.unsigned_abs(), row.best_cost.den as u128)
                            != 1
                    {
                        return Err(WireError::SemanticViolation {
                            path: format!("{rp}.best_cost"),
                            reason: "best_cost must be a canonical non-negative reduced rational"
                                .to_string(),
                        });
                    }
                    if row.tie_break_offsets.is_empty() {
                        return Err(WireError::InvalidValue {
                            path: format!("{rp}.tie_break_offsets"),
                            reason: "tie_break_offsets must be non-empty".to_string(),
                        });
                    }
                    let mut prev_t = 0_u64;
                    for &off in &row.tie_break_offsets {
                        if off == 0 || off <= prev_t {
                            return Err(WireError::SemanticViolation {
                                path: format!("{rp}.tie_break_offsets"),
                                reason:
                                    "tie_break_offsets must be strictly ascending positive integers"
                                        .to_string(),
                            });
                        }
                        prev_t = off;
                    }
                }

                prev_exit = Some(exit_p);
                prev_exit_b = Some(&isl.exit_boundary);
            }

            if prev_exit != Some(page_count_plus_one) {
                return Err(WireError::SemanticViolation {
                    path: "$.book_state.islands".to_string(),
                    reason: format!(
                        "final island exit_boundary.page must equal page_count + 1 ({page_count_plus_one})"
                    ),
                });
            }
        }

        if let Some(wc) = &self.word_replay_config {
            if wc.anchor_resolution_policy != "word_single_pass_replay" {
                return Err(WireError::SemanticViolation {
                    path: "$.word_replay_config.anchor_resolution_policy".to_string(),
                    reason: "anchor_resolution_policy must be 'word_single_pass_replay'"
                        .to_string(),
                });
            }
            let mut seen_flags: BTreeSet<&str> = BTreeSet::new();
            for (idx, flag) in wc.compat_flags.iter().enumerate() {
                validate_rule_id(flag, &format!("$.word_replay_config.compat_flags[{idx}]"))?;
                if !seen_flags.insert(flag.as_str()) {
                    return Err(WireError::SemanticViolation {
                        path: format!("$.word_replay_config.compat_flags[{idx}]"),
                        reason: format!("duplicate compat_flag {flag:?}"),
                    });
                }
            }
        }

        if let Some(fc) = &self.fit_contract {
            if !(1..u64::MAX).contains(&fc.target_page_count) {
                return Err(WireError::InvalidValue {
                    path: "$.fit_contract.target_page_count".to_string(),
                    reason: "target_page_count must be in 1..=u64::MAX - 1".to_string(),
                });
            }
            if fc.script_direction == TextDirection::Rtl && !fc.mirror_spreads {
                return Err(WireError::SemanticViolation {
                    path: "$.fit_contract.mirror_spreads".to_string(),
                    reason: "script_direction 'rtl' requires mirror_spreads == true".to_string(),
                });
            }
            let mt = fc.micro_typography_bounds;
            check_f64_range(
                mt.hz_scale_min_pct,
                95.0,
                105.0,
                "$.fit_contract.micro_typography_bounds.hz_scale_min_pct",
            )?;
            check_f64_range(
                mt.hz_scale_max_pct,
                95.0,
                105.0,
                "$.fit_contract.micro_typography_bounds.hz_scale_max_pct",
            )?;
            check_f64_range(
                mt.tracking_min_em,
                -0.05,
                0.05,
                "$.fit_contract.micro_typography_bounds.tracking_min_em",
            )?;
            check_f64_range(
                mt.tracking_max_em,
                -0.05,
                0.05,
                "$.fit_contract.micro_typography_bounds.tracking_max_em",
            )?;
            check_f64_range(
                mt.leading_min_pct,
                85.0,
                120.0,
                "$.fit_contract.micro_typography_bounds.leading_min_pct",
            )?;
            check_f64_range(
                mt.leading_max_pct,
                85.0,
                120.0,
                "$.fit_contract.micro_typography_bounds.leading_max_pct",
            )?;
            if mt.hz_scale_min_pct > mt.hz_scale_max_pct
                || mt.tracking_min_em > mt.tracking_max_em
                || mt.leading_min_pct > mt.leading_max_pct
            {
                return Err(WireError::SemanticViolation {
                    path: "$.fit_contract.micro_typography_bounds".to_string(),
                    reason: "min bound exceeds max bound".to_string(),
                });
            }

            let mut seen_pairs: BTreeSet<(&str, &str)> = BTreeSet::new();
            let mut chosen_per_slot: BTreeMap<&str, usize> = BTreeMap::new();
            for (idx, cand) in fc.wording_candidates.iter().enumerate() {
                let cp = format!("$.fit_contract.wording_candidates[{idx}]");
                validate_wording_slot_id(&cand.slot_id, &format!("{cp}.slot_id"))?;
                validate_candidate_id(&cand.candidate_id, &format!("{cp}.candidate_id"))?;
                if !seen_pairs.insert((cand.slot_id.as_str(), cand.candidate_id.as_str())) {
                    return Err(WireError::SemanticViolation {
                        path: cp,
                        reason: "duplicate (slot_id, candidate_id)".to_string(),
                    });
                }
                if cand.chosen {
                    *chosen_per_slot.entry(cand.slot_id.as_str()).or_insert(0) += 1;
                }
            }
            for (slot, count) in chosen_per_slot {
                if count > 1 {
                    return Err(WireError::SemanticViolation {
                        path: "$.fit_contract.wording_candidates".to_string(),
                        reason: format!(
                            "slot {slot:?} has {count} chosen candidates (at most 1 allowed)"
                        ),
                    });
                }
            }

            match &fc.fit_outcome {
                WireFitOutcome::Feasible {
                    achieved_pages,
                    overflow_boxes,
                    cost_certificate_digest_sha256,
                } => {
                    if !(1..u64::MAX).contains(achieved_pages) {
                        return Err(WireError::InvalidValue {
                            path: "$.fit_contract.fit_outcome.achieved_pages".to_string(),
                            reason: "achieved_pages must be in 1..=u64::MAX - 1".to_string(),
                        });
                    }
                    if *achieved_pages != fc.target_page_count {
                        return Err(WireError::SemanticViolation {
                            path: "$.fit_contract.fit_outcome.achieved_pages".to_string(),
                            reason: "feasible achieved_pages must equal target_page_count"
                                .to_string(),
                        });
                    }
                    if *achieved_pages != self.page_count {
                        return Err(WireError::SemanticViolation {
                            path: "$.fit_contract.fit_outcome.achieved_pages".to_string(),
                            reason: "feasible achieved_pages disagrees with root page_count"
                                .to_string(),
                        });
                    }
                    if *overflow_boxes != 0 || any_page_overflow {
                        return Err(WireError::SemanticViolation {
                            path: "$.fit_contract.fit_outcome.overflow_boxes".to_string(),
                            reason: "feasible outcome requires 0 overflow_boxes".to_string(),
                        });
                    }
                    if self.freshness == Freshness::Pending
                        && cost_certificate_digest_sha256.is_some()
                    {
                        return Err(WireError::SemanticViolation {
                            path: "$.fit_contract.fit_outcome.cost_certificate_digest_sha256"
                                .to_string(),
                            reason: "freshness 'pending' forbids cost_certificate_digest_sha256"
                                .to_string(),
                        });
                    }
                    if let (Some(c_dig), Some(o_dig)) = (
                        cost_certificate_digest_sha256,
                        self.optimum_certificate_digest_sha256,
                    ) && *c_dig != o_dig
                    {
                        return Err(WireError::SemanticViolation {
                            path: "$.fit_contract.fit_outcome.cost_certificate_digest_sha256"
                                .to_string(),
                            reason: "disagrees with optimum_certificate_digest_sha256".to_string(),
                        });
                    }
                }
                WireFitOutcome::TooFull {
                    minimum_achievable_pages,
                    required_reduction_sp,
                    infeasibility_certificate_digest_sha256,
                } => {
                    if *minimum_achievable_pages < 2
                        || *minimum_achievable_pages == u64::MAX
                        || *minimum_achievable_pages <= fc.target_page_count
                    {
                        return Err(WireError::SemanticViolation {
                            path: "$.fit_contract.fit_outcome.minimum_achievable_pages".to_string(),
                            reason: "too_full minimum_achievable_pages must exceed target_page_count and be in 2..=u64::MAX - 1".to_string(),
                        });
                    }
                    if self.page_count != *minimum_achievable_pages {
                        return Err(WireError::SemanticViolation {
                            path: "$.page_count".to_string(),
                            reason: "too_full requires page_count == minimum_achievable_pages"
                                .to_string(),
                        });
                    }
                    if *required_reduction_sp <= 0 {
                        return Err(WireError::SemanticViolation {
                            path: "$.fit_contract.fit_outcome.required_reduction_sp".to_string(),
                            reason: "required_reduction_sp must be > 0".to_string(),
                        });
                    }
                    if self.freshness != Freshness::Exact {
                        return Err(WireError::SemanticViolation {
                            path: "$.freshness".to_string(),
                            reason: "too_full infeasibility certificate requires freshness 'exact'"
                                .to_string(),
                        });
                    }
                    if self.optimum_certificate_digest_sha256
                        == Some(*infeasibility_certificate_digest_sha256)
                    {
                        return Err(WireError::SemanticViolation {
                            path: "$.optimum_certificate_digest_sha256".to_string(),
                            reason: "optimum_certificate_digest_sha256 cannot equal fit_outcome.infeasibility_certificate_digest_sha256".to_string(),
                        });
                    }
                }
            }
        }

        Ok(())
    }

    fn check_forbidden_struct_values(&self) -> Result<(), WireError> {
        check_not_forbidden_value(&self.layout_id, "$.layout_id")?;
        check_not_forbidden_value(&self.producer, "$.producer")?;
        check_not_forbidden_value(&self.engine_version, "$.engine_version")?;
        if let Some(pid) = &self.policy_id {
            check_not_forbidden_value(pid, "$.policy_id")?;
        }
        check_not_forbidden_value(&self.revision_id, "$.revision_id")?;
        if let Some(bs) = &self.book_state {
            for (idx, isl) in bs.islands.iter().enumerate() {
                check_not_forbidden_value(
                    &isl.island_id,
                    &format!("$.book_state.islands[{idx}].island_id"),
                )?;
                check_not_forbidden_value(
                    &isl.chapter_ref,
                    &format!("$.book_state.islands[{idx}].chapter_ref"),
                )?;
                for (r_idx, row) in isl.state_rows.iter().enumerate() {
                    check_not_forbidden_value(
                        &row.row_id,
                        &format!("$.book_state.islands[{idx}].state_rows[{r_idx}].row_id"),
                    )?;
                    if let Some(cid) = &row.cut_id {
                        check_not_forbidden_value(
                            cid,
                            &format!("$.book_state.islands[{idx}].state_rows[{r_idx}].cut_id"),
                        )?;
                    }
                }
            }
            for (idx, cut) in bs.width_cuts.iter().enumerate() {
                check_not_forbidden_value(
                    &cut.cut_id,
                    &format!("$.book_state.width_cuts[{idx}].cut_id"),
                )?;
            }
        }
        if let Some(wc) = &self.word_replay_config {
            check_not_forbidden_value(
                &wc.anchor_resolution_policy,
                "$.word_replay_config.anchor_resolution_policy",
            )?;
            for (idx, flag) in wc.compat_flags.iter().enumerate() {
                check_not_forbidden_value(
                    flag,
                    &format!("$.word_replay_config.compat_flags[{idx}]"),
                )?;
            }
        }
        if let Some(fc) = &self.fit_contract {
            for (idx, cand) in fc.wording_candidates.iter().enumerate() {
                check_not_forbidden_value(
                    &cand.slot_id,
                    &format!("$.fit_contract.wording_candidates[{idx}].slot_id"),
                )?;
                check_not_forbidden_value(
                    &cand.candidate_id,
                    &format!("$.fit_contract.wording_candidates[{idx}].candidate_id"),
                )?;
            }
        }
        Ok(())
    }

    /// Independently verifies a paired RFC 7 (`weavon.certificate` `1.0`) artifact byte slice
    /// pinned by this `LayoutDocument` under W14 RFC 13 semantics:
    /// - verifies `sha256(cert_bytes) == pinned_digest`,
    /// - parses and validates the RFC 7 envelope and forbidden certificate keys,
    /// - replays `two_table_join` (`Optimum`) or `height_bound_infeasible` (`Infeasibility`),
    /// - checks revision, generation, source digest, frame digest, mandatory `policy_id`,
    ///   page coverage, exact rational `required_reduction_sp`, and `<slot_id>:<candidate_id>`
    ///   domain case bindings.
    pub fn verify_paired_certificate(
        &self,
        cert_bytes: &[u8],
        pin_role: CertificatePinRole,
        fuel: &mut Fuel,
    ) -> Result<(), WireError> {
        self.verify_semantics()?;

        let pinned_digest = match pin_role {
            CertificatePinRole::Infeasibility => match &self.fit_contract {
                Some(fc) => match &fc.fit_outcome {
                    WireFitOutcome::TooFull {
                        infeasibility_certificate_digest_sha256,
                        ..
                    } => *infeasibility_certificate_digest_sha256,
                    WireFitOutcome::Feasible { .. } => {
                        return Err(WireError::SemanticViolation {
                            path: "$.fit_contract.fit_outcome".to_string(),
                            reason:
                                "pin_role Infeasibility requires fit_outcome.kind == 'too_full'"
                                    .to_string(),
                        });
                    }
                },
                None => {
                    return Err(WireError::SemanticViolation {
                        path: "$.fit_contract".to_string(),
                        reason:
                            "pin_role Infeasibility requires fit_contract with too_full outcome"
                                .to_string(),
                    });
                }
            },
            CertificatePinRole::Optimum => self
                .optimum_certificate_digest_sha256
                .or_else(|| {
                    self.fit_contract
                        .as_ref()
                        .and_then(|fc| match &fc.fit_outcome {
                            WireFitOutcome::Feasible {
                                cost_certificate_digest_sha256,
                                ..
                            } => *cost_certificate_digest_sha256,
                            WireFitOutcome::TooFull { .. } => None,
                        })
                })
                .ok_or_else(|| WireError::SemanticViolation {
                    path: "$.optimum_certificate_digest_sha256".to_string(),
                    reason: "pin_role Optimum requires an optimum or fit cost certificate digest"
                        .to_string(),
                })?,
        };

        fuel.step(cert_bytes.len().max(1))?;
        let actual_digest = Sha256::digest(cert_bytes);
        if actual_digest != pinned_digest {
            return Err(WireError::SemanticViolation {
                path: "certificate".to_string(),
                reason: format!(
                    "certificate digest mismatch: pinned {pinned_digest}, actual {actual_digest}"
                ),
            });
        }

        let cert_text = core::str::from_utf8(cert_bytes).map_err(|_| WireError::InvalidValue {
            path: "certificate".to_string(),
            reason: "certificate bytes are not valid UTF-8".to_string(),
        })?;
        let parsed = JsonValue::parse(cert_text, fuel)?;
        let root = parsed.root();
        scan_forbidden_tree(root, FORBIDDEN_CERTIFICATE_KEYS, &[], fuel)?;

        check_allowed_fields(
            root,
            "certificate",
            &[
                "schema",
                "schema_version",
                "certificate_id",
                "claim",
                "inputs",
                "output",
                "policy",
                "revision",
                "checker_version",
                "producer",
                "coverage",
                "evidence",
            ],
            fuel,
        )?;

        let schema = require_str(root, "schema", "certificate")?;
        if schema != RFC7_SCHEMA {
            return Err(WireError::InvalidValue {
                path: "certificate.schema".to_string(),
                reason: format!("expected {RFC7_SCHEMA:?}, got {schema:?}"),
            });
        }
        let schema_version = require_str(root, "schema_version", "certificate")?;
        if schema_version != RFC7_SCHEMA_VERSION {
            return Err(WireError::InvalidValue {
                path: "certificate.schema_version".to_string(),
                reason: format!("expected {RFC7_SCHEMA_VERSION:?}, got {schema_version:?}"),
            });
        }
        validate_certificate_id(
            require_str(root, "certificate_id", "certificate")?,
            "certificate.certificate_id",
        )?;
        validate_semver(
            require_str(root, "checker_version", "certificate")?,
            "certificate.checker_version",
        )?;
        validate_single_line_text(
            require_str(root, "producer", "certificate")?,
            "certificate.producer",
        )?;

        let claim = require_str(root, "claim", "certificate")?;
        let expected_claim = match pin_role {
            CertificatePinRole::Infeasibility => "layout_too_full",
            CertificatePinRole::Optimum => "layout_optimum",
        };
        if claim != expected_claim {
            return Err(WireError::SemanticViolation {
                path: "certificate.claim".to_string(),
                reason: format!("expected {expected_claim:?}, got {claim:?}"),
            });
        }

        let inputs_val = require_field(root, "inputs", "certificate")?;
        let JsonKind::Array(inp_len) = inputs_val.kind() else {
            return Err(WireError::InvalidValue {
                path: "certificate.inputs".to_string(),
                reason: "expected JSON array".to_string(),
            });
        };
        if inp_len == 0 {
            return Err(WireError::InvalidValue {
                path: "certificate.inputs".to_string(),
                reason: "inputs must contain at least one artifact".to_string(),
            });
        }
        let mut seen_inputs: BTreeSet<(&str, &str)> = BTreeSet::new();
        let mut has_source_input = false;
        for i in 0..inp_len {
            let ip = format!("certificate.inputs[{i}]");
            let inp = inputs_val
                .element(i)
                .ok_or_else(|| WireError::InvalidValue {
                    path: ip.clone(),
                    reason: "missing input artifact".to_string(),
                })?;
            let (role, art_id, dig) = parse_pinned_artifact(inp, &ip, fuel)?;
            if !seen_inputs.insert((role, art_id)) {
                return Err(WireError::SemanticViolation {
                    path: ip,
                    reason: "duplicate input (role, artifact_id)".to_string(),
                });
            }
            if dig == self.source_digest_sha256 {
                has_source_input = true;
            }
        }
        if !has_source_input {
            return Err(WireError::SemanticViolation {
                path: "certificate.inputs".to_string(),
                reason: "missing layout source_digest_sha256 binding".to_string(),
            });
        }

        let (out_role, _, out_dig) = parse_pinned_artifact(
            require_field(root, "output", "certificate")?,
            "certificate.output",
            fuel,
        )?;
        if out_role != "layout_frame" {
            return Err(WireError::SemanticViolation {
                path: "certificate.output.role".to_string(),
                reason: format!("expected 'layout_frame', got {out_role:?}"),
            });
        }
        if out_dig != self.frame_digest_sha256 {
            return Err(WireError::SemanticViolation {
                path: "certificate.output.digest_sha256".to_string(),
                reason: "disagrees with layout frame_digest_sha256".to_string(),
            });
        }

        let pol_val = require_field(root, "policy", "certificate")?;
        check_allowed_fields(
            pol_val,
            "certificate.policy",
            &["policy_id", "policy_version", "policy_digest_sha256"],
            fuel,
        )?;
        let cert_policy_id = require_str(pol_val, "policy_id", "certificate.policy")?;
        validate_rule_id(cert_policy_id, "certificate.policy.policy_id")?;
        validate_semver(
            require_str(pol_val, "policy_version", "certificate.policy")?,
            "certificate.policy.policy_version",
        )?;
        let _ = parse_sha256(
            require_str(pol_val, "policy_digest_sha256", "certificate.policy")?,
            "certificate.policy.policy_digest_sha256",
        )?;
        let Some(layout_policy_id) = &self.policy_id else {
            return Err(WireError::SemanticViolation {
                path: "$.policy_id".to_string(),
                reason: "layout.policy_id is required for paired certificate verification"
                    .to_string(),
            });
        };
        if cert_policy_id != layout_policy_id.as_str() {
            return Err(WireError::SemanticViolation {
                path: "certificate.policy.policy_id".to_string(),
                reason: format!(
                    "certificate policy_id {cert_policy_id:?} disagrees with layout {layout_policy_id:?}"
                ),
            });
        }

        let rev_val = require_field(root, "revision", "certificate")?;
        check_allowed_fields(
            rev_val,
            "certificate.revision",
            &["revision_id", "source_tree_digest_sha256", "generation"],
            fuel,
        )?;
        let cert_rev_id = require_str(rev_val, "revision_id", "certificate.revision")?;
        validate_revision_id(cert_rev_id, "certificate.revision.revision_id")?;
        if cert_rev_id != self.revision_id {
            return Err(WireError::SemanticViolation {
                path: "certificate.revision.revision_id".to_string(),
                reason: format!("disagrees with layout revision_id {:?}", self.revision_id),
            });
        }
        let cert_src_dig = parse_sha256(
            require_str(rev_val, "source_tree_digest_sha256", "certificate.revision")?,
            "certificate.revision.source_tree_digest_sha256",
        )?;
        if cert_src_dig != self.source_digest_sha256 {
            return Err(WireError::SemanticViolation {
                path: "certificate.revision.source_tree_digest_sha256".to_string(),
                reason: "disagrees with layout source_digest_sha256".to_string(),
            });
        }
        let cert_gen = match rev_val.get("generation") {
            Some(gv) => Some(parse_u64_token(
                gv,
                "certificate.revision.generation",
                fuel,
            )?),
            None => None,
        };
        if cert_gen != Some(self.generation) {
            return Err(WireError::SemanticViolation {
                path: "certificate.revision.generation".to_string(),
                reason: format!("expected generation {}, got {cert_gen:?}", self.generation),
            });
        }

        let cov_val = require_field(root, "coverage", "certificate")?;
        check_allowed_fields(
            cov_val,
            "certificate.coverage",
            &[
                "applicability",
                "unit",
                "covered",
                "total",
                "population_digest",
                "population_source",
            ],
            fuel,
        )?;
        let applicability = require_str(cov_val, "applicability", "certificate.coverage")?;
        let unit = require_str(cov_val, "unit", "certificate.coverage")?;
        if applicability != "applicable" || unit != "page" {
            return Err(WireError::SemanticViolation {
                path: "certificate.coverage".to_string(),
                reason: format!(
                    "expected applicable/page coverage, got {applicability:?}/{unit:?}"
                ),
            });
        }
        let covered = require_u64(cov_val, "covered", "certificate.coverage", fuel)?;
        let total = require_u64(cov_val, "total", "certificate.coverage", fuel)?;
        if total == 0 || covered > total {
            return Err(WireError::SemanticViolation {
                path: "certificate.coverage".to_string(),
                reason: format!(
                    "requires 0 <= covered <= total and total >= 1 (got {covered}/{total})"
                ),
            });
        }
        let _ = parse_sha256(
            require_str(cov_val, "population_digest", "certificate.coverage")?,
            "certificate.coverage.population_digest",
        )?;
        validate_single_line_text(
            require_str(cov_val, "population_source", "certificate.coverage")?,
            "certificate.coverage.population_source",
        )?;

        let ev_val = require_field(root, "evidence", "certificate")?;
        let ev_kind = require_str(ev_val, "kind", "certificate.evidence")?;
        if ev_kind != "cost_table_replay" {
            return Err(WireError::SemanticViolation {
                path: "certificate.evidence.kind".to_string(),
                reason: format!("expected 'cost_table_replay', got {ev_kind:?}"),
            });
        }
        let ev_mode = require_str(ev_val, "mode", "certificate.evidence")?;

        match pin_role {
            CertificatePinRole::Infeasibility => {
                if ev_mode != "height_bound_infeasible" {
                    return Err(WireError::SemanticViolation {
                        path: "certificate.evidence.mode".to_string(),
                        reason: format!("expected 'height_bound_infeasible', got {ev_mode:?}"),
                    });
                }
                let Some(fc) = &self.fit_contract else {
                    return Err(WireError::SemanticViolation {
                        path: "$.fit_contract".to_string(),
                        reason: "missing fit_contract".to_string(),
                    });
                };
                let WireFitOutcome::TooFull {
                    required_reduction_sp,
                    ..
                } = &fc.fit_outcome
                else {
                    return Err(WireError::SemanticViolation {
                        path: "$.fit_contract.fit_outcome".to_string(),
                        reason: "expected too_full outcome".to_string(),
                    });
                };
                if total != fc.target_page_count {
                    return Err(WireError::SemanticViolation {
                        path: "certificate.coverage.total".to_string(),
                        reason: format!(
                            "expected target_page_count {}, got {total}",
                            fc.target_page_count
                        ),
                    });
                }
                verify_height_bound_infeasible_evidence(
                    ev_val,
                    *required_reduction_sp,
                    &fc.wording_candidates,
                    fuel,
                )?;
            }
            CertificatePinRole::Optimum => {
                if ev_mode != "two_table_join" {
                    return Err(WireError::SemanticViolation {
                        path: "certificate.evidence.mode".to_string(),
                        reason: format!("expected 'two_table_join', got {ev_mode:?}"),
                    });
                }
                if total != self.page_count || covered != self.page_count {
                    return Err(WireError::SemanticViolation {
                        path: "certificate.coverage".to_string(),
                        reason: format!(
                            "expected covered == total == {}, got {covered}/{total}",
                            self.page_count
                        ),
                    });
                }
                verify_two_table_join_evidence(ev_val, fuel)?;
            }
        }

        Ok(())
    }

    /// Serializes this `LayoutDocument` to deterministic canonical UTF-8 JSON (keys sorted in
    /// UTF-8 byte order) after verifying every RFC 13 invariant.
    pub fn to_json(&self, fuel: &mut Fuel) -> Result<String, WireError> {
        self.verify_semantics()?;
        let mut out = BoundedBuf::new();
        let mut obj = JsonObjWriter::new(&mut out, fuel);
        obj.begin()?;

        if let Some(bs) = &self.book_state {
            obj.field_custom("book_state", |b, f| write_book_state(bs, b, f))?;
        }
        obj.field_str("chooser_kind", self.chooser_kind.as_str())?;
        obj.field_str("engine_version", &self.engine_version)?;
        if let Some(fc) = &self.fit_contract {
            obj.field_custom("fit_contract", |b, f| write_fit_contract(fc, b, f))?;
        }
        obj.field_str(
            "frame_digest_sha256",
            &format!("{}", self.frame_digest_sha256),
        )?;
        obj.field_str("freshness", self.freshness.as_str())?;
        obj.field_u64("generation", self.generation)?;
        obj.field_str("layout_id", &self.layout_id)?;
        if let Some(dig) = self.optimum_certificate_digest_sha256 {
            obj.field_str("optimum_certificate_digest_sha256", &format!("{dig}"))?;
        }
        obj.field_u64("page_count", self.page_count)?;
        obj.field_custom("pages", |b, f| {
            push_bytes(b, b"[", f)?;
            for (i, pf) in self.pages.iter().enumerate() {
                if i > 0 {
                    push_bytes(b, b",", f)?;
                }
                write_page_frame(pf, b, f)?;
            }
            push_bytes(b, b"]", f)
        })?;
        if let Some(pid) = &self.policy_id {
            obj.field_str("policy_id", pid)?;
        }
        obj.field_str("producer", &self.producer)?;
        obj.field_str("profile", self.profile.as_str())?;
        obj.field_str("revision_id", &self.revision_id)?;
        obj.field_str("schema", RFC13_SCHEMA)?;
        obj.field_str("schema_version", RFC13_SCHEMA_VERSION)?;
        obj.field_str(
            "source_digest_sha256",
            &format!("{}", self.source_digest_sha256),
        )?;
        obj.field_custom("timing", |b, f| write_timing(&self.timing, b, f))?;
        if let Some(wc) = &self.word_replay_config {
            obj.field_custom("word_replay_config", |b, f| {
                write_word_replay_config(wc, b, f)
            })?;
        }
        obj.end()?;

        String::from_utf8(out.into_vec()).map_err(|_| WireError::InvalidValue {
            path: "$".to_string(),
            reason: "invalid utf-8 in serializer".to_string(),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ExactDecimal {
    neg: bool,
    sig: Vec<u8>,
    adjusted: i64,
}

impl ExactDecimal {
    fn from_const(neg: bool, sig: &[u8], adjusted: i64) -> Self {
        Self {
            neg: if sig.is_empty() { false } else { neg },
            sig: sig.to_vec(),
            adjusted: if sig.is_empty() { 0 } else { adjusted },
        }
    }

    fn is_zero(&self) -> bool {
        self.sig.is_empty()
    }

    fn parse(tok: &str, path: &str, fuel: &mut Fuel) -> Result<Self, WireError> {
        if tok.is_empty() || tok.len() > MAX_JSON_NUMBER_CHARS {
            return Err(WireError::InvalidValue {
                path: path.to_string(),
                reason: format!("JSON number token length exceeds {MAX_JSON_NUMBER_CHARS}"),
            });
        }
        fuel.step(tok.len())?;

        let bytes = tok.as_bytes();
        let mut i = 0_usize;
        let neg = if bytes[i] == b'-' {
            i += 1;
            true
        } else {
            false
        };

        let int_start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        let int_part = &bytes[int_start..i];
        if int_part.is_empty() {
            return Err(WireError::InvalidValue {
                path: path.to_string(),
                reason: format!("invalid JSON number {tok:?}"),
            });
        }

        let frac_part = if i < bytes.len() && bytes[i] == b'.' {
            i += 1;
            let frac_start = i;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            if i == frac_start {
                return Err(WireError::InvalidValue {
                    path: path.to_string(),
                    reason: format!("invalid JSON fraction in {tok:?}"),
                });
            }
            &bytes[frac_start..i]
        } else {
            &bytes[0..0]
        };

        let mut exp_val: i128 = 0;
        if i < bytes.len() && (bytes[i] == b'e' || bytes[i] == b'E') {
            i += 1;
            let mut exp_neg = false;
            if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
                exp_neg = bytes[i] == b'-';
                i += 1;
            }
            let exp_start = i;
            let mut mag: i128 = 0;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                let d = i128::from(bytes[i] - b'0');
                mag = mag
                    .saturating_mul(10)
                    .saturating_add(d)
                    .min(1_000_000_000_000);
                i += 1;
            }
            if i == exp_start {
                return Err(WireError::InvalidValue {
                    path: path.to_string(),
                    reason: format!("invalid JSON exponent in {tok:?}"),
                });
            }
            exp_val = if exp_neg { -mag } else { mag };
        }
        if i != bytes.len() {
            return Err(WireError::InvalidValue {
                path: path.to_string(),
                reason: format!("trailing characters in JSON number {tok:?}"),
            });
        }

        let total_digits = int_part.len() + frac_part.len();
        let mut first_nz: Option<usize> = None;
        let mut last_nz: usize = 0;
        for idx in 0..total_digits {
            let b = if idx < int_part.len() {
                int_part[idx]
            } else {
                frac_part[idx - int_part.len()]
            };
            if b != b'0' {
                if first_nz.is_none() {
                    first_nz = Some(idx);
                }
                last_nz = idx;
            }
        }

        let Some(first) = first_nz else {
            return Ok(Self {
                neg: false,
                sig: Vec::new(),
                adjusted: 0,
            });
        };

        let sig_len = last_nz - first + 1;
        let mut sig_buf = BoundedVec::new();
        sig_buf.try_reserve_exact(sig_len, fuel)?;
        for idx in first..=last_nz {
            let b = if idx < int_part.len() {
                int_part[idx]
            } else {
                frac_part[idx - int_part.len()]
            };
            sig_buf.push(b, fuel)?;
        }
        let sig = sig_buf.into_vec();

        let adjusted_i128 = (int_part.len() as i128) - 1 - (first as i128) + exp_val;
        if adjusted_i128 > i128::from(MAX_FINITE_EXP10)
            || (adjusted_i128 == i128::from(MAX_FINITE_EXP10)
                && sig.as_slice() > MAX_FINITE_MANTISSA)
        {
            return Err(WireError::InvalidValue {
                path: path.to_string(),
                reason: format!("non-finite JSON number {tok:?} is forbidden"),
            });
        }
        let adjusted =
            adjusted_i128.clamp(i128::from(i64::MIN / 2), i128::from(i64::MAX / 2)) as i64;
        Ok(Self { neg, sig, adjusted })
    }

    fn cmp_exact(&self, other: &Self) -> Ordering {
        match (self.is_zero(), other.is_zero()) {
            (true, true) => Ordering::Equal,
            (true, false) => {
                if other.neg {
                    Ordering::Greater
                } else {
                    Ordering::Less
                }
            }
            (false, true) => {
                if self.neg {
                    Ordering::Less
                } else {
                    Ordering::Greater
                }
            }
            (false, false) => match (self.neg, other.neg) {
                (true, false) => Ordering::Less,
                (false, true) => Ordering::Greater,
                (false, false) => self
                    .adjusted
                    .cmp(&other.adjusted)
                    .then_with(|| self.sig.as_slice().cmp(other.sig.as_slice())),
                (true, true) => other
                    .adjusted
                    .cmp(&self.adjusted)
                    .then_with(|| other.sig.as_slice().cmp(self.sig.as_slice())),
            },
        }
    }

    fn to_exact_u128_mag(&self, path: &str) -> Result<(bool, u128), WireError> {
        if self.is_zero() {
            return Ok((false, 0));
        }
        let scale = self
            .adjusted
            .checked_add(1)
            .and_then(|v| v.checked_sub(self.sig.len() as i64))
            .ok_or_else(|| WireError::InvalidValue {
                path: path.to_string(),
                reason: "integer exponent out of range".to_string(),
            })?;
        if scale < 0 {
            return Err(WireError::InvalidValue {
                path: path.to_string(),
                reason: "expected exact integer, got fractional number".to_string(),
            });
        }
        if self.adjusted >= 20 {
            return Err(WireError::InvalidValue {
                path: path.to_string(),
                reason: "integer out of 64-bit range".to_string(),
            });
        }
        let mut val: u128 = 0;
        for &b in &self.sig {
            val = val
                .checked_mul(10)
                .and_then(|v| v.checked_add(u128::from(b - b'0')))
                .ok_or_else(|| WireError::InvalidValue {
                    path: path.to_string(),
                    reason: "integer overflow".to_string(),
                })?;
        }
        for _ in 0..scale {
            val = val.checked_mul(10).ok_or_else(|| WireError::InvalidValue {
                path: path.to_string(),
                reason: "integer overflow".to_string(),
            })?;
        }
        Ok((self.neg, val))
    }

    fn to_u64(&self, path: &str) -> Result<u64, WireError> {
        let (neg, mag) = self.to_exact_u128_mag(path)?;
        if neg {
            return Err(WireError::InvalidValue {
                path: path.to_string(),
                reason: "expected non-negative integer".to_string(),
            });
        }
        u64::try_from(mag).map_err(|_| WireError::InvalidValue {
            path: path.to_string(),
            reason: "integer out of u64 range".to_string(),
        })
    }

    fn to_i64(&self, path: &str) -> Result<i64, WireError> {
        let (neg, mag) = self.to_exact_u128_mag(path)?;
        if !neg {
            i64::try_from(mag).map_err(|_| WireError::InvalidValue {
                path: path.to_string(),
                reason: "integer out of i64 range".to_string(),
            })
        } else if mag == (i64::MAX as u128) + 1 {
            Ok(i64::MIN)
        } else if mag <= i64::MAX as u128 {
            Ok(-(mag as i64))
        } else {
            Err(WireError::InvalidValue {
                path: path.to_string(),
                reason: "integer out of i64 range".to_string(),
            })
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct U512([u64; 8]);

impl U512 {
    const ZERO: Self = Self([0; 8]);

    const fn from_u128(v: u128) -> Self {
        Self([v as u64, (v >> 64) as u64, 0, 0, 0, 0, 0, 0])
    }

    fn mul_u64(self, rhs: u64) -> Self {
        let mut out = [0_u64; 8];
        let mut carry = 0_u128;
        let r = u128::from(rhs);
        for (slot, &limb) in out.iter_mut().zip(self.0.iter()) {
            let prod = u128::from(limb) * r + carry;
            *slot = prod as u64;
            carry = prod >> 64;
        }
        Self(out)
    }

    fn shl64(self) -> Self {
        Self([
            0, self.0[0], self.0[1], self.0[2], self.0[3], self.0[4], self.0[5], self.0[6],
        ])
    }

    fn add(self, rhs: Self) -> Self {
        let mut out = [0_u64; 8];
        let mut carry = 0_u128;
        for (i, slot) in out.iter_mut().enumerate() {
            let sum = u128::from(self.0[i]) + u128::from(rhs.0[i]) + carry;
            *slot = sum as u64;
            carry = sum >> 64;
        }
        Self(out)
    }

    fn mul_u128(self, rhs: u128) -> Self {
        let lo = self.mul_u64(rhs as u64);
        let hi = self.mul_u64((rhs >> 64) as u64).shl64();
        lo.add(hi)
    }

    fn cmp_val(self, rhs: Self) -> Ordering {
        for i in (0..8).rev() {
            match self.0[i].cmp(&rhs.0[i]) {
                Ordering::Equal => {}
                ord => return ord,
            }
        }
        Ordering::Equal
    }
}

fn rational_cmp(a: WireRational, b: WireRational) -> Ordering {
    let a_neg = a.num < 0;
    let b_neg = b.num < 0;
    match (a_neg, b_neg) {
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        (false, false) => {
            let lhs = U512::from_u128(a.num as u128).mul_u128(b.den as u128);
            let rhs = U512::from_u128(b.num as u128).mul_u128(a.den as u128);
            lhs.cmp_val(rhs)
        }
        (true, true) => {
            let lhs = U512::from_u128(b.num.unsigned_abs()).mul_u128(a.den as u128);
            let rhs = U512::from_u128(a.num.unsigned_abs()).mul_u128(b.den as u128);
            lhs.cmp_val(rhs)
        }
    }
}

fn nonneg_rational_sum3_equals(
    a: WireRational,
    b: WireRational,
    c: WireRational,
    target: WireRational,
) -> bool {
    let t1 = U512::from_u128(a.num as u128)
        .mul_u128(b.den as u128)
        .mul_u128(c.den as u128);
    let t2 = U512::from_u128(b.num as u128)
        .mul_u128(a.den as u128)
        .mul_u128(c.den as u128);
    let t3 = U512::from_u128(c.num as u128)
        .mul_u128(a.den as u128)
        .mul_u128(b.den as u128);
    let lhs = t1.add(t2).add(t3).mul_u128(target.den as u128);
    let rhs = U512::from_u128(target.num as u128)
        .mul_u128(a.den as u128)
        .mul_u128(b.den as u128)
        .mul_u128(c.den as u128);
    lhs == rhs
}

fn positive_rational_diff_equals_int(
    min_req: WireRational,
    avail: WireRational,
    req_red: i64,
) -> bool {
    if req_red <= 0 || min_req.num <= 0 || avail.num <= 0 {
        return false;
    }
    let lhs = U512::from_u128(min_req.num as u128).mul_u128(avail.den as u128);
    let rhs_avail = U512::from_u128(avail.num as u128).mul_u128(min_req.den as u128);
    let rhs_red = U512::from_u128(req_red as u128)
        .mul_u128(avail.den as u128)
        .mul_u128(min_req.den as u128);
    let _ = U512::ZERO;
    lhs == rhs_avail.add(rhs_red)
}

const fn gcd_u128(mut a: u128, mut b: u128) -> u128 {
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    a
}

fn check_f64_range(val: f64, min: f64, max: f64, path: &str) -> Result<(), WireError> {
    if !val.is_finite() || val < min || val > max {
        return Err(WireError::InvalidValue {
            path: path.to_string(),
            reason: format!("value {val} out of finite range [{min}, {max}]"),
        });
    }
    Ok(())
}

fn check_not_forbidden_value(val: &str, path: &str) -> Result<(), WireError> {
    if FORBIDDEN_LAYOUT_VALUES.contains(&val) {
        return Err(WireError::InvalidValue {
            path: path.to_string(),
            reason: format!("forbidden reserved value {val:?}"),
        });
    }
    Ok(())
}

fn validate_boundary_state(
    b: &BoundaryState,
    expected_page: u64,
    must_be_flushed: bool,
    path: &str,
) -> Result<(), WireError> {
    if b.page != expected_page {
        return Err(WireError::SemanticViolation {
            path: format!("{path}.page"),
            reason: format!("expected {expected_page}, got {}", b.page),
        });
    }
    if b.waiting_note_lines == 0 && b.note_tail_state != NoteTailState::None {
        return Err(WireError::SemanticViolation {
            path: format!("{path}.note_tail_state"),
            reason: "waiting_note_lines == 0 requires note_tail_state 'none'".to_string(),
        });
    }
    if b.waiting_note_lines > 0 && b.note_tail_state == NoteTailState::None {
        return Err(WireError::SemanticViolation {
            path: format!("{path}.note_tail_state"),
            reason: "waiting_note_lines > 0 forbids note_tail_state 'none'".to_string(),
        });
    }
    if must_be_flushed && !b.is_flushed() {
        return Err(WireError::SemanticViolation {
            path: path.to_string(),
            reason: "flushed boundary requires 0 waiting notes, note_tail_state 'none', and 0 waiting floats".to_string(),
        });
    }
    Ok(())
}

fn is_id_body_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'/' | b'-')
}

fn is_slot_body_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'/' | b'-')
}

fn validate_single_line_text(s: &str, path: &str) -> Result<(), WireError> {
    if s.is_empty()
        || !s.chars().any(|c| !c.is_whitespace())
        || s.chars().any(|c| {
            let u = c as u32;
            u <= 0x1F || (0x7F..=0x9F).contains(&u) || u == 0x2028 || u == 0x2029
        })
    {
        return Err(WireError::InvalidValue {
            path: path.to_string(),
            reason: "must be a non-blank single-line identifier without control or line-separator characters".to_string(),
        });
    }
    Ok(())
}

fn validate_layout_id(s: &str, path: &str) -> Result<(), WireError> {
    let Some(rest) = s.strip_prefix("lay_") else {
        return Err(WireError::InvalidValue {
            path: path.to_string(),
            reason: "layout_id must start with 'lay_'".to_string(),
        });
    };
    if !(16..=32).contains(&rest.len())
        || !rest
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(WireError::InvalidValue {
            path: path.to_string(),
            reason: "layout_id must match ^lay_[0-9a-f]{16,32}$".to_string(),
        });
    }
    Ok(())
}

fn validate_certificate_id(s: &str, path: &str) -> Result<(), WireError> {
    let Some(rest) = s.strip_prefix("cert_") else {
        return Err(WireError::InvalidValue {
            path: path.to_string(),
            reason: "certificate_id must start with 'cert_'".to_string(),
        });
    };
    if !(16..=32).contains(&rest.len())
        || !rest
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(WireError::InvalidValue {
            path: path.to_string(),
            reason: "certificate_id must match ^cert_[0-9a-f]{16,32}$".to_string(),
        });
    }
    Ok(())
}

fn validate_prefixed_id(
    s: &str,
    prefix: &str,
    max_rest_len: usize,
    path: &str,
) -> Result<(), WireError> {
    let Some(rest) = s.strip_prefix(prefix) else {
        return Err(WireError::InvalidValue {
            path: path.to_string(),
            reason: format!("identifier must start with {prefix:?}"),
        });
    };
    if rest.is_empty() || rest.len() > max_rest_len || !rest.bytes().all(is_id_body_byte) {
        return Err(WireError::InvalidValue {
            path: path.to_string(),
            reason: format!(
                "identifier does not match ^{prefix}[A-Za-z0-9_.:/-]{{1,{max_rest_len}}}$"
            ),
        });
    }
    Ok(())
}

fn validate_island_id(s: &str, path: &str) -> Result<(), WireError> {
    validate_prefixed_id(s, "isl_", 60, path)
}

fn validate_cut_id(s: &str, path: &str) -> Result<(), WireError> {
    validate_prefixed_id(s, "wcut_", 60, path)
}

fn validate_row_id(s: &str, path: &str) -> Result<(), WireError> {
    validate_prefixed_id(s, "srow_", 60, path)
}

fn validate_candidate_id(s: &str, path: &str) -> Result<(), WireError> {
    validate_prefixed_id(s, "cand_", 59, path)
}

fn validate_wording_slot_id(s: &str, path: &str) -> Result<(), WireError> {
    let bytes = s.as_bytes();
    if bytes.is_empty()
        || bytes.len() > 63
        || !bytes[0].is_ascii_alphanumeric()
        || !bytes[1..].iter().copied().all(is_slot_body_byte)
    {
        return Err(WireError::InvalidValue {
            path: path.to_string(),
            reason: "slot_id must match ^[A-Za-z0-9][A-Za-z0-9_./-]{0,62}$ (colon-free)"
                .to_string(),
        });
    }
    Ok(())
}

fn validate_revision_id(s: &str, path: &str) -> Result<(), WireError> {
    let bytes = s.as_bytes();
    if bytes.is_empty()
        || bytes.len() > 128
        || !bytes[0].is_ascii_alphanumeric()
        || !bytes[1..].iter().copied().all(is_id_body_byte)
    {
        return Err(WireError::InvalidValue {
            path: path.to_string(),
            reason: "revision_id must match ^[A-Za-z0-9][A-Za-z0-9_.:/-]{0,127}$".to_string(),
        });
    }
    Ok(())
}

fn validate_item_id(s: &str, path: &str) -> Result<(), WireError> {
    validate_revision_id(s, path)
}

fn validate_rule_id(s: &str, path: &str) -> Result<(), WireError> {
    let mut parts = s.split('.');
    let Some(first) = parts.next() else {
        return Err(WireError::InvalidValue {
            path: path.to_string(),
            reason: "empty rule_id".to_string(),
        });
    };
    let fbytes = first.as_bytes();
    if fbytes.is_empty()
        || !fbytes[0].is_ascii_lowercase()
        || !fbytes[1..]
            .iter()
            .all(|&b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    {
        return Err(WireError::InvalidValue {
            path: path.to_string(),
            reason: "rule_id must match ^[a-z][a-z0-9_]*(\\.[a-z][a-z0-9_-]*)+$".to_string(),
        });
    }
    let mut count = 0_usize;
    for seg in parts {
        count += 1;
        let sb = seg.as_bytes();
        if sb.is_empty()
            || !sb[0].is_ascii_lowercase()
            || !sb[1..]
                .iter()
                .all(|&b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
        {
            return Err(WireError::InvalidValue {
                path: path.to_string(),
                reason: "rule_id segment invalid".to_string(),
            });
        }
    }
    if count == 0 {
        return Err(WireError::InvalidValue {
            path: path.to_string(),
            reason: "rule_id must contain at least one dot segment".to_string(),
        });
    }
    Ok(())
}

fn validate_semver(s: &str, path: &str) -> Result<(), WireError> {
    let (core_part, suffix) = match s.find(['+', '-']) {
        Some(idx) => (&s[..idx], Some(&s[idx + 1..])),
        None => (s, None),
    };
    let mut nums = core_part.split('.');
    for _ in 0..3 {
        let Some(p) = nums.next() else {
            return Err(WireError::InvalidValue {
                path: path.to_string(),
                reason: "engine_version must match semver x.y.z".to_string(),
            });
        };
        if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
            return Err(WireError::InvalidValue {
                path: path.to_string(),
                reason: "engine_version numeric component invalid".to_string(),
            });
        }
    }
    if nums.next().is_some() {
        return Err(WireError::InvalidValue {
            path: path.to_string(),
            reason: "engine_version has extra dot components".to_string(),
        });
    }
    if let Some(suf) = suffix
        && (suf.is_empty()
            || !suf
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-')))
    {
        return Err(WireError::InvalidValue {
            path: path.to_string(),
            reason: "engine_version suffix invalid".to_string(),
        });
    }
    Ok(())
}

fn scan_forbidden_tree<'a>(
    root: JsonRef<'a>,
    forbidden_keys: &[&str],
    forbidden_values: &[&str],
    fuel: &mut Fuel,
) -> Result<(), WireError> {
    enum Step<'a> {
        Enter(JsonRef<'a>, String),
        Leave,
    }

    let mut stack: BoundedVec<Step<'a>> = BoundedVec::new();
    let mut entered = 0_usize;
    let res = (|| -> Result<(), WireError> {
        stack.push(Step::Enter(root, "$".to_string()), fuel)?;
        while let Some(step) = stack.pop() {
            match step {
                Step::Leave => {
                    fuel.leave()?;
                    entered -= 1;
                }
                Step::Enter(node, path) => {
                    fuel.step(1)?;
                    match node.kind() {
                        JsonKind::String(s) => {
                            if forbidden_values.contains(&s) {
                                return Err(WireError::InvalidValue {
                                    path,
                                    reason: format!("forbidden reserved value {s:?}"),
                                });
                            }
                        }
                        JsonKind::Object(len) => {
                            fuel.enter()?;
                            entered += 1;
                            stack.push(Step::Leave, fuel)?;
                            for i in (0..len).rev() {
                                if let Some((k, child)) = node.field(i) {
                                    if forbidden_keys.contains(&k) {
                                        return Err(WireError::ForbiddenKey {
                                            path,
                                            key: k.to_string(),
                                        });
                                    }
                                    stack.push(Step::Enter(child, format!("{path}.{k}")), fuel)?;
                                }
                            }
                        }
                        JsonKind::Array(len) => {
                            fuel.enter()?;
                            entered += 1;
                            stack.push(Step::Leave, fuel)?;
                            for i in (0..len).rev() {
                                if let Some(child) = node.element(i) {
                                    stack.push(Step::Enter(child, format!("{path}[{i}]")), fuel)?;
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        Ok(())
    })();

    while entered > 0 {
        let _ = fuel.leave();
        entered -= 1;
    }
    res
}

fn check_allowed_fields(
    obj: JsonRef<'_>,
    path: &str,
    allowed: &[&str],
    fuel: &mut Fuel,
) -> Result<(), WireError> {
    let JsonKind::Object(len) = obj.kind() else {
        return Err(WireError::InvalidValue {
            path: path.to_string(),
            reason: "expected JSON object".to_string(),
        });
    };
    fuel.step(len.max(1))?;
    for i in 0..len {
        if let Some((k, _)) = obj.field(i)
            && !allowed.contains(&k)
        {
            return Err(WireError::UnknownField {
                path: path.to_string(),
                field: k.to_string(),
            });
        }
    }
    Ok(())
}

fn require_field<'a>(obj: JsonRef<'a>, name: &str, path: &str) -> Result<JsonRef<'a>, WireError> {
    obj.get(name).ok_or_else(|| WireError::MissingField {
        path: path.to_string(),
        field: name.to_string(),
    })
}

fn require_str<'a>(obj: JsonRef<'a>, name: &str, path: &str) -> Result<&'a str, WireError> {
    let v = require_field(obj, name, path)?;
    match v.kind() {
        JsonKind::String(s) => Ok(s),
        _ => Err(WireError::InvalidValue {
            path: format!("{path}.{name}"),
            reason: "expected string".to_string(),
        }),
    }
}

fn optional_str<'a>(
    obj: JsonRef<'a>,
    name: &str,
    path: &str,
) -> Result<Option<&'a str>, WireError> {
    match obj.get(name) {
        None => Ok(None),
        Some(v) => match v.kind() {
            JsonKind::String(s) => Ok(Some(s)),
            _ => Err(WireError::InvalidValue {
                path: format!("{path}.{name}"),
                reason: "expected string".to_string(),
            }),
        },
    }
}

fn require_bool(obj: JsonRef<'_>, name: &str, path: &str) -> Result<bool, WireError> {
    let v = require_field(obj, name, path)?;
    match v.kind() {
        JsonKind::Bool(b) => Ok(b),
        _ => Err(WireError::InvalidValue {
            path: format!("{path}.{name}"),
            reason: "expected boolean".to_string(),
        }),
    }
}

fn parse_exact_decimal_token(
    v: JsonRef<'_>,
    path: &str,
    fuel: &mut Fuel,
) -> Result<(ExactDecimal, f64), WireError> {
    let JsonKind::Number(tok) = v.kind() else {
        return Err(WireError::InvalidValue {
            path: path.to_string(),
            reason: "expected number".to_string(),
        });
    };
    let dec = ExactDecimal::parse(tok, path, fuel)?;
    let val = tok.parse::<f64>().map_err(|_| WireError::InvalidValue {
        path: path.to_string(),
        reason: format!("invalid number token {tok:?}"),
    })?;
    if !val.is_finite() {
        return Err(WireError::InvalidValue {
            path: path.to_string(),
            reason: format!("non-finite number {tok:?} is forbidden"),
        });
    }
    Ok((dec, val))
}

fn parse_u64_token(v: JsonRef<'_>, path: &str, fuel: &mut Fuel) -> Result<u64, WireError> {
    let JsonKind::Number(tok) = v.kind() else {
        return Err(WireError::InvalidValue {
            path: path.to_string(),
            reason: "expected integer".to_string(),
        });
    };
    let dec = ExactDecimal::parse(tok, path, fuel)?;
    dec.to_u64(path)
}

fn parse_i64_token(v: JsonRef<'_>, path: &str, fuel: &mut Fuel) -> Result<i64, WireError> {
    let JsonKind::Number(tok) = v.kind() else {
        return Err(WireError::InvalidValue {
            path: path.to_string(),
            reason: "expected integer".to_string(),
        });
    };
    let dec = ExactDecimal::parse(tok, path, fuel)?;
    dec.to_i64(path)
}

fn require_u64(
    obj: JsonRef<'_>,
    name: &str,
    path: &str,
    fuel: &mut Fuel,
) -> Result<u64, WireError> {
    parse_u64_token(
        require_field(obj, name, path)?,
        &format!("{path}.{name}"),
        fuel,
    )
}

fn require_i64(
    obj: JsonRef<'_>,
    name: &str,
    path: &str,
    fuel: &mut Fuel,
) -> Result<i64, WireError> {
    parse_i64_token(
        require_field(obj, name, path)?,
        &format!("{path}.{name}"),
        fuel,
    )
}

fn require_decimal(
    obj: JsonRef<'_>,
    name: &str,
    path: &str,
    fuel: &mut Fuel,
) -> Result<(ExactDecimal, f64), WireError> {
    parse_exact_decimal_token(
        require_field(obj, name, path)?,
        &format!("{path}.{name}"),
        fuel,
    )
}

fn parse_sha256(s: &str, path: &str) -> Result<Digest32, WireError> {
    Digest32::from_hex(s).map_err(|_| WireError::InvalidValue {
        path: path.to_string(),
        reason: "expected 64 lowercase hexadecimal characters".to_string(),
    })
}

fn parse_freshness(s: &str, path: &str) -> Result<Freshness, WireError> {
    match s {
        "exact" => Ok(Freshness::Exact),
        "pending" => Ok(Freshness::Pending),
        _ => Err(WireError::InvalidValue {
            path: path.to_string(),
            reason: format!("freshness admits only 'exact' or 'pending', got {s:?}"),
        }),
    }
}

fn parse_timing(v: JsonRef<'_>, path: &str, fuel: &mut Fuel) -> Result<TimingTelemetry, WireError> {
    check_allowed_fields(v, path, &["edit_class", "elapsed_ms", "deadline_ms"], fuel)?;
    let edit_class = EditClass::parse(
        require_str(v, "edit_class", path)?,
        &format!("{path}.edit_class"),
    )?;
    let zero = ExactDecimal::from_const(false, b"", 0);
    let d16 = ExactDecimal::from_const(false, b"16", 1);
    let d250 = ExactDecimal::from_const(false, b"25", 2);

    let (elapsed_dec, elapsed_ms) = require_decimal(v, "elapsed_ms", path, fuel)?;
    if elapsed_dec.cmp_exact(&zero) == Ordering::Less {
        return Err(WireError::InvalidValue {
            path: format!("{path}.elapsed_ms"),
            reason: "elapsed_ms must be >= 0".to_string(),
        });
    }

    let (deadline_dec, deadline_ms) = match v.get("deadline_ms") {
        Some(dl) => {
            let (dec, val) = parse_exact_decimal_token(dl, &format!("{path}.deadline_ms"), fuel)?;
            if dec.cmp_exact(&zero) != Ordering::Greater {
                return Err(WireError::InvalidValue {
                    path: format!("{path}.deadline_ms"),
                    reason: "deadline_ms must be > 0".to_string(),
                });
            }
            (Some(dec), Some(val))
        }
        None => (None, None),
    };

    match edit_class {
        EditClass::LocalEdit | EditClass::Jump => {
            if deadline_dec
                .as_ref()
                .is_none_or(|d| d.cmp_exact(&d16) != Ordering::Equal)
            {
                return Err(WireError::SemanticViolation {
                    path: format!("{path}.deadline_ms"),
                    reason: "local_edit and jump require exact deadline_ms == 16".to_string(),
                });
            }
        }
        EditClass::GlobalStyle | EditClass::ChapterMove => {
            if deadline_dec
                .as_ref()
                .is_none_or(|d| d.cmp_exact(&d250) != Ordering::Equal)
            {
                return Err(WireError::SemanticViolation {
                    path: format!("{path}.deadline_ms"),
                    reason: "global_style and chapter_move require exact deadline_ms == 250"
                        .to_string(),
                });
            }
        }
        EditClass::ColdFull => {}
    }

    Ok(TimingTelemetry {
        edit_class,
        elapsed_ms,
        deadline_ms,
    })
}

fn parse_float_queues(
    v: JsonRef<'_>,
    path: &str,
    fuel: &mut Fuel,
) -> Result<FloatQueueCounts, WireError> {
    check_allowed_fields(v, path, &["top", "bottom", "page", "margin"], fuel)?;
    Ok(FloatQueueCounts {
        top: require_u64(v, "top", path, fuel)?,
        bottom: require_u64(v, "bottom", path, fuel)?,
        page: require_u64(v, "page", path, fuel)?,
        margin: require_u64(v, "margin", path, fuel)?,
    })
}

fn parse_boundary(v: JsonRef<'_>, path: &str, fuel: &mut Fuel) -> Result<BoundaryState, WireError> {
    check_allowed_fields(
        v,
        path,
        &[
            "page",
            "waiting_note_lines",
            "note_tail_state",
            "waiting_floats",
            "verso_slack_sp",
        ],
        fuel,
    )?;
    let page = require_u64(v, "page", path, fuel)?;
    let waiting_note_lines = require_u64(v, "waiting_note_lines", path, fuel)?;
    let tail_str = require_str(v, "note_tail_state", path)?;
    let note_tail_state = match tail_str {
        "none" => NoteTailState::None,
        "split_continued" => NoteTailState::SplitContinued,
        "deferred_overflow" => NoteTailState::DeferredOverflow,
        _ => {
            return Err(WireError::InvalidValue {
                path: format!("{path}.note_tail_state"),
                reason: format!("unknown note_tail_state {tail_str:?}"),
            });
        }
    };
    let waiting_floats = parse_float_queues(
        require_field(v, "waiting_floats", path)?,
        &format!("{path}.waiting_floats"),
        fuel,
    )?;
    let verso_slack_sp = match v.get("verso_slack_sp") {
        Some(vs) => Some(parse_i64_token(
            vs,
            &format!("{path}.verso_slack_sp"),
            fuel,
        )?),
        None => None,
    };
    Ok(BoundaryState {
        page,
        waiting_note_lines,
        note_tail_state,
        waiting_floats,
        verso_slack_sp,
    })
}

fn parse_page_frame(
    v: JsonRef<'_>,
    path: &str,
    fuel: &mut Fuel,
) -> Result<WirePageFrame, WireError> {
    check_allowed_fields(
        v,
        path,
        &[
            "page",
            "width_sp",
            "height_sp",
            "line_count",
            "overflow_boxes",
            "boundary_in",
            "boundary_out",
        ],
        fuel,
    )?;
    Ok(WirePageFrame {
        page: require_u64(v, "page", path, fuel)?,
        width_sp: require_i64(v, "width_sp", path, fuel)?,
        height_sp: require_i64(v, "height_sp", path, fuel)?,
        line_count: require_u64(v, "line_count", path, fuel)?,
        overflow_boxes: require_u64(v, "overflow_boxes", path, fuel)?,
        boundary_in: parse_boundary(
            require_field(v, "boundary_in", path)?,
            &format!("{path}.boundary_in"),
            fuel,
        )?,
        boundary_out: parse_boundary(
            require_field(v, "boundary_out", path)?,
            &format!("{path}.boundary_out"),
            fuel,
        )?,
    })
}

fn parse_canonical_i128_str(s: &str, positive_only: bool, path: &str) -> Result<i128, WireError> {
    if s.is_empty() || s.bytes().any(|b| b <= 0x1F || b == 0x7F) {
        return Err(WireError::InvalidValue {
            path: path.to_string(),
            reason: "invalid integer string".to_string(),
        });
    }
    if positive_only {
        let bytes = s.as_bytes();
        if bytes.len() > 39
            || !(b'1'..=b'9').contains(&bytes[0])
            || !bytes[1..].iter().all(u8::is_ascii_digit)
        {
            return Err(WireError::InvalidValue {
                path: path.to_string(),
                reason: format!("non-canonical PositiveInt128String {s:?}"),
            });
        }
    } else if s != "0" {
        let rest = s.strip_prefix('-').unwrap_or(s);
        let bytes = rest.as_bytes();
        if bytes.is_empty()
            || bytes.len() > 39
            || !(b'1'..=b'9').contains(&bytes[0])
            || !bytes[1..].iter().all(u8::is_ascii_digit)
        {
            return Err(WireError::InvalidValue {
                path: path.to_string(),
                reason: format!("non-canonical CanonicalInt128String {s:?}"),
            });
        }
    }
    s.parse::<i128>().map_err(|_| WireError::InvalidValue {
        path: path.to_string(),
        reason: format!("i128 out of range: {s:?}"),
    })
}

fn parse_rational(v: JsonRef<'_>, path: &str, fuel: &mut Fuel) -> Result<WireRational, WireError> {
    check_allowed_fields(v, path, &["num", "den"], fuel)?;
    let num_s = require_str(v, "num", path)?;
    let den_s = require_str(v, "den", path)?;
    let num = parse_canonical_i128_str(num_s, false, &format!("{path}.num"))?;
    let den = parse_canonical_i128_str(den_s, true, &format!("{path}.den"))?;
    if gcd_u128(num.unsigned_abs(), den as u128) != 1 {
        return Err(WireError::SemanticViolation {
            path: path.to_string(),
            reason: format!("non-canonical unreduced rational {num}/{den}"),
        });
    }
    Ok(WireRational { num, den })
}

fn parse_page_key(v: JsonRef<'_>, path: &str, fuel: &mut Fuel) -> Result<PageKey, WireError> {
    let kind = require_str(v, "kind", path)?;
    match kind {
        "class" => {
            check_allowed_fields(v, path, &["kind", "side", "digits"], fuel)?;
            let side_s = require_str(v, "side", path)?;
            let side = match side_s {
                "recto" => PageSide::Recto,
                "verso" => PageSide::Verso,
                _ => {
                    return Err(WireError::InvalidValue {
                        path: format!("{path}.side"),
                        reason: format!("unknown page side {side_s:?}"),
                    });
                }
            };
            let d = require_u64(v, "digits", path, fuel)?;
            if !(1..=6).contains(&d) {
                return Err(WireError::InvalidValue {
                    path: format!("{path}.digits"),
                    reason: format!("digits must be in 1..=6, got {d}"),
                });
            }
            Ok(PageKey::Class {
                side,
                digits: d as u8,
            })
        }
        "exact" => {
            check_allowed_fields(v, path, &["kind", "page"], fuel)?;
            let page = require_u64(v, "page", path, fuel)?;
            if !(1..u64::MAX).contains(&page) {
                return Err(WireError::InvalidValue {
                    path: format!("{path}.page"),
                    reason: "exact page must be in 1..=u64::MAX - 1".to_string(),
                });
            }
            Ok(PageKey::Exact { page })
        }
        _ => Err(WireError::InvalidValue {
            path: format!("{path}.kind"),
            reason: format!("unknown page_key kind {kind:?}"),
        }),
    }
}

fn parse_book_state(
    v: JsonRef<'_>,
    path: &str,
    fuel: &mut Fuel,
) -> Result<WireBookIncrementalState, WireError> {
    check_allowed_fields(
        v,
        path,
        &["islands", "width_cuts", "cold_parity_digest_sha256"],
        fuel,
    )?;

    let islands_val = require_field(v, "islands", path)?;
    let JsonKind::Array(i_len) = islands_val.kind() else {
        return Err(WireError::InvalidValue {
            path: format!("{path}.islands"),
            reason: "expected array".to_string(),
        });
    };
    let mut islands = BoundedVec::new();
    islands.try_reserve_exact(i_len, fuel)?;
    for idx in 0..i_len {
        let ip = format!("{path}.islands[{idx}]");
        let item = islands_val
            .element(idx)
            .ok_or_else(|| WireError::InvalidValue {
                path: ip.clone(),
                reason: "missing island element".to_string(),
            })?;
        check_allowed_fields(
            item,
            &ip,
            &[
                "island_id",
                "chapter_ref",
                "forced_break_before",
                "page_key",
                "entry_boundary",
                "exit_boundary",
                "state_rows",
            ],
            fuel,
        )?;
        let rows_val = require_field(item, "state_rows", &ip)?;
        let JsonKind::Array(r_len) = rows_val.kind() else {
            return Err(WireError::InvalidValue {
                path: format!("{ip}.state_rows"),
                reason: "expected array".to_string(),
            });
        };
        let mut state_rows = BoundedVec::new();
        state_rows.try_reserve_exact(r_len, fuel)?;
        for r_idx in 0..r_len {
            let rp = format!("{ip}.state_rows[{r_idx}]");
            let r = rows_val
                .element(r_idx)
                .ok_or_else(|| WireError::InvalidValue {
                    path: rp.clone(),
                    reason: "missing state_row".to_string(),
                })?;
            check_allowed_fields(
                r,
                &rp,
                &[
                    "row_id",
                    "cut_id",
                    "window_min_sp",
                    "window_max_sp",
                    "least_outside_sp",
                    "best_cost",
                    "tie_break_offsets",
                ],
                fuel,
            )?;
            let tb_val = require_field(r, "tie_break_offsets", &rp)?;
            let JsonKind::Array(tb_len) = tb_val.kind() else {
                return Err(WireError::InvalidValue {
                    path: format!("{rp}.tie_break_offsets"),
                    reason: "expected array".to_string(),
                });
            };
            let mut tie_break_offsets = BoundedVec::new();
            tie_break_offsets.try_reserve_exact(tb_len, fuel)?;
            for t_idx in 0..tb_len {
                let tv = tb_val
                    .element(t_idx)
                    .ok_or_else(|| WireError::InvalidValue {
                        path: format!("{rp}.tie_break_offsets[{t_idx}]"),
                        reason: "missing tie_break offset".to_string(),
                    })?;
                tie_break_offsets.push(
                    parse_u64_token(tv, &format!("{rp}.tie_break_offsets[{t_idx}]"), fuel)?,
                    fuel,
                )?;
            }
            let cut_id = match optional_str(r, "cut_id", &rp)? {
                Some(s) => Some(reserve_string(s, fuel)?),
                None => None,
            };
            state_rows.push(
                WireStateRow {
                    row_id: reserve_string(require_str(r, "row_id", &rp)?, fuel)?,
                    cut_id,
                    window_min_sp: require_i64(r, "window_min_sp", &rp, fuel)?,
                    window_max_sp: require_i64(r, "window_max_sp", &rp, fuel)?,
                    least_outside_sp: require_i64(r, "least_outside_sp", &rp, fuel)?,
                    best_cost: parse_rational(
                        require_field(r, "best_cost", &rp)?,
                        &format!("{rp}.best_cost"),
                        fuel,
                    )?,
                    tie_break_offsets: tie_break_offsets.into_vec(),
                },
                fuel,
            )?;
        }
        islands.push(
            WireChapterIsland {
                island_id: reserve_string(require_str(item, "island_id", &ip)?, fuel)?,
                chapter_ref: reserve_string(require_str(item, "chapter_ref", &ip)?, fuel)?,
                forced_break_before: require_bool(item, "forced_break_before", &ip)?,
                page_key: parse_page_key(
                    require_field(item, "page_key", &ip)?,
                    &format!("{ip}.page_key"),
                    fuel,
                )?,
                entry_boundary: parse_boundary(
                    require_field(item, "entry_boundary", &ip)?,
                    &format!("{ip}.entry_boundary"),
                    fuel,
                )?,
                exit_boundary: parse_boundary(
                    require_field(item, "exit_boundary", &ip)?,
                    &format!("{ip}.exit_boundary"),
                    fuel,
                )?,
                state_rows: state_rows.into_vec(),
            },
            fuel,
        )?;
    }
    let islands = islands.into_vec();

    let cuts_val = require_field(v, "width_cuts", path)?;
    let JsonKind::Array(c_len) = cuts_val.kind() else {
        return Err(WireError::InvalidValue {
            path: format!("{path}.width_cuts"),
            reason: "expected array".to_string(),
        });
    };
    let mut width_cuts = BoundedVec::new();
    width_cuts.try_reserve_exact(c_len, fuel)?;
    for idx in 0..c_len {
        let cp = format!("{path}.width_cuts[{idx}]");
        let c = cuts_val
            .element(idx)
            .ok_or_else(|| WireError::InvalidValue {
                path: cp.clone(),
                reason: "missing width_cut".to_string(),
            })?;
        check_allowed_fields(
            c,
            &cp,
            &[
                "cut_id",
                "cut_page",
                "digit_count_before",
                "digit_count_after",
                "affected_measure_sp",
                "reversible_on_undo",
            ],
            fuel,
        )?;
        let db = require_u64(c, "digit_count_before", &cp, fuel)?;
        let da = require_u64(c, "digit_count_after", &cp, fuel)?;
        width_cuts.push(
            WireWidthCut {
                cut_id: reserve_string(require_str(c, "cut_id", &cp)?, fuel)?,
                cut_page: require_u64(c, "cut_page", &cp, fuel)?,
                digit_count_before: u8::try_from(db).unwrap_or(255),
                digit_count_after: u8::try_from(da).unwrap_or(255),
                affected_measure_sp: require_i64(c, "affected_measure_sp", &cp, fuel)?,
                reversible_on_undo: require_bool(c, "reversible_on_undo", &cp)?,
            },
            fuel,
        )?;
    }
    let width_cuts = width_cuts.into_vec();

    let cold_parity_digest_sha256 = match optional_str(v, "cold_parity_digest_sha256", path)? {
        Some(s) => Some(parse_sha256(
            s,
            &format!("{path}.cold_parity_digest_sha256"),
        )?),
        None => None,
    };

    Ok(WireBookIncrementalState {
        islands,
        width_cuts,
        cold_parity_digest_sha256,
    })
}

fn parse_word_replay_config(
    v: JsonRef<'_>,
    path: &str,
    fuel: &mut Fuel,
) -> Result<WireWordReplayConfig, WireError> {
    check_allowed_fields(
        v,
        path,
        &[
            "compat_version",
            "compat_flags",
            "anchor_resolution_policy",
            "font_metrics_digest_sha256",
            "anchored_drawing_count",
        ],
        fuel,
    )?;
    let cv_s = require_str(v, "compat_version", path)?;
    let compat_version = match cv_s {
        "word_2007" => WordCompatVersion::Word2007,
        "word_2010" => WordCompatVersion::Word2010,
        "word_2013" => WordCompatVersion::Word2013,
        "word_2016" => WordCompatVersion::Word2016,
        "word_365" => WordCompatVersion::Word365,
        _ => {
            return Err(WireError::InvalidValue {
                path: format!("{path}.compat_version"),
                reason: format!("unknown compat_version {cv_s:?}"),
            });
        }
    };
    let flags_val = require_field(v, "compat_flags", path)?;
    let JsonKind::Array(f_len) = flags_val.kind() else {
        return Err(WireError::InvalidValue {
            path: format!("{path}.compat_flags"),
            reason: "expected array".to_string(),
        });
    };
    let mut compat_flags = BoundedVec::new();
    compat_flags.try_reserve_exact(f_len, fuel)?;
    for i in 0..f_len {
        let fv = flags_val
            .element(i)
            .ok_or_else(|| WireError::InvalidValue {
                path: format!("{path}.compat_flags[{i}]"),
                reason: "missing compat_flag".to_string(),
            })?;
        match fv.kind() {
            JsonKind::String(s) => compat_flags.push(reserve_string(s, fuel)?, fuel)?,
            _ => {
                return Err(WireError::InvalidValue {
                    path: format!("{path}.compat_flags[{i}]"),
                    reason: "expected string".to_string(),
                });
            }
        }
    }
    let compat_flags = compat_flags.into_vec();
    let anchor_resolution_policy =
        reserve_string(require_str(v, "anchor_resolution_policy", path)?, fuel)?;
    let font_metrics_digest_sha256 = parse_sha256(
        require_str(v, "font_metrics_digest_sha256", path)?,
        &format!("{path}.font_metrics_digest_sha256"),
    )?;
    let anchored_drawing_count = match v.get("anchored_drawing_count") {
        Some(c) => Some(parse_u64_token(
            c,
            &format!("{path}.anchored_drawing_count"),
            fuel,
        )?),
        None => None,
    };

    Ok(WireWordReplayConfig {
        compat_version,
        compat_flags,
        anchor_resolution_policy,
        font_metrics_digest_sha256,
        anchored_drawing_count,
    })
}

fn check_exact_decimal_range(
    val: &ExactDecimal,
    min: &ExactDecimal,
    max: &ExactDecimal,
    path: &str,
) -> Result<(), WireError> {
    if val.cmp_exact(min) == Ordering::Less || val.cmp_exact(max) == Ordering::Greater {
        return Err(WireError::InvalidValue {
            path: path.to_string(),
            reason: "exact decimal value out of allowed RFC 13 range".to_string(),
        });
    }
    Ok(())
}

fn parse_fit_contract(
    v: JsonRef<'_>,
    path: &str,
    fuel: &mut Fuel,
) -> Result<WireMultilingualFitContract, WireError> {
    check_allowed_fields(
        v,
        path,
        &[
            "target_page_count",
            "script_direction",
            "mirror_spreads",
            "cjk_kinsoku_mode",
            "micro_typography_bounds",
            "wording_candidates",
            "fit_outcome",
        ],
        fuel,
    )?;
    let target_page_count = require_u64(v, "target_page_count", path, fuel)?;
    let dir_s = require_str(v, "script_direction", path)?;
    let script_direction = match dir_s {
        "ltr" => TextDirection::Ltr,
        "rtl" => TextDirection::Rtl,
        "mixed_bidi" => TextDirection::MixedBidi,
        _ => {
            return Err(WireError::InvalidValue {
                path: format!("{path}.script_direction"),
                reason: format!("unknown script_direction {dir_s:?}"),
            });
        }
    };
    let mirror_spreads = require_bool(v, "mirror_spreads", path)?;
    let kin_s = require_str(v, "cjk_kinsoku_mode", path)?;
    let cjk_kinsoku_mode = match kin_s {
        "none" => KinsokuMode::None,
        "strict" => KinsokuMode::Strict,
        "loose" => KinsokuMode::Loose,
        _ => {
            return Err(WireError::InvalidValue {
                path: format!("{path}.cjk_kinsoku_mode"),
                reason: format!("unknown cjk_kinsoku_mode {kin_s:?}"),
            });
        }
    };

    let mt_v = require_field(v, "micro_typography_bounds", path)?;
    let mt_p = format!("{path}.micro_typography_bounds");
    check_allowed_fields(
        mt_v,
        &mt_p,
        &[
            "hz_scale_min_pct",
            "hz_scale_max_pct",
            "tracking_min_em",
            "tracking_max_em",
            "leading_min_pct",
            "leading_max_pct",
        ],
        fuel,
    )?;
    let hz_lo_lim = ExactDecimal::from_const(false, b"95", 1);
    let hz_hi_lim = ExactDecimal::from_const(false, b"105", 2);
    let tr_lo_lim = ExactDecimal::from_const(true, b"5", -2);
    let tr_hi_lim = ExactDecimal::from_const(false, b"5", -2);
    let ld_lo_lim = ExactDecimal::from_const(false, b"85", 1);
    let ld_hi_lim = ExactDecimal::from_const(false, b"12", 2);

    let (hz_min_d, hz_scale_min_pct) = require_decimal(mt_v, "hz_scale_min_pct", &mt_p, fuel)?;
    let (hz_max_d, hz_scale_max_pct) = require_decimal(mt_v, "hz_scale_max_pct", &mt_p, fuel)?;
    let (tr_min_d, tracking_min_em) = require_decimal(mt_v, "tracking_min_em", &mt_p, fuel)?;
    let (tr_max_d, tracking_max_em) = require_decimal(mt_v, "tracking_max_em", &mt_p, fuel)?;
    let (ld_min_d, leading_min_pct) = require_decimal(mt_v, "leading_min_pct", &mt_p, fuel)?;
    let (ld_max_d, leading_max_pct) = require_decimal(mt_v, "leading_max_pct", &mt_p, fuel)?;

    check_exact_decimal_range(
        &hz_min_d,
        &hz_lo_lim,
        &hz_hi_lim,
        &format!("{mt_p}.hz_scale_min_pct"),
    )?;
    check_exact_decimal_range(
        &hz_max_d,
        &hz_lo_lim,
        &hz_hi_lim,
        &format!("{mt_p}.hz_scale_max_pct"),
    )?;
    check_exact_decimal_range(
        &tr_min_d,
        &tr_lo_lim,
        &tr_hi_lim,
        &format!("{mt_p}.tracking_min_em"),
    )?;
    check_exact_decimal_range(
        &tr_max_d,
        &tr_lo_lim,
        &tr_hi_lim,
        &format!("{mt_p}.tracking_max_em"),
    )?;
    check_exact_decimal_range(
        &ld_min_d,
        &ld_lo_lim,
        &ld_hi_lim,
        &format!("{mt_p}.leading_min_pct"),
    )?;
    check_exact_decimal_range(
        &ld_max_d,
        &ld_lo_lim,
        &ld_hi_lim,
        &format!("{mt_p}.leading_max_pct"),
    )?;
    if hz_min_d.cmp_exact(&hz_max_d) == Ordering::Greater
        || tr_min_d.cmp_exact(&tr_max_d) == Ordering::Greater
        || ld_min_d.cmp_exact(&ld_max_d) == Ordering::Greater
    {
        return Err(WireError::SemanticViolation {
            path: mt_p,
            reason: "exact min bound exceeds max bound".to_string(),
        });
    }

    let micro_typography_bounds = WireMicroTypographyBounds {
        hz_scale_min_pct,
        hz_scale_max_pct,
        tracking_min_em,
        tracking_max_em,
        leading_min_pct,
        leading_max_pct,
    };

    let wc_v = require_field(v, "wording_candidates", path)?;
    let JsonKind::Array(wc_len) = wc_v.kind() else {
        return Err(WireError::InvalidValue {
            path: format!("{path}.wording_candidates"),
            reason: "expected array".to_string(),
        });
    };
    let mut wording_candidates = BoundedVec::new();
    wording_candidates.try_reserve_exact(wc_len, fuel)?;
    for i in 0..wc_len {
        let cp = format!("{path}.wording_candidates[{i}]");
        let item = wc_v.element(i).ok_or_else(|| WireError::InvalidValue {
            path: cp.clone(),
            reason: "missing wording candidate".to_string(),
        })?;
        check_allowed_fields(
            item,
            &cp,
            &[
                "slot_id",
                "candidate_id",
                "chosen",
                "width_delta_sp",
                "source_authority",
                "text_digest_sha256",
            ],
            fuel,
        )?;
        let auth_s = require_str(item, "source_authority", &cp)?;
        if auth_s != "caller_supplied" {
            return Err(WireError::SemanticViolation {
                path: format!("{cp}.source_authority"),
                reason: format!("expected 'caller_supplied', got {auth_s:?}"),
            });
        }
        let text_digest_sha256 = match optional_str(item, "text_digest_sha256", &cp)? {
            Some(s) => Some(parse_sha256(s, &format!("{cp}.text_digest_sha256"))?),
            None => None,
        };
        wording_candidates.push(
            WireWordingCandidate {
                slot_id: reserve_string(require_str(item, "slot_id", &cp)?, fuel)?,
                candidate_id: reserve_string(require_str(item, "candidate_id", &cp)?, fuel)?,
                chosen: require_bool(item, "chosen", &cp)?,
                width_delta_sp: require_i64(item, "width_delta_sp", &cp, fuel)?,
                source_authority: SourceAuthority::CallerSupplied,
                text_digest_sha256,
            },
            fuel,
        )?;
    }
    let wording_candidates = wording_candidates.into_vec();

    let fo_v = require_field(v, "fit_outcome", path)?;
    let fo_p = format!("{path}.fit_outcome");
    let kind = require_str(fo_v, "kind", &fo_p)?;
    let fit_outcome = match kind {
        "feasible" => {
            check_allowed_fields(
                fo_v,
                &fo_p,
                &[
                    "kind",
                    "achieved_pages",
                    "overflow_boxes",
                    "cost_certificate_digest_sha256",
                ],
                fuel,
            )?;
            let cost_certificate_digest_sha256 =
                match optional_str(fo_v, "cost_certificate_digest_sha256", &fo_p)? {
                    Some(s) => Some(parse_sha256(
                        s,
                        &format!("{fo_p}.cost_certificate_digest_sha256"),
                    )?),
                    None => None,
                };
            WireFitOutcome::Feasible {
                achieved_pages: require_u64(fo_v, "achieved_pages", &fo_p, fuel)?,
                overflow_boxes: require_u64(fo_v, "overflow_boxes", &fo_p, fuel)?,
                cost_certificate_digest_sha256,
            }
        }
        "too_full" => {
            check_allowed_fields(
                fo_v,
                &fo_p,
                &[
                    "kind",
                    "minimum_achievable_pages",
                    "required_reduction_sp",
                    "infeasibility_certificate_digest_sha256",
                ],
                fuel,
            )?;
            let dig = parse_sha256(
                require_str(fo_v, "infeasibility_certificate_digest_sha256", &fo_p)?,
                &format!("{fo_p}.infeasibility_certificate_digest_sha256"),
            )?;
            WireFitOutcome::TooFull {
                minimum_achievable_pages: require_u64(
                    fo_v,
                    "minimum_achievable_pages",
                    &fo_p,
                    fuel,
                )?,
                required_reduction_sp: require_i64(fo_v, "required_reduction_sp", &fo_p, fuel)?,
                infeasibility_certificate_digest_sha256: dig,
            }
        }
        _ => {
            return Err(WireError::InvalidValue {
                path: format!("{fo_p}.kind"),
                reason: format!("unknown fit_outcome kind {kind:?}"),
            });
        }
    };

    Ok(WireMultilingualFitContract {
        target_page_count,
        script_direction,
        mirror_spreads,
        cjk_kinsoku_mode,
        micro_typography_bounds,
        wording_candidates,
        fit_outcome,
    })
}

fn parse_pinned_artifact<'a>(
    v: JsonRef<'a>,
    path: &str,
    fuel: &mut Fuel,
) -> Result<(&'a str, &'a str, Digest32), WireError> {
    check_allowed_fields(
        v,
        path,
        &["role", "artifact_id", "digest_sha256", "byte_size"],
        fuel,
    )?;
    let role = require_str(v, "role", path)?;
    validate_item_id(role, &format!("{path}.role"))?;
    let artifact_id = require_str(v, "artifact_id", path)?;
    validate_item_id(artifact_id, &format!("{path}.artifact_id"))?;
    let digest = parse_sha256(
        require_str(v, "digest_sha256", path)?,
        &format!("{path}.digest_sha256"),
    )?;
    let _byte_size = require_u64(v, "byte_size", path, fuel)?;
    Ok((role, artifact_id, digest))
}

fn parse_strictly_ascending_breaks(
    v: JsonRef<'_>,
    path: &str,
    fuel: &mut Fuel,
) -> Result<Vec<u64>, WireError> {
    let JsonKind::Array(len) = v.kind() else {
        return Err(WireError::InvalidValue {
            path: path.to_string(),
            reason: "expected array of positive integers".to_string(),
        });
    };
    if len == 0 {
        return Err(WireError::InvalidValue {
            path: path.to_string(),
            reason: "breaks array must be non-empty".to_string(),
        });
    }
    let mut out = BoundedVec::new();
    out.try_reserve_exact(len, fuel)?;
    let mut prev = 0_u64;
    for i in 0..len {
        let elem = v.element(i).ok_or_else(|| WireError::InvalidValue {
            path: format!("{path}[{i}]"),
            reason: "missing break entry".to_string(),
        })?;
        let val = parse_u64_token(elem, &format!("{path}[{i}]"), fuel)?;
        if val == 0 || val <= prev {
            return Err(WireError::SemanticViolation {
                path: path.to_string(),
                reason: "breaks must be strictly ascending positive integers".to_string(),
            });
        }
        prev = val;
        out.push(val, fuel)?;
    }
    Ok(out.into_vec())
}

fn verify_two_table_join_evidence(ev: JsonRef<'_>, fuel: &mut Fuel) -> Result<(), WireError> {
    let ep = "certificate.evidence";
    check_allowed_fields(
        ev,
        ep,
        &[
            "kind",
            "mode",
            "table_digest_sha256",
            "prefix_cut",
            "suffix_cut",
            "chosen_state_in",
            "chosen_state_out",
            "chosen_prefix_cost",
            "chosen_span_cost",
            "chosen_suffix_cost",
            "chosen_total_cost",
            "chosen_breaks",
            "candidates",
            "least_outside_window",
        ],
        fuel,
    )?;
    let _ = parse_sha256(
        require_str(ev, "table_digest_sha256", ep)?,
        &format!("{ep}.table_digest_sha256"),
    )?;
    let prefix_cut = require_u64(ev, "prefix_cut", ep, fuel)?;
    let suffix_cut = require_u64(ev, "suffix_cut", ep, fuel)?;
    if prefix_cut > suffix_cut {
        return Err(WireError::SemanticViolation {
            path: ep.to_string(),
            reason: "prefix_cut must be <= suffix_cut".to_string(),
        });
    }
    let chosen_in = require_str(ev, "chosen_state_in", ep)?;
    let chosen_out = require_str(ev, "chosen_state_out", ep)?;
    validate_item_id(chosen_in, &format!("{ep}.chosen_state_in"))?;
    validate_item_id(chosen_out, &format!("{ep}.chosen_state_out"))?;

    let cp = parse_rational(
        require_field(ev, "chosen_prefix_cost", ep)?,
        &format!("{ep}.chosen_prefix_cost"),
        fuel,
    )?;
    let cs = parse_rational(
        require_field(ev, "chosen_span_cost", ep)?,
        &format!("{ep}.chosen_span_cost"),
        fuel,
    )?;
    let cx = parse_rational(
        require_field(ev, "chosen_suffix_cost", ep)?,
        &format!("{ep}.chosen_suffix_cost"),
        fuel,
    )?;
    let ct = parse_rational(
        require_field(ev, "chosen_total_cost", ep)?,
        &format!("{ep}.chosen_total_cost"),
        fuel,
    )?;
    if cp.num < 0 || cs.num < 0 || cx.num < 0 || ct.num < 0 {
        return Err(WireError::SemanticViolation {
            path: ep.to_string(),
            reason: "chosen costs must be >= 0".to_string(),
        });
    }
    if !nonneg_rational_sum3_equals(cp, cs, cx, ct) {
        return Err(WireError::SemanticViolation {
            path: format!("{ep}.chosen_total_cost"),
            reason:
                "chosen_prefix_cost + chosen_span_cost + chosen_suffix_cost != chosen_total_cost"
                    .to_string(),
        });
    }
    let chosen_breaks = parse_strictly_ascending_breaks(
        require_field(ev, "chosen_breaks", ep)?,
        &format!("{ep}.chosen_breaks"),
        fuel,
    )?;

    let cands_v = require_field(ev, "candidates", ep)?;
    let JsonKind::Array(c_len) = cands_v.kind() else {
        return Err(WireError::InvalidValue {
            path: format!("{ep}.candidates"),
            reason: "expected array".to_string(),
        });
    };
    if c_len == 0 {
        return Err(WireError::InvalidValue {
            path: format!("{ep}.candidates"),
            reason: "candidates must be non-empty".to_string(),
        });
    }

    let mut found_chosen = false;
    for i in 0..c_len {
        let cap = format!("{ep}.candidates[{i}]");
        let cand = cands_v.element(i).ok_or_else(|| WireError::InvalidValue {
            path: cap.clone(),
            reason: "missing candidate".to_string(),
        })?;
        check_allowed_fields(
            cand,
            &cap,
            &[
                "state_in",
                "state_out",
                "prefix_cost",
                "span_cost",
                "suffix_cost",
                "total_cost",
                "breaks",
            ],
            fuel,
        )?;
        let s_in = require_str(cand, "state_in", &cap)?;
        let s_out = require_str(cand, "state_out", &cap)?;
        validate_item_id(s_in, &format!("{cap}.state_in"))?;
        validate_item_id(s_out, &format!("{cap}.state_out"))?;
        let p = parse_rational(
            require_field(cand, "prefix_cost", &cap)?,
            &format!("{cap}.prefix_cost"),
            fuel,
        )?;
        let s = parse_rational(
            require_field(cand, "span_cost", &cap)?,
            &format!("{cap}.span_cost"),
            fuel,
        )?;
        let x = parse_rational(
            require_field(cand, "suffix_cost", &cap)?,
            &format!("{cap}.suffix_cost"),
            fuel,
        )?;
        let t = parse_rational(
            require_field(cand, "total_cost", &cap)?,
            &format!("{cap}.total_cost"),
            fuel,
        )?;
        if p.num < 0 || s.num < 0 || x.num < 0 || t.num < 0 {
            return Err(WireError::SemanticViolation {
                path: cap,
                reason: "candidate costs must be >= 0".to_string(),
            });
        }
        if !nonneg_rational_sum3_equals(p, s, x, t) {
            return Err(WireError::SemanticViolation {
                path: format!("{cap}.total_cost"),
                reason: "candidate prefix + span + suffix != total_cost".to_string(),
            });
        }
        let c_breaks = parse_strictly_ascending_breaks(
            require_field(cand, "breaks", &cap)?,
            &format!("{cap}.breaks"),
            fuel,
        )?;
        if s_in == chosen_in
            && s_out == chosen_out
            && p == cp
            && s == cs
            && x == cx
            && t == ct
            && c_breaks == chosen_breaks
        {
            found_chosen = true;
        }
        let cmp = rational_cmp(t, ct).then_with(|| c_breaks.cmp(&chosen_breaks));
        if cmp == Ordering::Less {
            return Err(WireError::SemanticViolation {
                path: cap,
                reason: "candidate strictly beats chosen_total_cost / chosen_breaks".to_string(),
            });
        }
    }
    if !found_chosen {
        return Err(WireError::SemanticViolation {
            path: format!("{ep}.candidates"),
            reason: "chosen join tuple must appear in candidates".to_string(),
        });
    }

    if let Some(low_v) = ev.get("least_outside_window") {
        let low = parse_rational(low_v, &format!("{ep}.least_outside_window"), fuel)?;
        if low.num < 0 {
            return Err(WireError::SemanticViolation {
                path: format!("{ep}.least_outside_window"),
                reason: "least_outside_window must be >= 0".to_string(),
            });
        }
        if rational_cmp(ct, low) == Ordering::Greater {
            return Err(WireError::SemanticViolation {
                path: format!("{ep}.least_outside_window"),
                reason: "chosen_total_cost exceeds least_outside_window".to_string(),
            });
        }
    }
    Ok(())
}

fn verify_height_bound_infeasible_evidence(
    ev: JsonRef<'_>,
    required_reduction_sp: i64,
    wording_candidates: &[WireWordingCandidate],
    fuel: &mut Fuel,
) -> Result<(), WireError> {
    let ep = "certificate.evidence";
    check_allowed_fields(
        ev,
        ep,
        &[
            "kind",
            "mode",
            "table_digest_sha256",
            "available_budget",
            "minimum_required_bound",
            "domain_cases",
        ],
        fuel,
    )?;
    let _ = parse_sha256(
        require_str(ev, "table_digest_sha256", ep)?,
        &format!("{ep}.table_digest_sha256"),
    )?;
    let budget = parse_rational(
        require_field(ev, "available_budget", ep)?,
        &format!("{ep}.available_budget"),
        fuel,
    )?;
    let min_req = parse_rational(
        require_field(ev, "minimum_required_bound", ep)?,
        &format!("{ep}.minimum_required_bound"),
        fuel,
    )?;
    if budget.num <= 0 {
        return Err(WireError::SemanticViolation {
            path: format!("{ep}.available_budget"),
            reason: "available_budget must be > 0".to_string(),
        });
    }
    if rational_cmp(min_req, budget) != Ordering::Greater {
        return Err(WireError::SemanticViolation {
            path: format!("{ep}.minimum_required_bound"),
            reason: "minimum_required_bound must exceed available_budget".to_string(),
        });
    }
    if !positive_rational_diff_equals_int(min_req, budget, required_reduction_sp) {
        return Err(WireError::SemanticViolation {
            path: format!("{ep}.minimum_required_bound"),
            reason: "minimum_required_bound - available_budget disagrees with layout required_reduction_sp".to_string(),
        });
    }

    let cases_v = require_field(ev, "domain_cases", ep)?;
    let JsonKind::Array(len) = cases_v.kind() else {
        return Err(WireError::InvalidValue {
            path: format!("{ep}.domain_cases"),
            reason: "expected array".to_string(),
        });
    };
    if len == 0 {
        return Err(WireError::InvalidValue {
            path: format!("{ep}.domain_cases"),
            reason: "domain_cases must be non-empty".to_string(),
        });
    }

    let mut seen_variants: BTreeSet<&str> = BTreeSet::new();
    let mut min_case_height: Option<WireRational> = None;
    for i in 0..len {
        let cp = format!("{ep}.domain_cases[{i}]");
        let item = cases_v.element(i).ok_or_else(|| WireError::InvalidValue {
            path: cp.clone(),
            reason: "missing domain case".to_string(),
        })?;
        check_allowed_fields(item, &cp, &["variant_id", "min_height"], fuel)?;
        let vid = require_str(item, "variant_id", &cp)?;
        validate_item_id(vid, &format!("{cp}.variant_id"))?;
        reserve_map_entry::<&str, ()>(fuel)?;
        if !seen_variants.insert(vid) {
            return Err(WireError::SemanticViolation {
                path: format!("{cp}.variant_id"),
                reason: format!("duplicate variant_id {vid:?}"),
            });
        }
        let h = parse_rational(
            require_field(item, "min_height", &cp)?,
            &format!("{cp}.min_height"),
            fuel,
        )?;
        if rational_cmp(h, budget) != Ordering::Greater {
            return Err(WireError::SemanticViolation {
                path: format!("{cp}.min_height"),
                reason: "domain case min_height fits within available_budget".to_string(),
            });
        }
        if min_case_height.is_none_or(|cur| rational_cmp(h, cur) == Ordering::Less) {
            min_case_height = Some(h);
        }
    }
    if min_case_height != Some(min_req) {
        return Err(WireError::SemanticViolation {
            path: format!("{ep}.minimum_required_bound"),
            reason: "minimum_required_bound must equal minimum domain_cases min_height".to_string(),
        });
    }

    for (idx, cand) in wording_candidates.iter().enumerate() {
        if cand.slot_id.contains(':') {
            return Err(WireError::InvalidValue {
                path: format!("$.fit_contract.wording_candidates[{idx}].slot_id"),
                reason: "colon ':' is forbidden in WordingSlotId".to_string(),
            });
        }
        let composite = format!("{}:{}", cand.slot_id, cand.candidate_id);
        if !seen_variants.contains(composite.as_str()) {
            return Err(WireError::SemanticViolation {
                path: format!("{ep}.domain_cases"),
                reason: format!("missing <slot_id>:<candidate_id> domain case {composite:?}"),
            });
        }
    }
    Ok(())
}

fn push_bytes(buf: &mut BoundedBuf, data: &[u8], fuel: &mut Fuel) -> Result<(), WireError> {
    fuel.step(data.len().max(1))?;
    buf.extend_from_slice(data, fuel)?;
    Ok(())
}

fn push_quoted(buf: &mut BoundedBuf, s: &str, fuel: &mut Fuel) -> Result<(), WireError> {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    fuel.step(s.len().max(1))?;
    buf.push(b'"', fuel)?;
    for b in s.bytes() {
        match b {
            b'"' => buf.extend_from_slice(br#"\""#, fuel)?,
            b'\\' => buf.extend_from_slice(br"\\", fuel)?,
            8 => buf.extend_from_slice(br"\b", fuel)?,
            12 => buf.extend_from_slice(br"\f", fuel)?,
            10 => buf.extend_from_slice(br"\n", fuel)?,
            13 => buf.extend_from_slice(br"\r", fuel)?,
            9 => buf.extend_from_slice(br"\t", fuel)?,
            0..=31 => {
                let esc = [
                    b'\\',
                    b'u',
                    b'0',
                    b'0',
                    HEX[(b >> 4) as usize],
                    HEX[(b & 0x0F) as usize],
                ];
                buf.extend_from_slice(&esc, fuel)?;
            }
            _ => buf.push(b, fuel)?,
        }
    }
    buf.push(b'"', fuel)?;
    Ok(())
}

fn format_finite_f64(val: f64) -> Result<String, WireError> {
    if !val.is_finite() {
        return Err(WireError::InvalidValue {
            path: "$".to_string(),
            reason: "cannot serialize non-finite float".to_string(),
        });
    }
    let normalized = if val == 0.0 { 0.0 } else { val };
    let s = format!("{normalized}");
    if !s.contains(['.', 'e', 'E']) {
        Ok(format!("{s}.0"))
    } else {
        Ok(s)
    }
}

struct JsonObjWriter<'a, 'f> {
    buf: &'a mut BoundedBuf,
    fuel: &'f mut Fuel,
    first: bool,
}

impl<'a, 'f> JsonObjWriter<'a, 'f> {
    fn new(buf: &'a mut BoundedBuf, fuel: &'f mut Fuel) -> Self {
        Self {
            buf,
            fuel,
            first: true,
        }
    }

    fn begin(&mut self) -> Result<(), WireError> {
        push_bytes(self.buf, b"{", self.fuel)
    }

    fn end(&mut self) -> Result<(), WireError> {
        push_bytes(self.buf, b"}", self.fuel)
    }

    fn write_key(&mut self, key: &str) -> Result<(), WireError> {
        if !self.first {
            push_bytes(self.buf, b",", self.fuel)?;
        }
        self.first = false;
        push_quoted(self.buf, key, self.fuel)?;
        push_bytes(self.buf, b":", self.fuel)
    }

    fn field_str(&mut self, key: &str, val: &str) -> Result<(), WireError> {
        self.write_key(key)?;
        push_quoted(self.buf, val, self.fuel)
    }

    fn field_u64(&mut self, key: &str, val: u64) -> Result<(), WireError> {
        self.write_key(key)?;
        push_bytes(self.buf, format!("{val}").as_bytes(), self.fuel)
    }

    fn field_i64(&mut self, key: &str, val: i64) -> Result<(), WireError> {
        self.write_key(key)?;
        push_bytes(self.buf, format!("{val}").as_bytes(), self.fuel)
    }

    fn field_f64(&mut self, key: &str, val: f64) -> Result<(), WireError> {
        self.write_key(key)?;
        let s = format_finite_f64(val)?;
        push_bytes(self.buf, s.as_bytes(), self.fuel)
    }

    fn field_bool(&mut self, key: &str, val: bool) -> Result<(), WireError> {
        self.write_key(key)?;
        push_bytes(self.buf, if val { b"true" } else { b"false" }, self.fuel)
    }

    fn field_custom(
        &mut self,
        key: &str,
        f: impl FnOnce(&mut BoundedBuf, &mut Fuel) -> Result<(), WireError>,
    ) -> Result<(), WireError> {
        self.write_key(key)?;
        f(self.buf, self.fuel)
    }
}

fn write_timing(
    t: &TimingTelemetry,
    buf: &mut BoundedBuf,
    fuel: &mut Fuel,
) -> Result<(), WireError> {
    let mut o = JsonObjWriter::new(buf, fuel);
    o.begin()?;
    if let Some(dl) = t.deadline_ms {
        o.field_f64("deadline_ms", dl)?;
    }
    o.field_str("edit_class", t.edit_class.as_str())?;
    o.field_f64("elapsed_ms", t.elapsed_ms)?;
    o.end()
}

fn write_float_queues(
    fq: FloatQueueCounts,
    buf: &mut BoundedBuf,
    fuel: &mut Fuel,
) -> Result<(), WireError> {
    let mut o = JsonObjWriter::new(buf, fuel);
    o.begin()?;
    o.field_u64("bottom", fq.bottom)?;
    o.field_u64("margin", fq.margin)?;
    o.field_u64("page", fq.page)?;
    o.field_u64("top", fq.top)?;
    o.end()
}

fn write_boundary(
    b: &BoundaryState,
    buf: &mut BoundedBuf,
    fuel: &mut Fuel,
) -> Result<(), WireError> {
    let mut o = JsonObjWriter::new(buf, fuel);
    o.begin()?;
    let tail_s = match b.note_tail_state {
        NoteTailState::None => "none",
        NoteTailState::SplitContinued => "split_continued",
        NoteTailState::DeferredOverflow => "deferred_overflow",
    };
    o.field_str("note_tail_state", tail_s)?;
    o.field_u64("page", b.page)?;
    if let Some(vs) = b.verso_slack_sp {
        o.field_i64("verso_slack_sp", vs)?;
    }
    o.field_custom("waiting_floats", |buf, f| {
        write_float_queues(b.waiting_floats, buf, f)
    })?;
    o.field_u64("waiting_note_lines", b.waiting_note_lines)?;
    o.end()
}

fn write_page_frame(
    pf: &WirePageFrame,
    buf: &mut BoundedBuf,
    fuel: &mut Fuel,
) -> Result<(), WireError> {
    let mut o = JsonObjWriter::new(buf, fuel);
    o.begin()?;
    o.field_custom("boundary_in", |b, f| write_boundary(&pf.boundary_in, b, f))?;
    o.field_custom("boundary_out", |b, f| {
        write_boundary(&pf.boundary_out, b, f)
    })?;
    o.field_i64("height_sp", pf.height_sp)?;
    o.field_u64("line_count", pf.line_count)?;
    o.field_u64("overflow_boxes", pf.overflow_boxes)?;
    o.field_u64("page", pf.page)?;
    o.field_i64("width_sp", pf.width_sp)?;
    o.end()
}

fn write_page_key(pk: PageKey, buf: &mut BoundedBuf, fuel: &mut Fuel) -> Result<(), WireError> {
    let mut o = JsonObjWriter::new(buf, fuel);
    o.begin()?;
    match pk {
        PageKey::Class { side, digits } => {
            o.field_u64("digits", u64::from(digits))?;
            o.field_str("kind", "class")?;
            o.field_str(
                "side",
                match side {
                    PageSide::Recto => "recto",
                    PageSide::Verso => "verso",
                },
            )?;
        }
        PageKey::Exact { page } => {
            o.field_str("kind", "exact")?;
            o.field_u64("page", page)?;
        }
    }
    o.end()
}

fn write_rational(r: WireRational, buf: &mut BoundedBuf, fuel: &mut Fuel) -> Result<(), WireError> {
    let mut o = JsonObjWriter::new(buf, fuel);
    o.begin()?;
    o.field_str("den", &format!("{}", r.den))?;
    o.field_str("num", &format!("{}", r.num))?;
    o.end()
}

fn write_state_row(
    row: &WireStateRow,
    buf: &mut BoundedBuf,
    fuel: &mut Fuel,
) -> Result<(), WireError> {
    let mut o = JsonObjWriter::new(buf, fuel);
    o.begin()?;
    o.field_custom("best_cost", |b, f| write_rational(row.best_cost, b, f))?;
    if let Some(cid) = &row.cut_id {
        o.field_str("cut_id", cid)?;
    }
    o.field_i64("least_outside_sp", row.least_outside_sp)?;
    o.field_str("row_id", &row.row_id)?;
    o.field_custom("tie_break_offsets", |b, f| {
        push_bytes(b, b"[", f)?;
        for (i, &off) in row.tie_break_offsets.iter().enumerate() {
            if i > 0 {
                push_bytes(b, b",", f)?;
            }
            push_bytes(b, format!("{off}").as_bytes(), f)?;
        }
        push_bytes(b, b"]", f)
    })?;
    o.field_i64("window_max_sp", row.window_max_sp)?;
    o.field_i64("window_min_sp", row.window_min_sp)?;
    o.end()
}

fn write_book_state(
    bs: &WireBookIncrementalState,
    buf: &mut BoundedBuf,
    fuel: &mut Fuel,
) -> Result<(), WireError> {
    let mut o = JsonObjWriter::new(buf, fuel);
    o.begin()?;
    if let Some(dig) = bs.cold_parity_digest_sha256 {
        o.field_str("cold_parity_digest_sha256", &format!("{dig}"))?;
    }
    o.field_custom("islands", |b, f| {
        push_bytes(b, b"[", f)?;
        for (i, isl) in bs.islands.iter().enumerate() {
            if i > 0 {
                push_bytes(b, b",", f)?;
            }
            let mut io = JsonObjWriter::new(b, f);
            io.begin()?;
            io.field_str("chapter_ref", &isl.chapter_ref)?;
            io.field_custom("entry_boundary", |b2, f2| {
                write_boundary(&isl.entry_boundary, b2, f2)
            })?;
            io.field_custom("exit_boundary", |b2, f2| {
                write_boundary(&isl.exit_boundary, b2, f2)
            })?;
            io.field_bool("forced_break_before", isl.forced_break_before)?;
            io.field_str("island_id", &isl.island_id)?;
            io.field_custom("page_key", |b2, f2| write_page_key(isl.page_key, b2, f2))?;
            io.field_custom("state_rows", |b2, f2| {
                push_bytes(b2, b"[", f2)?;
                for (ri, r) in isl.state_rows.iter().enumerate() {
                    if ri > 0 {
                        push_bytes(b2, b",", f2)?;
                    }
                    write_state_row(r, b2, f2)?;
                }
                push_bytes(b2, b"]", f2)
            })?;
            io.end()?;
        }
        push_bytes(b, b"]", f)
    })?;
    o.field_custom("width_cuts", |b, f| {
        push_bytes(b, b"[", f)?;
        for (i, wc) in bs.width_cuts.iter().enumerate() {
            if i > 0 {
                push_bytes(b, b",", f)?;
            }
            let mut co = JsonObjWriter::new(b, f);
            co.begin()?;
            co.field_i64("affected_measure_sp", wc.affected_measure_sp)?;
            co.field_str("cut_id", &wc.cut_id)?;
            co.field_u64("cut_page", wc.cut_page)?;
            co.field_u64("digit_count_after", u64::from(wc.digit_count_after))?;
            co.field_u64("digit_count_before", u64::from(wc.digit_count_before))?;
            co.field_bool("reversible_on_undo", wc.reversible_on_undo)?;
            co.end()?;
        }
        push_bytes(b, b"]", f)
    })?;
    o.end()
}

fn write_word_replay_config(
    wc: &WireWordReplayConfig,
    buf: &mut BoundedBuf,
    fuel: &mut Fuel,
) -> Result<(), WireError> {
    let mut o = JsonObjWriter::new(buf, fuel);
    o.begin()?;
    o.field_str("anchor_resolution_policy", &wc.anchor_resolution_policy)?;
    if let Some(cnt) = wc.anchored_drawing_count {
        o.field_u64("anchored_drawing_count", cnt)?;
    }
    o.field_custom("compat_flags", |b, f| {
        push_bytes(b, b"[", f)?;
        for (i, flag) in wc.compat_flags.iter().enumerate() {
            if i > 0 {
                push_bytes(b, b",", f)?;
            }
            push_quoted(b, flag, f)?;
        }
        push_bytes(b, b"]", f)
    })?;
    o.field_str("compat_version", wc.compat_version.as_str())?;
    o.field_str(
        "font_metrics_digest_sha256",
        &format!("{}", wc.font_metrics_digest_sha256),
    )?;
    o.end()
}

fn write_fit_contract(
    fc: &WireMultilingualFitContract,
    buf: &mut BoundedBuf,
    fuel: &mut Fuel,
) -> Result<(), WireError> {
    let mut o = JsonObjWriter::new(buf, fuel);
    o.begin()?;
    o.field_str(
        "cjk_kinsoku_mode",
        match fc.cjk_kinsoku_mode {
            KinsokuMode::None => "none",
            KinsokuMode::Strict => "strict",
            KinsokuMode::Loose => "loose",
        },
    )?;
    o.field_custom("fit_outcome", |b, f| {
        let mut fo = JsonObjWriter::new(b, f);
        fo.begin()?;
        match &fc.fit_outcome {
            WireFitOutcome::Feasible {
                achieved_pages,
                overflow_boxes,
                cost_certificate_digest_sha256,
            } => {
                fo.field_u64("achieved_pages", *achieved_pages)?;
                if let Some(dig) = cost_certificate_digest_sha256 {
                    fo.field_str("cost_certificate_digest_sha256", &format!("{dig}"))?;
                }
                fo.field_str("kind", "feasible")?;
                fo.field_u64("overflow_boxes", *overflow_boxes)?;
            }
            WireFitOutcome::TooFull {
                minimum_achievable_pages,
                required_reduction_sp,
                infeasibility_certificate_digest_sha256,
            } => {
                fo.field_str(
                    "infeasibility_certificate_digest_sha256",
                    &format!("{infeasibility_certificate_digest_sha256}"),
                )?;
                fo.field_str("kind", "too_full")?;
                fo.field_u64("minimum_achievable_pages", *minimum_achievable_pages)?;
                fo.field_i64("required_reduction_sp", *required_reduction_sp)?;
            }
        }
        fo.end()
    })?;
    o.field_custom("micro_typography_bounds", |b, f| {
        let mt = fc.micro_typography_bounds;
        let mut mo = JsonObjWriter::new(b, f);
        mo.begin()?;
        mo.field_f64("hz_scale_max_pct", mt.hz_scale_max_pct)?;
        mo.field_f64("hz_scale_min_pct", mt.hz_scale_min_pct)?;
        mo.field_f64("leading_max_pct", mt.leading_max_pct)?;
        mo.field_f64("leading_min_pct", mt.leading_min_pct)?;
        mo.field_f64("tracking_max_em", mt.tracking_max_em)?;
        mo.field_f64("tracking_min_em", mt.tracking_min_em)?;
        mo.end()
    })?;
    o.field_bool("mirror_spreads", fc.mirror_spreads)?;
    o.field_str(
        "script_direction",
        match fc.script_direction {
            TextDirection::Ltr => "ltr",
            TextDirection::Rtl => "rtl",
            TextDirection::MixedBidi => "mixed_bidi",
        },
    )?;
    o.field_u64("target_page_count", fc.target_page_count)?;
    o.field_custom("wording_candidates", |b, f| {
        push_bytes(b, b"[", f)?;
        for (i, c) in fc.wording_candidates.iter().enumerate() {
            if i > 0 {
                push_bytes(b, b",", f)?;
            }
            let mut co = JsonObjWriter::new(b, f);
            co.begin()?;
            co.field_str("candidate_id", &c.candidate_id)?;
            co.field_bool("chosen", c.chosen)?;
            co.field_str("slot_id", &c.slot_id)?;
            co.field_str("source_authority", c.source_authority.as_str())?;
            if let Some(dig) = c.text_digest_sha256 {
                co.field_str("text_digest_sha256", &format!("{dig}"))?;
            }
            co.field_i64("width_delta_sp", c.width_delta_sp)?;
            co.end()?;
        }
        push_bytes(b, b"]", f)
    })?;
    o.end()
}

/// One candidate path in an RFC 7 `layout_optimum` (`two_table_join`) cost table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptimumCandidate {
    /// Entry state identifier.
    pub state_in: String,
    /// Exit state identifier.
    pub state_out: String,
    /// Non-negative prefix cost.
    pub prefix_cost: WireRational,
    /// Non-negative span cost.
    pub span_cost: WireRational,
    /// Non-negative suffix cost.
    pub suffix_cost: WireRational,
    /// Exact total cost (`prefix_cost + span_cost + suffix_cost`).
    pub total_cost: WireRational,
    /// Strictly ascending positive block break offsets.
    pub breaks: Vec<u64>,
}

/// Inputs required to build a grounded RFC 7 `layout_optimum` (`two_table_join`) certificate.
pub type OptimumCertificateInput<'a> = OptimumCertificateFields<'a, &'a [u8]>;

/// Inputs that transfer their encoded source and frame to the certificate.
pub type OwnedOptimumCertificateInput<'a> = OptimumCertificateFields<'a, Vec<u8>>;

/// Common certificate fields for owned and borrowed input buffers.
#[derive(Debug, Clone)]
pub struct OptimumCertificateFields<'a, Bytes> {
    /// Certificate identifier (`^cert_[0-9a-f]{16,32}$`).
    pub cert_id: &'a str,
    /// Policy identifier (`RuleId`).
    pub policy_id: &'a str,
    /// Policy semantic version string.
    pub policy_version: &'a str,
    /// Revision identifier matching the paired `LayoutDocument`.
    pub revision_id: &'a str,
    /// Generation number matching the paired `LayoutDocument`.
    pub generation: u64,
    /// Actual source bytes pinned by `inputs[0]` and `revision.source_tree_digest_sha256`.
    pub source_bytes: Bytes,
    /// Actual layout frame bytes pinned by `output`.
    pub frame_bytes: Bytes,
    /// Realized page count matching the paired `LayoutDocument`.
    pub page_count: u64,
    /// Prefix cut index (`<= suffix_cut`).
    pub prefix_cut: u64,
    /// Suffix cut index (`>= prefix_cut`).
    pub suffix_cut: u64,
    /// Chosen optimal candidate path.
    pub chosen: OptimumCandidate,
    /// Complete candidate set including `chosen`.
    pub candidates: Vec<OptimumCandidate>,
    /// Optional lower bound on layouts outside the candidate window.
    pub least_outside_window: Option<WireRational>,
}

/// Inputs required to build a grounded RFC 7 `layout_too_full` (`height_bound_infeasible`)
/// certificate.
#[derive(Debug, Clone)]
pub struct TooFullCertificateInput<'a> {
    /// Certificate identifier (`^cert_[0-9a-f]{16,32}$`).
    pub cert_id: &'a str,
    /// Policy identifier (`RuleId`).
    pub policy_id: &'a str,
    /// Policy semantic version string.
    pub policy_version: &'a str,
    /// Revision identifier matching the paired `LayoutDocument`.
    pub revision_id: &'a str,
    /// Generation number matching the paired `LayoutDocument`.
    pub generation: u64,
    /// Actual source bytes pinned by `inputs[0]` and `revision.source_tree_digest_sha256`.
    pub source_bytes: &'a [u8],
    /// Actual layout frame bytes pinned by `output`.
    pub frame_bytes: &'a [u8],
    /// Target page count matching `fit_contract.target_page_count`.
    pub target_page_count: u64,
    /// Available vertical height budget in scaled points (`> 0`).
    pub available_budget_sp: i128,
    /// Strictly positive required vertical reduction in scaled points.
    pub required_reduction_sp: i64,
    /// Exhaustive `(variant_id, min_height_sp)` domain cases (`<slot_id>:<candidate_id>`).
    pub domain_cases: &'a [(String, i128)],
}

/// Canonical RFC 7 certificate paired with every pinned artifact byte slice it commits to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroundedCertificate {
    /// Canonical RFC 7 `weavon.certificate` JSON document bytes (UTF-8 string with trailing LF).
    pub certificate_json: String,
    /// SHA-256 digest of `certificate_json.as_bytes()`.
    pub certificate_digest_sha256: Digest32,
    /// Artifact identifier for `source_document`.
    pub source_artifact_id: String,
    /// Exact pinned `source_document` (and `source_tree`) bytes.
    pub source_bytes: Vec<u8>,
    /// SHA-256 digest of `source_bytes`.
    pub source_digest_sha256: Digest32,
    /// Artifact identifier for `layout_frame`.
    pub frame_artifact_id: String,
    /// Exact pinned `layout_frame` bytes.
    pub frame_bytes: Vec<u8>,
    /// SHA-256 digest of `frame_bytes`.
    pub frame_digest_sha256: Digest32,
    /// Policy identifier pinned in `policy.policy_id`.
    pub policy_id: String,
    /// Exact pinned policy artifact bytes.
    pub policy_bytes: Vec<u8>,
    /// SHA-256 digest of `policy_bytes`.
    pub policy_digest_sha256: Digest32,
    /// Population source identifier pinned in `coverage.population_source`.
    pub population_source: String,
    /// Exact pinned page population JSON array bytes.
    pub population_bytes: Vec<u8>,
    /// SHA-256 digest of `population_bytes`.
    pub population_digest_sha256: Digest32,
    /// Exact canonical compact sorted JSON cost table bytes matching Wave 0 replay.
    pub table_bytes: Vec<u8>,
    /// SHA-256 digest of `table_bytes`.
    pub table_digest_sha256: Digest32,
}

/// Serializes `pages` into canonical compact sorted-key JSON bytes suitable for pinning as
/// `layout_frame` bytes in RFC 13 and RFC 7 certificates.
pub fn canonical_page_frames_bytes(
    pages: &[WirePageFrame],
    fuel: &mut Fuel,
) -> Result<Vec<u8>, WireError> {
    let mut buf = BoundedBuf::new();
    push_bytes(&mut buf, b"[", fuel)?;
    for (i, pf) in pages.iter().enumerate() {
        if i > 0 {
            push_bytes(&mut buf, b",", fuel)?;
        }
        write_page_frame(pf, &mut buf, fuel)?;
    }
    push_bytes(&mut buf, b"]", fuel)?;
    Ok(buf.into_vec())
}

/// Serializes the independent `page_count` population inventory (`["p1","p2",...]`) as
/// canonical compact JSON bytes.
pub fn canonical_page_population_bytes(
    page_count: u64,
    fuel: &mut Fuel,
) -> Result<Vec<u8>, WireError> {
    if !(1..u64::MAX).contains(&page_count) {
        return Err(WireError::InvalidValue {
            path: "population".to_string(),
            reason: "page_count must be in 1..=u64::MAX - 1".to_string(),
        });
    }
    let mut buf = BoundedBuf::new();
    push_bytes(&mut buf, b"[", fuel)?;
    for p in 1..=page_count {
        if p > 1 {
            push_bytes(&mut buf, b",", fuel)?;
        }
        push_quoted(&mut buf, &format!("p{p}"), fuel)?;
    }
    push_bytes(&mut buf, b"]", fuel)?;
    Ok(buf.into_vec())
}

/// Serializes policy identity metadata as canonical compact sorted-key JSON bytes.
pub fn canonical_policy_bytes(
    policy_id: &str,
    policy_version: &str,
    fuel: &mut Fuel,
) -> Result<Vec<u8>, WireError> {
    validate_rule_id(policy_id, "policy.policy_id")?;
    validate_semver(policy_version, "policy.policy_version")?;
    let mut buf = BoundedBuf::new();
    let mut o = JsonObjWriter::new(&mut buf, fuel);
    o.begin()?;
    o.field_str("policy_id", policy_id)?;
    o.field_str("policy_version", policy_version)?;
    o.end()?;
    Ok(buf.into_vec())
}

fn write_u64_array(vals: &[u64], buf: &mut BoundedBuf, fuel: &mut Fuel) -> Result<(), WireError> {
    push_bytes(buf, b"[", fuel)?;
    for (i, &v) in vals.iter().enumerate() {
        if i > 0 {
            push_bytes(buf, b",", fuel)?;
        }
        push_bytes(buf, format!("{v}").as_bytes(), fuel)?;
    }
    push_bytes(buf, b"]", fuel)
}

fn write_optimum_candidate(
    cand: &OptimumCandidate,
    buf: &mut BoundedBuf,
    fuel: &mut Fuel,
) -> Result<(), WireError> {
    let mut o = JsonObjWriter::new(buf, fuel);
    o.begin()?;
    o.field_custom("breaks", |b, f| write_u64_array(&cand.breaks, b, f))?;
    o.field_custom("prefix_cost", |b, f| write_rational(cand.prefix_cost, b, f))?;
    o.field_custom("span_cost", |b, f| write_rational(cand.span_cost, b, f))?;
    o.field_str("state_in", &cand.state_in)?;
    o.field_str("state_out", &cand.state_out)?;
    o.field_custom("suffix_cost", |b, f| write_rational(cand.suffix_cost, b, f))?;
    o.field_custom("total_cost", |b, f| write_rational(cand.total_cost, b, f))?;
    o.end()
}

fn write_toofull_cases(
    cases: &[(String, i128)],
    buf: &mut BoundedBuf,
    fuel: &mut Fuel,
) -> Result<(), WireError> {
    push_bytes(buf, b"[", fuel)?;
    for (i, (vid, min_h)) in cases.iter().enumerate() {
        if i > 0 {
            push_bytes(buf, b",", fuel)?;
        }
        let mut o = JsonObjWriter::new(buf, fuel);
        o.begin()?;
        o.field_custom("min_height", |b, f| {
            write_rational(WireRational::from_int(*min_h), b, f)
        })?;
        o.field_str("variant_id", vid)?;
        o.end()?;
    }
    push_bytes(buf, b"]", fuel)
}

/// Builds a grounded RFC 7 `layout_optimum` (`two_table_join`) certificate with exact
/// `byte_size` commitments, canonical compact sorted-key cost table bytes, and page inventory.
pub fn build_optimum_certificate(
    input: &OptimumCertificateInput<'_>,
    fuel: &mut Fuel,
) -> Result<GroundedCertificate, WireError> {
    let mut source = BoundedBuf::new();
    source.extend_from_slice(input.source_bytes, fuel)?;
    let mut frame = BoundedBuf::new();
    frame.extend_from_slice(input.frame_bytes, fuel)?;
    encode_optimum(input, source.into_vec(), frame.into_vec(), fuel)
}

/// Builds the same grounded certificate while retaining the original source and frame buffers.
pub fn build_owned_optimum_certificate(
    mut input: OwnedOptimumCertificateInput<'_>,
    fuel: &mut Fuel,
) -> Result<GroundedCertificate, WireError> {
    let source = core::mem::take(&mut input.source_bytes);
    let frame = core::mem::take(&mut input.frame_bytes);
    encode_optimum(&input, source, frame, fuel)
}

fn encode_optimum<B>(
    input: &OptimumCertificateFields<'_, B>,
    source_bytes: Vec<u8>,
    frame_bytes: Vec<u8>,
    fuel: &mut Fuel,
) -> Result<GroundedCertificate, WireError> {
    if source_bytes.is_empty() || frame_bytes.is_empty() {
        return Err(WireError::InvalidValue {
            path: "certificate".to_string(),
            reason: "source_bytes and frame_bytes must be non-empty".to_string(),
        });
    }
    let source_digest = Sha256::digest(&source_bytes);
    let frame_digest = Sha256::digest(&frame_bytes);
    let policy_bytes = canonical_policy_bytes(input.policy_id, input.policy_version, fuel)?;
    let policy_digest = Sha256::digest(&policy_bytes);
    let population_source = reserve_string("weavon-flow.pages", fuel)?;
    let population_bytes = canonical_page_population_bytes(input.page_count, fuel)?;
    let population_digest = Sha256::digest(&population_bytes);

    let mut table_buf = BoundedBuf::new();
    let mut candidates = 0..0;
    {
        let mut to = JsonObjWriter::new(&mut table_buf, fuel);
        to.begin()?;
        to.field_custom("candidates", |b, f| {
            candidates.start = b.len();
            push_bytes(b, b"[", f)?;
            for (i, c) in input.candidates.iter().enumerate() {
                if i > 0 {
                    push_bytes(b, b",", f)?;
                }
                write_optimum_candidate(c, b, f)?;
            }
            push_bytes(b, b"]", f)?;
            candidates.end = b.len();
            Ok(())
        })?;
        if let Some(low) = input.least_outside_window {
            to.field_custom("least_outside_window", |b, f| write_rational(low, b, f))?;
        }
        to.field_u64("prefix_cut", input.prefix_cut)?;
        to.field_u64("suffix_cut", input.suffix_cut)?;
        to.end()?;
    }
    let table_bytes = table_buf.into_vec();
    let table_digest = Sha256::digest(&table_bytes);

    let source_artifact_id = reserve_string(&format!("src_{}", input.revision_id), fuel)?;
    let frame_artifact_id = reserve_string(&format!("frame_{}", input.revision_id), fuel)?;
    let policy_id = reserve_string(input.policy_id, fuel)?;

    let mut cert_buf = BoundedBuf::new();
    {
        let mut co = JsonObjWriter::new(&mut cert_buf, fuel);
        co.begin()?;
        co.field_str("certificate_id", input.cert_id)?;
        co.field_str("checker_version", "0.4.0")?;
        co.field_str("claim", "layout_optimum")?;
        co.field_custom("coverage", |b, f| {
            let mut cv = JsonObjWriter::new(b, f);
            cv.begin()?;
            cv.field_str("applicability", "applicable")?;
            cv.field_u64("covered", input.page_count)?;
            cv.field_str("population_digest", &format!("{population_digest}"))?;
            cv.field_str("population_source", &population_source)?;
            cv.field_u64("total", input.page_count)?;
            cv.field_str("unit", "page")?;
            cv.end()
        })?;
        co.field_custom("evidence", |b, f| {
            let mut ev = JsonObjWriter::new(b, f);
            ev.begin()?;
            ev.field_custom("candidates", |b2, f2| {
                push_bytes(b2, &table_bytes[candidates], f2)
            })?;
            ev.field_custom("chosen_breaks", |b2, f2| {
                write_u64_array(&input.chosen.breaks, b2, f2)
            })?;
            ev.field_custom("chosen_prefix_cost", |b2, f2| {
                write_rational(input.chosen.prefix_cost, b2, f2)
            })?;
            ev.field_custom("chosen_span_cost", |b2, f2| {
                write_rational(input.chosen.span_cost, b2, f2)
            })?;
            ev.field_str("chosen_state_in", &input.chosen.state_in)?;
            ev.field_str("chosen_state_out", &input.chosen.state_out)?;
            ev.field_custom("chosen_suffix_cost", |b2, f2| {
                write_rational(input.chosen.suffix_cost, b2, f2)
            })?;
            ev.field_custom("chosen_total_cost", |b2, f2| {
                write_rational(input.chosen.total_cost, b2, f2)
            })?;
            ev.field_str("kind", "cost_table_replay")?;
            if let Some(low) = input.least_outside_window {
                ev.field_custom("least_outside_window", |b2, f2| write_rational(low, b2, f2))?;
            }
            ev.field_str("mode", "two_table_join")?;
            ev.field_u64("prefix_cut", input.prefix_cut)?;
            ev.field_u64("suffix_cut", input.suffix_cut)?;
            ev.field_str("table_digest_sha256", &format!("{table_digest}"))?;
            ev.end()
        })?;
        co.field_custom("inputs", |b, f| {
            push_bytes(b, b"[", f)?;
            let mut io = JsonObjWriter::new(b, f);
            io.begin()?;
            io.field_str("artifact_id", &source_artifact_id)?;
            io.field_u64("byte_size", source_bytes.len() as u64)?;
            io.field_str("digest_sha256", &format!("{source_digest}"))?;
            io.field_str("role", "source_document")?;
            io.end()?;
            push_bytes(b, b"]", f)
        })?;
        co.field_custom("output", |b, f| {
            let mut oo = JsonObjWriter::new(b, f);
            oo.begin()?;
            oo.field_str("artifact_id", &frame_artifact_id)?;
            oo.field_u64("byte_size", frame_bytes.len() as u64)?;
            oo.field_str("digest_sha256", &format!("{frame_digest}"))?;
            oo.field_str("role", "layout_frame")?;
            oo.end()
        })?;
        co.field_custom("policy", |b, f| {
            let mut po = JsonObjWriter::new(b, f);
            po.begin()?;
            po.field_str("policy_digest_sha256", &format!("{policy_digest}"))?;
            po.field_str("policy_id", input.policy_id)?;
            po.field_str("policy_version", input.policy_version)?;
            po.end()
        })?;
        co.field_str("producer", "weavon-flow 0.4.0")?;
        co.field_custom("revision", |b, f| {
            let mut ro = JsonObjWriter::new(b, f);
            ro.begin()?;
            ro.field_u64("generation", input.generation)?;
            ro.field_str("revision_id", input.revision_id)?;
            ro.field_str("source_tree_digest_sha256", &format!("{source_digest}"))?;
            ro.end()
        })?;
        co.field_str("schema", RFC7_SCHEMA)?;
        co.field_str("schema_version", RFC7_SCHEMA_VERSION)?;
        co.end()?;
    }
    push_bytes(&mut cert_buf, b"\n", fuel)?;
    let cert_bytes = cert_buf.into_vec();
    let certificate_digest_sha256 = Sha256::digest(&cert_bytes);
    let certificate_json = String::from_utf8(cert_bytes).map_err(|_| WireError::InvalidValue {
        path: "certificate".to_string(),
        reason: "non-UTF-8 certificate bytes".to_string(),
    })?;

    Ok(GroundedCertificate {
        certificate_json,
        certificate_digest_sha256,
        source_artifact_id,
        source_bytes,
        source_digest_sha256: source_digest,
        frame_artifact_id,
        frame_bytes,
        frame_digest_sha256: frame_digest,
        policy_id,
        policy_bytes,
        policy_digest_sha256: policy_digest,
        population_source,
        population_bytes,
        population_digest_sha256: population_digest,
        table_bytes,
        table_digest_sha256: table_digest,
    })
}

/// Builds a grounded RFC 7 `layout_too_full` (`height_bound_infeasible`) certificate with exact
/// `byte_size` commitments, canonical compact sorted-key height-bound table bytes, and target
/// page inventory.
pub fn build_toofull_certificate(
    input: &TooFullCertificateInput<'_>,
    fuel: &mut Fuel,
) -> Result<GroundedCertificate, WireError> {
    if input.source_bytes.is_empty() || input.frame_bytes.is_empty() {
        return Err(WireError::InvalidValue {
            path: "certificate".to_string(),
            reason: "source_bytes and frame_bytes must be non-empty".to_string(),
        });
    }
    let min_req = input
        .available_budget_sp
        .checked_add(i128::from(input.required_reduction_sp))
        .ok_or_else(|| WireError::InvalidValue {
            path: "evidence.minimum_required_bound".to_string(),
            reason: "minimum_required_bound overflow".to_string(),
        })?;
    let source_digest = Sha256::digest(input.source_bytes);
    let frame_digest = Sha256::digest(input.frame_bytes);
    let policy_bytes = canonical_policy_bytes(input.policy_id, input.policy_version, fuel)?;
    let policy_digest = Sha256::digest(&policy_bytes);
    let population_source = reserve_string("weavon-flow.fit_target_pages", fuel)?;
    let population_bytes = canonical_page_population_bytes(input.target_page_count, fuel)?;
    let population_digest = Sha256::digest(&population_bytes);

    let mut table_buf = BoundedBuf::new();
    {
        let mut to = JsonObjWriter::new(&mut table_buf, fuel);
        to.begin()?;
        to.field_custom("available_budget", |b, f| {
            write_rational(WireRational::from_int(input.available_budget_sp), b, f)
        })?;
        to.field_custom("domain_cases", |b, f| {
            write_toofull_cases(input.domain_cases, b, f)
        })?;
        to.end()?;
    }
    let table_bytes = table_buf.into_vec();
    let table_digest = Sha256::digest(&table_bytes);

    let source_artifact_id = reserve_string(&format!("src_{}", input.revision_id), fuel)?;
    let frame_artifact_id = reserve_string(&format!("frame_{}", input.revision_id), fuel)?;
    let policy_id = reserve_string(input.policy_id, fuel)?;

    let mut cert_buf = BoundedBuf::new();
    {
        let mut co = JsonObjWriter::new(&mut cert_buf, fuel);
        co.begin()?;
        co.field_str("certificate_id", input.cert_id)?;
        co.field_str("checker_version", "0.4.0")?;
        co.field_str("claim", "layout_too_full")?;
        co.field_custom("coverage", |b, f| {
            let mut cv = JsonObjWriter::new(b, f);
            cv.begin()?;
            cv.field_str("applicability", "applicable")?;
            cv.field_u64("covered", input.target_page_count)?;
            cv.field_str("population_digest", &format!("{population_digest}"))?;
            cv.field_str("population_source", &population_source)?;
            cv.field_u64("total", input.target_page_count)?;
            cv.field_str("unit", "page")?;
            cv.end()
        })?;
        co.field_custom("evidence", |b, f| {
            let mut ev = JsonObjWriter::new(b, f);
            ev.begin()?;
            ev.field_custom("available_budget", |b2, f2| {
                write_rational(WireRational::from_int(input.available_budget_sp), b2, f2)
            })?;
            ev.field_custom("domain_cases", |b2, f2| {
                write_toofull_cases(input.domain_cases, b2, f2)
            })?;
            ev.field_str("kind", "cost_table_replay")?;
            ev.field_custom("minimum_required_bound", |b2, f2| {
                write_rational(WireRational::from_int(min_req), b2, f2)
            })?;
            ev.field_str("mode", "height_bound_infeasible")?;
            ev.field_str("table_digest_sha256", &format!("{table_digest}"))?;
            ev.end()
        })?;
        co.field_custom("inputs", |b, f| {
            push_bytes(b, b"[", f)?;
            let mut io = JsonObjWriter::new(b, f);
            io.begin()?;
            io.field_str("artifact_id", &source_artifact_id)?;
            io.field_u64("byte_size", input.source_bytes.len() as u64)?;
            io.field_str("digest_sha256", &format!("{source_digest}"))?;
            io.field_str("role", "source_document")?;
            io.end()?;
            push_bytes(b, b"]", f)
        })?;
        co.field_custom("output", |b, f| {
            let mut oo = JsonObjWriter::new(b, f);
            oo.begin()?;
            oo.field_str("artifact_id", &frame_artifact_id)?;
            oo.field_u64("byte_size", input.frame_bytes.len() as u64)?;
            oo.field_str("digest_sha256", &format!("{frame_digest}"))?;
            oo.field_str("role", "layout_frame")?;
            oo.end()
        })?;
        co.field_custom("policy", |b, f| {
            let mut po = JsonObjWriter::new(b, f);
            po.begin()?;
            po.field_str("policy_digest_sha256", &format!("{policy_digest}"))?;
            po.field_str("policy_id", input.policy_id)?;
            po.field_str("policy_version", input.policy_version)?;
            po.end()
        })?;
        co.field_str("producer", "weavon-flow 0.4.0")?;
        co.field_custom("revision", |b, f| {
            let mut ro = JsonObjWriter::new(b, f);
            ro.begin()?;
            ro.field_u64("generation", input.generation)?;
            ro.field_str("revision_id", input.revision_id)?;
            ro.field_str("source_tree_digest_sha256", &format!("{source_digest}"))?;
            ro.end()
        })?;
        co.field_str("schema", RFC7_SCHEMA)?;
        co.field_str("schema_version", RFC7_SCHEMA_VERSION)?;
        co.end()?;
    }
    push_bytes(&mut cert_buf, b"\n", fuel)?;
    let cert_bytes = cert_buf.into_vec();
    let certificate_digest_sha256 = Sha256::digest(&cert_bytes);
    let certificate_json = String::from_utf8(cert_bytes).map_err(|_| WireError::InvalidValue {
        path: "certificate".to_string(),
        reason: "non-UTF-8 certificate bytes".to_string(),
    })?;

    let mut src_copy = BoundedBuf::new();
    src_copy.extend_from_slice(input.source_bytes, fuel)?;
    let mut frm_copy = BoundedBuf::new();
    frm_copy.extend_from_slice(input.frame_bytes, fuel)?;

    Ok(GroundedCertificate {
        certificate_json,
        certificate_digest_sha256,
        source_artifact_id,
        source_bytes: src_copy.into_vec(),
        source_digest_sha256: source_digest,
        frame_artifact_id,
        frame_bytes: frm_copy.into_vec(),
        frame_digest_sha256: frame_digest,
        policy_id,
        policy_bytes,
        policy_digest_sha256: policy_digest,
        population_source,
        population_bytes,
        population_digest_sha256: population_digest,
        table_bytes,
        table_digest_sha256: table_digest,
    })
}
