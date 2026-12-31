//! GC11 Exact Incremental Global Typesetter Core.
//!
//! Implements the locked two-level exact incremental pagination architecture:
//! - Complete `BoundaryState` (`page`, `waiting_note_lines`, `note_tail_state`, `waiting_floats`,
//!   `verso_slack_sp`) preserved across every page and chapter transition.
//! - Width-aware `PageKey::{Class { side, digits }, Exact { page }}` (never parity-only, never
//!   reusing a near-border transfer across a digit boundary).
//! - Reversible `WidthCut` tables across power-of-ten digit borders (`10^1..=10^19`).
//! - Windowed `StateRow` with sound `least_outside_cost` lower-bound fallback (`E27`).
//! - Strict binary `Freshness::{Exact, Pending}` with resumable step-bounded work cursors and
//!   transactional rollback on failed edits.

mod width;
use alloc::boxed::Box;
use alloc::collections::btree_map::Entry as BTreeEntry;
use alloc::collections::{BTreeMap, BTreeSet, BinaryHeap};
use alloc::format;
use alloc::string::{String, ToString};
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;
use core::cell::Cell;
use core::cmp::Reverse;
use weavon_base::fuel::{BoundedVec, Fuel};

use crate::error::{FlowError, reserve_map_entry, reserve_string};
use crate::measure::{Sp, digits_base10, pow10_u64};
use crate::moves::{BoundaryState, FloatQueueCounts, NoteTailState, PageSide};
use crate::optimize::{
    COST_INF, EnumeratedPageStep, FlowBlock, PageDpState, PageModelConfig, PageStep,
    PaginationSolution, TransitionQuery, enumerate_page_transitions_into,
    enumerate_page_transitions_with_query, validate_blocks_targets,
};

/// Strict binary frame freshness (RFC 13 & GC11 lock; `VisibleExact` is structurally absent).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Freshness {
    /// Exact global optimum committed atomically across the full document.
    Exact,
    /// Recomputation paused under a caller step budget; not yet globally exact.
    Pending,
}

impl Freshness {
    /// Canonical RFC 13 wire string.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Exact => "exact",
            Self::Pending => "pending",
        }
    }
}

/// Width-aware chapter cache key. Parity-only caching is structurally unrepresentable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PageKey {
    /// Valid ONLY when an island's entire reachable span stays within a single base-10 digit
    /// width `digits` (`1..=6`) and holds no border-sensitive targets.
    Class {
        /// Recto (odd) or verso (even) entry side.
        side: PageSide,
        /// Base-10 digit count (`1..=6`).
        digits: u8,
    },
    /// Required whenever an island crosses a power-of-ten digit border, sits on a `>= 7`-digit
    /// page, or holds targets.
    Exact {
        /// Exact 1-based entry page number (`1 <= page <= u64::MAX - 1`).
        page: u64,
    },
}

impl PageKey {
    /// Constructs a validated `PageKey::Class` enforcing `digits in 1..=6`.
    pub fn class(side: PageSide, digits: u8) -> Result<Self, FlowError> {
        if !(1..=6).contains(&digits) {
            return Err(FlowError::InvalidInput(
                "PageKey::Class digits must be in 1..=6".to_string(),
            ));
        }
        Ok(Self::Class { side, digits })
    }

    /// Constructs a validated `PageKey::Exact` enforcing `1 <= page <= u64::MAX - 1`.
    pub fn exact(page: u64) -> Result<Self, FlowError> {
        if page == 0 {
            return Err(FlowError::InvalidInput(
                "PageKey::Exact page must be >= 1".to_string(),
            ));
        }
        if page == u64::MAX {
            return Err(FlowError::ArithmeticOverflow);
        }
        Ok(Self::Exact { page })
    }
}

/// Power-of-ten digit-border cut descriptor (`9 -> 10`, `99 -> 100`, ..., up to `10^19`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct WidthCutRecord {
    /// Stable cut identifier matching RFC 13 (`^wcut_[A-Za-z0-9_.:/-]{1,60}$`).
    pub cut_id: String,
    /// Power-of-ten border page (`10^digit_count_before`).
    pub cut_page: u64,
    /// Digit count immediately before `cut_page` (`1..=19`).
    pub digit_count_before: u8,
    /// Digit count starting at `cut_page` (`digit_count_before + 1`).
    pub digit_count_after: u8,
    /// Affected horizontal measure in scaled points (`>= 1`).
    pub affected_measure_sp: Sp,
    /// Always `true`: cuts revert cleanly on undo.
    pub reversible_on_undo: bool,
}

impl WidthCutRecord {
    /// Builds all required power-of-ten `WidthCutRecord`s up to `page_count` (`10^1..=10^19`).
    pub fn for_page_count(
        page_count: u64,
        affected_measure_sp: Sp,
    ) -> Result<Vec<Self>, FlowError> {
        if affected_measure_sp.0 <= 0 {
            return Err(FlowError::InvalidInput(
                "affected_measure_sp must be positive".to_string(),
            ));
        }
        let mut out = Vec::new();
        for d_before in 1_u8..=19_u8 {
            let Some(border) = pow10_u64(d_before) else {
                break;
            };
            if border > page_count {
                break;
            }
            out.push(Self {
                cut_id: format!("wcut_p{border}"),
                cut_page: border,
                digit_count_before: d_before,
                digit_count_after: d_before + 1,
                affected_measure_sp,
                reversible_on_undo: true,
            });
        }
        Ok(out)
    }

    fn for_page_count_metered(
        page_count: u64,
        affected_measure_sp: Sp,
        fuel: &mut Fuel,
    ) -> Result<Vec<Self>, FlowError> {
        if affected_measure_sp.0 <= 0 {
            return Err(FlowError::InvalidInput(
                "affected_measure_sp must be positive".to_string(),
            ));
        }
        let mut out = BoundedVec::new();
        for d_before in 1_u8..=19_u8 {
            let Some(border) = pow10_u64(d_before) else {
                break;
            };
            if border > page_count {
                break;
            }
            let cut_id_len = 6_usize.saturating_add(usize::from(d_before) + 1);
            fuel.reserve(cut_id_len)?;
            let mut cut_id = String::new();
            cut_id
                .try_reserve_exact(cut_id_len)
                .map_err(|_| weavon_base::fuel::BudgetError::BytesExhausted)?;
            use core::fmt::Write as _;
            let _ = write!(&mut cut_id, "wcut_p{border}");
            out.push(
                Self {
                    cut_id,
                    cut_page: border,
                    digit_count_before: d_before,
                    digit_count_after: d_before + 1,
                    affected_measure_sp,
                    reversible_on_undo: true,
                },
                fuel,
            )?;
        }
        Ok(out.into_vec())
    }
}

/// Windowed state-row telemetry capturing observed page slack bounds (`Sp`) and the exact
/// excluded-state DP cost lower bound (`least_outside_cost`).
///
/// When no states remain excluded outside the evaluated window (exhausted window),
/// `least_outside_cost` is `None` and `least_outside_sp` is `i64::MAX`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowedStateRow {
    /// Unique RFC 13 row identifier (`^srow_[A-Za-z0-9_.:/-]{1,60}$`).
    pub row_id: String,
    /// Optional referenced `WidthCutRecord::cut_id` when this island crosses a digit border.
    pub cut_id: Option<String>,
    /// Minimum page slack observed inside the evaluated window (in `Sp`, `>= 0`).
    pub window_min_sp: i64,
    /// Maximum page slack observed inside the evaluated window (in `Sp`, `>= window_min_sp`).
    pub window_max_sp: i64,
    /// Lower-bound slack outside the window in `Sp` (`i64::MAX` when the window is exhausted,
    /// or `>= window_max_sp` when `Exact` with pruned outside states).
    pub least_outside_sp: i64,
    /// Exact DP cost lower bound across excluded states outside the window (`None` when the
    /// window is exhausted and zero excluded states remain).
    pub least_outside_cost: Option<u128>,
    /// Exact integer best cost for this row (in DP cost units).
    pub best_cost: u128,
    /// Strictly ascending 1-based tie-break block offsets.
    pub tie_break_offsets: Vec<u64>,
    /// Whether `least_outside_cost` triggered full-row fallback evaluation on this chapter (`E27`).
    pub fallback_triggered: bool,
}

/// One chapter island bounded by a forced note-and-float-flushing break.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChapterInput {
    /// Stable RFC 13 island identifier (`^isl_[A-Za-z0-9_.:/-]{1,60}$`).
    pub island_id: String,
    /// Human-readable chapter reference (single-line, non-blank).
    pub chapter_ref: String,
    /// Ordered vertical blocks belonging to this chapter.
    pub blocks: Vec<FlowBlock>,
}

/// Per-island exact summary emitted after an incremental commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChapterIslandSnapshot {
    /// Stable island identifier.
    pub island_id: String,
    /// Chapter reference label.
    pub chapter_ref: String,
    /// Whether a forced break precedes this island (`true` for all islands after index `0`).
    pub forced_break_before: bool,
    /// Width-aware `PageKey` (`Class { side, digits }` or `Exact { page }`).
    pub page_key: PageKey,
    /// Actual entry boundary state derived from the first page step of this island.
    pub entry_boundary: BoundaryState,
    /// Actual exit boundary state derived from the last page step of this island.
    pub exit_boundary: BoundaryState,
    /// Windowed state row telemetry for this island.
    pub state_row: WindowedStateRow,
}

/// Edit operation class for telemetry and undo history.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IncrementalEditClass {
    /// Keystroke or paragraph edit inside a chapter.
    LocalEdit,
    /// Viewport cursor jump to another chapter.
    Jump,
    /// Global style, font, margin, or page-size change.
    GlobalStyle,
    /// Moving or reordering a chapter island.
    ChapterMove,
    /// Initial cold layout or undo restoration.
    ColdOrUndo,
}

/// Result of an incremental operation on `IncrementalBook`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncrementalCommitReport {
    /// Strict binary freshness (`Exact` once complete, `Pending` only if step-budget paused).
    pub freshness: Freshness,
    /// Monotonic committed generation number.
    pub generation: u64,
    /// Edit class executed.
    pub edit_class: IncrementalEditClass,
    /// Optimal global total cost (valid when `freshness == Exact`).
    pub total_cost: u128,
    /// Total pages in the committed global layout.
    pub page_count: u64,
    /// Number of chapters served from cache on this operation.
    pub chapter_cache_hits: usize,
    /// Number of chapters recomputed on this operation.
    pub chapter_recomputes: usize,
    /// Number of times windowed `least_outside_cost` triggered exact full-row fallback (`E27`).
    pub window_fallbacks: usize,
    /// Number of DP steps executed in this call (strictly `<= step_budget` when budgeted).
    pub steps_executed: usize,
}

type LocalTargetSig = Vec<(u32, u8)>;
type OuterKey = (u64, Option<i64>);
type ExitKey = (u64, Option<i64>);
type ClassCacheKey = (PageSide, u8, Option<i64>, bool, LocalTargetSig);
type ExactCacheKey = (u64, Option<i64>, bool, LocalTargetSig);
type BackMemoVal = Option<(u128, u32, PageDpState)>;
type BackMemoMap = BTreeMap<(usize, PageDpState), BackMemoVal>;

#[derive(Clone, Debug)]
struct ExitEntry {
    cost: u128,
    break_ends: Vec<usize>,
    pages: Vec<PageStep>,
    exit_state: PageDpState,
    min_slack_sp: i64,
    max_slack_sp: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ExitCap {
    Impossible,
    Bounded(u128),
    Unbounded,
}

impl ExitCap {
    fn from_global_cap(ub: Option<u128>, prefix_cost: u128, next_lb: Option<u128>) -> Self {
        let Some(nlb) = next_lb else {
            return Self::Impossible;
        };
        let Some(u) = ub else {
            return Self::Unbounded;
        };
        match prefix_cost.checked_add(nlb) {
            Some(used) if used <= u => Self::Bounded(u - used),
            _ => Self::Impossible,
        }
    }

    fn from_opt(cap: Option<u128>) -> Self {
        match cap {
            None => Self::Unbounded,
            Some(v) => Self::Bounded(v),
        }
    }

    fn pair_from_global(
        ub: Option<u128>,
        prefix_cost: u128,
        next_book_lb: &[Option<u128>; 2],
    ) -> [Self; 2] {
        [
            Self::from_global_cap(ub, prefix_cost, next_book_lb[0]),
            Self::from_global_cap(ub, prefix_cost, next_book_lb[1]),
        ]
    }

    fn satisfies(self, query: Self) -> bool {
        match (self, query) {
            (_, Self::Impossible) => true,
            (Self::Unbounded, _) => true,
            (Self::Bounded(p), Self::Bounded(q)) => p >= q,
            _ => false,
        }
    }

    fn allows(self, cost: u128) -> bool {
        match self {
            Self::Impossible => false,
            Self::Bounded(c) => cost <= c,
            Self::Unbounded => true,
        }
    }

    fn tighter(self, cap: u128) -> Self {
        match self {
            Self::Impossible => Self::Impossible,
            Self::Unbounded => Self::Bounded(cap),
            Self::Bounded(c) => Self::Bounded(c.min(cap)),
        }
    }
}

#[derive(Clone, Debug)]
struct ChapterTransfer {
    base_entry_page: u64,
    exits: BTreeMap<ExitKey, ExitEntry>,
    proved_caps: [ExitCap; 2],
}

impl ChapterTransfer {
    fn satisfies_caps(&self, query: [ExitCap; 2]) -> bool {
        self.proved_caps[0].satisfies(query[0]) && self.proved_caps[1].satisfies(query[1])
    }

    fn merge_from(&mut self, other: Self) {
        if other.satisfies_caps(self.proved_caps) {
            *self = other;
            return;
        }
        if self.satisfies_caps(other.proved_caps) {
            return;
        }
        let delta = i128::from(self.base_entry_page) - i128::from(other.base_entry_page);
        let upgrade = [
            !self.proved_caps[0].satisfies(other.proved_caps[0]),
            !self.proved_caps[1].satisfies(other.proved_caps[1]),
        ];
        for (ex, &should_upgrade) in upgrade.iter().enumerate() {
            if should_upgrade {
                self.proved_caps[ex] = other.proved_caps[ex];
            }
        }
        let base_self = self.base_entry_page;
        self.exits.retain(|&(span, _), _| {
            let ex = side_index(PageSide::from_page(base_self.saturating_add(span)));
            !upgrade[ex]
        });
        for ((span, exit_verso), mut entry) in other.exits {
            let ex = side_index(PageSide::from_page(
                other.base_entry_page.saturating_add(span),
            ));
            if !upgrade[ex] {
                continue;
            }
            if delta != 0 {
                for p in &mut entry.pages {
                    p.page = (i128::from(p.page) + delta) as u64;
                    p.boundary_in.page = (i128::from(p.boundary_in.page) + delta) as u64;
                    p.boundary_out.page = (i128::from(p.boundary_out.page) + delta) as u64;
                }
                entry.exit_state.boundary.page =
                    (i128::from(entry.exit_state.boundary.page) + delta) as u64;
            }
            self.exits.insert((span, exit_verso), entry);
        }
    }
}

#[derive(Clone, Debug)]
struct EdgeNode {
    prev_node: u32,
    step: PageStep,
}

const fn side_index(side: PageSide) -> usize {
    match side {
        PageSide::Recto => 0,
        PageSide::Verso => 1,
    }
}

const fn class_digit_key(digit_sensitive: bool, entry_page: u64) -> u8 {
    if digit_sensitive {
        digits_base10(entry_page)
    } else {
        0
    }
}

const fn require_flush_for_chapter(c: usize, c_len: usize, config: &PageModelConfig) -> bool {
    c + 1 < c_len || config.require_final_flush
}

fn opt_add(a: Option<u128>, b: Option<u128>) -> Result<Option<u128>, FlowError> {
    match (a, b) {
        (Some(x), Some(y)) => x
            .checked_add(y)
            .map(Some)
            .ok_or(FlowError::ArithmeticOverflow),
        _ => Ok(None),
    }
}

fn opt_min(a: Option<u128>, b: Option<u128>) -> Option<u128> {
    match (a, b) {
        (Some(x), Some(y)) => Some(x.min(y)),
        (Some(x), None) => Some(x),
        (None, Some(y)) => Some(y),
        (None, None) => None,
    }
}

fn exceeds_cap(cost: u128, cap: Option<u128>) -> bool {
    match cap {
        Some(limit) => cost > limit,
        None => false,
    }
}

fn opt_exceeds_cap(cost: Option<u128>, cap: Option<u128>) -> bool {
    match cost {
        None => true,
        Some(v) => exceeds_cap(v, cap),
    }
}

const HEUR_N_CAP: usize = 128;
const HEUR_TB_CAP: usize = 8;
const HEUR_INF: u128 = u128::MAX;
const HEUR_INF_U32: u32 = u32::MAX / 4;

type SideBoundKey = (bool, bool, LocalTargetSig);

#[derive(Clone, Debug)]
enum HeurTable {
    U32 { dp0: Vec<u32>, dp1: Vec<u32> },
    U128(Vec<[u128; 2]>),
}

#[derive(Clone, Debug)]
struct ChapterHeuristic {
    n_blocks: usize,
    suffix_body_lines: Vec<u64>,
    suffix_note_lines: Vec<u64>,
    suffix_tb_floats: Vec<u64>,
    suffix_page_floats: Vec<u64>,
    /// Minimum cost of an unavoidable float-only page. Charge it at the anchor
    /// and subtract it from flush edges that could discharge that float.
    /// A page with a top or bottom float cannot be a float-only page.
    page_float_credit: u128,
    suffix_margin_floats: Vec<u64>,
    suffix_greedy_pages: Vec<u64>,
    target_max_pages: Vec<(usize, u64)>,
    max_cap: u64,
    require_flush: bool,
    row_offsets: Vec<usize>,
    row_n_len: Vec<u8>,
    row_t_len: Vec<u8>,
    dp_lb: HeurTable,
    row_min_tail: Vec<[u128; 2]>,
}

fn side_slack_cost(
    config: &PageModelConfig,
    side: PageSide,
    slack_lines: u32,
) -> Result<u128, FlowError> {
    let s = u128::from(slack_lines);
    let s_sq = s.checked_mul(s).ok_or(FlowError::ArithmeticOverflow)?;
    let quad = s_sq
        .checked_mul(u128::from(config.slack_quadratic_weight))
        .ok_or(FlowError::ArithmeticOverflow)?;
    let lin_w = match side {
        PageSide::Recto => config.recto_slack_linear_weight,
        PageSide::Verso => config.verso_slack_linear_weight,
    };
    let lin = s
        .checked_mul(u128::from(lin_w))
        .ok_or(FlowError::ArithmeticOverflow)?;
    quad.checked_add(lin).ok_or(FlowError::ArithmeticOverflow)
}

fn distinct_caps_by_side(config: &PageModelConfig) -> [Vec<u32>; 2] {
    let mut recto = Vec::new();
    let mut verso = Vec::new();
    for d in 1_u8..=6_u8 {
        let extra = config.page_number_extra_slots_by_digits[(d - 1) as usize];
        let rc = config.recto_capacity_lines.saturating_sub(extra);
        let vc = config.verso_capacity_lines.saturating_sub(extra);
        if !recto.contains(&rc) {
            recto.push(rc);
        }
        if !verso.contains(&vc) {
            verso.push(vc);
        }
    }
    [recto, verso]
}

struct ChapterZeroBoundArgs<'a> {
    blocks: &'a [FlowBlock],
    config: &'a PageModelConfig,
    target_digits: &'a BTreeMap<u32, u8>,
    require_flush: bool,
    heuristic: &'a ChapterHeuristic,
    base_bound: ChapterSideBound,
}

struct ChapterStepCtx<'a> {
    blocks: &'a [FlowBlock],
    config: &'a PageModelConfig,
    target_digits: &'a BTreeMap<u32, u8>,
    require_flush: bool,
    heuristic: &'a ChapterHeuristic,
}

#[derive(Clone, Debug)]
struct Ch0RefineCursor {
    out: ChapterSideBound,
    base_entry_exits0: [Option<u128>; 2],
    combined_tr: Option<ChapterTransfer>,
    consistent_h: bool,
    feasible: bool,
    exit_idx: usize,
    exit_steps: usize,
    active_dp: Option<ChapterDpCursor>,
}

impl Ch0RefineCursor {
    fn new(
        blocks: &[FlowBlock],
        config: &PageModelConfig,
        target_digits: &BTreeMap<u32, u8>,
        heuristic: &ChapterHeuristic,
        base_bound: ChapterSideBound,
    ) -> Self {
        let feasible = chapter_targets_feasible_from_entry(blocks, 1, config, target_digits);
        let consistent_h = matches!(heuristic.dp_lb, HeurTable::U32 { .. })
            && config.verso_slack_balance_weight == 0
            && !config.is_digit_sensitive();
        let base_entry_exits0 = base_bound.entry_exits[0];
        let mut out = base_bound;
        let exit_idx = if !feasible {
            out.entry_exits[0] = [None, None];
            2
        } else {
            0
        };
        Self {
            out,
            base_entry_exits0,
            combined_tr: None,
            consistent_h,
            feasible,
            exit_idx,
            exit_steps: 0,
            active_dp: None,
        }
    }

    fn step_once(
        &mut self,
        ctx: &ChapterStepCtx<'_>,
        scratch: &mut BoundedVec<EnumeratedPageStep>,
        fuel: &mut Fuel,
    ) -> Result<bool, FlowError> {
        let blocks = ctx.blocks;
        let config = ctx.config;
        let target_digits = ctx.target_digits;
        let require_flush = ctx.require_flush;
        let heuristic = ctx.heuristic;
        if !self.feasible {
            return Ok(true);
        }
        while self.exit_idx < 2 {
            let ex = self.exit_idx;
            if self.active_dp.is_none() {
                if self.base_entry_exits0[ex].is_none() {
                    self.exit_idx += 1;
                    continue;
                }
                let exit_caps = if ex == 0 {
                    [ExitCap::Unbounded, ExitCap::Impossible]
                } else {
                    [ExitCap::Impossible, ExitCap::Unbounded]
                };
                self.active_dp = Some(ChapterDpCursor::new(
                    ChapterDpSpec {
                        blocks,
                        entry_page: 1,
                        entry_verso_slack: None,
                        require_flush,
                        has_targets: true,
                        config,
                        target_digits,
                        heuristic,
                        exit_caps,
                        desired_slack: Some(0),
                    },
                    scratch,
                    fuel,
                )?);
                self.exit_steps = 0;
            }
            let done = match self.active_dp.as_mut() {
                Some(dp) => {
                    self.exit_steps += 1;
                    dp.step_once(blocks, config, target_digits, heuristic, scratch, fuel)?
                }
                None => true,
            };
            let probe_budget = if config.is_digit_sensitive() { 48 } else { 512 };
            if done || self.exit_steps >= probe_budget {
                if let Some(cursor) = self.active_dp.take() {
                    if done {
                        self.out.entry_exits[0][ex] = cursor.best_goal_cost;
                        let tr = cursor.finish(config)?;
                        match &mut self.combined_tr {
                            Some(old) => old.merge_from(tr),
                            None => self.combined_tr = Some(tr),
                        }
                    } else if let Some(bg) = cursor.best_goal_cost {
                        self.out.entry_exits[0][ex] = Some(bg);
                    } else if self.consistent_h
                        && let Some(Reverse((top_f, ..))) = cursor.heap.peek().copied()
                    {
                        let cur_lb = self.out.entry_exits[0][ex].map_or(top_f, |v| v.max(top_f));
                        self.out.entry_exits[0][ex] = Some(cur_lb);
                    }
                }
                self.exit_idx += 1;
                self.exit_steps = 0;
                while self.exit_idx < 2 && self.base_entry_exits0[self.exit_idx].is_none() {
                    self.exit_idx += 1;
                }
                return Ok(self.exit_idx >= 2);
            }
            return Ok(false);
        }
        Ok(true)
    }

    fn finish(self) -> (ChapterSideBound, Option<ChapterTransfer>) {
        (self.out, self.combined_tr)
    }
}

fn refine_chapter_zero_target_bound(
    args: &ChapterZeroBoundArgs<'_>,
    scratch: &mut BoundedVec<EnumeratedPageStep>,
    fuel: &mut Fuel,
) -> Result<(ChapterSideBound, Option<ChapterTransfer>), FlowError> {
    let mut cursor = Ch0RefineCursor::new(
        args.blocks,
        args.config,
        args.target_digits,
        args.heuristic,
        args.base_bound.clone(),
    );
    let ctx = ChapterStepCtx {
        blocks: args.blocks,
        config: args.config,
        target_digits: args.target_digits,
        require_flush: args.require_flush,
        heuristic: args.heuristic,
    };
    while !cursor.step_once(&ctx, scratch, fuel)? {}
    Ok(cursor.finish())
}

struct ChapterTableBuilt {
    heur: ChapterHeuristic,
    dp_side_bound: ChapterSideBound,
    need_side_astar: bool,
}

struct ChapterBoundOutput {
    heur: ChapterHeuristic,
    side_bound: ChapterSideBound,
}

impl ChapterHeuristic {
    fn build(
        blocks: &[FlowBlock],
        config: &PageModelConfig,
        target_digits: &BTreeMap<u32, u8>,
        require_flush: bool,
        has_targets: bool,
        scratch: &mut BoundedVec<EnumeratedPageStep>,
        fuel: &mut Fuel,
    ) -> Result<ChapterBoundOutput, FlowError> {
        let built = Self::build_table(blocks, config, target_digits, require_flush, None, fuel)?;
        let side_bound = if built.need_side_astar {
            let build_transfers = !has_targets && config.verso_slack_balance_weight == 0;
            let sb_args = SideBoundArgs {
                blocks,
                config,
                target_digits,
                require_flush,
                heuristic: &built.heur,
                dp_bound: &built.dp_side_bound,
            };
            solve_side_bound_forward(&sb_args, build_transfers, scratch, fuel)?.0
        } else {
            built.dp_side_bound
        };
        Ok(ChapterBoundOutput {
            heur: built.heur,
            side_bound,
        })
    }

    fn build_table(
        blocks: &[FlowBlock],
        config: &PageModelConfig,
        target_digits: &BTreeMap<u32, u8>,
        require_flush: bool,
        reuse: Option<(usize, &Self)>,
        fuel: &mut Fuel,
    ) -> Result<ChapterTableBuilt, FlowError> {
        let n = blocks.len();
        let mut suffix_body_lines = BoundedVec::new();
        let mut suffix_note_lines = BoundedVec::new();
        let mut suffix_tb_floats = BoundedVec::new();
        let mut suffix_page_floats = BoundedVec::new();
        let mut suffix_margin_floats = BoundedVec::new();
        let mut suffix_greedy_pages = BoundedVec::new();
        suffix_body_lines.try_reserve_exact(n + 1, fuel)?;
        suffix_note_lines.try_reserve_exact(n + 1, fuel)?;
        suffix_tb_floats.try_reserve_exact(n + 1, fuel)?;
        suffix_page_floats.try_reserve_exact(n + 1, fuel)?;
        suffix_margin_floats.try_reserve_exact(n + 1, fuel)?;
        suffix_greedy_pages.try_reserve_exact(n + 1, fuel)?;
        for _ in 0..=n {
            suffix_body_lines.push(0_u64, fuel)?;
            suffix_note_lines.push(0_u64, fuel)?;
            suffix_tb_floats.push(0_u64, fuel)?;
            suffix_page_floats.push(0_u64, fuel)?;
            suffix_margin_floats.push(0_u64, fuel)?;
            suffix_greedy_pages.push(0_u64, fuel)?;
        }
        let mut sb = suffix_body_lines.into_vec();
        let mut sn = suffix_note_lines.into_vec();
        let mut stb = suffix_tb_floats.into_vec();
        let mut spf = suffix_page_floats.into_vec();
        let mut smf = suffix_margin_floats.into_vec();
        let mut sgp = suffix_greedy_pages.into_vec();
        let mut eff_lines = BoundedVec::new();
        eff_lines.try_reserve_exact(n, fuel)?;
        let mut prefix_n = BoundedVec::new();
        let mut prefix_tb = BoundedVec::new();
        prefix_n.try_reserve_exact(n + 1, fuel)?;
        prefix_tb.try_reserve_exact(n + 1, fuel)?;
        prefix_n.push(0_u64, fuel)?;
        prefix_tb.push(0_u64, fuel)?;
        let mut acc_n = 0_u64;
        let mut acc_tb = 0_u64;
        let mut max_cont = 0_u32;
        let mut has_page_floats = false;
        let mut target_max_pages = Vec::new();
        let fli = u64::from(config.float_lines_per_item);
        for (idx, blk) in blocks.iter().enumerate() {
            eff_lines.push(blk.effective_lines(target_digits), fuel)?;
            if blk.continuation_lines_on_next > max_cont {
                max_cont = blk.continuation_lines_on_next;
            }
            if config.allow_float_only_pages && blk.floats.page > 0 {
                has_page_floats = true;
            }
            if let Some(tid) = blk.target_id
                && let Some(&d) = target_digits.get(&tid)
            {
                let max_p = pow10_u64(d).map_or(u64::MAX, |p| p - 1);
                target_max_pages.push((idx, max_p));
            }
            acc_n = acc_n.saturating_add(u64::from(blk.note_lines));
            acc_tb = acc_tb.saturating_add(blk.floats.top.saturating_add(blk.floats.bottom));
            prefix_n.push(acc_n, fuel)?;
            prefix_tb.push(acc_tb, fuel)?;
        }
        let has_cont = max_cont > 0;
        let caps = distinct_caps_by_side(config);
        let max_cap_side = [
            caps[0].iter().copied().max().unwrap_or(0),
            caps[1].iter().copied().max().unwrap_or(0),
        ];
        let max_cap = u64::from(max_cap_side[0].max(max_cap_side[1]).max(1));

        let mut win_r = n;
        let mut win_sum: u64 = 0;
        for i in (0..n).rev() {
            let blk = &blocks[i];
            let li = u64::from(eff_lines[i]);
            sb[i] = sb[i + 1].saturating_add(li);
            sn[i] = sn[i + 1].saturating_add(u64::from(blk.note_lines));
            stb[i] = stb[i + 1].saturating_add(blk.floats.top.saturating_add(blk.floats.bottom));
            spf[i] = spf[i + 1].saturating_add(blk.floats.page);
            smf[i] = smf[i + 1].saturating_add(blk.floats.margin);

            win_sum = win_sum.saturating_add(li);
            while win_r > i + 1 && win_sum > max_cap {
                win_r -= 1;
                win_sum = win_sum.saturating_sub(u64::from(eff_lines[win_r]));
            }
            sgp[i] = sgp[win_r].saturating_add(1);
        }

        let mut row_offsets_bv: BoundedVec<usize> = BoundedVec::new();
        let mut row_n_len_bv: BoundedVec<u8> = BoundedVec::new();
        let mut row_t_len_bv: BoundedVec<u8> = BoundedVec::new();
        let mut row_n_ov: Vec<bool> = Vec::with_capacity(n + 1);
        let mut row_t_ov: Vec<bool> = Vec::with_capacity(n + 1);
        row_offsets_bv.try_reserve_exact(n + 1, fuel)?;
        row_n_len_bv.try_reserve_exact(n + 1, fuel)?;
        row_t_len_bv.try_reserve_exact(n + 1, fuel)?;
        let spare_notes = match acc_n {
            0..=2 if n > 512 => 2 - acc_n,
            1.. if n >= 64 && acc_n <= HEUR_N_CAP as u64 => {
                (acc_n + 2).next_multiple_of(4).min(HEUR_N_CAP as u64) - acc_n
            }
            _ => 0,
        };
        let mut total_cells: usize = 0;
        for i in 0..=n {
            let n_ov = prefix_n[i] > HEUR_N_CAP as u64;
            let t_ov = prefix_tb[i] > HEUR_TB_CAP as u64;
            let nl = (prefix_n[i] as usize).min(HEUR_N_CAP)
                + 1
                + usize::from(n_ov)
                + if i == 0 { 0 } else { spare_notes as usize };
            let tl = (prefix_tb[i] as usize).min(HEUR_TB_CAP) + 1 + usize::from(t_ov);
            row_offsets_bv.push(total_cells, fuel)?;
            row_n_len_bv.push(nl as u8, fuel)?;
            row_t_len_bv.push(tl as u8, fuel)?;
            row_n_ov.push(n_ov);
            row_t_ov.push(t_ov);
            total_cells = total_cells
                .checked_add(2 * nl * tl)
                .ok_or(FlowError::ArithmeticOverflow)?;
        }
        let row_offsets = row_offsets_bv.into_vec();
        let row_n_len = row_n_len_bv.into_vec();
        let row_t_len = row_t_len_bv.into_vec();

        let base_r = u128::from(config.base_page_cost)
            .checked_add(u128::from(config.recto_page_cost))
            .ok_or(FlowError::ArithmeticOverflow)?;
        let base_v = u128::from(config.base_page_cost)
            .checked_add(u128::from(config.verso_page_cost))
            .ok_or(FlowError::ArithmeticOverflow)?;
        let base_by_side = [base_r, base_v];

        let split_pen = u128::from(config.split_note_penalty);
        let defer_pen = u128::from(config.deferred_note_penalty);
        let single_pen = u128::from(config.single_line_note_penalty);
        let note_defer_pen = split_pen.min(defer_pen);
        let float_defer_pen = u128::from(config.float_defer_penalty);

        let max_note_cap = u64::from(config.max_note_lines_per_page);
        let max_tb_cap = u64::from(config.max_floats_per_page);
        let max_mar_cap = u64::from(config.max_margin_floats_per_page);
        let mut has_deferrable_margin = false;
        if smf[0] > 0 {
            if max_mar_cap == 0 {
                has_deferrable_margin = true;
            } else {
                let mut l = 0_usize;
                let mut w_lines = 0_u64;
                let mut w_mar = 0_u64;
                for r in 0..n {
                    w_lines = w_lines.saturating_add(u64::from(eff_lines[r]));
                    w_mar = w_mar.saturating_add(blocks[r].floats.margin);
                    while l < r && w_lines > max_cap {
                        w_lines = w_lines.saturating_sub(u64::from(eff_lines[l]));
                        w_mar = w_mar.saturating_sub(blocks[l].floats.margin);
                        l += 1;
                    }
                    if w_mar > max_mar_cap {
                        has_deferrable_margin = true;
                        break;
                    }
                }
            }
        }
        let has_end_other_floats = has_page_floats || has_deferrable_margin;

        let mut min_slack_cost_by_used: [Vec<u128>; 2] = [Vec::new(), Vec::new()];
        for s in 0..2_usize {
            let side = if s == 0 {
                PageSide::Recto
            } else {
                PageSide::Verso
            };
            let mc = max_cap_side[s] as usize;
            let mut tbl = BoundedVec::new();
            tbl.try_reserve_exact(mc + 1, fuel)?;
            for used in 0..=mc {
                let used_u32 = used as u32;
                let mut min_sl = max_cap_side[s].saturating_sub(used_u32);
                for &c in &caps[s] {
                    if c >= used_u32 {
                        let sl = c - used_u32;
                        if sl < min_sl {
                            min_sl = sl;
                        }
                    }
                }
                tbl.push(side_slack_cost(config, side, min_sl)?, fuel)?;
            }
            min_slack_cost_by_used[s] = tbl.into_vec();
        }

        let mut row_min_tail: BoundedVec<[u128; 2]> = BoundedVec::new();
        row_min_tail.try_reserve_exact(n + 1, fuel)?;
        for _ in 0..=n {
            row_min_tail.push([HEUR_INF; 2], fuel)?;
        }
        row_min_tail[n] = [0, 0];

        let single_cap = !config.is_digit_sensitive();
        let min_cap = caps.iter().flatten().copied().min().unwrap_or(0);
        let page_float_credit = if has_page_floats
            && require_flush
            && config.charge_last_page_slack
            && !row_n_ov[n]
            && !row_t_ov[n]
        {
            let items = acc_n.min(max_note_cap) as u32;
            let least = min_cap.saturating_sub(max_cont).saturating_sub(items);
            base_r.min(base_v).saturating_add(
                side_slack_cost(config, PageSide::Recto, least)?.min(side_slack_cost(
                    config,
                    PageSide::Verso,
                    least,
                )?),
            )
        } else {
            0
        };
        let flush_fits = u64::from(min_cap) >= max_note_cap.saturating_add(fli * max_tb_cap);
        let exact_mode_all =
            (single_cap || flush_fits) && !has_cont && !has_page_floats && !has_deferrable_margin;
        let max_brk_pen = blocks
            .iter()
            .map(|b| u128::from(b.break_after_penalty))
            .max()
            .unwrap_or(0);
        let max_sl_pen = min_slack_cost_by_used
            .iter()
            .flatten()
            .copied()
            .max()
            .unwrap_or(0);
        let total_floats_ch = prefix_tb[n].saturating_add(spf[0]).saturating_add(smf[0]);
        let max_page_upper = base_r
            .max(base_v)
            .checked_add(max_brk_pen)
            .and_then(|v| v.checked_add(max_sl_pen))
            .and_then(|v| v.checked_add(split_pen.max(defer_pen)))
            .and_then(|v| v.checked_add(single_pen))
            .and_then(|v| {
                u128::from(total_floats_ch)
                    .checked_mul(float_defer_pen)
                    .and_then(|fp| v.checked_add(fp))
            });
        let max_span_ch =
            u128::from(chapter_max_possible_span(blocks, config)) + u128::from(spare_notes);
        let use_u32_fast = exact_mode_all
            && !row_n_ov[n]
            && !row_t_ov[n]
            && max_cap <= 4096
            && max_page_upper
                .and_then(|p| p.checked_mul(max_span_ch))
                .is_some_and(|tot| tot < u128::from(HEUR_INF_U32 / 2));

        let reuse = reuse.filter(|&(start, old)| {
            !has_deferrable_margin
                && !has_cont
                && !has_page_floats
                && old.suffix_margin_floats[0] == smf[0]
                && (smf[0] == 0 || matches!(old.dp_lb, HeurTable::U32 { .. }))
                && matches!(old.dp_lb, HeurTable::U32 { .. }) == use_u32_fast
                && row_n_len[start..] == old.row_n_len[start..]
                && row_t_len[start..] == old.row_t_len[start..]
        });
        let rebuild = reuse.map_or(n, |(start, old)| {
            row_min_tail[start..].copy_from_slice(&old.row_min_tail[start..]);
            start
        });
        let (dp_table, dp_side_bound) = if use_u32_fast {
            let mut dp0_bv: BoundedVec<u32> = BoundedVec::new();
            dp0_bv.try_reserve_exact(total_cells, fuel)?;
            let mut dp0 = dp0_bv.into_vec();
            dp0.resize(total_cells, HEUR_INF_U32);
            let mut dp1_bv: BoundedVec<u32> = BoundedVec::new();
            dp1_bv.try_reserve_exact(total_cells, fuel)?;
            let mut dp1 = dp1_bv.into_vec();
            dp1.resize(total_cells, HEUR_INF_U32);

            let base32 = [base_r as u32, base_v as u32];
            let split32 = split_pen as u32;
            let defer32 = defer_pen as u32;
            let single32 = single_pen as u32;
            let note_defer32 = note_defer_pen as u32;
            let float_defer32 = float_defer_pen as u32;
            let fli_u = fli as usize;
            let max_nc_u = max_note_cap as usize;
            let max_fc_u = max_tb_cap as usize;
            let sl32: [Vec<u32>; 2] = [
                min_slack_cost_by_used[0]
                    .iter()
                    .map(|&v| v as u32)
                    .collect(),
                min_slack_cost_by_used[1]
                    .iter()
                    .map(|&v| v as u32)
                    .collect(),
            ];
            let mut div_fli = Vec::with_capacity((max_cap as usize) + 1);
            for r in 0..=(max_cap as usize) {
                div_fli.push((r as u64).checked_div(fli).unwrap_or(0) as usize);
            }

            let max_tl = row_t_len[n] as usize;
            let max_fn_cap = max_nc_u.min(max_cap_side[0].max(max_cap_side[1]) as usize);
            let fl_stride = max_fn_cap + 1;
            let fl_table_len = 2 * max_tl * fl_stride;
            let mut fl_rt_bv: BoundedVec<usize> = BoundedVec::new();
            fl_rt_bv.try_reserve_exact(fl_table_len, fuel)?;
            let mut fl_rt = fl_rt_bv.into_vec();
            fl_rt.resize(fl_table_len, 0);
            let mut fl_sc0_bv: BoundedVec<u32> = BoundedVec::new();
            fl_sc0_bv.try_reserve_exact(fl_table_len, fuel)?;
            let mut fl_sc0 = fl_sc0_bv.into_vec();
            fl_sc0.resize(fl_table_len, HEUR_INF_U32);
            let mut fl_pref_min_bv: BoundedVec<u32> = BoundedVec::new();
            fl_pref_min_bv.try_reserve_exact(fl_table_len, fuel)?;
            let mut fl_pref_min = fl_pref_min_bv.into_vec();
            fl_pref_min.resize(fl_table_len, HEUR_INF_U32);
            let mut fl_rev_sc_bv: BoundedVec<u32> = BoundedVec::new();
            fl_rev_sc_bv.try_reserve_exact(fl_table_len, fuel)?;
            let mut fl_rev_sc = fl_rev_sc_bv.into_vec();
            fl_rev_sc.resize(fl_table_len, HEUR_INF_U32);

            for (s, &cap_side) in max_cap_side.iter().enumerate() {
                let cap_s = cap_side as usize;
                let max_fn_s = max_nc_u.min(cap_s);
                for qt in 0..max_tl {
                    let b_idx = (s * max_tl + qt) * fl_stride;
                    let mut pmin = HEUR_INF_U32;
                    for fn_u in 1..=max_fn_s {
                        let ft_u = div_fli[cap_s - fn_u].min(qt).min(max_fc_u);
                        let rt = qt - ft_u;
                        let used = fn_u + ft_u * fli_u;
                        let sc0 = base32[s] + sl32[s][used] + (rt as u32) * float_defer32;
                        if sc0 < pmin {
                            pmin = sc0;
                        }
                        fl_rt[b_idx + fn_u] = rt;
                        fl_sc0[b_idx + fn_u] = sc0;
                        fl_pref_min[b_idx + fn_u] = pmin;
                        let sp = if fn_u == 1 { single32 } else { 0 };
                        fl_rev_sc[b_idx + (max_fn_cap - fn_u)] = sc0 + split32 + sp;
                    }
                }
            }

            {
                let n_nl = row_n_len[n] as usize;
                let n_tl = row_t_len[n] as usize;
                let n_off = row_offsets[n];
                let d0_n = &mut dp0[n_off..n_off + 2 * n_tl * n_nl];
                let d1_n = &mut dp1[n_off..n_off + 2 * n_tl * n_nl];
                d0_n[0] = 0;
                d1_n[n_tl * n_nl] = 0;
                if !require_flush {
                    for (s, &flip) in base32.iter().enumerate() {
                        let s_off = s * n_tl * n_nl;
                        for qt in 0..n_tl {
                            let r_off = s_off + qt * n_nl;
                            for qn in 0..n_nl {
                                let idx_c = r_off + qn;
                                if s == 0 {
                                    d0_n[idx_c] = 0;
                                    if qn > 0 || qt > 0 {
                                        d1_n[idx_c] = flip;
                                    }
                                } else {
                                    d1_n[idx_c] = 0;
                                    if qn > 0 || qt > 0 {
                                        d0_n[idx_c] = flip;
                                    }
                                }
                            }
                        }
                    }
                } else {
                    for qn in 0..n_nl {
                        for qt in 0..n_tl {
                            if qn == 0 && qt == 0 {
                                continue;
                            }
                            for (s, &cap_side) in max_cap_side.iter().enumerate() {
                                let next_s = 1 - s;
                                let page_base = base32[s];
                                let flush_cap = cap_side as usize;
                                let max_fn = qn.min(max_nc_u).min(flush_cap);
                                let cur_idx = (s * n_tl + qt) * n_nl + qn;
                                let mut b0 = d0_n[cur_idx];
                                let mut b1 = d1_n[cur_idx];
                                for fn_u in 0..=max_fn {
                                    let rn = qn - fn_u;
                                    let rem_l = flush_cap - fn_u;
                                    let max_ft = div_fli[rem_l].min(qt).min(max_fc_u);
                                    let lo_ft = usize::from(fn_u == 0);
                                    for ft_u in lo_ft..=max_ft {
                                        let rt = qt - ft_u;
                                        let t_idx = (next_s * n_tl + rt) * n_nl + rn;
                                        let used = fn_u + ft_u * fli_u;
                                        let sl_c =
                                            if !config.charge_last_page_slack && rn == 0 && rt == 0
                                            {
                                                0
                                            } else {
                                                sl32[s][used]
                                            };
                                        let n_p = if rn > 0 {
                                            let bn = if fn_u == 0 { note_defer32 } else { split32 };
                                            let sp = if qn > 1 && (fn_u == 1 || rn == 1) {
                                                single32
                                            } else {
                                                0
                                            };
                                            bn + sp
                                        } else {
                                            0
                                        };
                                        let step_c =
                                            page_base + sl_c + n_p + (rt as u32) * float_defer32;
                                        b0 = b0.min(step_c + d0_n[t_idx]);
                                        b1 = b1.min(step_c + d1_n[t_idx]);
                                    }
                                }
                                d0_n[cur_idx] = b0;
                                d1_n[cur_idx] = b1;
                            }
                        }
                    }
                }
            }

            if let Some((start, old)) = reuse
                && let HeurTable::U32 {
                    dp0: tail0,
                    dp1: tail1,
                } = &old.dp_lb
            {
                dp0[row_offsets[start]..].copy_from_slice(&tail0[old.row_offsets[start]..]);
                dp1[row_offsets[start]..].copy_from_slice(&tail1[old.row_offsets[start]..]);
            }
            for i in (0..rebuild).rev() {
                fuel.step(1)?;
                let i_nl = row_n_len[i] as usize;
                let i_tl = row_t_len[i] as usize;
                let i_off = row_offsets[i];
                let split_pt = row_offsets[i + 1];
                let (h0, t0) = dp0.split_at_mut(split_pt);
                let (h1, t1) = dp1.split_at_mut(split_pt);

                for (s, &max_c_u32) in max_cap_side.iter().enumerate() {
                    let next_s = 1 - s;
                    let max_c = max_c_u32 as usize;
                    if max_c == 0 {
                        continue;
                    }
                    let page_base = base32[s];
                    let sl_tbl = &sl32[s];
                    let cur0_s = &mut h0[i_off + s * i_tl * i_nl..i_off + (s + 1) * i_tl * i_nl];
                    let cur1_s = &mut h1[i_off + s * i_tl * i_nl..i_off + (s + 1) * i_tl * i_nl];

                    let mut body_u = 0_usize;
                    let mut slice_notes = 0_usize;
                    let mut slice_tb = 0_usize;

                    for j in (i + 1)..=n {
                        let blk = &blocks[j - 1];
                        let bl = eff_lines[j - 1] as usize;
                        if body_u + bl > max_c {
                            break;
                        }
                        body_u += bl;
                        slice_notes += blk.note_lines as usize;
                        slice_tb += (blk.floats.top + blk.floats.bottom) as usize;
                        if row_min_tail[j][next_s] == HEUR_INF {
                            continue;
                        }
                        let room_u = max_c - body_u;
                        let max_fn_sl = max_nc_u.min(room_u);
                        let brk_pen = if j < n {
                            blk.break_after_penalty as u32
                        } else {
                            0
                        };
                        let fixed = page_base + brk_pen;
                        let last_free_base = j == n && !config.charge_last_page_slack;
                        let j_nl = row_n_len[j] as usize;
                        let j_tl = row_t_len[j] as usize;
                        let j_base = (row_offsets[j] - split_pt) + next_s * j_tl * j_nl;
                        let nxt0 = &t0[j_base..j_base + j_tl * j_nl];
                        let nxt1 = &t1[j_base..j_base + j_tl * j_nl];

                        for qt in 0..i_tl {
                            let av_t = qt + slice_tb;
                            let dst0 = &mut cur0_s[qt * i_nl..(qt + 1) * i_nl];
                            let dst1 = &mut cur1_s[qt * i_nl..(qt + 1) * i_nl];

                            for fn_u in 0..=max_fn_sl.min(slice_notes + i_nl - 1) {
                                let high = div_fli[room_u - fn_u].min(av_t).min(max_fc_u);
                                let low = if single_cap {
                                    high
                                } else {
                                    div_fli[(min_cap as usize).saturating_sub(body_u + fn_u)]
                                        .min(high)
                                };
                                for ft in low..=high {
                                    let rt = av_t - ft;
                                    let used = body_u + fn_u + ft * fli_u;
                                    let bc_no_sl = fixed + (rt as u32) * float_defer32;
                                    let bc_sl = bc_no_sl + sl_tbl[used];
                                    let bc_mid = if last_free_base && !require_flush {
                                        bc_no_sl
                                    } else {
                                        bc_sl
                                    };
                                    let src0_row = &nxt0[rt * j_nl..(rt + 1) * j_nl];
                                    let src1_row = &nxt1[rt * j_nl..(rt + 1) * j_nl];

                                    if fn_u == 0 {
                                        let bc0 = if last_free_base
                                            && (!require_flush || (slice_notes == 0 && rt == 0))
                                        {
                                            bc_no_sl
                                        } else {
                                            bc_sl
                                        };
                                        let sc0 = bc0 + if slice_notes == 0 { 0 } else { defer32 };
                                        dst0[0] = dst0[0].min(sc0 + src0_row[slice_notes]);
                                        dst1[0] = dst1[0].min(sc0 + src1_row[slice_notes]);
                                        if (max_fn_sl == 0
                                            || (!single_cap && body_u >= min_cap as usize))
                                            && i_nl > 1
                                        {
                                            let sc = bc_mid + split32;
                                            for (d, &v) in dst0[1..i_nl]
                                                .iter_mut()
                                                .zip(&src0_row[1 + slice_notes..i_nl + slice_notes])
                                            {
                                                *d = (*d).min(v + sc);
                                            }
                                            for (d, &v) in dst1[1..i_nl]
                                                .iter_mut()
                                                .zip(&src1_row[1 + slice_notes..i_nl + slice_notes])
                                            {
                                                *d = (*d).min(v + sc);
                                            }
                                        }
                                        continue;
                                    }

                                    let q_start = fn_u.saturating_sub(slice_notes);
                                    if q_start >= i_nl {
                                        continue;
                                    }
                                    let mut q_lo = q_start;
                                    if fn_u >= slice_notes && (fn_u - slice_notes) < i_nl {
                                        let q0 = fn_u - slice_notes;
                                        let bc0 = if last_free_base && (!require_flush || rt == 0) {
                                            bc_no_sl
                                        } else {
                                            bc_sl
                                        };
                                        dst0[q0] = dst0[q0].min(bc0 + src0_row[0]);
                                        dst1[q0] = dst1[q0].min(bc0 + src1_row[0]);
                                        q_lo = q0 + 1;
                                    }
                                    if q_lo >= i_nl {
                                        continue;
                                    }
                                    if fn_u + 1 >= slice_notes
                                        && (fn_u + 1 - slice_notes) == q_lo
                                        && q_lo < i_nl
                                    {
                                        let sc1 = bc_mid + split32 + single32;
                                        dst0[q_lo] = dst0[q_lo].min(sc1 + src0_row[1]);
                                        dst1[q_lo] = dst1[q_lo].min(sc1 + src1_row[1]);
                                        q_lo += 1;
                                    }
                                    if q_lo >= i_nl {
                                        continue;
                                    }
                                    let sc =
                                        bc_mid + split32 + if fn_u == 1 { single32 } else { 0 };
                                    let r_lo = q_lo + slice_notes - fn_u;
                                    let len = i_nl - q_lo;
                                    for (d, &v) in dst0[q_lo..q_lo + len]
                                        .iter_mut()
                                        .zip(&src0_row[r_lo..r_lo + len])
                                    {
                                        *d = (*d).min(v + sc);
                                    }
                                    for (d, &v) in dst1[q_lo..q_lo + len]
                                        .iter_mut()
                                        .zip(&src1_row[r_lo..r_lo + len])
                                    {
                                        *d = (*d).min(v + sc);
                                    }
                                }
                            }
                        }
                    }
                }

                let d0_i = &mut h0[i_off..i_off + 2 * i_tl * i_nl];
                let d1_i = &mut h1[i_off..i_off + 2 * i_tl * i_nl];
                if i_nl > 1 && max_fn_cap > 0 {
                    let mut mn0 = HEUR_INF_U32;
                    let mut mn1 = HEUR_INF_U32;
                    for &v in d0_i.iter() {
                        mn0 = mn0.min(v);
                    }
                    for &v in d1_i.iter() {
                        mn1 = mn1.min(v);
                    }
                    let mn_both = mn0.min(mn1);
                    for qn in 1..i_nl {
                        for qt in 0..i_tl {
                            for (s, &cap_side) in max_cap_side.iter().enumerate() {
                                let max_fn = qn.min(max_nc_u).min(cap_side as usize);
                                if max_fn == 0 {
                                    continue;
                                }
                                let next_s = 1 - s;
                                let cur = (s * i_tl + qt) * i_nl + qn;
                                let mut b0 = d0_i[cur];
                                let mut b1 = d1_i[cur];
                                let b_idx = (s * max_tl + qt) * fl_stride;
                                let sc_lb = fl_pref_min[b_idx + max_fn]
                                    + if qn > max_fn { split32 } else { 0 };
                                if sc_lb + mn_both >= b0.max(b1) {
                                    continue;
                                }
                                let rt_lo = fl_rt[b_idx + 1];
                                let rt_hi = fl_rt[b_idx + max_fn];
                                if rt_lo == rt_hi {
                                    let src0 = &d0_i[(next_s * i_tl + rt_lo) * i_nl..];
                                    let src1 = &d1_i[(next_s * i_tl + rt_lo) * i_nl..];
                                    let hi_mid = if max_fn == qn {
                                        let sc0 = fl_sc0[b_idx + qn];
                                        b0 = b0.min(sc0 + src0[0]);
                                        b1 = b1.min(sc0 + src1[0]);
                                        qn - 1
                                    } else {
                                        max_fn
                                    };
                                    let hi_mid = if hi_mid > 0 && hi_mid == qn - 1 {
                                        let sc1 = fl_sc0[b_idx + hi_mid] + split32 + single32;
                                        b0 = b0.min(sc1 + src0[1]);
                                        b1 = b1.min(sc1 + src1[1]);
                                        hi_mid - 1
                                    } else {
                                        hi_mid
                                    };
                                    if hi_mid >= 1 {
                                        let r0 = qn - hi_mid;
                                        let k0 = b_idx + (max_fn_cap - hi_mid);
                                        let rev = &fl_rev_sc[k0..k0 + hi_mid];
                                        for (&sc, &v) in rev.iter().zip(&src0[r0..r0 + hi_mid]) {
                                            b0 = b0.min(sc + v);
                                        }
                                        for (&sc, &v) in rev.iter().zip(&src1[r0..r0 + hi_mid]) {
                                            b1 = b1.min(sc + v);
                                        }
                                    }
                                } else {
                                    for fn_u in 1..=max_fn {
                                        let rn = qn - fn_u;
                                        let rt = fl_rt[b_idx + fn_u];
                                        let t_idx = (next_s * i_tl + rt) * i_nl + rn;
                                        let np = if rn > 0 {
                                            let sp = if qn > 1 && (fn_u == 1 || rn == 1) {
                                                single32
                                            } else {
                                                0
                                            };
                                            split32 + sp
                                        } else {
                                            0
                                        };
                                        let sc = fl_sc0[b_idx + fn_u] + np;
                                        b0 = b0.min(sc + d0_i[t_idx]);
                                        b1 = b1.min(sc + d1_i[t_idx]);
                                    }
                                }
                                d0_i[cur] = b0;
                                d1_i[cur] = b1;
                            }
                        }
                    }
                }

                for (s, tail_slot) in row_min_tail[i].iter_mut().enumerate() {
                    let s_off = s * i_tl * i_nl;
                    let s_end = s_off + i_tl * i_nl;
                    let mut mn = HEUR_INF_U32;
                    for &v in &d0_i[s_off..s_end] {
                        mn = mn.min(v);
                    }
                    for &v in &d1_i[s_off..s_end] {
                        mn = mn.min(v);
                    }
                    *tail_slot = if mn >= HEUR_INF_U32 {
                        HEUR_INF
                    } else {
                        u128::from(mn)
                    };
                }
            }

            let sb = ChapterSideBound {
                entry_exits: [
                    [
                        (dp0[0] < HEUR_INF_U32).then_some(u128::from(dp0[0])),
                        (dp1[0] < HEUR_INF_U32).then_some(u128::from(dp1[0])),
                    ],
                    [
                        (dp0[1] < HEUR_INF_U32).then_some(u128::from(dp0[1])),
                        (dp1[1] < HEUR_INF_U32).then_some(u128::from(dp1[1])),
                    ],
                ],
            };
            (HeurTable::U32 { dp0, dp1 }, sb)
        } else {
            let mut dp: BoundedVec<[u128; 2]> = BoundedVec::new();
            dp.try_reserve_exact(total_cells, fuel)?;
            let mut dp = dp.into_vec();
            if let Some((start, old)) = reuse
                && let HeurTable::U128(tail) = &old.dp_lb
            {
                dp.resize(row_offsets[start], [HEUR_INF; 2]);
                dp.extend_from_slice(&tail[old.row_offsets[start]..]);
            } else {
                dp.resize(total_cells, [HEUR_INF; 2]);
            }

            {
                let n_nl = row_n_len[n] as usize;
                let n_tl = row_t_len[n] as usize;
                let n_off = row_offsets[n];
                let dp_n = &mut dp[n_off..n_off + 2 * n_nl * n_tl];
                dp_n[0][0] = 0;
                dp_n[n_nl * n_tl][1] = 0;
                if !require_flush {
                    for (s, &cost) in base_by_side.iter().enumerate() {
                        let flip = cost.min(HEUR_INF - 1);
                        let s_off = s * n_nl * n_tl;
                        for qn in 0..n_nl {
                            for qt in 0..n_tl {
                                let idx_c = s_off + qn * n_tl + qt;
                                dp_n[idx_c][s] = 0;
                                if qn > 0 || qt > 0 || has_end_other_floats {
                                    dp_n[idx_c][1 - s] = flip;
                                }
                            }
                        }
                    }
                } else {
                    if has_end_other_floats {
                        dp_n[0][1] = base_r.saturating_sub(page_float_credit).min(HEUR_INF - 1);
                        dp_n[n_nl * n_tl][0] =
                            base_v.saturating_sub(page_float_credit).min(HEUR_INF - 1);
                    }
                    let need_n_ov_end = row_n_ov[n];
                    let need_t_ov_end = row_t_ov[n];
                    let max_n_end = if need_n_ov_end { HEUR_N_CAP } else { n_nl - 1 };
                    let max_t_end = if need_t_ov_end { HEUR_TB_CAP } else { n_tl - 1 };

                    for qn in 0..=max_n_end {
                        for qt in 0..=max_t_end {
                            if qn == 0 && qt == 0 {
                                continue;
                            }
                            for _ in 0..2 {
                                for s in 0..2_usize {
                                    let next_s = 1 - s;
                                    let page_base = base_by_side[s];
                                    let flush_cap = u64::from(max_cap_side[s]);
                                    let max_fn = (qn as u64).min(max_note_cap).min(flush_cap);
                                    let cur_idx = (s * n_nl + qn) * n_tl + qt;
                                    let mut best = dp_n[cur_idx];
                                    for fn_u64 in 0..=max_fn {
                                        let rn = qn - (fn_u64 as usize);
                                        let rem_l = flush_cap - fn_u64;
                                        let max_ft = rem_l
                                            .checked_div(fli)
                                            .unwrap_or(0)
                                            .min(qt as u64)
                                            .min(max_tb_cap);
                                        for ft_u64 in 0..=max_ft {
                                            if fn_u64 == 0 && ft_u64 == 0 && !has_end_other_floats {
                                                continue;
                                            }
                                            let rt = qt - (ft_u64 as usize);
                                            let tail = dp_n[(next_s * n_nl + rn) * n_tl + rt];
                                            if tail[0] == HEUR_INF && tail[1] == HEUR_INF {
                                                continue;
                                            }
                                            let sl_c = if !config.charge_last_page_slack
                                                && rn == 0
                                                && rt == 0
                                            {
                                                0
                                            } else {
                                                let used = (fn_u64 as usize)
                                                    + ((ft_u64.saturating_mul(fli)) as usize);
                                                let sl_tbl = &min_slack_cost_by_used[s];
                                                if !has_cont {
                                                    sl_tbl[used.min(max_cap_side[s] as usize)]
                                                } else {
                                                    let u_hi = used
                                                        .saturating_add(max_cont as usize)
                                                        .min(max_cap_side[s] as usize);
                                                    let u_lo = used.min(u_hi);
                                                    if caps[s].len() == 1 {
                                                        sl_tbl[u_hi]
                                                    } else {
                                                        sl_tbl[u_lo..=u_hi]
                                                            .iter()
                                                            .copied()
                                                            .min()
                                                            .unwrap_or(0)
                                                    }
                                                }
                                            };
                                            let n_p = if rn > 0 {
                                                let base_n = if fn_u64 == 0 {
                                                    note_defer_pen
                                                } else {
                                                    split_pen
                                                };
                                                let s_p = if qn > 1 && (fn_u64 == 1 || rn == 1) {
                                                    single_pen
                                                } else {
                                                    0
                                                };
                                                base_n
                                                    .checked_add(s_p)
                                                    .ok_or(FlowError::ArithmeticOverflow)?
                                            } else {
                                                0
                                            };
                                            let t_p = (rt as u128)
                                                .checked_mul(float_defer_pen)
                                                .ok_or(FlowError::ArithmeticOverflow)?;
                                            let step_c = page_base
                                                .checked_add(sl_c)
                                                .and_then(|v| v.checked_add(n_p))
                                                .and_then(|v| v.checked_add(t_p))
                                                .ok_or(FlowError::ArithmeticOverflow)?;
                                            let step_c = if ft_u64 == 0 && has_page_floats {
                                                step_c.saturating_sub(page_float_credit)
                                            } else {
                                                step_c
                                            };
                                            for ex in 0..2_usize {
                                                if tail[ex] != HEUR_INF {
                                                    let cand = step_c
                                                        .saturating_add(tail[ex])
                                                        .min(HEUR_INF - 1);
                                                    if cand < best[ex] {
                                                        best[ex] = cand;
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    dp_n[cur_idx] = best;
                                }
                            }
                        }
                    }
                    if need_n_ov_end || need_t_ov_end {
                        let n_ov_idx = n_nl - 1;
                        let t_ov_idx = n_tl - 1;
                        for _ in 0..3 {
                            for s in 0..2_usize {
                                let next_s = 1 - s;
                                let page_base = base_by_side[s];
                                let flush_cap = u64::from(max_cap_side[s]);
                                let max_dn = max_note_cap.min(flush_cap) as usize;
                                let max_dt = flush_cap.checked_div(fli).unwrap_or(0).min(max_tb_cap)
                                    as usize;
                                for qn in 0..n_nl {
                                    let is_n_ov = need_n_ov_end && qn == n_ov_idx;
                                    for qt in 0..n_tl {
                                        let is_t_ov = need_t_ov_end && qt == t_ov_idx;
                                        if !is_n_ov && !is_t_ov {
                                            continue;
                                        }
                                        let lo_rn = qn.saturating_sub(max_dn);
                                        let lo_rt = qt.saturating_sub(max_dt);
                                        let cur_idx = (s * n_nl + qn) * n_tl + qt;
                                        let mut best = dp_n[cur_idx];
                                        for rn in lo_rn..=qn {
                                            for rt in lo_rt..=qt {
                                                let tail = dp_n[(next_s * n_nl + rn) * n_tl + rt];
                                                if tail[0] == HEUR_INF && tail[1] == HEUR_INF {
                                                    continue;
                                                }
                                                let n_p = if rn > 0 { note_defer_pen } else { 0 };
                                                let t_p = (rt as u128)
                                                    .checked_mul(float_defer_pen)
                                                    .ok_or(FlowError::ArithmeticOverflow)?;
                                                let step_c = page_base
                                                    .checked_add(n_p)
                                                    .and_then(|v| v.checked_add(t_p))
                                                    .ok_or(FlowError::ArithmeticOverflow)?;
                                                for ex in 0..2_usize {
                                                    if tail[ex] != HEUR_INF {
                                                        let cand = step_c
                                                            .saturating_add(tail[ex])
                                                            .min(HEUR_INF - 1);
                                                        if cand < best[ex] {
                                                            best[ex] = cand;
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                        dp_n[cur_idx] = best;
                                    }
                                }
                            }
                        }
                    }
                }
            }

            struct SliceInfo {
                j: usize,
                body_sum: u32,
                slice_notes: u64,
                slice_tb: u64,
                slice_page: u64,
                slice_mar: u64,
                fixed_cost: u128,
            }
            let mut slices: Vec<SliceInfo> = Vec::with_capacity(64);

            for i in (0..rebuild).rev() {
                fuel.step(1)?;
                let i_nl = row_n_len[i] as usize;
                let i_tl = row_t_len[i] as usize;
                let i_off = row_offsets[i];
                let max_cont = if i == 0 {
                    0
                } else {
                    blocks[i - 1].continuation_lines_on_next
                };
                let has_cont = max_cont != 0;
                let has_page_floats = has_page_floats && spf[i] < spf[0];
                let need_n_ov = row_n_ov[i];
                let need_t_ov = row_t_ov[i];
                let max_n_here = if need_n_ov { HEUR_N_CAP } else { i_nl - 1 };
                let max_t_here = if need_t_ov { HEUR_TB_CAP } else { i_tl - 1 };

                for s in 0..2_usize {
                    let next_s = 1 - s;
                    let max_c = max_cap_side[s];
                    if max_c == 0 {
                        continue;
                    }
                    let page_base = base_by_side[s];
                    let sl_tbl = &min_slack_cost_by_used[s];
                    let single_cap = caps[s].len() == 1;
                    let exact_mode = single_cap && !has_cont;

                    slices.clear();
                    let mut body_sum: u32 = 0;
                    let mut slice_notes: u64 = 0;
                    let mut slice_tb: u64 = 0;
                    let mut slice_page: u64 = 0;
                    let mut slice_mar: u64 = 0;

                    for j in (i + 1)..=n {
                        let blk = &blocks[j - 1];
                        let Some(next_body) = body_sum.checked_add(eff_lines[j - 1]) else {
                            break;
                        };
                        if next_body > max_c {
                            break;
                        }
                        body_sum = next_body;
                        slice_notes = slice_notes.saturating_add(u64::from(blk.note_lines));
                        slice_tb = slice_tb
                            .saturating_add(blk.floats.top.saturating_add(blk.floats.bottom));
                        slice_page = slice_page.saturating_add(blk.floats.page);
                        slice_mar = slice_mar.saturating_add(blk.floats.margin);
                        let page_float_pen = u128::from(slice_page)
                            .checked_mul(float_defer_pen.saturating_add(page_float_credit))
                            .ok_or(FlowError::ArithmeticOverflow)?;
                        let min_extra_mar_pen = if slice_mar > max_mar_cap {
                            u128::from(slice_mar - max_mar_cap)
                                .checked_mul(float_defer_pen)
                                .ok_or(FlowError::ArithmeticOverflow)?
                        } else {
                            0
                        };
                        let slice_forced_defer_pen = page_float_pen
                            .checked_add(min_extra_mar_pen)
                            .ok_or(FlowError::ArithmeticOverflow)?;
                        let brk_pen = if j < n {
                            u128::from(blk.break_after_penalty)
                        } else {
                            0
                        };
                        let fixed_cost = page_base
                            .checked_add(brk_pen)
                            .and_then(|v| v.checked_add(slice_forced_defer_pen))
                            .ok_or(FlowError::ArithmeticOverflow)?;
                        slices.push(SliceInfo {
                            j,
                            body_sum,
                            slice_notes,
                            slice_tb,
                            slice_page,
                            slice_mar,
                            fixed_cost,
                        });
                    }

                    let split_pt = row_offsets[i + 1];
                    let (head_dp, tail_dp) = dp.split_at_mut(split_pt);
                    let cur_start = i_off + s * i_nl * i_tl;
                    let cur_dp = &mut head_dp[cur_start..cur_start + i_nl * i_tl];

                    for sl in slices.iter().rev() {
                        let j = sl.j;
                        let body_sum = sl.body_sum;
                        let slice_notes = sl.slice_notes;
                        let slice_tb = sl.slice_tb;
                        let slice_page = sl.slice_page;
                        let slice_mar = sl.slice_mar;
                        let fixed_cost = sl.fixed_cost;
                        let min_tail_j = row_min_tail[j][next_s];
                        if min_tail_j == HEUR_INF {
                            continue;
                        }

                        let max_room = u64::from(max_c - body_sum);
                        let last_free_base = j == n
                            && !config.charge_last_page_slack
                            && (!require_flush || (slice_page == 0 && slice_mar <= max_mar_cap));
                        let j_nl = row_n_len[j] as usize;
                        let j_tl = row_t_len[j] as usize;
                        let j_base = (row_offsets[j] - split_pt) + next_s * j_nl * j_tl;
                        let next_row = &tail_dp[j_base..j_base + j_nl * j_tl];

                        for qn in 0..=max_n_here {
                            let avail_n = (qn as u64).saturating_add(slice_notes);
                            let max_fn = avail_n.min(max_note_cap).min(max_room);
                            let first_fn = if exact_mode && qn > 0 && max_fn > 0 {
                                1
                            } else {
                                0
                            };

                            for qt in 0..=max_t_here {
                                let avail_t = (qt as u64).saturating_add(slice_tb);
                                let cur_idx = qn * i_tl + qt;
                                let mut best = cur_dp[cur_idx];

                                if single_cap && !last_free_base {
                                    let max_tb_all = max_room
                                        .checked_div(fli)
                                        .unwrap_or(0)
                                        .min(avail_t)
                                        .min(max_tb_cap);
                                    let max_extra = max_fn
                                        .saturating_add(max_tb_all.saturating_mul(fli))
                                        .saturating_add(u64::from(max_cont))
                                        .min(max_room);
                                    let lb_here = fixed_cost
                                        .saturating_add(
                                            sl_tbl[(body_sum as usize) + (max_extra as usize)],
                                        )
                                        .saturating_add(min_tail_j);
                                    if lb_here >= best[0].max(best[1]) {
                                        continue;
                                    }
                                }

                                for fn_u64 in first_fn..=max_fn {
                                    let rn = avail_n - fn_u64;
                                    let next_qn = (rn as usize).min(j_nl - 1);
                                    let rem_after_n = max_room - fn_u64;
                                    let max_ft = rem_after_n
                                        .checked_div(fli)
                                        .unwrap_or(0)
                                        .min(avail_t)
                                        .min(max_tb_cap);
                                    let lo_ft = if exact_mode { max_ft } else { 0 };
                                    let n_p = if rn == 0 {
                                        0
                                    } else {
                                        let base_n = if qn == 0 && fn_u64 == 0 {
                                            defer_pen
                                        } else {
                                            split_pen
                                        };
                                        let s_p = if avail_n > 1 && (fn_u64 == 1 || rn == 1) {
                                            single_pen
                                        } else {
                                            0
                                        };
                                        base_n
                                            .checked_add(s_p)
                                            .ok_or(FlowError::ArithmeticOverflow)?
                                    };

                                    for ft_u64 in lo_ft..=max_ft {
                                        let rt = avail_t - ft_u64;
                                        let next_qt = (rt as usize).min(j_tl - 1);
                                        let tail = next_row[next_qn * j_tl + next_qt];
                                        if tail[0] == HEUR_INF && tail[1] == HEUR_INF {
                                            continue;
                                        }
                                        let used = (body_sum as usize)
                                            + (fn_u64 as usize)
                                            + ((ft_u64.saturating_mul(fli)) as usize);
                                        let sl_cost = if last_free_base
                                            && (!require_flush || (rn == 0 && rt == 0))
                                        {
                                            0
                                        } else if !has_cont {
                                            sl_tbl[used]
                                        } else {
                                            let used_hi = used
                                                .saturating_add(max_cont as usize)
                                                .min(max_c as usize);
                                            if single_cap {
                                                sl_tbl[used_hi]
                                            } else {
                                                sl_tbl[used..=used_hi]
                                                    .iter()
                                                    .copied()
                                                    .min()
                                                    .unwrap_or(0)
                                            }
                                        };
                                        let t_p = u128::from(rt)
                                            .checked_mul(float_defer_pen)
                                            .ok_or(FlowError::ArithmeticOverflow)?;
                                        let step_c = fixed_cost
                                            .checked_add(sl_cost)
                                            .and_then(|v| v.checked_add(n_p))
                                            .and_then(|v| v.checked_add(t_p))
                                            .ok_or(FlowError::ArithmeticOverflow)?;
                                        for ex in 0..2_usize {
                                            if tail[ex] != HEUR_INF {
                                                let cand = step_c
                                                    .saturating_add(tail[ex])
                                                    .min(HEUR_INF - 1);
                                                if cand < best[ex] {
                                                    best[ex] = cand;
                                                }
                                            }
                                        }
                                    }
                                }
                                cur_dp[cur_idx] = best;
                            }
                        }

                        if need_n_ov || need_t_ov {
                            let i_n_ov = i_nl - 1;
                            let i_t_ov = i_tl - 1;
                            let max_dn = max_note_cap.min(max_room);
                            let max_dt = max_room.checked_div(fli).unwrap_or(0).min(max_tb_cap);
                            let max_fill_ov = max_dn
                                .saturating_add(max_dt.saturating_mul(fli))
                                .saturating_add(u64::from(max_cont))
                                .min(max_room);
                            for qn in 0..i_nl {
                                let is_n_ov = need_n_ov && qn == i_n_ov;
                                for qt in 0..i_tl {
                                    let is_t_ov = need_t_ov && qt == i_t_ov;
                                    if !is_n_ov && !is_t_ov {
                                        continue;
                                    }
                                    let min_an = (qn as u64).saturating_add(slice_notes);
                                    let min_at = (qt as u64).saturating_add(slice_tb);
                                    let lo_qn =
                                        (min_an.saturating_sub(max_dn) as usize).min(j_nl - 1);
                                    let hi_qn = if is_n_ov {
                                        j_nl - 1
                                    } else {
                                        (min_an as usize).min(j_nl - 1)
                                    };
                                    let lo_qt =
                                        (min_at.saturating_sub(max_dt) as usize).min(j_tl - 1);
                                    let hi_qt = if is_t_ov {
                                        j_tl - 1
                                    } else {
                                        (min_at as usize).min(j_tl - 1)
                                    };
                                    let ov_sl = if last_free_base
                                        && (!require_flush || (lo_qn == 0 && lo_qt == 0))
                                    {
                                        0
                                    } else if single_cap {
                                        sl_tbl[(body_sum as usize) + (max_fill_ov as usize)]
                                    } else {
                                        0
                                    };
                                    let cur_idx = qn * i_tl + qt;
                                    let mut best = cur_dp[cur_idx];
                                    if fixed_cost.saturating_add(ov_sl).saturating_add(min_tail_j)
                                        >= best[0].max(best[1])
                                    {
                                        continue;
                                    }
                                    for next_qn in lo_qn..=hi_qn {
                                        let n_p = if next_qn > 0 { note_defer_pen } else { 0 };
                                        for next_qt in lo_qt..=hi_qt {
                                            let tail = next_row[next_qn * j_tl + next_qt];
                                            if tail[0] == HEUR_INF && tail[1] == HEUR_INF {
                                                continue;
                                            }
                                            let t_p = (next_qt as u128)
                                                .checked_mul(float_defer_pen)
                                                .ok_or(FlowError::ArithmeticOverflow)?;
                                            let step_c = fixed_cost
                                                .checked_add(ov_sl)
                                                .and_then(|v| v.checked_add(n_p))
                                                .and_then(|v| v.checked_add(t_p))
                                                .ok_or(FlowError::ArithmeticOverflow)?;
                                            for ex in 0..2_usize {
                                                if tail[ex] != HEUR_INF {
                                                    let cand = step_c
                                                        .saturating_add(tail[ex])
                                                        .min(HEUR_INF - 1);
                                                    if cand < best[ex] {
                                                        best[ex] = cand;
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    cur_dp[cur_idx] = best;
                                }
                            }
                        }
                    }
                }

                let dp_i = &mut dp[i_off..i_off + 2 * i_nl * i_tl];
                if max_n_here > 0 || need_n_ov || has_page_floats {
                    let start_qn = if has_page_floats { 0 } else { 1 };
                    for qn in start_qn..=max_n_here {
                        for qt in 0..=max_t_here {
                            for _ in 0..2 {
                                for s in 0..2_usize {
                                    let next_s = 1 - s;
                                    let page_base = base_by_side[s];
                                    let flush_cap = u64::from(max_cap_side[s]);
                                    let max_fn = (qn as u64).min(max_note_cap).min(flush_cap);
                                    let first_fn = if has_page_floats { 0 } else { 1 };
                                    let cur_idx = (s * i_nl + qn) * i_tl + qt;
                                    let mut best = dp_i[cur_idx];
                                    for fn_u64 in first_fn..=max_fn {
                                        let rn = qn - (fn_u64 as usize);
                                        let rem_l = flush_cap - fn_u64;
                                        let max_ft = if fn_u64 == 0 {
                                            0
                                        } else {
                                            rem_l
                                                .checked_div(fli)
                                                .unwrap_or(0)
                                                .min(qt as u64)
                                                .min(max_tb_cap)
                                        };
                                        let lo_ft = if !has_page_floats
                                            && !has_cont
                                            && caps[s].len() == 1
                                        {
                                            max_ft
                                        } else {
                                            0
                                        };
                                        for ft_u64 in lo_ft..=max_ft {
                                            let rt = qt - (ft_u64 as usize);
                                            let tail = dp_i[(next_s * i_nl + rn) * i_tl + rt];
                                            if tail[0] == HEUR_INF && tail[1] == HEUR_INF {
                                                continue;
                                            }
                                            let used = (fn_u64 as usize)
                                                + ((ft_u64.saturating_mul(fli)) as usize);
                                            let sl_tbl = &min_slack_cost_by_used[s];
                                            let sl_c = if !has_cont {
                                                sl_tbl[used.min(max_cap_side[s] as usize)]
                                            } else {
                                                let u_hi = used
                                                    .saturating_add(max_cont as usize)
                                                    .min(max_cap_side[s] as usize);
                                                let u_lo = used.min(u_hi);
                                                if caps[s].len() == 1 {
                                                    sl_tbl[u_hi]
                                                } else {
                                                    sl_tbl[u_lo..=u_hi]
                                                        .iter()
                                                        .copied()
                                                        .min()
                                                        .unwrap_or(0)
                                                }
                                            };
                                            let n_p = if rn > 0 {
                                                let base_n = if fn_u64 == 0 {
                                                    note_defer_pen
                                                } else {
                                                    split_pen
                                                };
                                                let s_p = if qn > 1 && (fn_u64 == 1 || rn == 1) {
                                                    single_pen
                                                } else {
                                                    0
                                                };
                                                base_n
                                                    .checked_add(s_p)
                                                    .ok_or(FlowError::ArithmeticOverflow)?
                                            } else {
                                                0
                                            };
                                            let t_p = (rt as u128)
                                                .checked_mul(float_defer_pen)
                                                .ok_or(FlowError::ArithmeticOverflow)?;
                                            let step_c = page_base
                                                .checked_add(sl_c)
                                                .and_then(|v| v.checked_add(n_p))
                                                .and_then(|v| v.checked_add(t_p))
                                                .ok_or(FlowError::ArithmeticOverflow)?;
                                            let step_c = if ft_u64 == 0 && has_page_floats {
                                                step_c.saturating_sub(page_float_credit)
                                            } else {
                                                step_c
                                            };
                                            for ex in 0..2_usize {
                                                if tail[ex] != HEUR_INF {
                                                    let cand = step_c
                                                        .saturating_add(tail[ex])
                                                        .min(HEUR_INF - 1);
                                                    if cand < best[ex] {
                                                        best[ex] = cand;
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    dp_i[cur_idx] = best;
                                }
                            }
                        }
                    }
                    if need_n_ov || need_t_ov {
                        let i_n_ov = i_nl - 1;
                        let i_t_ov = i_tl - 1;
                        for _ in 0..2 {
                            for s in 0..2_usize {
                                let next_s = 1 - s;
                                let page_base = base_by_side[s];
                                let flush_cap = u64::from(max_cap_side[s]);
                                let max_dn = max_note_cap.min(flush_cap) as usize;
                                let max_dt = flush_cap.checked_div(fli).unwrap_or(0).min(max_tb_cap)
                                    as usize;
                                for qn in start_qn..i_nl {
                                    let is_n_ov = need_n_ov && qn == i_n_ov;
                                    for qt in 0..i_tl {
                                        let is_t_ov = need_t_ov && qt == i_t_ov;
                                        if !is_n_ov && !is_t_ov {
                                            continue;
                                        }
                                        let lo_rn = qn.saturating_sub(max_dn);
                                        let lo_rt = qt.saturating_sub(max_dt);
                                        let cur_idx = (s * i_nl + qn) * i_tl + qt;
                                        let mut best = dp_i[cur_idx];
                                        for rn in lo_rn..=qn {
                                            let n_p = if rn > 0 { note_defer_pen } else { 0 };
                                            for rt in lo_rt..=qt {
                                                let tail = dp_i[(next_s * i_nl + rn) * i_tl + rt];
                                                if tail[0] == HEUR_INF && tail[1] == HEUR_INF {
                                                    continue;
                                                }
                                                let t_p = (rt as u128)
                                                    .checked_mul(float_defer_pen)
                                                    .ok_or(FlowError::ArithmeticOverflow)?;
                                                let step_c = page_base
                                                    .checked_add(n_p)
                                                    .and_then(|v| v.checked_add(t_p))
                                                    .ok_or(FlowError::ArithmeticOverflow)?;
                                                for ex in 0..2_usize {
                                                    if tail[ex] != HEUR_INF {
                                                        let cand = step_c
                                                            .saturating_add(tail[ex])
                                                            .min(HEUR_INF - 1);
                                                        if cand < best[ex] {
                                                            best[ex] = cand;
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                        dp_i[cur_idx] = best;
                                    }
                                }
                            }
                        }
                    }
                }

                for (s, tail_slot) in row_min_tail[i].iter_mut().enumerate() {
                    let s_off = s * i_nl * i_tl;
                    let mut mn = HEUR_INF;
                    for cell in &dp_i[s_off..s_off + i_nl * i_tl] {
                        let v = cell[0].min(cell[1]);
                        if v < mn {
                            mn = v;
                        }
                    }
                    *tail_slot = mn;
                }
            }

            let sb = ChapterSideBound {
                entry_exits: [
                    [
                        (dp[0][0] != HEUR_INF).then_some(dp[0][0]),
                        (dp[0][1] != HEUR_INF).then_some(dp[0][1]),
                    ],
                    [
                        (dp[1][0] != HEUR_INF).then_some(dp[1][0]),
                        (dp[1][1] != HEUR_INF).then_some(dp[1][1]),
                    ],
                ],
            };
            (HeurTable::U128(dp), sb)
        };

        let heur = Self {
            n_blocks: n,
            suffix_body_lines: sb,
            suffix_note_lines: sn,
            suffix_tb_floats: stb,
            suffix_page_floats: spf,
            page_float_credit,
            suffix_margin_floats: smf,
            suffix_greedy_pages: sgp,
            target_max_pages,
            max_cap,
            require_flush,
            row_offsets,
            row_n_len,
            row_t_len,
            dp_lb: dp_table,
            row_min_tail: row_min_tail.into_vec(),
        };

        let need_side_astar = !config.is_digit_sensitive()
            && (config.verso_slack_balance_weight > 0
                || has_cont
                || has_page_floats
                || has_deferrable_margin);

        Ok(ChapterTableBuilt {
            heur,
            dp_side_bound,
            need_side_astar,
        })
    }

    fn target_bounds_feasible(&self, idx: usize, page: u64) -> bool {
        for &(k, max_p) in &self.target_max_pages {
            if k < idx {
                continue;
            }
            let lines_needed =
                self.suffix_body_lines[idx].saturating_sub(self.suffix_body_lines[k + 1]);
            let greedy =
                self.suffix_greedy_pages[idx].saturating_sub(self.suffix_greedy_pages[k + 1]);
            let min_pages_inc = lines_needed.div_ceil(self.max_cap).max(greedy).max(1);
            let min_target_page = page.saturating_add(min_pages_inc.saturating_sub(1));
            if min_target_page > max_p {
                return false;
            }
        }
        true
    }

    fn queue_defer_units(waiting: u64, per_page_cap: u32) -> u128 {
        if per_page_cap == 0 || waiting <= u64::from(per_page_cap) {
            return 0;
        }
        let c = u128::from(per_page_cap);
        let w = u128::from(waiting);
        let k = (w - 1) / c;
        k * w - c * (k * (k + 1) / 2)
    }

    fn eval(
        &self,
        idx: usize,
        side: PageSide,
        waiting_notes: u64,
        waiting_floats: FloatQueueCounts,
        continuation_slots: u32,
        config: &PageModelConfig,
    ) -> Result<Option<u128>, FlowError> {
        let pair = self.eval_by_exit(
            idx,
            side,
            waiting_notes,
            waiting_floats,
            continuation_slots,
            config,
        )?;
        Ok(opt_min(pair[0], pair[1]))
    }

    fn eval_by_exit(
        &self,
        idx: usize,
        side: PageSide,
        waiting_notes: u64,
        waiting_floats: FloatQueueCounts,
        continuation_slots: u32,
        config: &PageModelConfig,
    ) -> Result<[Option<u128>; 2], FlowError> {
        let nl = self.row_n_len[idx] as usize;
        let tl = self.row_t_len[idx] as usize;
        let q_n = (waiting_notes as usize).min(nl - 1);
        let q_t = (waiting_floats.top.saturating_add(waiting_floats.bottom) as usize).min(tl - 1);
        let pair = match &self.dp_lb {
            HeurTable::U32 { dp0, dp1 } => {
                let cell = self.row_offsets[idx] + (side_index(side) * tl + q_t) * nl + q_n;
                let c0 = dp0[cell];
                let c1 = dp1[cell];
                [
                    if c0 >= HEUR_INF_U32 {
                        HEUR_INF
                    } else {
                        u128::from(c0)
                    },
                    if c1 >= HEUR_INF_U32 {
                        HEUR_INF
                    } else {
                        u128::from(c1)
                    },
                ]
            }
            HeurTable::U128(tbl) => {
                tbl[self.row_offsets[idx] + (side_index(side) * nl + q_n) * tl + q_t]
            }
        };
        let is_flushed = waiting_notes == 0 && waiting_floats.is_empty();
        if idx == self.n_blocks && (!self.require_flush || is_flushed) {
            return Ok([
                (pair[0] != HEUR_INF).then_some(pair[0]),
                (pair[1] != HEUR_INF).then_some(pair[1]),
            ]);
        }
        if pair[0] == HEUR_INF && pair[1] == HEUR_INF {
            return Ok([None, None]);
        }

        let rem_body = self.suffix_body_lines[idx];
        let greedy_body = u128::from(self.suffix_greedy_pages[idx]);
        let min_pages: u128;
        let mut extra_lb: u128 = 0;

        if self.require_flush {
            let req_notes = waiting_notes.saturating_add(self.suffix_note_lines[idx]);
            let req_tb = waiting_floats
                .top
                .saturating_add(waiting_floats.bottom)
                .saturating_add(self.suffix_tb_floats[idx]);
            let req_page = waiting_floats
                .page
                .saturating_add(self.suffix_page_floats[idx]);
            let req_margin = waiting_floats
                .margin
                .saturating_add(self.suffix_margin_floats[idx]);

            if req_notes > 0 && config.max_note_lines_per_page == 0 {
                return Ok([None, None]);
            }
            if req_page > 0 && !config.allow_float_only_pages {
                return Ok([None, None]);
            }
            if req_tb > 0 && (config.max_floats_per_page == 0 || config.float_lines_per_item == 0) {
                return Ok([None, None]);
            }
            if req_margin > 0 && config.max_margin_floats_per_page == 0 {
                return Ok([None, None]);
            }

            let tb_lines = u128::from(req_tb) * u128::from(config.float_lines_per_item);
            let total_lines = u128::from(continuation_slots)
                + u128::from(rem_body)
                + u128::from(req_notes)
                + tb_lines;
            let p_lines = total_lines.div_ceil(u128::from(self.max_cap));
            let p_notes = if req_notes > 0 {
                u128::from(req_notes).div_ceil(u128::from(config.max_note_lines_per_page))
            } else {
                0
            };
            let p_tb = if req_tb > 0 {
                u128::from(req_tb).div_ceil(u128::from(config.max_floats_per_page))
            } else {
                0
            };
            let p_margin = if req_margin > 0 {
                u128::from(req_margin).div_ceil(u128::from(config.max_margin_floats_per_page))
            } else {
                0
            };
            let p_body_tb = (u128::from(rem_body) + tb_lines).div_ceil(u128::from(self.max_cap));
            let p_non_page = p_body_tb
                .max(greedy_body)
                .max(p_tb)
                .max(p_margin)
                .max(u128::from(idx < self.n_blocks));
            let p_combined = u128::from(req_page) + p_non_page;
            min_pages = p_lines.max(p_notes).max(p_combined).max(1);

            if config.float_defer_penalty > 0 {
                let d_page = Self::queue_defer_units(waiting_floats.page, 1);
                let d_tb = Self::queue_defer_units(
                    waiting_floats.top.saturating_add(waiting_floats.bottom),
                    config.max_floats_per_page,
                );
                let d_mar = Self::queue_defer_units(
                    waiting_floats.margin,
                    config.max_margin_floats_per_page,
                );
                let defer_units = d_page
                    .checked_add(d_tb)
                    .and_then(|v| v.checked_add(d_mar))
                    .ok_or(FlowError::ArithmeticOverflow)?;
                let defer_cost = defer_units
                    .checked_mul(u128::from(config.float_defer_penalty))
                    .ok_or(FlowError::ArithmeticOverflow)?;
                extra_lb = extra_lb
                    .checked_add(defer_cost)
                    .ok_or(FlowError::ArithmeticOverflow)?;
            }
            if waiting_notes > 0 && config.max_note_lines_per_page > 0 {
                let min_splits = u128::from(waiting_notes)
                    .div_ceil(u128::from(config.max_note_lines_per_page))
                    .saturating_sub(1);
                let min_note_pen =
                    u128::from(config.split_note_penalty.min(config.deferred_note_penalty));
                let note_lb = min_splits
                    .checked_mul(min_note_pen)
                    .ok_or(FlowError::ArithmeticOverflow)?;
                extra_lb = extra_lb
                    .checked_add(note_lb)
                    .ok_or(FlowError::ArithmeticOverflow)?;
            }
        } else {
            let total_lines = u128::from(continuation_slots) + u128::from(rem_body);
            min_pages = total_lines
                .div_ceil(u128::from(self.max_cap))
                .max(greedy_body)
                .max(u128::from(idx < self.n_blocks));
        }

        let recto_cnt = match side {
            PageSide::Recto => min_pages.div_ceil(2),
            PageSide::Verso => min_pages / 2,
        };
        let verso_cnt = min_pages - recto_cnt;

        let base_lb = min_pages
            .checked_mul(u128::from(config.base_page_cost))
            .ok_or(FlowError::ArithmeticOverflow)?;
        let r_lb = recto_cnt
            .checked_mul(u128::from(config.recto_page_cost))
            .ok_or(FlowError::ArithmeticOverflow)?;
        let v_lb = verso_cnt
            .checked_mul(u128::from(config.verso_page_cost))
            .ok_or(FlowError::ArithmeticOverflow)?;

        let queue_lb = base_lb
            .checked_add(r_lb)
            .and_then(|v| v.checked_add(v_lb))
            .and_then(|v| v.checked_add(extra_lb))
            .ok_or(FlowError::ArithmeticOverflow)?;
        let credit = u128::from(waiting_floats.page).saturating_mul(self.page_float_credit);
        Ok(pair.map(|p| (p != HEUR_INF).then_some(p.saturating_add(credit).max(queue_lb))))
    }
}

#[derive(Clone, Debug)]
struct ChapterSideBound {
    entry_exits: [[Option<u128>; 2]; 2],
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct SideDpState {
    idx: usize,
    side_idx: u8,
    waiting_note_lines: u64,
    note_tail_state: NoteTailState,
    waiting_floats: FloatQueueCounts,
    verso_slack_sp: Option<i64>,
    continuation_slots: u32,
}

impl SideDpState {
    fn is_flushed(self) -> bool {
        self.waiting_note_lines == 0 && self.waiting_floats.is_empty()
    }
}

fn greedy_upper_bound_side(
    args: &SideBoundArgs<'_>,
    entry_side: usize,
    scratch: &mut BoundedVec<EnumeratedPageStep>,
    fuel: &mut Fuel,
) -> Result<Option<u128>, FlowError> {
    let blocks = args.blocks;
    let config = args.config;
    let target_digits = args.target_digits;
    let require_flush = args.require_flush;
    let heuristic = args.heuristic;
    let n = blocks.len();
    let mut g = 0_u128;
    let mut st = SideDpState {
        idx: 0,
        side_idx: entry_side as u8,
        waiting_note_lines: 0,
        note_tail_state: NoteTailState::None,
        waiting_floats: FloatQueueCounts::ZERO,
        verso_slack_sp: None,
        continuation_slots: 0,
    };
    let max_iters = n.saturating_add(128);
    for _ in 0..max_iters {
        if st.idx == n && (!require_flush || st.is_flushed()) {
            return Ok(Some(g));
        }
        let dp_state = PageDpState {
            boundary: BoundaryState {
                page: if st.side_idx == 0 { 1 } else { 2 },
                waiting_note_lines: st.waiting_note_lines,
                note_tail_state: st.note_tail_state,
                waiting_floats: st.waiting_floats,
                verso_slack_sp: st.verso_slack_sp,
            },
            continuation_slots: st.continuation_slots,
        };
        while scratch.pop().is_some() {}
        let _ = enumerate_page_transitions_with_query(
            &TransitionQuery {
                blocks,
                start_block: st.idx,
                state: dp_state,
                config,
                target_digits,
                enforce_target_digits: false,
                remaining_budget: None,
                row_min_tail: None,
            },
            scratch,
            fuel,
        )?;
        let mut best: Option<(u128, u128, SideDpState)> = None;
        for tr in scratch.iter().copied() {
            let next_idx = tr.step.end_block;
            let ns = tr.next_state;
            let next_g = g
                .checked_add(tr.step.page_cost)
                .ok_or(FlowError::ArithmeticOverflow)?;
            let next_side = PageSide::from_page(ns.boundary.page);
            let next_st = SideDpState {
                idx: next_idx,
                side_idx: side_index(next_side) as u8,
                waiting_note_lines: ns.boundary.waiting_note_lines,
                note_tail_state: ns.boundary.note_tail_state,
                waiting_floats: ns.boundary.waiting_floats,
                verso_slack_sp: ns.boundary.verso_slack_sp,
                continuation_slots: ns.continuation_slots,
            };
            let Some(h) = heuristic.eval(
                next_idx,
                next_side,
                next_st.waiting_note_lines,
                next_st.waiting_floats,
                next_st.continuation_slots,
                config,
            )?
            else {
                continue;
            };
            let f = next_g.checked_add(h).ok_or(FlowError::ArithmeticOverflow)?;
            let cand = (f, next_g, next_st);
            if best.is_none_or(|b| cand < b) {
                best = Some(cand);
            }
        }
        let Some((_, next_g, next_st)) = best else {
            return Ok(None);
        };
        g = next_g;
        st = next_st;
    }
    Ok(None)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct SideKey {
    side_idx: u8,
    waiting_note_lines: u64,
    note_tail_state: NoteTailState,
    waiting_floats: FloatQueueCounts,
    verso_slack_sp: Option<i64>,
    continuation_slots: u32,
}

impl SideKey {
    fn is_flushed(self) -> bool {
        self.waiting_note_lines == 0 && self.waiting_floats.is_empty()
    }
}

#[derive(Clone, Copy, Debug)]
struct SideEntry {
    g: u128,
    span: u64,
    node_id: u32,
    closed: bool,
}

struct SideBoundArgs<'a> {
    blocks: &'a [FlowBlock],
    config: &'a PageModelConfig,
    target_digits: &'a BTreeMap<u32, u8>,
    require_flush: bool,
    heuristic: &'a ChapterHeuristic,
    dp_bound: &'a ChapterSideBound,
}

#[derive(Clone, Debug)]
struct SideEntryCursor {
    cap: Option<u128>,
    min_pruned_f: Option<u128>,
    min_dropped_alt_span_f: Option<u128>,
    heap: BinaryHeap<Reverse<(u128, u64, usize, SideKey)>>,
    layers: Vec<BTreeMap<SideKey, SideEntry>>,
    nodes: Vec<EdgeNode>,
    goals: Vec<(u64, u128, u32, SideKey)>,
    first_goal_cost: Option<u128>,
}

#[derive(Clone, Debug)]
struct SideBoundCursor {
    build_transfers: bool,
    dp_bound: ChapterSideBound,
    entry_exits: [[Option<u128>; 2]; 2],
    out_transfers: [Option<ChapterTransfer>; 2],
    entry_s: usize,
    active: Option<Box<SideEntryCursor>>,
}

impl SideBoundCursor {
    fn new(build_transfers: bool, dp_bound: ChapterSideBound) -> Self {
        Self {
            build_transfers,
            dp_bound,
            entry_exits: [[None; 2]; 2],
            out_transfers: [None, None],
            entry_s: 0,
            active: None,
        }
    }

    fn finalize_entry(
        &mut self,
        entry_s: usize,
        active: SideEntryCursor,
        config: &PageModelConfig,
    ) -> Result<(), FlowError> {
        if self.build_transfers
            && let Some(opt_c) = active.first_goal_cost
        {
            let safe_cap = opt_min(
                active.cap,
                active.min_dropped_alt_span_f.map(|v| v.saturating_sub(1)),
            );
            let enough = match safe_cap {
                None => true,
                Some(sc) => sc >= opt_c,
            };
            if enough {
                let base_entry_page = if entry_s == 0 { 1_u64 } else { 2_u64 };
                let mut exits: BTreeMap<ExitKey, ExitEntry> = BTreeMap::new();
                for (span, cost, node_id, end_sk) in active.goals {
                    if exceeds_cap(cost, safe_cap) {
                        continue;
                    }
                    let mut pages = reconstruct_front_steps(&active.nodes, node_id);
                    let mut cur_p = base_entry_page;
                    for p in &mut pages {
                        let next_p = cur_p.checked_add(1).ok_or(FlowError::ArithmeticOverflow)?;
                        p.page = cur_p;
                        p.boundary_in.page = cur_p;
                        p.boundary_out.page = next_p;
                        cur_p = next_p;
                    }
                    let break_ends: Vec<usize> = pages.iter().map(|p| p.end_block).collect();
                    let (min_sl, max_sl) = slack_bounds_sp(&pages, config.line_height_sp)?;
                    let exit_key = (span, end_sk.verso_slack_sp);
                    let replace = match exits.get(&exit_key) {
                        None => true,
                        Some(cur) => (cost, &break_ends) < (cur.cost, &cur.break_ends),
                    };
                    if replace {
                        exits.insert(
                            exit_key,
                            ExitEntry {
                                cost,
                                break_ends,
                                pages,
                                exit_state: PageDpState {
                                    boundary: BoundaryState {
                                        page: cur_p,
                                        waiting_note_lines: end_sk.waiting_note_lines,
                                        note_tail_state: end_sk.note_tail_state,
                                        waiting_floats: end_sk.waiting_floats,
                                        verso_slack_sp: end_sk.verso_slack_sp,
                                    },
                                    continuation_slots: end_sk.continuation_slots,
                                },
                                min_slack_sp: min_sl,
                                max_slack_sp: max_sl,
                            },
                        );
                    }
                }
                if !exits.is_empty() {
                    let pc = ExitCap::from_opt(safe_cap);
                    self.out_transfers[entry_s] = Some(ChapterTransfer {
                        base_entry_page,
                        exits,
                        proved_caps: [pc, pc],
                    });
                }
            }
        }

        for (ex, slot) in self.entry_exits[entry_s].iter_mut().enumerate() {
            let dp_lb_ex = self.dp_bound.entry_exits[entry_s][ex];
            if slot.is_none() {
                *slot = match (active.min_pruned_f, dp_lb_ex) {
                    (Some(mpf), Some(dlb)) => Some(mpf.max(dlb)),
                    (Some(mpf), None) => Some(mpf),
                    (None, _) => None,
                };
            } else if let (Some(found), Some(mpf)) = (*slot, active.min_pruned_f)
                && mpf < found
            {
                *slot = Some(dp_lb_ex.map_or(mpf, |dlb| mpf.max(dlb)));
            }
        }
        Ok(())
    }

    fn step_once(
        &mut self,
        ctx: &ChapterStepCtx<'_>,
        scratch: &mut BoundedVec<EnumeratedPageStep>,
        fuel: &mut Fuel,
    ) -> Result<bool, FlowError> {
        let blocks = ctx.blocks;
        let config = ctx.config;
        let target_digits = ctx.target_digits;
        let require_flush = ctx.require_flush;
        let heuristic = ctx.heuristic;
        let n = blocks.len();
        while self.entry_s < 2 {
            let entry_s = self.entry_s;
            if self.active.is_none() {
                let entry_side = if entry_s == 0 {
                    PageSide::Recto
                } else {
                    PageSide::Verso
                };
                let Some(h0) =
                    heuristic.eval(0, entry_side, 0, FloatQueueCounts::ZERO, 0, config)?
                else {
                    self.entry_s += 1;
                    continue;
                };
                let sb_args = SideBoundArgs {
                    blocks,
                    config,
                    target_digits,
                    require_flush,
                    heuristic,
                    dp_bound: &self.dp_bound,
                };
                let greedy_ub = greedy_upper_bound_side(&sb_args, entry_s, scratch, fuel)?;
                fuel.reserve(
                    n.saturating_add(1)
                        .saturating_mul(core::mem::size_of::<BTreeMap<SideKey, SideEntry>>()),
                )?;
                let mut layers: Vec<BTreeMap<SideKey, SideEntry>> = vec![BTreeMap::new(); n + 1];
                let start = SideKey {
                    side_idx: entry_s as u8,
                    waiting_note_lines: 0,
                    note_tail_state: NoteTailState::None,
                    waiting_floats: FloatQueueCounts::ZERO,
                    verso_slack_sp: None,
                    continuation_slots: 0,
                };
                reserve_map_entry::<SideKey, SideEntry>(fuel)?;
                layers[0].insert(
                    start,
                    SideEntry {
                        g: 0,
                        span: 0,
                        node_id: u32::MAX,
                        closed: false,
                    },
                );
                let mut heap = BinaryHeap::new();
                heap.push(Reverse((h0, 0, n, start)));
                self.active = Some(Box::new(SideEntryCursor {
                    cap: greedy_ub,
                    min_pruned_f: None,
                    min_dropped_alt_span_f: None,
                    heap,
                    layers,
                    nodes: Vec::new(),
                    goals: Vec::new(),
                    first_goal_cost: None,
                }));
            }

            let mut entry_finished = false;
            let mut did_step = false;
            if let Some(active) = self.active.as_mut() {
                while let Some(Reverse((f_cost, _span_ord, rev_idx, st))) = active.heap.pop() {
                    let idx = n - rev_idx;
                    if exceeds_cap(f_cost, active.cap) {
                        active.min_pruned_f = opt_min(active.min_pruned_f, Some(f_cost));
                        entry_finished = true;
                        break;
                    }
                    let Some(entry) = active.layers[idx].get_mut(&st) else {
                        continue;
                    };
                    if entry.closed {
                        continue;
                    }
                    entry.closed = true;
                    did_step = true;
                    let g = entry.g;
                    let cur_span = entry.span;
                    let cur_node = entry.node_id;

                    if idx == n && (!require_flush || st.is_flushed()) {
                        let ex = st.side_idx as usize;
                        if self.entry_exits[entry_s][ex].is_none() {
                            self.entry_exits[entry_s][ex] = Some(g);
                        }
                        if active.first_goal_cost.is_none() {
                            active.first_goal_cost = Some(g);
                            active.cap = opt_min(active.cap, Some(g));
                        }
                        if self.build_transfers && cur_span > 0 {
                            active.goals.push((cur_span, g, cur_node, st));
                        }
                        if (self.entry_exits[entry_s][0].is_some()
                            && self.entry_exits[entry_s][1].is_some()
                            && !self.build_transfers)
                            || active.heap.is_empty()
                        {
                            entry_finished = true;
                        }
                        break;
                    }

                    let dp_state = PageDpState {
                        boundary: BoundaryState {
                            page: if st.side_idx == 0 { 1 } else { 2 },
                            waiting_note_lines: st.waiting_note_lines,
                            note_tail_state: st.note_tail_state,
                            waiting_floats: st.waiting_floats,
                            verso_slack_sp: st.verso_slack_sp,
                        },
                        continuation_slots: st.continuation_slots,
                    };
                    while scratch.pop().is_some() {}
                    let pruned = enumerate_page_transitions_with_query(
                        &TransitionQuery {
                            blocks,
                            start_block: idx,
                            state: dp_state,
                            config,
                            target_digits,
                            enforce_target_digits: false,
                            remaining_budget: active.cap.map(|c| c.saturating_sub(g)),
                            row_min_tail: Some(&heuristic.row_min_tail),
                        },
                        scratch,
                        fuel,
                    )?;
                    if pruned && let Some(c) = active.cap {
                        active.min_pruned_f =
                            opt_min(active.min_pruned_f, Some(c.saturating_add(1)));
                    }

                    for tr in scratch.iter().copied() {
                        let next_idx = tr.step.end_block;
                        let ns = tr.next_state;
                        let next_side = PageSide::from_page(ns.boundary.page);
                        let next_st = SideKey {
                            side_idx: side_index(next_side) as u8,
                            waiting_note_lines: ns.boundary.waiting_note_lines,
                            note_tail_state: ns.boundary.note_tail_state,
                            waiting_floats: ns.boundary.waiting_floats,
                            verso_slack_sp: ns.boundary.verso_slack_sp,
                            continuation_slots: ns.continuation_slots,
                        };
                        let next_g = g
                            .checked_add(tr.step.page_cost)
                            .ok_or(FlowError::ArithmeticOverflow)?;
                        let next_span = cur_span
                            .checked_add(1)
                            .ok_or(FlowError::ArithmeticOverflow)?;
                        let Some(nh) = heuristic.eval(
                            next_idx,
                            next_side,
                            next_st.waiting_note_lines,
                            next_st.waiting_floats,
                            next_st.continuation_slots,
                            config,
                        )?
                        else {
                            continue;
                        };
                        let nf = next_g
                            .checked_add(nh)
                            .ok_or(FlowError::ArithmeticOverflow)?;
                        if exceeds_cap(nf, active.cap) {
                            active.min_pruned_f = opt_min(active.min_pruned_f, Some(nf));
                            continue;
                        }

                        let existing = active.layers[next_idx].get(&next_st).copied();
                        if let Some(ex_e) = existing {
                            if ex_e.closed {
                                if self.build_transfers && next_span != ex_e.span {
                                    active.min_dropped_alt_span_f =
                                        opt_min(active.min_dropped_alt_span_f, Some(nf));
                                }
                                continue;
                            }
                            if next_g < ex_e.g {
                                if self.build_transfers && next_span != ex_e.span {
                                    let old_f = ex_e
                                        .g
                                        .checked_add(nh)
                                        .ok_or(FlowError::ArithmeticOverflow)?;
                                    active.min_dropped_alt_span_f =
                                        opt_min(active.min_dropped_alt_span_f, Some(old_f));
                                }
                            } else if next_g > ex_e.g {
                                if self.build_transfers && next_span != ex_e.span {
                                    active.min_dropped_alt_span_f =
                                        opt_min(active.min_dropped_alt_span_f, Some(nf));
                                }
                                continue;
                            } else {
                                if self.build_transfers && next_span != ex_e.span {
                                    active.min_dropped_alt_span_f =
                                        opt_min(active.min_dropped_alt_span_f, Some(nf));
                                }
                                if !self.build_transfers {
                                    continue;
                                }
                                let mut cand_b = reconstruct_front_breaks(&active.nodes, cur_node);
                                cand_b.push(tr.step.end_block);
                                let cur_b = reconstruct_front_breaks(&active.nodes, ex_e.node_id);
                                if cand_b >= cur_b {
                                    continue;
                                }
                            }
                        } else {
                            reserve_map_entry::<SideKey, SideEntry>(fuel)?;
                        }

                        let new_id = if self.build_transfers {
                            fuel.reserve(core::mem::size_of::<EdgeNode>())?;
                            let id = active.nodes.len() as u32;
                            active.nodes.push(EdgeNode {
                                prev_node: cur_node,
                                step: tr.step,
                            });
                            id
                        } else {
                            u32::MAX
                        };
                        active.layers[next_idx].insert(
                            next_st,
                            SideEntry {
                                g: next_g,
                                span: next_span,
                                node_id: new_id,
                                closed: false,
                            },
                        );
                        active
                            .heap
                            .push(Reverse((nf, next_span, n - next_idx, next_st)));
                    }
                    if active.heap.is_empty() {
                        entry_finished = true;
                    }
                    break;
                }
                if !did_step {
                    entry_finished = true;
                }
            }

            if entry_finished {
                if let Some(active) = self.active.take() {
                    self.finalize_entry(entry_s, *active, config)?;
                }
                self.entry_s += 1;
            }
            if did_step || self.entry_s >= 2 {
                return Ok(self.entry_s >= 2);
            }
        }
        Ok(true)
    }

    fn finish(self) -> (ChapterSideBound, [Option<ChapterTransfer>; 2]) {
        (
            ChapterSideBound {
                entry_exits: self.entry_exits,
            },
            self.out_transfers,
        )
    }
}

fn solve_side_bound_forward(
    args: &SideBoundArgs<'_>,
    build_transfers: bool,
    scratch: &mut BoundedVec<EnumeratedPageStep>,
    fuel: &mut Fuel,
) -> Result<(ChapterSideBound, [Option<ChapterTransfer>; 2]), FlowError> {
    let mut cursor = SideBoundCursor::new(build_transfers, args.dp_bound.clone());
    let ctx = ChapterStepCtx {
        blocks: args.blocks,
        config: args.config,
        target_digits: args.target_digits,
        require_flush: args.require_flush,
        heuristic: args.heuristic,
    };
    while !cursor.step_once(&ctx, scratch, fuel)? {}
    Ok(cursor.finish())
}

fn greedy_upper_bound_page(
    spec: &ChapterDpSpec<'_>,
    scratch: &mut BoundedVec<EnumeratedPageStep>,
    fuel: &mut Fuel,
) -> Result<Option<u128>, FlowError> {
    let blocks = spec.blocks;
    let n = blocks.len();
    let mut i = 0_usize;
    let mut g = 0_u128;
    let mut st = PageDpState {
        boundary: BoundaryState {
            page: spec.entry_page,
            waiting_note_lines: 0,
            note_tail_state: NoteTailState::None,
            waiting_floats: FloatQueueCounts::ZERO,
            verso_slack_sp: spec.entry_verso_slack,
        },
        continuation_slots: 0,
    };
    let max_iters = n.saturating_add(128);
    for _ in 0..max_iters {
        if i == n && (!spec.require_flush || st.boundary.is_flushed()) {
            let ex = side_index(PageSide::from_page(st.boundary.page));
            return Ok(spec.exit_caps[ex].allows(g).then_some(g));
        }
        if st.boundary.page == u64::MAX {
            return Ok(None);
        }
        let rem_budget = match (spec.exit_caps[0], spec.exit_caps[1]) {
            (ExitCap::Unbounded, _) | (_, ExitCap::Unbounded) => None,
            (ExitCap::Bounded(a), ExitCap::Bounded(b)) => Some(a.max(b).saturating_sub(g)),
            (ExitCap::Bounded(a), ExitCap::Impossible) => Some(a.saturating_sub(g)),
            (ExitCap::Impossible, ExitCap::Bounded(b)) => Some(b.saturating_sub(g)),
            (ExitCap::Impossible, ExitCap::Impossible) => return Ok(None),
        };
        while scratch.pop().is_some() {}
        let _ = enumerate_page_transitions_with_query(
            &TransitionQuery {
                blocks,
                start_block: i,
                state: st,
                config: spec.config,
                target_digits: spec.target_digits,
                enforce_target_digits: true,
                remaining_budget: rem_budget,
                row_min_tail: Some(&spec.heuristic.row_min_tail),
            },
            scratch,
            fuel,
        )?;
        let mut best: Option<(u128, u128, usize, PageDpState)> = None;
        for tr in scratch.iter().copied() {
            let next_idx = tr.step.end_block;
            let ns = tr.next_state;
            if !spec
                .heuristic
                .target_bounds_feasible(next_idx, ns.boundary.page)
            {
                continue;
            }
            let next_g = g
                .checked_add(tr.step.page_cost)
                .ok_or(FlowError::ArithmeticOverflow)?;
            let next_h = spec.heuristic.eval_by_exit(
                next_idx,
                PageSide::from_page(ns.boundary.page),
                ns.boundary.waiting_note_lines,
                ns.boundary.waiting_floats,
                ns.continuation_slots,
                spec.config,
            )?;
            let Some(f) = eval_capped_f(next_g, next_h, spec.exit_caps)? else {
                continue;
            };
            let cand = (f, next_g, next_idx, ns);
            if best.is_none_or(|b| cand < b) {
                best = Some(cand);
            }
        }
        let Some((_, next_g, next_idx, next_st)) = best else {
            return Ok(None);
        };
        g = next_g;
        i = next_idx;
        st = next_st;
    }
    Ok(None)
}

fn chapter_max_possible_span(blocks: &[FlowBlock], config: &PageModelConfig) -> u64 {
    let mut span: u64 = blocks.len() as u64;
    for blk in blocks {
        if config.max_note_lines_per_page > 0 {
            span = span.saturating_add(u64::from(blk.note_lines));
        }
        if config.allow_float_only_pages {
            span = span.saturating_add(blk.floats.page);
        }
        if config.max_floats_per_page > 0 && config.float_lines_per_item > 0 {
            span = span.saturating_add(blk.floats.top.saturating_add(blk.floats.bottom));
        }
        if config.max_margin_floats_per_page > 0 {
            span = span.saturating_add(blk.floats.margin);
        }
    }
    span.max(1)
}

type BoundTables = BTreeMap<SideBoundKey, Arc<ChapterHeuristic>>;

#[derive(Clone, Debug)]
struct ChapterRuntime {
    input: ChapterInput,
    relevant_targets: Vec<(u32, [u8; 6])>,
    has_targets: bool,
    max_possible_span: u64,
    class_cache: BTreeMap<ClassCacheKey, ChapterTransfer>,
    exact_cache: BTreeMap<ExactCacheKey, ChapterTransfer>,
    side_bounds: BTreeMap<SideBoundKey, ChapterSideBound>,
    heuristics: BoundTables,
    suffix: Option<(usize, BoundTables)>,
    prices: width::Prices,
    min_pages_1d_cache: BTreeMap<(bool, LocalTargetSig), Option<u64>>,
}

fn missing_bound() -> FlowError {
    FlowError::InvalidInput("missing chapter bound".to_string())
}

fn map_heap_bytes<K, V>(map: &BTreeMap<K, V>) -> usize {
    const ENTRIES: usize = 11;
    const LEAST: usize = 5;
    const LINKS: usize = (ENTRIES + 3) * size_of::<usize>();
    if map.is_empty() {
        return 0;
    }
    let nodes = 1 + map.len() / LEAST;
    nodes * (ENTRIES * (size_of::<K>() + size_of::<V>()) + LINKS)
}

fn transfers_heap_bytes<'a>(transfers: impl Iterator<Item = &'a ChapterTransfer>) -> usize {
    transfers
        .map(|transfer| {
            let exits = transfer.exits.values();
            map_heap_bytes(&transfer.exits)
                + exits
                    .map(|e| size_of_val(&e.break_ends[..]) + size_of_val(&e.pages[..]))
                    .sum::<usize>()
        })
        .sum()
}

impl ChapterRuntime {
    fn bound_bytes(&self) -> usize {
        let keys = self.side_bounds.keys().chain(self.heuristics.keys());
        map_heap_bytes(&self.side_bounds)
            + map_heap_bytes(&self.heuristics)
            + keys.map(|k| size_of_val(&k.2[..])).sum::<usize>()
    }

    fn min_pages_heap_bytes(&self) -> usize {
        let keys = self.min_pages_1d_cache.keys();
        map_heap_bytes(&self.min_pages_1d_cache)
            + keys.map(|(_, sig)| size_of_val(&sig[..])).sum::<usize>()
    }

    fn heap_bytes(&self) -> usize {
        let input = &self.input;
        let signatures = self
            .class_cache
            .keys()
            .map(|key| &key.4)
            .chain(self.exact_cache.keys().map(|key| &key.3));
        input.island_id.len()
            + input.chapter_ref.len()
            + size_of_val(&input.blocks[..])
            + input
                .blocks
                .iter()
                .map(|b| size_of_val(&b.cross_refs[..]))
                .sum::<usize>()
            + size_of_val(&self.relevant_targets[..])
            + map_heap_bytes(&self.class_cache)
            + transfers_heap_bytes(self.class_cache.values())
            + map_heap_bytes(&self.exact_cache)
            + transfers_heap_bytes(self.exact_cache.values())
            + self.bound_bytes()
            + signatures.map(|sig| size_of_val(&sig[..])).sum::<usize>()
            + self.prices.bytes()
            + self.min_pages_heap_bytes()
    }

    fn from_input(input: ChapterInput, config: &PageModelConfig) -> Self {
        let mut rt = Self {
            input,
            relevant_targets: Vec::new(),
            has_targets: false,
            max_possible_span: 1,
            class_cache: BTreeMap::new(),
            exact_cache: BTreeMap::new(),
            side_bounds: BTreeMap::new(),
            heuristics: BTreeMap::new(),
            suffix: None,
            prices: width::Prices::default(),
            min_pages_1d_cache: BTreeMap::new(),
        };
        rt.refresh_metadata(config);
        rt
    }

    fn refresh_metadata(&mut self, config: &PageModelConfig) {
        let mut set = BTreeMap::new();
        self.has_targets = false;
        for blk in &self.input.blocks {
            if let Some(tid) = blk.target_id {
                set.insert(tid, [1, 2, 3, 4, 5, 6]);
                self.has_targets = true;
            }
            for xref in &blk.cross_refs {
                let bucket = set.entry(xref.target_id).or_insert([1; 6]);
                for d in (0..6).rev() {
                    let same = (0..d).find(|&k| {
                        bucket[k] == bucket[d]
                            && xref.extra_lines_by_digits[k] == xref.extra_lines_by_digits[d]
                    });
                    bucket[d] = same.map_or(d as u8 + 1, |k| k as u8 + 1);
                }
            }
        }
        self.relevant_targets = set.into_iter().collect();
        self.max_possible_span = chapter_max_possible_span(&self.input.blocks, config);
    }

    fn local_signature(&self, target_digits: &BTreeMap<u32, u8>) -> Vec<(u32, u8)> {
        self.relevant_targets
            .iter()
            .map(|&(tid, buckets)| {
                let d = target_digits.get(&tid).copied().unwrap_or(1);
                (tid, buckets.get(usize::from(d - 1)).copied().unwrap_or(d))
            })
            .collect()
    }

    fn is_class_eligible(&self, config: &PageModelConfig, entry_page: u64) -> bool {
        if self.has_targets {
            return false;
        }
        if !config.is_digit_sensitive() {
            return true;
        }
        let d = digits_base10(entry_page);
        if d > 6 {
            return false;
        }
        let Some(next_border) = pow10_u64(d) else {
            return false;
        };
        entry_page.saturating_add(self.max_possible_span.saturating_sub(1)) < next_border
    }
}

#[derive(Clone, Debug)]
struct SavedChapterCaches {
    relevant_targets: Vec<(u32, [u8; 6])>,
    has_targets: bool,
    max_possible_span: u64,
    class_cache: BTreeMap<ClassCacheKey, ChapterTransfer>,
    exact_cache: BTreeMap<ExactCacheKey, ChapterTransfer>,
    side_bounds: BTreeMap<SideBoundKey, ChapterSideBound>,
    heuristics: BoundTables,
    suffix: Option<(usize, BoundTables)>,
    prices: width::Prices,
    min_pages_1d_cache: BTreeMap<(bool, LocalTargetSig), Option<u64>>,
}

impl SavedChapterCaches {
    fn take_from(ch: &mut ChapterRuntime) -> Self {
        Self {
            relevant_targets: ch.relevant_targets.clone(),
            has_targets: ch.has_targets,
            max_possible_span: ch.max_possible_span,
            class_cache: core::mem::take(&mut ch.class_cache),
            exact_cache: core::mem::take(&mut ch.exact_cache),
            side_bounds: core::mem::take(&mut ch.side_bounds),
            heuristics: core::mem::take(&mut ch.heuristics),
            suffix: ch.suffix.take(),
            prices: core::mem::take(&mut ch.prices),
            min_pages_1d_cache: core::mem::take(&mut ch.min_pages_1d_cache),
        }
    }

    fn restore_to(self, ch: &mut ChapterRuntime) {
        ch.relevant_targets = self.relevant_targets;
        ch.has_targets = self.has_targets;
        ch.max_possible_span = self.max_possible_span;
        ch.class_cache = self.class_cache;
        ch.exact_cache = self.exact_cache;
        ch.side_bounds = self.side_bounds;
        ch.heuristics = self.heuristics;
        ch.suffix = self.suffix;
        ch.prices = self.prices;
        ch.min_pages_1d_cache = self.min_pages_1d_cache;
    }
}

#[derive(Clone, Debug)]
enum UndoAction {
    Block {
        chapter_idx: usize,
        block_idx: usize,
        old_block: FlowBlock,
    },
    Config {
        old_config: PageModelConfig,
    },
    ChapterMove {
        from_idx: usize,
        to_idx: usize,
    },
}

#[derive(Clone, Debug)]
struct ChapterDpCursor {
    n_blocks: usize,
    entry_page: u64,
    require_flush: bool,
    exit_caps: [ExitCap; 2],
    desired_slack: Option<u128>,
    heap: BinaryHeap<Reverse<(u128, u64, usize, PageDpState)>>,
    layers: Vec<BTreeMap<PageDpState, (u128, u32, bool)>>,
    nodes: Vec<EdgeNode>,
    goals: BTreeMap<PageDpState, (u128, u32)>,
    best_goal_cost: Option<u128>,
    steps_done: usize,
}

struct ChapterDpSpec<'a> {
    blocks: &'a [FlowBlock],
    entry_page: u64,
    entry_verso_slack: Option<i64>,
    require_flush: bool,
    has_targets: bool,
    config: &'a PageModelConfig,
    target_digits: &'a BTreeMap<u32, u8>,
    heuristic: &'a ChapterHeuristic,
    exit_caps: [ExitCap; 2],
    desired_slack: Option<u128>,
}

fn eval_capped_f(
    g: u128,
    h_pair: [Option<u128>; 2],
    caps: [ExitCap; 2],
) -> Result<Option<u128>, FlowError> {
    let mut best_f: Option<u128> = None;
    for ex in 0..2_usize {
        let Some(h_ex) = h_pair[ex] else {
            continue;
        };
        let f_ex = g.checked_add(h_ex).ok_or(FlowError::ArithmeticOverflow)?;
        if caps[ex].allows(f_ex) {
            best_f = opt_min(best_f, Some(f_ex));
        }
    }
    Ok(best_f)
}

struct ColdProbeArgs<'a> {
    assignment: &'a BTreeMap<u32, u8>,
    book_lb: &'a [[Option<u128>; 2]],
    bounds_maps: &'a [BTreeMap<SideBoundKey, ChapterSideBound>],
    heur_maps: &'a [BTreeMap<(bool, LocalTargetSig), ChapterHeuristic>],
    upper_bound: Option<u128>,
}

struct ColdSolveArgs<'a> {
    assignment: &'a BTreeMap<u32, u8>,
    bounds_maps: &'a [BTreeMap<SideBoundKey, ChapterSideBound>],
    heur_maps: &'a [BTreeMap<(bool, LocalTargetSig), ChapterHeuristic>],
    book_lb: &'a [[Option<u128>; 2]],
    upper_bound: Option<u128>,
}

/// Only the facing page can observe a difference of incoming slack. The reverse
/// triangle inequality bounds its largest possible effect, including at a chapter cut.
fn dominates_spread(
    config: &PageModelConfig,
    cost: u128,
    slack: i64,
    other: u128,
    other_slack: i64,
) -> bool {
    cost < other
        && config.line_height_sp.0 > 0
        && u128::from(
            slack
                .abs_diff(other_slack)
                .div_ceil(config.line_height_sp.0 as u64),
        ) * u128::from(config.verso_slack_balance_weight)
            < other - cost
}

impl ChapterDpCursor {
    fn new(
        spec: ChapterDpSpec<'_>,
        scratch: &mut BoundedVec<EnumeratedPageStep>,
        fuel: &mut Fuel,
    ) -> Result<Self, FlowError> {
        let blocks = spec.blocks;
        let entry_page = spec.entry_page;
        let entry_verso_slack = spec.entry_verso_slack;
        let require_flush = spec.require_flush;
        let has_targets = spec.has_targets;
        let config = spec.config;
        let target_digits = spec.target_digits;
        let heuristic = spec.heuristic;
        let mut exit_caps = spec.exit_caps;
        let desired_slack = spec.desired_slack;
        if entry_page == 0 {
            return Err(FlowError::InvalidInput(
                "entry_page must be >= 1".to_string(),
            ));
        }
        if entry_page == u64::MAX {
            return Err(FlowError::ArithmeticOverflow);
        }

        let target_ok = !has_targets
            || (heuristic.target_bounds_feasible(0, entry_page)
                && chapter_targets_feasible_from_entry(blocks, entry_page, config, target_digits));

        if target_ok
            && let Some(slack) = desired_slack
            && let Some(greedy_ub) = greedy_upper_bound_page(&spec, scratch, fuel)?
            && let Some(g_cap) = greedy_ub.checked_add(slack)
        {
            exit_caps[0] = exit_caps[0].tighter(g_cap);
            exit_caps[1] = exit_caps[1].tighter(g_cap);
        }

        let n = blocks.len();
        fuel.reserve(
            n.saturating_add(1)
                .saturating_mul(core::mem::size_of::<BTreeMap<PageDpState, (u128, u32, bool)>>()),
        )?;
        let mut heap = BinaryHeap::new();
        let mut layers: Vec<BTreeMap<PageDpState, (u128, u32, bool)>> =
            vec![BTreeMap::new(); n + 1];
        if target_ok {
            let start_state = PageDpState {
                boundary: BoundaryState {
                    page: entry_page,
                    waiting_note_lines: 0,
                    note_tail_state: NoteTailState::None,
                    waiting_floats: FloatQueueCounts::ZERO,
                    verso_slack_sp: entry_verso_slack,
                },
                continuation_slots: 0,
            };
            let h0_pair = heuristic.eval_by_exit(
                0,
                PageSide::from_page(entry_page),
                0,
                FloatQueueCounts::ZERO,
                0,
                config,
            )?;
            if let Some(f0) = eval_capped_f(0, h0_pair, exit_caps)? {
                reserve_map_entry::<PageDpState, (u128, u32, bool)>(fuel)?;
                layers[0].insert(start_state, (0, u32::MAX, false));
                heap.push(Reverse((f0, entry_page, n, start_state)));
            }
        }
        Ok(Self {
            n_blocks: n,
            entry_page,
            require_flush,
            exit_caps,
            desired_slack,
            heap,
            layers,
            nodes: Vec::new(),
            goals: BTreeMap::new(),
            best_goal_cost: None,
            steps_done: 0,
        })
    }

    fn step_once(
        &mut self,
        blocks: &[FlowBlock],
        config: &PageModelConfig,
        target_digits: &BTreeMap<u32, u8>,
        heuristic: &ChapterHeuristic,
        scratch: &mut BoundedVec<EnumeratedPageStep>,
        fuel: &mut Fuel,
    ) -> Result<bool, FlowError> {
        while let Some(Reverse((f_cost, page, rev_idx, state))) = self.heap.pop() {
            let idx = self.n_blocks - rev_idx;
            if !self.exit_caps[0].allows(f_cost) && !self.exit_caps[1].allows(f_cost) {
                self.heap.clear();
                return Ok(true);
            }
            let Some(entry) = self.layers[idx].get_mut(&state) else {
                continue;
            };
            if entry.2 {
                continue;
            }
            entry.2 = true;
            let (g_cost, node_id) = (entry.0, entry.1);
            self.steps_done += 1;

            if idx == blocks.len() && (!self.require_flush || state.boundary.is_flushed()) {
                let ex = side_index(PageSide::from_page(page));
                if !self.exit_caps[ex].allows(g_cost) {
                    return Ok(self.heap.is_empty());
                }
                if self.best_goal_cost.is_none() {
                    self.best_goal_cost = Some(g_cost);
                    if let Some(slack) = self.desired_slack
                        && let Some(slack_cap) = g_cost.checked_add(slack)
                    {
                        self.exit_caps[0] = self.exit_caps[0].tighter(slack_cap);
                        self.exit_caps[1] = self.exit_caps[1].tighter(slack_cap);
                    }
                }
                reserve_map_entry::<PageDpState, (u128, u32)>(fuel)?;
                self.goals.insert(state, (g_cost, node_id));
                return Ok(self.heap.is_empty());
            }

            if page == u64::MAX {
                return Err(FlowError::ArithmeticOverflow);
            }
            let cur_h = heuristic.eval_by_exit(
                idx,
                PageSide::from_page(page),
                state.boundary.waiting_note_lines,
                state.boundary.waiting_floats,
                state.continuation_slots,
                config,
            )?;
            let mut max_alive_cap: Option<u128> = None;
            let mut any_unbounded = false;
            let mut any_alive = false;
            for (ex, h_opt) in cur_h.iter().enumerate() {
                let Some(h_ex) = *h_opt else {
                    continue;
                };
                let f_ex = g_cost
                    .checked_add(h_ex)
                    .ok_or(FlowError::ArithmeticOverflow)?;
                match self.exit_caps[ex] {
                    ExitCap::Impossible => {}
                    ExitCap::Unbounded => {
                        any_alive = true;
                        any_unbounded = true;
                    }
                    ExitCap::Bounded(c) if f_ex <= c => {
                        any_alive = true;
                        max_alive_cap = Some(max_alive_cap.map_or(c, |m| m.max(c)));
                    }
                    ExitCap::Bounded(_) => {}
                }
            }
            if !any_alive {
                return Ok(self.heap.is_empty());
            }
            let remaining_budget = if any_unbounded {
                None
            } else {
                max_alive_cap.map(|c| c.saturating_sub(g_cost))
            };

            while scratch.pop().is_some() {}
            let _ = enumerate_page_transitions_with_query(
                &TransitionQuery {
                    blocks,
                    start_block: idx,
                    state,
                    config,
                    target_digits,
                    enforce_target_digits: true,
                    remaining_budget,
                    row_min_tail: Some(&heuristic.row_min_tail),
                },
                scratch,
                fuel,
            )?;

            for tr in scratch.iter().copied() {
                let next_idx = tr.step.end_block;
                let next_st = tr.next_state;
                if !heuristic.target_bounds_feasible(next_idx, next_st.boundary.page) {
                    continue;
                }
                let next_g = g_cost
                    .checked_add(tr.step.page_cost)
                    .ok_or(FlowError::ArithmeticOverflow)?;
                let existing = self.layers[next_idx].get(&next_st);
                if let Some(&(cost, head, _)) = existing
                    && (next_g > cost
                        || (next_g == cost
                            && !earlier_prefix(
                                &self.nodes,
                                node_id,
                                self.nodes[head as usize].prev_node,
                            )))
                {
                    continue;
                }
                let next_h = heuristic.eval_by_exit(
                    next_idx,
                    PageSide::from_page(next_st.boundary.page),
                    next_st.boundary.waiting_note_lines,
                    next_st.boundary.waiting_floats,
                    next_st.continuation_slots,
                    config,
                )?;
                let Some(next_f) = eval_capped_f(next_g, next_h, self.exit_caps)? else {
                    continue;
                };
                if let Some(slack) = next_st.boundary.verso_slack_sp
                    && self.layers[next_idx].len() > 1
                {
                    let mut lo = next_st;
                    let mut hi = next_st;
                    lo.boundary.verso_slack_sp = Some(0);
                    hi.boundary.verso_slack_sp = Some(i64::MAX);
                    if self.layers[next_idx]
                        .range(lo..=hi)
                        .any(|(other, &(cost, _, _))| {
                            other.continuation_slots == next_st.continuation_slots
                                && other.boundary.verso_slack_sp.is_some_and(|s| {
                                    dominates_spread(config, cost, s, next_g, slack)
                                })
                        })
                    {
                        continue;
                    }
                }
                if existing.is_none() {
                    reserve_map_entry::<PageDpState, (u128, u32, bool)>(fuel)?;
                }
                fuel.reserve(core::mem::size_of::<EdgeNode>())?;
                let new_id = self.nodes.len() as u32;
                self.nodes.push(EdgeNode {
                    prev_node: node_id,
                    step: tr.step,
                });
                self.layers[next_idx].insert(next_st, (next_g, new_id, false));
                self.heap.push(Reverse((
                    next_f,
                    next_st.boundary.page,
                    self.n_blocks - next_idx,
                    next_st,
                )));
            }
            return Ok(self.heap.is_empty());
        }
        Ok(true)
    }

    fn finish(self, config: &PageModelConfig) -> Result<ChapterTransfer, FlowError> {
        let mut exits: BTreeMap<ExitKey, ExitEntry> = BTreeMap::new();
        for (&state, &(cost, node_id)) in &self.goals {
            if self.require_flush && !state.boundary.is_flushed() {
                continue;
            }
            if state.boundary.page <= self.entry_page {
                continue;
            }
            let ex = side_index(PageSide::from_page(state.boundary.page));
            if !self.exit_caps[ex].allows(cost) {
                continue;
            }
            let span = state.boundary.page - self.entry_page;
            let exit_key = (span, state.boundary.verso_slack_sp);
            let pages = reconstruct_front_steps(&self.nodes, node_id);
            let break_ends: Vec<usize> = pages.iter().map(|p| p.end_block).collect();
            let (min_sl, max_sl) = slack_bounds_sp(&pages, config.line_height_sp)?;
            let replace = match exits.get(&exit_key) {
                None => true,
                Some(cur) => (cost, &break_ends) < (cur.cost, &cur.break_ends),
            };
            if replace {
                exits.insert(
                    exit_key,
                    ExitEntry {
                        cost,
                        break_ends,
                        pages,
                        exit_state: state,
                        min_slack_sp: min_sl,
                        max_slack_sp: max_sl,
                    },
                );
            }
        }
        Ok(ChapterTransfer {
            base_entry_page: self.entry_page,
            exits,
            proved_caps: self.exit_caps,
        })
    }
}

#[derive(Clone, Copy, Debug)]
struct FrontierVal {
    cost: u128,
    node_id: u32,
}

#[derive(Clone, Debug)]
struct ChainNode {
    prev_node: u32,
    entry_page: u64,
    entry_verso_slack: Option<i64>,
    span: u64,
    exit_verso_slack: Option<i64>,
    ch_cost: u128,
    ch_slacks: (i64, i64),
    ch_used_class: bool,
}

#[derive(Clone, Debug)]
struct ChapterWinEntry {
    entry_page: u64,
    entry_verso_slack: Option<i64>,
    span: u64,
    exit_verso_slack: Option<i64>,
    ch_cost: u128,
    ch_slacks: (i64, i64),
    ch_used_class: bool,
}

#[derive(Clone, Debug)]
struct Winner {
    assignment: BTreeMap<u32, u8>,
    total_cost: u128,
    chapter_entries: Vec<ChapterWinEntry>,
    chapter_fallbacks: Vec<bool>,
    chapter_outside_costs: Vec<Option<u128>>,
    chapter_outside_slack_lbs: Vec<Option<i64>>,
}

#[derive(Clone, Debug)]
struct ProbeCursor {
    ranked_pos: usize,
    chapter_idx: usize,
    cur_page: u64,
    cur_verso: Option<i64>,
    acc_cost: u128,
    active_dp: Option<ChapterDpCursor>,
}

#[derive(Clone, Debug)]
struct AssignmentPassCursor {
    full_mode: bool,
    hit_outside: bool,
    least_outside_bound: Option<u128>,
    saw_outside_at: Vec<bool>,
    outside_cost_at: Vec<Option<u128>>,
    outside_slack_lb_at: Vec<Option<i64>>,
    ever_fallback_at: Vec<bool>,
    chain_nodes: Vec<ChainNode>,
    chapter_idx: usize,
    frontier_entries: Vec<(OuterKey, FrontierVal)>,
    entry_cursor: usize,
    next_frontier: BTreeMap<OuterKey, FrontierVal>,
    active_dp: Option<ChapterDpCursor>,
}

impl AssignmentPassCursor {
    fn start(c_len: usize, full_mode: bool, ever_fallback_at: Vec<bool>) -> Self {
        Self {
            full_mode,
            hit_outside: false,
            least_outside_bound: None,
            saw_outside_at: vec![false; c_len],
            outside_cost_at: vec![None; c_len],
            outside_slack_lb_at: vec![None; c_len],
            ever_fallback_at,
            chain_nodes: Vec::new(),
            chapter_idx: 0,
            frontier_entries: vec![(
                (1, None),
                FrontierVal {
                    cost: 0,
                    node_id: u32::MAX,
                },
            )],
            entry_cursor: 0,
            next_frontier: BTreeMap::new(),
            active_dp: None,
        }
    }
}

type RankedAssignment = (Option<u128>, usize, Vec<[Option<u128>; 2]>);

#[derive(Clone, Debug)]
enum SideBoundStage {
    Idle,
    SideAstar {
        cursor: Box<SideBoundCursor>,
    },
    Ch0Refine {
        side_transfers: [Option<ChapterTransfer>; 2],
        cursor: Box<Ch0RefineCursor>,
    },
}

#[derive(Clone, Debug)]
enum JobPhase {
    SideBounds {
        assign_idx: usize,
        chapter_idx: usize,
        stage: SideBoundStage,
    },
    Probe {
        ranked: Vec<RankedAssignment>,
        probe_order: Vec<usize>,
        probe_order_pos: usize,
        best_global_cost: Option<u128>,
        cursor: Option<Box<ProbeCursor>>,
    },
    Solve {
        ranked: Vec<RankedAssignment>,
        ranked_idx: usize,
        best_global_cost: Option<u128>,
        best_winner: Option<Winner>,
        pass: Option<Box<AssignmentPassCursor>>,
    },
}

#[derive(Clone, Debug)]
struct PendingJob {
    edit_class: IncrementalEditClass,
    assignments: Vec<BTreeMap<u32, u8>>,
    phase: JobPhase,
}

/// Lower bounds on the cost of finishing a book from any state of its page model.
///
/// The bounds come from the tables that guide the exact search. They are a pure function of
/// the blocks and the configuration, so an incremental book and a cold one give equal values.
#[derive(Debug)]
pub struct CompletionBounds<'a> {
    config: &'a PageModelConfig,
    chapters: Vec<(&'a ChapterHeuristic, [Option<u128>; 2])>,
    other_widths: Option<u128>,
}

impl CompletionBounds<'_> {
    /// Returns a cost that no completion of the book undercuts, from `state` at the cut before
    /// `block` of `chapter`, under the committed reference widths. `None` means that no legal
    /// completion exists.
    pub fn after(
        &self,
        chapter: usize,
        block: usize,
        state: &PageDpState,
    ) -> Result<Option<u128>, FlowError> {
        let (heuristic, next) = self
            .chapters
            .get(chapter)
            .filter(|(heuristic, _)| block <= heuristic.n_blocks)
            .ok_or_else(|| FlowError::InvalidInput("cut out of bounds".to_string()))?;
        let boundary = &state.boundary;
        let exits = heuristic.eval_by_exit(
            block,
            PageSide::from_page(boundary.page),
            boundary.waiting_note_lines,
            boundary.waiting_floats,
            state.continuation_slots,
            self.config,
        )?;
        Ok(opt_min(
            opt_add(exits[0], next[0])?,
            opt_add(exits[1], next[1])?,
        ))
    }

    /// Returns a cost that no layout with other reference widths undercuts. `None` means that
    /// the committed widths are the only feasible ones.
    pub const fn other_widths(&self) -> Option<u128> {
        self.other_widths
    }
}

/// GC11 exact incremental global book typesetter.
#[derive(Clone, Debug)]
pub struct IncrementalBook {
    config: PageModelConfig,
    chapters: Vec<ChapterRuntime>,
    window_radius: u64,
    active_chapter: usize,
    generation: u64,
    freshness: Freshness,
    committed: PaginationSolution,
    nominal_entry_pages: Vec<u64>,
    island_snapshots: Vec<ChapterIslandSnapshot>,
    width_cuts: Vec<WidthCutRecord>,
    undo_stack: Vec<UndoAction>,
    pending: Option<PendingJob>,
    total_window_fallbacks: usize,
}

impl IncrementalBook {
    /// Builds and commits the initial exact global layout of a multi-chapter (or continuous
    /// 1-chapter) book.
    pub fn new(
        chapters: Vec<ChapterInput>,
        config: PageModelConfig,
        window_radius: u64,
        fuel: &mut Fuel,
    ) -> Result<Self, FlowError> {
        Self::new_with_report(chapters, config, window_radius, fuel).map(|(book, _)| book)
    }

    /// Builds the same book as [`Self::new`] and returns the report of its first commit.
    pub fn new_with_report(
        chapters: Vec<ChapterInput>,
        config: PageModelConfig,
        window_radius: u64,
        fuel: &mut Fuel,
    ) -> Result<(Self, IncrementalCommitReport), FlowError> {
        if chapters.is_empty() || chapters.iter().any(|c| c.blocks.is_empty()) {
            return Err(FlowError::InvalidInput(
                "book must contain at least one chapter with at least one block".to_string(),
            ));
        }
        if config.line_height_sp.0 <= 0 {
            return Err(FlowError::InvalidInput(
                "line_height_sp must be positive".to_string(),
            ));
        }
        validate_book_chapters_targets(&chapters)?;
        let chapter_count = chapters.len();
        fuel.reserve(chapter_count.saturating_mul(
            core::mem::size_of::<ChapterRuntime>().saturating_add(core::mem::size_of::<u64>()),
        ))?;
        let runtimes: Vec<ChapterRuntime> = chapters
            .into_iter()
            .map(|c| ChapterRuntime::from_input(c, &config))
            .collect();
        let mut book = Self {
            config,
            chapters: runtimes,
            window_radius: window_radius.max(1),
            active_chapter: 0,
            generation: 0,
            freshness: Freshness::Pending,
            committed: PaginationSolution {
                total_cost: COST_INF,
                break_ends: Vec::new(),
                pages: Vec::new(),
                exit_state: PageDpState::flushed(1),
                target_digits: BTreeMap::new(),
            },
            nominal_entry_pages: vec![1; chapter_count],
            island_snapshots: Vec::new(),
            width_cuts: Vec::new(),
            undo_stack: Vec::new(),
            pending: None,
            total_window_fallbacks: 0,
        };
        let report =
            book.run_or_resume_recompute(IncrementalEditClass::ColdOrUndo, None, true, fuel)?;
        Ok((book, report))
    }

    /// Forgets the edits that [`Self::undo`] can revert and frees their blocks.
    ///
    /// Each edit records its inverse. A host that keeps its own history calls this after an
    /// edit, so that the record does not grow for the life of the book.
    pub fn clear_undo_history(&mut self) {
        self.undo_stack = Vec::new();
    }

    /// Copies the book and charges its private allocations. Copies share immutable bound tables.
    ///
    /// Returns [`FlowError::InvalidInput`] while a recomputation is pending.
    pub fn clone_metered(&self, fuel: &mut Fuel) -> Result<Self, FlowError> {
        if self.pending.is_some() {
            return Err(FlowError::InvalidInput(
                "a pending book cannot be copied".to_string(),
            ));
        }
        fuel.step(self.chapters.iter().map(|c| c.input.blocks.len()).sum())?;
        fuel.reserve(self.heap_bytes())?;
        Ok(self.clone())
    }

    fn stored_book_lb(
        &self,
        assignment: &BTreeMap<u32, u8>,
    ) -> Result<Vec<[Option<u128>; 2]>, FlowError> {
        let missing = Cell::new(false);
        let bounds = self.compute_book_lb_with(assignment, |c, req, fixed_ch0, sig| {
            let key = (req, fixed_ch0, sig.to_vec());
            let bound = self.chapters[c].side_bounds.get(&key);
            missing.set(missing.get() || bound.is_none());
            bound
        })?;
        if missing.get() {
            return Err(missing_bound());
        }
        Ok(bounds)
    }

    fn heap_bytes(&self) -> usize {
        let undo = self.undo_stack.iter().map(|action| match action {
            UndoAction::Block { old_block, .. } => size_of_val(&old_block.cross_refs[..]),
            UndoAction::Config { .. } | UndoAction::ChapterMove { .. } => 0,
        });
        let islands = self.island_snapshots.iter().map(|island| {
            let row = &island.state_row;
            island.island_id.len()
                + island.chapter_ref.len()
                + row.row_id.len()
                + row.cut_id.as_ref().map_or(0, String::len)
                + size_of_val(&row.tie_break_offsets[..])
        });
        let committed = &self.committed;
        size_of_val(&self.chapters[..])
            + self
                .chapters
                .iter()
                .map(ChapterRuntime::heap_bytes)
                .sum::<usize>()
            + size_of_val(&committed.break_ends[..])
            + size_of_val(&committed.pages[..])
            + map_heap_bytes(&committed.target_digits)
            + size_of_val(&self.nominal_entry_pages[..])
            + size_of_val(&self.island_snapshots[..])
            + islands.sum::<usize>()
            + size_of_val(&self.width_cuts[..])
            + self
                .width_cuts
                .iter()
                .map(|cut| cut.cut_id.len())
                .sum::<usize>()
            + size_of_val(&self.undo_stack[..])
            + undo.sum::<usize>()
    }

    /// Collects the lower bounds that the committed solve used for its search.
    ///
    /// Returns [`FlowError::InvalidInput`] unless the book is `Exact`.
    pub fn completion_bounds(&self, fuel: &mut Fuel) -> Result<CompletionBounds<'_>, FlowError> {
        if self.freshness != Freshness::Exact || self.pending.is_some() {
            return Err(FlowError::InvalidInput(
                "completion bounds need an exact book".to_string(),
            ));
        }
        let digits = &self.committed.target_digits;
        let c_len = self.chapters.len();
        fuel.reserve((c_len + 1).saturating_mul(size_of::<[Option<u128>; 2]>()))?;
        let book_lb = self.stored_book_lb(digits)?;
        let mut chapters = BoundedVec::new();
        chapters.try_reserve_exact(c_len, fuel)?;
        for (c, chapter) in self.chapters.iter().enumerate() {
            let key = (
                require_flush_for_chapter(c, c_len, &self.config),
                c == 0 && chapter.has_targets,
                chapter.local_signature(digits),
            );
            let heuristic = chapter.heuristics.get(&key).ok_or_else(missing_bound)?;
            chapters.push((heuristic.as_ref(), book_lb[c + 1]), fuel)?;
        }
        let mut other_widths = None;
        if !digits.is_empty() {
            let mut caches = Vec::new();
            for chapter in &self.chapters {
                fuel.reserve(chapter.min_pages_heap_bytes())?;
                caches.push(chapter.min_pages_1d_cache.clone());
            }
            let assignments = enumerate_book_digit_assignments_with_caches(
                &self.chapters,
                &self.config,
                &mut caches,
                fuel,
            )?;
            for other in assignments.iter().filter(|a| *a != digits) {
                fuel.step(c_len)?;
                let bounds = self.stored_book_lb(other)?;
                other_widths = opt_min(other_widths, bounds[0][side_index(PageSide::Recto)]);
            }
        }
        Ok(CompletionBounds {
            config: &self.config,
            chapters: chapters.into_vec(),
            other_widths,
        })
    }

    /// Returns the current strict binary freshness (`Exact` or `Pending`).
    pub const fn freshness(&self) -> Freshness {
        self.freshness
    }

    /// Returns the current committed generation number.
    pub const fn generation(&self) -> u64 {
        self.generation
    }

    /// Returns the current `PageModelConfig`.
    pub const fn config(&self) -> &PageModelConfig {
        &self.config
    }

    /// Returns the active viewport chapter index.
    pub const fn active_chapter(&self) -> usize {
        self.active_chapter
    }

    /// Returns the committed global pagination solution.
    pub const fn committed_solution(&self) -> &PaginationSolution {
        &self.committed
    }

    /// Returns the committed RFC 13 chapter island snapshots.
    pub fn island_snapshots(&self) -> &[ChapterIslandSnapshot] {
        &self.island_snapshots
    }

    /// Returns the committed reversible power-of-ten `WidthCutRecord`s.
    pub fn width_cuts(&self) -> &[WidthCutRecord] {
        &self.width_cuts
    }

    /// Returns cumulative `E27` window fallback triggers.
    pub const fn total_window_fallbacks(&self) -> usize {
        self.total_window_fallbacks
    }

    /// Returns the blocks of chapter `chapter_idx`.
    pub fn chapter_blocks(&self, chapter_idx: usize) -> Option<&[FlowBlock]> {
        self.chapters
            .get(chapter_idx)
            .map(|c| c.input.blocks.as_slice())
    }

    /// Returns the number of chapters.
    pub fn chapter_count(&self) -> usize {
        self.chapters.len()
    }

    /// Applies a local edit to a single block inside `chapter_idx` transactionally.
    ///
    /// On error (infeasibility, invalid target graph, or budget exhaustion), all book state,
    /// caches, history, and freshness remain at their exact pre-call values.
    pub fn apply_local_edit(
        &mut self,
        chapter_idx: usize,
        block_idx: usize,
        new_block: FlowBlock,
        step_budget: Option<usize>,
        fuel: &mut Fuel,
    ) -> Result<IncrementalCommitReport, FlowError> {
        if chapter_idx >= self.chapters.len() {
            return Err(FlowError::InvalidInput(
                "chapter_idx out of bounds".to_string(),
            ));
        }
        if block_idx >= self.chapters[chapter_idx].input.blocks.len() {
            return Err(FlowError::InvalidInput(
                "block_idx out of bounds".to_string(),
            ));
        }

        let tables = &self.chapters[chapter_idx].heuristics;
        fuel.reserve(
            map_heap_bytes(tables) + tables.keys().map(|k| size_of_val(&k.2[..])).sum::<usize>(),
        )?;
        let old_active = self.active_chapter;
        let old_freshness = self.freshness;
        let old_pending = self.pending.take();
        let old_fallbacks = self.total_window_fallbacks;
        let saved_caches = SavedChapterCaches::take_from(&mut self.chapters[chapter_idx]);
        let old_block = core::mem::replace(
            &mut self.chapters[chapter_idx].input.blocks[block_idx],
            new_block,
        );
        let chapter = &mut self.chapters[chapter_idx];
        chapter.refresh_metadata(&self.config);
        if old_block.cross_refs == chapter.input.blocks[block_idx].cross_refs
            && old_block.target_id == chapter.input.blocks[block_idx].target_id
            && (!chapter.has_targets
                || !self.config.is_digit_sensitive()
                || digits_base10(chapter.max_possible_span)
                    == digits_base10(saved_caches.max_possible_span))
            && old_block.floats == chapter.input.blocks[block_idx].floats
            && old_block.continuation_lines_on_next
                == chapter.input.blocks[block_idx].continuation_lines_on_next
        {
            chapter.suffix = Some((block_idx + 1, saved_caches.heuristics.clone()));
        }
        self.active_chapter = chapter_idx;

        let res = self.validate_targets().and_then(|()| {
            self.run_or_resume_recompute(IncrementalEditClass::LocalEdit, step_budget, true, fuel)
        });

        match res {
            Ok(report) => {
                self.undo_stack.push(UndoAction::Block {
                    chapter_idx,
                    block_idx,
                    old_block,
                });
                Ok(report)
            }
            Err(err) => {
                self.chapters[chapter_idx].input.blocks[block_idx] = old_block;
                saved_caches.restore_to(&mut self.chapters[chapter_idx]);
                self.active_chapter = old_active;
                self.freshness = old_freshness;
                self.pending = old_pending;
                self.total_window_fallbacks = old_fallbacks;
                Err(err)
            }
        }
    }

    /// Moves the active viewport to `target_chapter` and commits or advances any pending exact
    /// global layout.
    pub fn jump_viewport(
        &mut self,
        target_chapter: usize,
        step_budget: Option<usize>,
        fuel: &mut Fuel,
    ) -> Result<IncrementalCommitReport, FlowError> {
        if target_chapter >= self.chapters.len() {
            return Err(FlowError::InvalidInput(
                "target_chapter out of bounds".to_string(),
            ));
        }
        let old_active = self.active_chapter;
        self.active_chapter = target_chapter;
        if self.freshness == Freshness::Exact && self.pending.is_none() {
            return Ok(IncrementalCommitReport {
                freshness: Freshness::Exact,
                generation: self.generation,
                edit_class: IncrementalEditClass::Jump,
                total_cost: self.committed.total_cost,
                page_count: self.committed.pages.len() as u64,
                chapter_cache_hits: self.chapters.len(),
                chapter_recomputes: 0,
                window_fallbacks: 0,
                steps_executed: 0,
            });
        }
        let old_freshness = self.freshness;
        let old_fallbacks = self.total_window_fallbacks;
        let res =
            self.run_or_resume_recompute(IncrementalEditClass::Jump, step_budget, false, fuel);
        if res.is_err() {
            self.active_chapter = old_active;
            self.freshness = old_freshness;
            self.total_window_fallbacks = old_fallbacks;
        }
        res
    }

    /// Applies a global style, page-capacity, or side-cost change transactionally.
    pub fn apply_global_style_change(
        &mut self,
        new_config: PageModelConfig,
        step_budget: Option<usize>,
        fuel: &mut Fuel,
    ) -> Result<IncrementalCommitReport, FlowError> {
        if new_config.line_height_sp.0 <= 0 {
            return Err(FlowError::InvalidInput(
                "line_height_sp must be positive".to_string(),
            ));
        }
        let same_line_costs = new_config.verso_slack_balance_weight == 0
            && new_config
                == PageModelConfig {
                    line_height_sp: new_config.line_height_sp,
                    page_width_sp: new_config.page_width_sp,
                    ..self.config
                };
        if same_line_costs {
            fuel.reserve(self.chapters.iter().map(ChapterRuntime::bound_bytes).sum())?;
        }
        let old_config = core::mem::replace(&mut self.config, new_config);
        let old_freshness = self.freshness;
        let old_pending = self.pending.take();
        let old_fallbacks = self.total_window_fallbacks;
        let mut saved: Vec<SavedChapterCaches> = Vec::with_capacity(self.chapters.len());
        for ch in &mut self.chapters {
            let previous = SavedChapterCaches::take_from(ch);
            if same_line_costs {
                ch.heuristics = previous.heuristics.clone();
                ch.side_bounds = previous.side_bounds.clone();
            }
            saved.push(previous);
            ch.refresh_metadata(&self.config);
        }

        let res = self.run_or_resume_recompute(
            IncrementalEditClass::GlobalStyle,
            step_budget,
            true,
            fuel,
        );
        match res {
            Ok(report) => {
                self.undo_stack.push(UndoAction::Config { old_config });
                Ok(report)
            }
            Err(err) => {
                self.config = old_config;
                for (ch, s) in self.chapters.iter_mut().zip(saved) {
                    s.restore_to(ch);
                }
                self.freshness = old_freshness;
                self.pending = old_pending;
                self.total_window_fallbacks = old_fallbacks;
                Err(err)
            }
        }
    }

    /// Moves chapter `from_idx` to position `to_idx` transactionally, preserving valid cached
    /// summaries.
    pub fn move_chapter(
        &mut self,
        from_idx: usize,
        to_idx: usize,
        step_budget: Option<usize>,
        fuel: &mut Fuel,
    ) -> Result<IncrementalCommitReport, FlowError> {
        if from_idx >= self.chapters.len() || to_idx >= self.chapters.len() {
            return Err(FlowError::InvalidInput(
                "chapter move index out of bounds".to_string(),
            ));
        }
        let old_active = self.active_chapter;
        let old_freshness = self.freshness;
        let old_pending = self.pending.take();
        let old_fallbacks = self.total_window_fallbacks;

        if from_idx != to_idx {
            let item = self.chapters.remove(from_idx);
            self.chapters.insert(to_idx, item);
            let nom = self.nominal_entry_pages.remove(from_idx);
            self.nominal_entry_pages.insert(to_idx, nom);
        }
        self.active_chapter = to_idx;

        let res = self.run_or_resume_recompute(
            IncrementalEditClass::ChapterMove,
            step_budget,
            true,
            fuel,
        );
        match res {
            Ok(report) => {
                if from_idx != to_idx {
                    self.undo_stack
                        .push(UndoAction::ChapterMove { from_idx, to_idx });
                }
                Ok(report)
            }
            Err(err) => {
                if from_idx != to_idx {
                    let item = self.chapters.remove(to_idx);
                    self.chapters.insert(from_idx, item);
                    let nom = self.nominal_entry_pages.remove(to_idx);
                    self.nominal_entry_pages.insert(from_idx, nom);
                }
                self.active_chapter = old_active;
                self.freshness = old_freshness;
                self.pending = old_pending;
                self.total_window_fallbacks = old_fallbacks;
                Err(err)
            }
        }
    }

    /// Reverts the most recent edit, style change, or chapter move transactionally and recomputes
    /// the exact global optimum.
    pub fn undo(
        &mut self,
        step_budget: Option<usize>,
        fuel: &mut Fuel,
    ) -> Result<IncrementalCommitReport, FlowError> {
        let action = self
            .undo_stack
            .pop()
            .ok_or_else(|| FlowError::InvalidInput("undo stack is empty".to_string()))?;

        let old_active = self.active_chapter;
        let old_freshness = self.freshness;
        let old_pending = self.pending.take();
        let old_fallbacks = self.total_window_fallbacks;

        enum Rollback {
            Block {
                chapter_idx: usize,
                block_idx: usize,
                replaced: FlowBlock,
                caches: SavedChapterCaches,
            },
            Config {
                replaced: PageModelConfig,
                caches: Vec<SavedChapterCaches>,
            },
            ChapterMove {
                from_idx: usize,
                to_idx: usize,
            },
        }

        let rollback = match action {
            UndoAction::Block {
                chapter_idx,
                block_idx,
                old_block,
            } => {
                let caches = SavedChapterCaches::take_from(&mut self.chapters[chapter_idx]);
                let replaced = core::mem::replace(
                    &mut self.chapters[chapter_idx].input.blocks[block_idx],
                    old_block,
                );
                self.chapters[chapter_idx].refresh_metadata(&self.config);
                self.active_chapter = chapter_idx;
                Rollback::Block {
                    chapter_idx,
                    block_idx,
                    replaced,
                    caches,
                }
            }
            UndoAction::Config { old_config } => {
                let replaced = core::mem::replace(&mut self.config, old_config);
                let mut caches = Vec::with_capacity(self.chapters.len());
                for ch in &mut self.chapters {
                    caches.push(SavedChapterCaches::take_from(ch));
                    ch.refresh_metadata(&self.config);
                }
                Rollback::Config { replaced, caches }
            }
            UndoAction::ChapterMove { from_idx, to_idx } => {
                let item = self.chapters.remove(to_idx);
                self.chapters.insert(from_idx, item);
                let nom = self.nominal_entry_pages.remove(to_idx);
                self.nominal_entry_pages.insert(from_idx, nom);
                self.active_chapter = from_idx;
                Rollback::ChapterMove { from_idx, to_idx }
            }
        };

        let res = self.validate_targets().and_then(|()| {
            self.run_or_resume_recompute(IncrementalEditClass::ColdOrUndo, step_budget, true, fuel)
        });
        match res {
            Ok(report) => Ok(report),
            Err(err) => {
                let restored_action = match rollback {
                    Rollback::Block {
                        chapter_idx,
                        block_idx,
                        replaced,
                        caches,
                    } => {
                        let old_block = core::mem::replace(
                            &mut self.chapters[chapter_idx].input.blocks[block_idx],
                            replaced,
                        );
                        caches.restore_to(&mut self.chapters[chapter_idx]);
                        UndoAction::Block {
                            chapter_idx,
                            block_idx,
                            old_block,
                        }
                    }
                    Rollback::Config { replaced, caches } => {
                        let old_config = core::mem::replace(&mut self.config, replaced);
                        for (ch, s) in self.chapters.iter_mut().zip(caches) {
                            s.restore_to(ch);
                        }
                        UndoAction::Config { old_config }
                    }
                    Rollback::ChapterMove { from_idx, to_idx } => {
                        let item = self.chapters.remove(from_idx);
                        self.chapters.insert(to_idx, item);
                        let nom = self.nominal_entry_pages.remove(from_idx);
                        self.nominal_entry_pages.insert(to_idx, nom);
                        UndoAction::ChapterMove { from_idx, to_idx }
                    }
                };
                self.undo_stack.push(restored_action);
                self.active_chapter = old_active;
                self.freshness = old_freshness;
                self.pending = old_pending;
                self.total_window_fallbacks = old_fallbacks;
                Err(err)
            }
        }
    }

    /// Resumes an interrupted `Freshness::Pending` recomputation under a new `step_budget`.
    pub fn continue_recompute(
        &mut self,
        step_budget: Option<usize>,
        fuel: &mut Fuel,
    ) -> Result<IncrementalCommitReport, FlowError> {
        let edit_class = self
            .pending
            .as_ref()
            .map_or(IncrementalEditClass::ColdOrUndo, |p| p.edit_class);
        if self.freshness == Freshness::Exact && self.pending.is_none() {
            return Ok(IncrementalCommitReport {
                freshness: Freshness::Exact,
                generation: self.generation,
                edit_class,
                total_cost: self.committed.total_cost,
                page_count: self.committed.pages.len() as u64,
                chapter_cache_hits: self.chapters.len(),
                chapter_recomputes: 0,
                window_fallbacks: 0,
                steps_executed: 0,
            });
        }
        self.run_or_resume_recompute(edit_class, step_budget, false, fuel)
    }

    /// Computes a full cold reference pagination of the current book (forced chapter breaks
    /// respected, zero incremental cache reused) to cross-check incremental parity.
    pub fn solve_cold_reference(&self, fuel: &mut Fuel) -> Result<PaginationSolution, FlowError> {
        self.validate_targets()?;
        let assignments = self.enumerate_book_digit_assignments(fuel)?;
        let c_len = self.chapters.len();
        let mut scratch = BoundedVec::new();
        let mut fresh_bounds: Vec<BTreeMap<SideBoundKey, ChapterSideBound>> =
            vec![BTreeMap::new(); c_len];
        let mut fresh_heuristics: Vec<BTreeMap<(bool, LocalTargetSig), ChapterHeuristic>> =
            vec![BTreeMap::new(); c_len];

        for assignment in &assignments {
            for (c, (ch, (bounds_map, heur_map))) in self
                .chapters
                .iter()
                .zip(fresh_bounds.iter_mut().zip(fresh_heuristics.iter_mut()))
                .enumerate()
            {
                let req_flush = require_flush_for_chapter(c, c_len, &self.config);
                let fixed_ch0 = c == 0 && ch.has_targets;
                let sig = ch.local_signature(assignment);
                let sb_key = (req_flush, fixed_ch0, sig.clone());
                let h_key = (req_flush, sig);
                if let BTreeEntry::Vacant(vac) = bounds_map.entry(sb_key) {
                    let built = ChapterHeuristic::build(
                        &ch.input.blocks,
                        &self.config,
                        assignment,
                        req_flush,
                        ch.has_targets,
                        &mut scratch,
                        fuel,
                    )?;
                    let side_bound = if fixed_ch0 {
                        let (refined, _) = refine_chapter_zero_target_bound(
                            &ChapterZeroBoundArgs {
                                blocks: &ch.input.blocks,
                                config: &self.config,
                                target_digits: assignment,
                                require_flush: req_flush,
                                heuristic: &built.heur,
                                base_bound: built.side_bound,
                            },
                            &mut scratch,
                            fuel,
                        )?;
                        refined
                    } else {
                        built.side_bound
                    };
                    vac.insert(side_bound);
                    heur_map.insert(h_key, built.heur);
                }
            }
        }

        let mut ranked: Vec<RankedAssignment> = Vec::with_capacity(assignments.len());
        for (idx, assignment) in assignments.iter().enumerate() {
            let book_lb = self.compute_book_lb_with(assignment, |c, req, fixed_ch0, sig| {
                fresh_bounds[c].get(&(req, fixed_ch0, sig.to_vec()))
            })?;
            ranked.push((book_lb[0][0], idx, book_lb));
        }
        ranked.sort_by_key(|&(lb, idx, _)| (lb.is_none(), lb.unwrap_or(u128::MAX), idx));

        let mut cold_class_cache: Vec<BTreeMap<ClassCacheKey, ChapterTransfer>> =
            vec![BTreeMap::new(); c_len];
        let mut best_global_cost: Option<u128> = None;
        for &(lb0, idx, ref book_lb) in &ranked {
            if opt_exceeds_cap(lb0, best_global_cost)
                || (best_global_cost.is_some() && lb0 == best_global_cost)
            {
                continue;
            }
            if let Some(ub) = self.probe_cold_ub(
                ColdProbeArgs {
                    assignment: &assignments[idx],
                    book_lb,
                    bounds_maps: &fresh_bounds,
                    heur_maps: &fresh_heuristics,
                    upper_bound: best_global_cost,
                },
                &mut cold_class_cache,
                &mut scratch,
                fuel,
            )? {
                best_global_cost = opt_min(best_global_cost, Some(ub));
            }
        }

        let mut best: Option<PaginationSolution> = None;
        for (lb0, idx, book_lb) in ranked {
            if opt_exceeds_cap(lb0, best_global_cost) {
                continue;
            }
            if let Some(sol) = self.solve_cold_for_assignment(
                ColdSolveArgs {
                    assignment: &assignments[idx],
                    bounds_maps: &fresh_bounds,
                    heur_maps: &fresh_heuristics,
                    book_lb: &book_lb,
                    upper_bound: best_global_cost,
                },
                &mut cold_class_cache,
                &mut scratch,
                fuel,
            )? {
                best_global_cost = opt_min(best_global_cost, Some(sol.total_cost));
                let replace = match &best {
                    None => true,
                    Some(cur) => {
                        (sol.total_cost, &sol.break_ends) < (cur.total_cost, &cur.break_ends)
                    }
                };
                if replace {
                    best = Some(sol);
                }
            }
        }

        Ok(best.unwrap_or_else(|| PaginationSolution {
            total_cost: COST_INF,
            break_ends: Vec::new(),
            pages: Vec::new(),
            exit_state: PageDpState::flushed(1),
            target_digits: BTreeMap::new(),
        }))
    }

    fn validate_targets(&self) -> Result<(), FlowError> {
        let mut defined = BTreeSet::new();
        for ch in &self.chapters {
            for blk in &ch.input.blocks {
                if let Some(tid) = blk.target_id
                    && !defined.insert(tid)
                {
                    return Err(FlowError::InvalidInput(format!(
                        "duplicate target_id {tid}"
                    )));
                }
            }
        }
        for ch in &self.chapters {
            for blk in &ch.input.blocks {
                for xref in &blk.cross_refs {
                    if !defined.contains(&xref.target_id) {
                        return Err(FlowError::InvalidInput(format!(
                            "unresolved cross-reference target_id {}",
                            xref.target_id
                        )));
                    }
                }
            }
        }
        Ok(())
    }

    fn enumerate_book_digit_assignments(
        &self,
        fuel: &mut Fuel,
    ) -> Result<Vec<BTreeMap<u32, u8>>, FlowError> {
        let mut local_caches: Vec<BTreeMap<(bool, LocalTargetSig), Option<u64>>> =
            vec![BTreeMap::new(); self.chapters.len()];
        enumerate_book_digit_assignments_with_caches(
            &self.chapters,
            &self.config,
            &mut local_caches,
            fuel,
        )
    }

    fn enumerate_book_digit_assignments_cached(
        &mut self,
        fuel: &mut Fuel,
    ) -> Result<Vec<BTreeMap<u32, u8>>, FlowError> {
        if !self.chapters.iter().any(|c| c.has_targets) {
            let mut single = BoundedVec::new();
            single.push(BTreeMap::new(), fuel)?;
            return Ok(single.into_vec());
        }
        let mut caches: Vec<BTreeMap<(bool, LocalTargetSig), Option<u64>>> = self
            .chapters
            .iter_mut()
            .map(|ch| core::mem::take(&mut ch.min_pages_1d_cache))
            .collect();
        let res = enumerate_book_digit_assignments_with_caches(
            &self.chapters,
            &self.config,
            &mut caches,
            fuel,
        );
        for (ch, cache) in self.chapters.iter_mut().zip(caches) {
            ch.min_pages_1d_cache = cache;
        }
        res
    }

    fn compute_book_lb_with<'a>(
        &'a self,
        assignment: &BTreeMap<u32, u8>,
        get_bound: impl Fn(usize, bool, bool, &[(u32, u8)]) -> Option<&'a ChapterSideBound>,
    ) -> Result<Vec<[Option<u128>; 2]>, FlowError> {
        let c_len = self.chapters.len();
        let mut book_lb = vec![[Some(0_u128); 2]; c_len + 1];
        for c in (0..c_len).rev() {
            let req = require_flush_for_chapter(c, c_len, &self.config);
            let fixed_ch0 = c == 0 && self.chapters[c].has_targets;
            let sig = self.chapters[c].local_signature(assignment);
            let Some(sb) = get_bound(c, req, fixed_ch0, &sig) else {
                book_lb[c] = [None, None];
                continue;
            };
            for s in 0..2 {
                let via_r = opt_add(sb.entry_exits[s][0], book_lb[c + 1][0])?;
                let via_v = opt_add(sb.entry_exits[s][1], book_lb[c + 1][1])?;
                book_lb[c][s] = opt_min(via_r, via_v);
            }
        }
        if let Some(&digits) = assignment.values().max() {
            let first = pow10_u64(digits - 1).unwrap_or(u64::MAX);
            let floor = u128::from(first) * u128::from(self.config.base_page_cost);
            book_lb[0][0] = book_lb[0][0].map(|cost| cost.max(floor));
        }
        Ok(book_lb)
    }

    fn probe_cold_ub(
        &self,
        args: ColdProbeArgs<'_>,
        cold_class_cache: &mut [BTreeMap<ClassCacheKey, ChapterTransfer>],
        scratch: &mut BoundedVec<EnumeratedPageStep>,
        fuel: &mut Fuel,
    ) -> Result<Option<u128>, FlowError> {
        let ColdProbeArgs {
            assignment,
            book_lb,
            bounds_maps,
            heur_maps,
            upper_bound,
        } = args;
        let c_len = self.chapters.len();
        let mut cur_page = 1_u64;
        let mut cur_verso: Option<i64> = None;
        let mut acc_cost = 0_u128;

        for (c, ch) in self.chapters.iter().enumerate() {
            let req = require_flush_for_chapter(c, c_len, &self.config);
            let sig = ch.local_signature(assignment);
            let Some(heur) = heur_maps[c].get(&(req, sig.clone())) else {
                return Ok(None);
            };
            let side = PageSide::from_page(cur_page);
            let Some(rem_lb) = book_lb[c][side_index(side)] else {
                return Ok(None);
            };
            let est_total = acc_cost
                .checked_add(rem_lb)
                .ok_or(FlowError::ArithmeticOverflow)?;
            if exceeds_cap(est_total, upper_bound) {
                return Ok(None);
            }
            let mut probe_caps = ExitCap::pair_from_global(upper_bound, acc_cost, &book_lb[c + 1]);
            let mut pref_ex_opt: Option<usize> = None;
            if !ch.has_targets
                && heur.suffix_page_floats[0] == 0
                && !self.config.is_digit_sensitive()
                && let Some(sb) = bounds_maps[c].get(&(req, false, sig.clone()))
            {
                let via0 = opt_add(sb.entry_exits[side_index(side)][0], book_lb[c + 1][0])?;
                let via1 = opt_add(sb.entry_exits[side_index(side)][1], book_lb[c + 1][1])?;
                match (via0, via1) {
                    (Some(v0), Some(v1)) if v0 < v1 => {
                        pref_ex_opt = Some(0);
                        probe_caps[1] = ExitCap::Impossible;
                    }
                    (Some(v0), Some(v1)) if v1 < v0 => {
                        pref_ex_opt = Some(1);
                        probe_caps[0] = ExitCap::Impossible;
                    }
                    (Some(_), None) => {
                        pref_ex_opt = Some(0);
                        probe_caps[1] = ExitCap::Impossible;
                    }
                    (None, Some(_)) => {
                        pref_ex_opt = Some(1);
                        probe_caps[0] = ExitCap::Impossible;
                    }
                    _ => {}
                }
            }
            let probe_slack = Some(0);

            let eligible_class = ch.is_class_eligible(&self.config, cur_page);
            let d_key = class_digit_key(self.config.is_digit_sensitive(), cur_page);
            let ckey = (side, d_key, cur_verso, req, sig);

            let owned_tr;
            let tr = if eligible_class {
                let needs_build = cold_class_cache[c].get(&ckey).is_none_or(|t| {
                    let has_pref = match pref_ex_opt {
                        Some(pe) => t.exits.keys().any(|&(sp, _)| {
                            side_index(PageSide::from_page(cur_page.saturating_add(sp))) == pe
                        }),
                        None => !t.exits.is_empty(),
                    };
                    !has_pref && !t.satisfies_caps(probe_caps)
                });
                if needs_build {
                    let mut cursor = ChapterDpCursor::new(
                        ChapterDpSpec {
                            blocks: &ch.input.blocks,
                            entry_page: cur_page,
                            entry_verso_slack: cur_verso,
                            require_flush: req,
                            has_targets: ch.has_targets,
                            config: &self.config,
                            target_digits: assignment,
                            heuristic: heur,
                            exit_caps: probe_caps,
                            desired_slack: probe_slack,
                        },
                        scratch,
                        fuel,
                    )?;
                    while !cursor.step_once(
                        &ch.input.blocks,
                        &self.config,
                        assignment,
                        heur,
                        scratch,
                        fuel,
                    )? {}
                    let built = cursor.finish(&self.config)?;
                    if let Some(old) = cold_class_cache[c].get_mut(&ckey) {
                        old.merge_from(built);
                    } else {
                        cold_class_cache[c].insert(ckey.clone(), built);
                    }
                }
                match cold_class_cache[c].get(&ckey) {
                    Some(t) => t,
                    None => return Ok(None),
                }
            } else {
                let mut cursor = ChapterDpCursor::new(
                    ChapterDpSpec {
                        blocks: &ch.input.blocks,
                        entry_page: cur_page,
                        entry_verso_slack: cur_verso,
                        require_flush: req,
                        has_targets: ch.has_targets,
                        config: &self.config,
                        target_digits: assignment,
                        heuristic: heur,
                        exit_caps: probe_caps,
                        desired_slack: probe_slack,
                    },
                    scratch,
                    fuel,
                )?;
                while !cursor.step_once(
                    &ch.input.blocks,
                    &self.config,
                    assignment,
                    heur,
                    scratch,
                    fuel,
                )? {}
                owned_tr = cursor.finish(&self.config)?;
                &owned_tr
            };

            let Some((ch_c, sp, nv)) = pick_best_probe_exit(tr, cur_page, &book_lb[c + 1])? else {
                return Ok(None);
            };
            acc_cost = acc_cost
                .checked_add(ch_c)
                .ok_or(FlowError::ArithmeticOverflow)?;
            cur_page = cur_page
                .checked_add(sp)
                .ok_or(FlowError::ArithmeticOverflow)?;
            cur_verso = nv;
        }
        Ok(Some(acc_cost))
    }

    fn solve_cold_for_assignment(
        &self,
        args: ColdSolveArgs<'_>,
        cold_class_cache: &mut [BTreeMap<ClassCacheKey, ChapterTransfer>],
        scratch: &mut BoundedVec<EnumeratedPageStep>,
        fuel: &mut Fuel,
    ) -> Result<Option<PaginationSolution>, FlowError> {
        let ColdSolveArgs {
            assignment,
            bounds_maps,
            heur_maps,
            book_lb,
            upper_bound,
        } = args;
        #[derive(Clone)]
        struct ColdPath {
            cost: u128,
            break_ends: Vec<usize>,
            pages: Vec<PageStep>,
            exit_state: PageDpState,
        }

        let c_len = self.chapters.len();
        let mut frontier: BTreeMap<OuterKey, ColdPath> = BTreeMap::new();
        frontier.insert(
            (1, None),
            ColdPath {
                cost: 0,
                break_ends: Vec::new(),
                pages: Vec::new(),
                exit_state: PageDpState::flushed(1),
            },
        );

        let mut block_offset = 0_usize;
        for (c, ch) in self.chapters.iter().enumerate() {
            let req = require_flush_for_chapter(c, c_len, &self.config);
            let fixed_ch0 = c == 0 && ch.has_targets;
            let sig = ch.local_signature(assignment);
            if !bounds_maps[c].contains_key(&(req, fixed_ch0, sig.clone())) {
                return Ok(None);
            }
            let Some(heur) = heur_maps[c].get(&(req, sig.clone())) else {
                return Ok(None);
            };
            let mut next_frontier: BTreeMap<OuterKey, ColdPath> = BTreeMap::new();

            for (&(entry_page, entry_verso), prefix) in &frontier {
                let side = PageSide::from_page(entry_page);
                let s_idx = side_index(side);
                let Some(rem_lb) = book_lb[c][s_idx] else {
                    continue;
                };
                let path_lb = prefix
                    .cost
                    .checked_add(rem_lb)
                    .ok_or(FlowError::ArithmeticOverflow)?;
                if exceeds_cap(path_lb, upper_bound) {
                    continue;
                }
                let needed_caps =
                    ExitCap::pair_from_global(upper_bound, prefix.cost, &book_lb[c + 1]);

                let eligible_class = ch.is_class_eligible(&self.config, entry_page);
                let d_key = class_digit_key(self.config.is_digit_sensitive(), entry_page);
                let ckey = (side, d_key, entry_verso, req, sig.clone());

                let owned_tr;
                let transfer = if eligible_class {
                    let needs_build = cold_class_cache[c]
                        .get(&ckey)
                        .is_none_or(|tr| !tr.satisfies_caps(needed_caps));
                    if needs_build {
                        let mut cursor = ChapterDpCursor::new(
                            ChapterDpSpec {
                                blocks: &ch.input.blocks,
                                entry_page,
                                entry_verso_slack: entry_verso,
                                require_flush: req,
                                has_targets: ch.has_targets,
                                config: &self.config,
                                target_digits: assignment,
                                heuristic: heur,
                                exit_caps: needed_caps,
                                desired_slack: None,
                            },
                            scratch,
                            fuel,
                        )?;
                        while !cursor.step_once(
                            &ch.input.blocks,
                            &self.config,
                            assignment,
                            heur,
                            scratch,
                            fuel,
                        )? {}
                        let tr = cursor.finish(&self.config)?;
                        if let Some(old) = cold_class_cache[c].get_mut(&ckey) {
                            old.merge_from(tr);
                        } else {
                            cold_class_cache[c].insert(ckey.clone(), tr);
                        }
                    }
                    match cold_class_cache[c].get(&ckey) {
                        Some(tr) => tr,
                        None => continue,
                    }
                } else {
                    let mut cursor = ChapterDpCursor::new(
                        ChapterDpSpec {
                            blocks: &ch.input.blocks,
                            entry_page,
                            entry_verso_slack: entry_verso,
                            require_flush: req,
                            has_targets: ch.has_targets,
                            config: &self.config,
                            target_digits: assignment,
                            heuristic: heur,
                            exit_caps: needed_caps,
                            desired_slack: None,
                        },
                        scratch,
                        fuel,
                    )?;
                    while !cursor.step_once(
                        &ch.input.blocks,
                        &self.config,
                        assignment,
                        heur,
                        scratch,
                        fuel,
                    )? {}
                    owned_tr = cursor.finish(&self.config)?;
                    &owned_tr
                };

                let delta_page = i128::from(entry_page) - i128::from(transfer.base_entry_page);
                for (&(span, exit_verso), exit_entry) in &transfer.exits {
                    let exit_page = entry_page
                        .checked_add(span)
                        .ok_or(FlowError::ArithmeticOverflow)?;
                    let total_cost = prefix
                        .cost
                        .checked_add(exit_entry.cost)
                        .ok_or(FlowError::ArithmeticOverflow)?;
                    let Some(after_lb) = book_lb[c + 1][side_index(PageSide::from_page(exit_page))]
                    else {
                        continue;
                    };
                    let est = total_cost
                        .checked_add(after_lb)
                        .ok_or(FlowError::ArithmeticOverflow)?;
                    if exceeds_cap(est, upper_bound) {
                        continue;
                    }
                    let mut break_ends = prefix.break_ends.clone();
                    for &b in &exit_entry.break_ends {
                        break_ends.push(b + block_offset);
                    }
                    let out_key = (exit_page, exit_verso);
                    let replace = match next_frontier.get(&out_key) {
                        None => true,
                        Some(cur) => (total_cost, &break_ends) < (cur.cost, &cur.break_ends),
                    };
                    if replace {
                        let mut pages = prefix.pages.clone();
                        for mut p in exit_entry.pages.iter().copied() {
                            p.page = (i128::from(p.page) + delta_page) as u64;
                            p.boundary_in.page =
                                (i128::from(p.boundary_in.page) + delta_page) as u64;
                            p.boundary_out.page =
                                (i128::from(p.boundary_out.page) + delta_page) as u64;
                            p.start_block += block_offset;
                            p.end_block += block_offset;
                            pages.push(p);
                        }
                        let mut exit_state = exit_entry.exit_state;
                        exit_state.boundary.page = exit_page;
                        next_frontier.insert(
                            out_key,
                            ColdPath {
                                cost: total_cost,
                                break_ends,
                                pages,
                                exit_state,
                            },
                        );
                    }
                }
            }
            frontier = next_frontier;
            block_offset += ch.input.blocks.len();
            if frontier.is_empty() {
                return Ok(None);
            }
        }

        let mut best: Option<ColdPath> = None;
        for (_, path) in frontier {
            let replace = match &best {
                None => true,
                Some(cur) => (path.cost, &path.break_ends) < (cur.cost, &cur.break_ends),
            };
            if replace {
                best = Some(path);
            }
        }
        Ok(best.map(|p| PaginationSolution {
            total_cost: p.cost,
            break_ends: p.break_ends,
            pages: p.pages,
            exit_state: p.exit_state,
            target_digits: assignment.clone(),
        }))
    }

    fn run_or_resume_recompute(
        &mut self,
        edit_class: IncrementalEditClass,
        step_budget: Option<usize>,
        fresh_start: bool,
        fuel: &mut Fuel,
    ) -> Result<IncrementalCommitReport, FlowError> {
        let mut steps_executed = 0_usize;
        let mut cache_hits = 0_usize;
        let mut recomputes = 0_usize;
        let mut window_fallbacks = 0_usize;

        let mut job = if fresh_start || self.pending.is_none() {
            let assignments = self.enumerate_book_digit_assignments_cached(fuel)?;
            PendingJob {
                edit_class,
                assignments,
                phase: JobPhase::SideBounds {
                    assign_idx: 0,
                    chapter_idx: 0,
                    stage: SideBoundStage::Idle,
                },
            }
        } else {
            let mut j = self.pending.take().ok_or_else(|| {
                FlowError::InvalidInput("missing pending recomputation state".to_string())
            })?;
            j.edit_class = edit_class;
            j
        };

        if let Some(0) = step_budget {
            self.freshness = Freshness::Pending;
            self.pending = Some(job);
            return Ok(IncrementalCommitReport {
                freshness: Freshness::Pending,
                generation: self.generation,
                edit_class,
                total_cost: self.committed.total_cost,
                page_count: self.committed.pages.len() as u64,
                chapter_cache_hits: 0,
                chapter_recomputes: 0,
                window_fallbacks: 0,
                steps_executed: 0,
            });
        }

        let c_len = self.chapters.len();
        let mut scratch = BoundedVec::new();

        loop {
            match &mut job.phase {
                JobPhase::SideBounds {
                    assign_idx,
                    chapter_idx,
                    stage,
                } => {
                    if *assign_idx >= job.assignments.len() {
                        let mut ranked: Vec<RankedAssignment> =
                            Vec::with_capacity(job.assignments.len());
                        for (idx, assignment) in job.assignments.iter().enumerate() {
                            let book_lb =
                                self.compute_book_lb_with(assignment, |c, req, fixed_ch0, sig| {
                                    self.chapters[c].side_bounds.get(&(
                                        req,
                                        fixed_ch0,
                                        sig.to_vec(),
                                    ))
                                })?;
                            ranked.push((book_lb[0][0], idx, book_lb));
                        }
                        ranked.sort_by_key(|&(lb, idx, _)| {
                            (lb.is_none(), lb.unwrap_or(u128::MAX), idx)
                        });

                        let mut probe_order = Vec::with_capacity(ranked.len());
                        if self.generation > 0
                            && let Some(prev_pos) = ranked.iter().position(|&(_, idx, _)| {
                                job.assignments[idx] == self.committed.target_digits
                            })
                        {
                            probe_order.push(prev_pos);
                        }
                        for pos in 0..ranked.len() {
                            if !probe_order.contains(&pos) {
                                probe_order.push(pos);
                            }
                        }

                        job.phase = JobPhase::Probe {
                            ranked,
                            probe_order,
                            probe_order_pos: 0,
                            best_global_cost: None,
                            cursor: None,
                        };
                        continue;
                    }

                    if *chapter_idx >= c_len {
                        *assign_idx += 1;
                        *chapter_idx = 0;
                        *stage = SideBoundStage::Idle;
                        continue;
                    }

                    let c = *chapter_idx;
                    let assignment = &job.assignments[*assign_idx];
                    let req = require_flush_for_chapter(c, c_len, &self.config);
                    let fixed_ch0 = c == 0 && self.chapters[c].has_targets;
                    let sig = self.chapters[c].local_signature(assignment);

                    match stage {
                        SideBoundStage::Idle => {
                            if self.chapters[c].side_bounds.contains_key(&(
                                req,
                                fixed_ch0,
                                sig.clone(),
                            )) && self.chapters[c].heuristics.contains_key(&(
                                req,
                                fixed_ch0,
                                sig.clone(),
                            )) {
                                *chapter_idx += 1;
                                continue;
                            }

                            if let Some(limit) = step_budget
                                && steps_executed >= limit
                            {
                                self.freshness = Freshness::Pending;
                                self.pending = Some(job);
                                return Ok(IncrementalCommitReport {
                                    freshness: Freshness::Pending,
                                    generation: self.generation,
                                    edit_class,
                                    total_cost: self.committed.total_cost,
                                    page_count: self.committed.pages.len() as u64,
                                    chapter_cache_hits: cache_hits,
                                    chapter_recomputes: recomputes,
                                    window_fallbacks,
                                    steps_executed,
                                });
                            }

                            steps_executed += 1;
                            let mut local = self.config;
                            if fixed_ch0 {
                                let hi = usize::from(
                                    digits_base10(self.chapters[c].max_possible_span).min(6) - 1,
                                );
                                let slots = local.page_number_extra_slots_by_digits[hi];
                                local.page_number_extra_slots_by_digits[hi..].fill(slots);
                            }
                            let built = ChapterHeuristic::build_table(
                                &self.chapters[c].input.blocks,
                                &local,
                                assignment,
                                req,
                                self.chapters[c].suffix.as_ref().and_then(|(at, old)| {
                                    old.get(&(req, fixed_ch0, sig.clone()))
                                        .map(|h| (*at, h.as_ref()))
                                }),
                                fuel,
                            )?;
                            self.chapters[c]
                                .heuristics
                                .insert((req, fixed_ch0, sig.clone()), Arc::new(built.heur));
                            if built.need_side_astar
                                && c_len > 1
                                && !self.config.is_digit_sensitive()
                            {
                                let build_transfers = !self.chapters[c].has_targets
                                    && self.config.verso_slack_balance_weight == 0;
                                *stage = SideBoundStage::SideAstar {
                                    cursor: Box::new(SideBoundCursor::new(
                                        build_transfers,
                                        built.dp_side_bound,
                                    )),
                                };
                            } else if fixed_ch0 {
                                let Some(heur) =
                                    self.chapters[c].heuristics.get(&(req, fixed_ch0, sig))
                                else {
                                    *chapter_idx += 1;
                                    continue;
                                };
                                let ch0_cur = Ch0RefineCursor::new(
                                    &self.chapters[c].input.blocks,
                                    &self.config,
                                    assignment,
                                    heur,
                                    built.dp_side_bound,
                                );
                                *stage = SideBoundStage::Ch0Refine {
                                    side_transfers: [None, None],
                                    cursor: Box::new(ch0_cur),
                                };
                            } else {
                                self.chapters[c]
                                    .side_bounds
                                    .insert((req, fixed_ch0, sig), built.dp_side_bound);
                                *chapter_idx += 1;
                            }
                        }
                        SideBoundStage::SideAstar { cursor } => {
                            if let Some(limit) = step_budget
                                && steps_executed >= limit
                            {
                                self.freshness = Freshness::Pending;
                                self.pending = Some(job);
                                return Ok(IncrementalCommitReport {
                                    freshness: Freshness::Pending,
                                    generation: self.generation,
                                    edit_class,
                                    total_cost: self.committed.total_cost,
                                    page_count: self.committed.pages.len() as u64,
                                    chapter_cache_hits: cache_hits,
                                    chapter_recomputes: recomputes,
                                    window_fallbacks,
                                    steps_executed,
                                });
                            }
                            let done = match self.chapters[c].heuristics.get(&(
                                req,
                                fixed_ch0,
                                sig.clone(),
                            )) {
                                Some(heur) => {
                                    steps_executed += 1;
                                    let ctx = ChapterStepCtx {
                                        blocks: &self.chapters[c].input.blocks,
                                        config: &self.config,
                                        target_digits: assignment,
                                        require_flush: req,
                                        heuristic: heur,
                                    };
                                    cursor.step_once(&ctx, &mut scratch, fuel)?
                                }
                                None => true,
                            };
                            if done {
                                let prev = core::mem::replace(stage, SideBoundStage::Idle);
                                if let SideBoundStage::SideAstar { cursor } = prev {
                                    let (side_bound, side_transfers) = cursor.finish();
                                    if fixed_ch0 {
                                        if let Some(heur) =
                                            self.chapters[c].heuristics.get(&(req, fixed_ch0, sig))
                                        {
                                            let ch0_cur = Ch0RefineCursor::new(
                                                &self.chapters[c].input.blocks,
                                                &self.config,
                                                assignment,
                                                heur,
                                                side_bound,
                                            );
                                            *stage = SideBoundStage::Ch0Refine {
                                                side_transfers,
                                                cursor: Box::new(ch0_cur),
                                            };
                                        }
                                    } else {
                                        self.chapters[c]
                                            .side_bounds
                                            .insert((req, fixed_ch0, sig), side_bound);
                                        for (s_idx, tr_opt) in
                                            side_transfers.into_iter().enumerate()
                                        {
                                            if let Some(tr) = tr_opt {
                                                let ep = if s_idx == 0 { 1_u64 } else { 2_u64 };
                                                let _ = self.store_chapter_transfer(
                                                    c, ep, None, req, assignment, tr,
                                                );
                                            }
                                        }
                                        *chapter_idx += 1;
                                    }
                                }
                            }
                        }
                        SideBoundStage::Ch0Refine { cursor, .. } => {
                            if let Some(limit) = step_budget
                                && steps_executed >= limit
                            {
                                self.freshness = Freshness::Pending;
                                self.pending = Some(job);
                                return Ok(IncrementalCommitReport {
                                    freshness: Freshness::Pending,
                                    generation: self.generation,
                                    edit_class,
                                    total_cost: self.committed.total_cost,
                                    page_count: self.committed.pages.len() as u64,
                                    chapter_cache_hits: cache_hits,
                                    chapter_recomputes: recomputes,
                                    window_fallbacks,
                                    steps_executed,
                                });
                            }
                            let done = match self.chapters[c].heuristics.get(&(
                                req,
                                fixed_ch0,
                                sig.clone(),
                            )) {
                                Some(heur) => {
                                    steps_executed += 1;
                                    let ctx = ChapterStepCtx {
                                        blocks: &self.chapters[c].input.blocks,
                                        config: &self.config,
                                        target_digits: assignment,
                                        require_flush: req,
                                        heuristic: heur,
                                    };
                                    cursor.step_once(&ctx, &mut scratch, fuel)?
                                }
                                None => true,
                            };
                            if done {
                                let prev = core::mem::replace(stage, SideBoundStage::Idle);
                                if let SideBoundStage::Ch0Refine {
                                    side_transfers,
                                    cursor,
                                } = prev
                                {
                                    let (side_bound, ch0_tr) = cursor.finish();
                                    self.chapters[c]
                                        .side_bounds
                                        .insert((req, fixed_ch0, sig), side_bound);
                                    if let Some(tr) = ch0_tr {
                                        let _ = self.store_chapter_transfer(
                                            0, 1, None, req, assignment, tr,
                                        );
                                    }
                                    for (s_idx, tr_opt) in side_transfers.into_iter().enumerate() {
                                        if let Some(tr) = tr_opt {
                                            let ep = if s_idx == 0 { 1_u64 } else { 2_u64 };
                                            let _ = self.store_chapter_transfer(
                                                c, ep, None, req, assignment, tr,
                                            );
                                        }
                                    }
                                }
                                *chapter_idx += 1;
                            }
                        }
                    }
                }

                JobPhase::Probe {
                    ranked,
                    probe_order,
                    probe_order_pos,
                    best_global_cost,
                    cursor,
                } => {
                    if *probe_order_pos >= probe_order.len() {
                        if self.config.is_digit_sensitive() {
                            fuel.reserve(c_len * size_of::<width::Prices>())?;
                            let mut prices: Vec<_> = self
                                .chapters
                                .iter_mut()
                                .map(|c| core::mem::take(&mut c.prices))
                                .collect();
                            let result = self.narrow_widths(
                                ranked,
                                &job.assignments,
                                *best_global_cost,
                                &mut prices,
                                fuel,
                            );
                            for (c, p) in self.chapters.iter_mut().zip(prices) {
                                c.prices = p;
                            }
                            result?;
                        }
                        let moved_ranked = core::mem::take(ranked);
                        let ub = *best_global_cost;
                        job.phase = JobPhase::Solve {
                            ranked: moved_ranked,
                            ranked_idx: 0,
                            best_global_cost: ub,
                            best_winner: None,
                            pass: None,
                        };
                        continue;
                    }

                    if cursor.is_none() {
                        let rpos = probe_order[*probe_order_pos];
                        let (lb0, _, _) = &ranked[rpos];
                        if opt_exceeds_cap(*lb0, *best_global_cost)
                            || (best_global_cost.is_some() && *lb0 == *best_global_cost)
                        {
                            *probe_order_pos += 1;
                            continue;
                        }
                        *cursor = Some(Box::new(ProbeCursor {
                            ranked_pos: rpos,
                            chapter_idx: 0,
                            cur_page: 1,
                            cur_verso: None,
                            acc_cost: 0,
                            active_dp: None,
                        }));
                    }

                    let Some(pcur) = cursor.as_mut() else {
                        continue;
                    };
                    let (_, assign_idx, ref book_lb) = ranked[pcur.ranked_pos];
                    let assignment = &job.assignments[assign_idx];

                    if pcur.chapter_idx >= c_len {
                        *best_global_cost = opt_min(*best_global_cost, Some(pcur.acc_cost));
                        *cursor = None;
                        *probe_order_pos += 1;
                        continue;
                    }

                    let c = pcur.chapter_idx;
                    let req = require_flush_for_chapter(c, c_len, &self.config);
                    let sig = self.chapters[c].local_signature(assignment);
                    let Some(heur) = self.chapters[c].heuristics.get(&(
                        req,
                        c == 0 && self.chapters[c].has_targets,
                        sig,
                    )) else {
                        *cursor = None;
                        *probe_order_pos += 1;
                        continue;
                    };

                    if pcur.active_dp.is_none() {
                        let p_side = PageSide::from_page(pcur.cur_page);
                        let Some(rem_lb) = book_lb[c][side_index(p_side)] else {
                            *cursor = None;
                            *probe_order_pos += 1;
                            continue;
                        };
                        let est_total = pcur
                            .acc_cost
                            .checked_add(rem_lb)
                            .ok_or(FlowError::ArithmeticOverflow)?;
                        if exceeds_cap(est_total, *best_global_cost) {
                            *cursor = None;
                            *probe_order_pos += 1;
                            continue;
                        }
                        let mut probe_caps = ExitCap::pair_from_global(
                            *best_global_cost,
                            pcur.acc_cost,
                            &book_lb[c + 1],
                        );
                        let mut pref_ex_opt: Option<usize> = None;
                        if !self.chapters[c].has_targets
                            && heur.suffix_page_floats[0] == 0
                            && !self.config.is_digit_sensitive()
                        {
                            let sig_sb = self.chapters[c].local_signature(assignment);
                            if let Some(sb) =
                                self.chapters[c].side_bounds.get(&(req, false, sig_sb))
                            {
                                let via0 = opt_add(
                                    sb.entry_exits[side_index(p_side)][0],
                                    book_lb[c + 1][0],
                                )?;
                                let via1 = opt_add(
                                    sb.entry_exits[side_index(p_side)][1],
                                    book_lb[c + 1][1],
                                )?;
                                match (via0, via1) {
                                    (Some(v0), Some(v1)) if v0 < v1 => {
                                        pref_ex_opt = Some(0);
                                        probe_caps[1] = ExitCap::Impossible;
                                    }
                                    (Some(v0), Some(v1)) if v1 < v0 => {
                                        pref_ex_opt = Some(1);
                                        probe_caps[0] = ExitCap::Impossible;
                                    }
                                    (Some(_), None) => {
                                        pref_ex_opt = Some(0);
                                        probe_caps[1] = ExitCap::Impossible;
                                    }
                                    (None, Some(_)) => {
                                        pref_ex_opt = Some(1);
                                        probe_caps[0] = ExitCap::Impossible;
                                    }
                                    _ => {}
                                }
                            }
                        }
                        let probe_slack = Some(0);

                        if let Some(tr) = self.lookup_transfer_any(
                            c,
                            pcur.cur_page,
                            pcur.cur_verso,
                            req,
                            assignment,
                        ) && let Some((ch_c, sp, nv)) =
                            pick_best_probe_exit(tr, pcur.cur_page, &book_lb[c + 1])?
                            && pref_ex_opt.is_none_or(|pe| {
                                side_index(PageSide::from_page(pcur.cur_page.saturating_add(sp)))
                                    == pe
                            })
                        {
                            pcur.acc_cost = pcur
                                .acc_cost
                                .checked_add(ch_c)
                                .ok_or(FlowError::ArithmeticOverflow)?;
                            pcur.cur_page = pcur
                                .cur_page
                                .checked_add(sp)
                                .ok_or(FlowError::ArithmeticOverflow)?;
                            pcur.cur_verso = nv;
                            pcur.chapter_idx += 1;
                            continue;
                        }

                        if self.chapters[c].has_targets
                            && !chapter_targets_feasible_from_entry(
                                &self.chapters[c].input.blocks,
                                pcur.cur_page,
                                &self.config,
                                assignment,
                            )
                        {
                            *cursor = None;
                            *probe_order_pos += 1;
                            continue;
                        }

                        pcur.active_dp = Some(ChapterDpCursor::new(
                            ChapterDpSpec {
                                blocks: &self.chapters[c].input.blocks,
                                entry_page: pcur.cur_page,
                                entry_verso_slack: pcur.cur_verso,
                                require_flush: req,
                                has_targets: self.chapters[c].has_targets,
                                config: &self.config,
                                target_digits: assignment,
                                heuristic: heur,
                                exit_caps: probe_caps,
                                desired_slack: probe_slack,
                            },
                            &mut scratch,
                            fuel,
                        )?);
                    }

                    if let Some(limit) = step_budget
                        && steps_executed >= limit
                    {
                        self.freshness = Freshness::Pending;
                        self.pending = Some(job);
                        return Ok(IncrementalCommitReport {
                            freshness: Freshness::Pending,
                            generation: self.generation,
                            edit_class,
                            total_cost: self.committed.total_cost,
                            page_count: self.committed.pages.len() as u64,
                            chapter_cache_hits: cache_hits,
                            chapter_recomputes: recomputes,
                            window_fallbacks,
                            steps_executed,
                        });
                    }

                    let done = match pcur.active_dp.as_mut() {
                        Some(dp) => {
                            steps_executed += 1;
                            dp.step_once(
                                &self.chapters[c].input.blocks,
                                &self.config,
                                assignment,
                                heur,
                                &mut scratch,
                                fuel,
                            )?
                        }
                        None => true,
                    };

                    if done {
                        let Some(dp) = pcur.active_dp.take() else {
                            continue;
                        };
                        let tr = dp.finish(&self.config)?;
                        let chosen = pick_best_probe_exit(&tr, pcur.cur_page, &book_lb[c + 1])?;
                        self.store_chapter_transfer(
                            c,
                            pcur.cur_page,
                            pcur.cur_verso,
                            req,
                            assignment,
                            tr,
                        );
                        recomputes += 1;
                        if let Some((ch_c, sp, nv)) = chosen {
                            pcur.acc_cost = pcur
                                .acc_cost
                                .checked_add(ch_c)
                                .ok_or(FlowError::ArithmeticOverflow)?;
                            pcur.cur_page = pcur
                                .cur_page
                                .checked_add(sp)
                                .ok_or(FlowError::ArithmeticOverflow)?;
                            pcur.cur_verso = nv;
                            pcur.chapter_idx += 1;
                        } else {
                            *cursor = None;
                            *probe_order_pos += 1;
                        }
                    }
                }

                JobPhase::Solve {
                    ranked,
                    ranked_idx,
                    best_global_cost,
                    best_winner,
                    pass,
                } => {
                    if *ranked_idx >= ranked.len() {
                        let winner = best_winner.take().ok_or_else(|| {
                            FlowError::InvalidInput(
                                "no feasible global pagination exists for book".to_string(),
                            )
                        })?;
                        match self.commit_winner(
                            &winner,
                            CommitStats {
                                edit_class,
                                cache_hits,
                                recomputes,
                                window_fallbacks,
                                steps_executed,
                            },
                            fuel,
                        ) {
                            Ok(report) => return Ok(report),
                            Err(err) => {
                                *best_winner = Some(winner);
                                self.pending = Some(job);
                                return Err(err);
                            }
                        }
                    }

                    let (lb0, assign_idx, ref book_lb) = ranked[*ranked_idx];
                    if pass.is_none() {
                        if opt_exceeds_cap(lb0, *best_global_cost) {
                            *ranked_idx += 1;
                            continue;
                        }
                        *pass = Some(Box::new(AssignmentPassCursor::start(
                            c_len,
                            self.generation == 0,
                            vec![false; c_len],
                        )));
                    }

                    let assignment = &job.assignments[assign_idx];
                    let Some(p) = pass.as_mut() else {
                        continue;
                    };

                    if p.chapter_idx >= c_len {
                        let mut best_in_pass: Option<FrontierVal> = None;
                        for &(_, fv) in &p.frontier_entries {
                            let replace = match best_in_pass {
                                None => true,
                                Some(cur) => {
                                    if fv.cost < cur.cost {
                                        true
                                    } else if fv.cost > cur.cost {
                                        false
                                    } else {
                                        let cand_chain =
                                            collect_chain_links(&p.chain_nodes, fv.node_id, None);
                                        let cur_chain =
                                            collect_chain_links(&p.chain_nodes, cur.node_id, None);
                                        self.compare_chains_lex(&cand_chain, &cur_chain, assignment)
                                            == core::cmp::Ordering::Less
                                    }
                                }
                            };
                            if replace {
                                best_in_pass = Some(fv);
                            }
                        }

                        let pass_cost = best_in_pass.map(|b| b.cost);
                        let cmp_bound = opt_min(pass_cost, *best_global_cost);
                        let mut need_fallback = !p.full_mode
                            && p.hit_outside
                            && match (p.least_outside_bound, cmp_bound) {
                                (Some(lo), Some(pc)) => lo <= pc,
                                (Some(_), None) => true,
                                (None, _) => false,
                            };

                        if !need_fallback
                            && !p.full_mode
                            && p.hit_outside
                            && let Some(win_fv) = best_in_pass
                        {
                            let mut cur_id = win_fv.node_id;
                            let mut ch_pos = c_len;
                            while cur_id != u32::MAX && ch_pos > 0 {
                                ch_pos -= 1;
                                let nd = &p.chain_nodes[cur_id as usize];
                                if let Some(out_sl_lb) = p.outside_slack_lb_at[ch_pos] {
                                    let norm_min = nd.ch_slacks.0.max(0);
                                    let norm_max = nd.ch_slacks.1.max(norm_min);
                                    if out_sl_lb < norm_max {
                                        need_fallback = true;
                                        break;
                                    }
                                }
                                cur_id = nd.prev_node;
                            }
                        }

                        if need_fallback {
                            window_fallbacks += 1;
                            self.total_window_fallbacks += 1;
                            let mut ever_fb = core::mem::take(&mut p.ever_fallback_at);
                            for (dst, &saw) in ever_fb.iter_mut().zip(p.saw_outside_at.iter()) {
                                if saw {
                                    *dst = true;
                                }
                            }
                            *pass =
                                Some(Box::new(AssignmentPassCursor::start(c_len, true, ever_fb)));
                            continue;
                        }

                        if let Some(win_fv) = best_in_pass {
                            *best_global_cost = opt_min(*best_global_cost, Some(win_fv.cost));
                            let mut entries = Vec::with_capacity(c_len);
                            let mut cur_id = win_fv.node_id;
                            while cur_id != u32::MAX {
                                let nd = &p.chain_nodes[cur_id as usize];
                                entries.push(ChapterWinEntry {
                                    entry_page: nd.entry_page,
                                    entry_verso_slack: nd.entry_verso_slack,
                                    span: nd.span,
                                    exit_verso_slack: nd.exit_verso_slack,
                                    ch_cost: nd.ch_cost,
                                    ch_slacks: nd.ch_slacks,
                                    ch_used_class: nd.ch_used_class,
                                });
                                cur_id = nd.prev_node;
                            }
                            entries.reverse();

                            let replace = match best_winner {
                                None => true,
                                Some(cur) => {
                                    if win_fv.cost < cur.total_cost {
                                        true
                                    } else if win_fv.cost > cur.total_cost {
                                        false
                                    } else {
                                        let cand_links: Vec<ChainLink> = entries
                                            .iter()
                                            .map(|e| {
                                                (
                                                    e.entry_page,
                                                    e.entry_verso_slack,
                                                    e.span,
                                                    e.exit_verso_slack,
                                                )
                                            })
                                            .collect();
                                        let cur_links: Vec<ChainLink> = cur
                                            .chapter_entries
                                            .iter()
                                            .map(|e| {
                                                (
                                                    e.entry_page,
                                                    e.entry_verso_slack,
                                                    e.span,
                                                    e.exit_verso_slack,
                                                )
                                            })
                                            .collect();
                                        let cand_b =
                                            self.reconstruct_chain_breaks(&cand_links, assignment);
                                        let cur_b = self
                                            .reconstruct_chain_breaks(&cur_links, &cur.assignment);
                                        cand_b < cur_b
                                    }
                                }
                            };
                            if replace {
                                let outside_costs = if p.full_mode {
                                    vec![None; c_len]
                                } else {
                                    p.outside_cost_at.clone()
                                };
                                let outside_slack_lbs = if p.full_mode {
                                    vec![None; c_len]
                                } else {
                                    p.outside_slack_lb_at.clone()
                                };
                                *best_winner = Some(Winner {
                                    assignment: assignment.clone(),
                                    total_cost: win_fv.cost,
                                    chapter_entries: entries,
                                    chapter_fallbacks: p.ever_fallback_at.clone(),
                                    chapter_outside_costs: outside_costs,
                                    chapter_outside_slack_lbs: outside_slack_lbs,
                                });
                            }
                        }

                        *pass = None;
                        *ranked_idx += 1;
                        continue;
                    }

                    if p.entry_cursor >= p.frontier_entries.len() {
                        let next_vec: Vec<(OuterKey, FrontierVal)> =
                            core::mem::take(&mut p.next_frontier).into_iter().collect();
                        p.frontier_entries = next_vec;
                        p.entry_cursor = 0;
                        p.chapter_idx += 1;
                        if p.frontier_entries.is_empty() {
                            p.chapter_idx = c_len;
                        }
                        continue;
                    }

                    let c = p.chapter_idx;
                    let ((entry_page, entry_verso), prefix) = p.frontier_entries[p.entry_cursor];
                    let req = require_flush_for_chapter(c, c_len, &self.config);
                    let side = PageSide::from_page(entry_page);
                    let Some(rem_lb) = book_lb[c][side_index(side)] else {
                        p.entry_cursor += 1;
                        continue;
                    };
                    let lb = prefix
                        .cost
                        .checked_add(rem_lb)
                        .ok_or(FlowError::ArithmeticOverflow)?;
                    if exceeds_cap(lb, *best_global_cost) {
                        p.entry_cursor += 1;
                        continue;
                    }

                    let nom_p = self.nominal_entry_pages.get(c).copied().unwrap_or(1);
                    let w_lo = nom_p.saturating_sub(self.window_radius).max(1);
                    let w_hi = nom_p.saturating_add(self.window_radius);
                    if !p.full_mode && c > 0 && (entry_page < w_lo || entry_page > w_hi) {
                        p.hit_outside = true;
                        p.saw_outside_at[c] = true;
                        p.least_outside_bound = opt_min(p.least_outside_bound, Some(lb));
                        p.outside_cost_at[c] = opt_min(p.outside_cost_at[c], Some(lb));
                        let sl_lb = chapter_excluded_max_slack_lb_sp(
                            &self.chapters[c],
                            entry_page,
                            req,
                            assignment,
                            &self.config,
                        )?;
                        p.outside_slack_lb_at[c] =
                            Some(p.outside_slack_lb_at[c].map_or(sl_lb, |prev| prev.min(sl_lb)));
                        p.entry_cursor += 1;
                        continue;
                    }

                    let needed_caps =
                        ExitCap::pair_from_global(*best_global_cost, prefix.cost, &book_lb[c + 1]);

                    if p.active_dp.is_none() {
                        if let Some(limit) = step_budget
                            && steps_executed >= limit
                        {
                            self.freshness = Freshness::Pending;
                            self.pending = Some(job);
                            return Ok(IncrementalCommitReport {
                                freshness: Freshness::Pending,
                                generation: self.generation,
                                edit_class,
                                total_cost: self.committed.total_cost,
                                page_count: self.committed.pages.len() as u64,
                                chapter_cache_hits: cache_hits,
                                chapter_recomputes: recomputes,
                                window_fallbacks,
                                steps_executed,
                            });
                        }

                        if let Some(used_class) = self.cached_transfer_kind(
                            c,
                            entry_page,
                            entry_verso,
                            req,
                            assignment,
                            needed_caps,
                        ) {
                            steps_executed += 1;
                            cache_hits += 1;
                            self.expand_outer_transitions(
                                OuterExpandArgs {
                                    chapter_idx: c,
                                    entry_page,
                                    entry_verso,
                                    require_flush: req,
                                    prefix,
                                    used_class,
                                    assignment,
                                    next_book_lb: &book_lb[c + 1],
                                    best_global_cost: *best_global_cost,
                                },
                                &mut p.chain_nodes,
                                &mut p.next_frontier,
                                fuel,
                            )?;
                            p.entry_cursor += 1;
                            continue;
                        }

                        let sig = self.chapters[c].local_signature(assignment);
                        let Some(heur) = self.chapters[c].heuristics.get(&(
                            req,
                            c == 0 && self.chapters[c].has_targets,
                            sig.clone(),
                        )) else {
                            p.entry_cursor += 1;
                            continue;
                        };
                        let mut solve_caps = needed_caps;
                        let ch_ref = &self.chapters[c];
                        let existing_tr = if ch_ref.is_class_eligible(&self.config, entry_page) {
                            let side_k = PageSide::from_page(entry_page);
                            let d_key =
                                class_digit_key(self.config.is_digit_sensitive(), entry_page);
                            ch_ref
                                .class_cache
                                .get(&(side_k, d_key, entry_verso, req, sig))
                        } else {
                            ch_ref.exact_cache.get(&(entry_page, entry_verso, req, sig))
                        };
                        if let Some(old_tr) = existing_tr {
                            for (cap_slot, &old_cap) in
                                solve_caps.iter_mut().zip(old_tr.proved_caps.iter())
                            {
                                if old_cap.satisfies(*cap_slot) {
                                    *cap_slot = ExitCap::Impossible;
                                }
                            }
                        }
                        p.active_dp = Some(ChapterDpCursor::new(
                            ChapterDpSpec {
                                blocks: &self.chapters[c].input.blocks,
                                entry_page,
                                entry_verso_slack: entry_verso,
                                require_flush: req,
                                has_targets: self.chapters[c].has_targets,
                                config: &self.config,
                                target_digits: assignment,
                                heuristic: heur,
                                exit_caps: solve_caps,
                                desired_slack: None,
                            },
                            &mut scratch,
                            fuel,
                        )?);
                    }

                    if let Some(limit) = step_budget
                        && steps_executed >= limit
                    {
                        self.freshness = Freshness::Pending;
                        self.pending = Some(job);
                        return Ok(IncrementalCommitReport {
                            freshness: Freshness::Pending,
                            generation: self.generation,
                            edit_class,
                            total_cost: self.committed.total_cost,
                            page_count: self.committed.pages.len() as u64,
                            chapter_cache_hits: cache_hits,
                            chapter_recomputes: recomputes,
                            window_fallbacks,
                            steps_executed,
                        });
                    }

                    let sig = self.chapters[c].local_signature(assignment);
                    let done = match (
                        p.active_dp.as_mut(),
                        self.chapters[c].heuristics.get(&(
                            req,
                            c == 0 && self.chapters[c].has_targets,
                            sig,
                        )),
                    ) {
                        (Some(dp), Some(heur)) => {
                            steps_executed += 1;
                            dp.step_once(
                                &self.chapters[c].input.blocks,
                                &self.config,
                                assignment,
                                heur,
                                &mut scratch,
                                fuel,
                            )?
                        }
                        _ => true,
                    };

                    if done {
                        let Some(dp) = p.active_dp.take() else {
                            continue;
                        };
                        let tr = dp.finish(&self.config)?;
                        let used_class = self.store_chapter_transfer(
                            c,
                            entry_page,
                            entry_verso,
                            req,
                            assignment,
                            tr,
                        );
                        recomputes += 1;
                        self.expand_outer_transitions(
                            OuterExpandArgs {
                                chapter_idx: c,
                                entry_page,
                                entry_verso,
                                require_flush: req,
                                prefix,
                                used_class,
                                assignment,
                                next_book_lb: &book_lb[c + 1],
                                best_global_cost: *best_global_cost,
                            },
                            &mut p.chain_nodes,
                            &mut p.next_frontier,
                            fuel,
                        )?;
                        p.entry_cursor += 1;
                    }
                }
            }
        }
    }

    fn expand_outer_transitions(
        &self,
        args: OuterExpandArgs<'_>,
        chain_nodes: &mut Vec<ChainNode>,
        next_frontier: &mut BTreeMap<OuterKey, FrontierVal>,
        fuel: &mut Fuel,
    ) -> Result<(), FlowError> {
        let c = args.chapter_idx;
        let entry_page = args.entry_page;
        let entry_verso = args.entry_verso;
        let require_flush = args.require_flush;
        let prefix = args.prefix;
        let used_class = args.used_class;
        let assignment = args.assignment;
        let next_book_lb = args.next_book_lb;
        let best_global_cost = args.best_global_cost;
        let Some(transfer) = self.get_cached_transfer_ref(
            c,
            entry_page,
            entry_verso,
            require_flush,
            assignment,
            used_class,
        ) else {
            return Ok(());
        };
        for (&(span, exit_verso), exit_entry) in &transfer.exits {
            let exit_page = entry_page
                .checked_add(span)
                .ok_or(FlowError::ArithmeticOverflow)?;
            let total_cost = prefix
                .cost
                .checked_add(exit_entry.cost)
                .ok_or(FlowError::ArithmeticOverflow)?;
            let Some(after_lb) = next_book_lb[side_index(PageSide::from_page(exit_page))] else {
                continue;
            };
            let est = total_cost
                .checked_add(after_lb)
                .ok_or(FlowError::ArithmeticOverflow)?;
            if exceeds_cap(est, best_global_cost) {
                continue;
            }
            let out_key = (exit_page, exit_verso);
            let replace = match next_frontier.get(&out_key) {
                None => true,
                Some(cur) => {
                    if total_cost < cur.cost {
                        true
                    } else if total_cost > cur.cost {
                        false
                    } else {
                        let cand_chain = collect_chain_links(
                            chain_nodes,
                            prefix.node_id,
                            Some((entry_page, entry_verso, span, exit_verso)),
                        );
                        let cur_chain = collect_chain_links(chain_nodes, cur.node_id, None);
                        self.compare_chains_lex(&cand_chain, &cur_chain, assignment)
                            == core::cmp::Ordering::Less
                    }
                }
            };
            if replace {
                if !next_frontier.contains_key(&out_key) {
                    reserve_map_entry::<OuterKey, FrontierVal>(fuel)?;
                }
                fuel.reserve(core::mem::size_of::<ChainNode>())?;
                let new_id = chain_nodes.len() as u32;
                chain_nodes.push(ChainNode {
                    prev_node: prefix.node_id,
                    entry_page,
                    entry_verso_slack: entry_verso,
                    span,
                    exit_verso_slack: exit_verso,
                    ch_cost: exit_entry.cost,
                    ch_slacks: (exit_entry.min_slack_sp, exit_entry.max_slack_sp),
                    ch_used_class: used_class,
                });
                next_frontier.insert(
                    out_key,
                    FrontierVal {
                        cost: total_cost,
                        node_id: new_id,
                    },
                );
            }
        }
        Ok(())
    }

    fn commit_winner(
        &mut self,
        winner: &Winner,
        stats: CommitStats,
        fuel: &mut Fuel,
    ) -> Result<IncrementalCommitReport, FlowError> {
        let c_len = self.chapters.len();
        let mut all_pages: BoundedVec<PageStep> = BoundedVec::new();
        let mut all_breaks: BoundedVec<usize> = BoundedVec::new();
        let mut chapter_entry_pages: BoundedVec<u64> = BoundedVec::new();
        chapter_entry_pages.try_reserve_exact(c_len, fuel)?;
        let mut chapter_entry_bounds: BoundedVec<BoundaryState> = BoundedVec::new();
        chapter_entry_bounds.try_reserve_exact(c_len, fuel)?;
        let mut chapter_exit_bounds: BoundedVec<BoundaryState> = BoundedVec::new();
        chapter_exit_bounds.try_reserve_exact(c_len, fuel)?;
        let mut chapter_tie_breaks: BoundedVec<Vec<u64>> = BoundedVec::new();
        chapter_tie_breaks.try_reserve_exact(c_len, fuel)?;
        let mut final_exit_state = PageDpState::flushed(1);
        let mut block_offset = 0_usize;

        for (c, entry) in winner.chapter_entries.iter().enumerate() {
            let entry_p = entry.entry_page;
            let span = entry.span;
            let req = require_flush_for_chapter(c, c_len, &self.config);
            let exit_p = entry_p
                .checked_add(span)
                .ok_or(FlowError::ArithmeticOverflow)?;
            chapter_entry_pages.push(entry_p, fuel)?;
            let transfer = self
                .get_cached_transfer_ref(
                    c,
                    entry_p,
                    entry.entry_verso_slack,
                    req,
                    &winner.assignment,
                    entry.ch_used_class,
                )
                .ok_or_else(|| {
                    FlowError::InvalidInput(
                        "missing cached chapter transfer for winner".to_string(),
                    )
                })?;
            let exit_entry = transfer
                .exits
                .get(&(span, entry.exit_verso_slack))
                .ok_or_else(|| {
                    FlowError::InvalidInput("missing exit span for winning chapter".to_string())
                })?;
            let delta_page = i128::from(entry_p) - i128::from(transfer.base_entry_page);

            let mut ch_tie: BoundedVec<u64> = BoundedVec::new();
            ch_tie.try_reserve_exact(exit_entry.break_ends.len().max(1), fuel)?;
            for &b in &exit_entry.break_ends {
                let global_b = b + block_offset;
                all_breaks.push(global_b, fuel)?;
                let off = (global_b as u64).max(1);
                if ch_tie.last().is_none_or(|&prev| off > prev) {
                    ch_tie.push(off, fuel)?;
                }
            }
            if ch_tie.is_empty() {
                ch_tie.push((block_offset as u64 + 1).max(1), fuel)?;
            }
            chapter_tie_breaks.push(ch_tie.into_vec(), fuel)?;

            let start_page_idx = all_pages.len();
            for mut p in exit_entry.pages.iter().copied() {
                p.page = (i128::from(p.page) + delta_page) as u64;
                p.boundary_in.page = (i128::from(p.boundary_in.page) + delta_page) as u64;
                p.boundary_out.page = (i128::from(p.boundary_out.page) + delta_page) as u64;
                p.start_block += block_offset;
                p.end_block += block_offset;
                all_pages.push(p, fuel)?;
            }
            let first_b_in = all_pages
                .get(start_page_idx)
                .map_or(BoundaryState::flushed(entry_p), |p| p.boundary_in);
            let last_b_out = all_pages
                .last()
                .map_or(BoundaryState::flushed(exit_p), |p| p.boundary_out);
            chapter_entry_bounds.push(first_b_in, fuel)?;
            chapter_exit_bounds.push(last_b_out, fuel)?;

            final_exit_state = exit_entry.exit_state;
            final_exit_state.boundary.page = exit_p;
            block_offset += self.chapters[c].input.blocks.len();
        }

        for chapter in &mut self.chapters {
            chapter.suffix = None;
        }
        let page_count = all_pages.len() as u64;
        let width_cuts =
            WidthCutRecord::for_page_count_metered(page_count, self.config.page_width_sp, fuel)?;

        let next_gen = self.generation + 1;
        let next_gen_digits = usize::from(digits_base10(next_gen));
        let mut snapshots: BoundedVec<ChapterIslandSnapshot> = BoundedVec::new();
        snapshots.try_reserve_exact(c_len, fuel)?;
        let mut tie_breaks_iter = chapter_tie_breaks.into_vec().into_iter();
        for (c, entry) in winner.chapter_entries.iter().enumerate() {
            let entry_p = entry.entry_page;
            let span = entry.span;
            let ch_cost = entry.ch_cost;
            let (w_min, w_max) = entry.ch_slacks;
            let exit_p = entry_p
                .checked_add(span)
                .ok_or(FlowError::ArithmeticOverflow)?;
            let end_p = exit_p.saturating_sub(1).max(entry_p);
            let d_entry = digits_base10(entry_p);
            let crosses_border = d_entry != digits_base10(end_p);
            let page_key = if !crosses_border && entry.ch_used_class && d_entry <= 6 {
                PageKey::class(PageSide::from_page(entry_p), d_entry)?
            } else {
                PageKey::exact(entry_p)?
            };
            let cut_id = if crosses_border {
                match width_cuts
                    .iter()
                    .find(|wc| wc.cut_page > entry_p && wc.cut_page <= end_p)
                {
                    Some(wc) => Some(reserve_string(&wc.cut_id, fuel)?),
                    None => None,
                }
            } else {
                None
            };
            let norm_min = w_min.max(0);
            let norm_max = w_max.max(norm_min);
            let outside_cost = winner.chapter_outside_costs[c];
            let least_outside_sp = match (outside_cost, winner.chapter_outside_slack_lbs[c]) {
                (Some(_), Some(sl_lb)) => sl_lb,
                _ => i64::MAX,
            };

            let island_id = reserve_string(&self.chapters[c].input.island_id, fuel)?;
            let chapter_ref = reserve_string(&self.chapters[c].input.chapter_ref, fuel)?;
            let c_digits = if c == 0 {
                1_usize
            } else {
                usize::from(digits_base10(c as u64))
            };
            let row_id_len = 8_usize
                .saturating_add(c_digits)
                .saturating_add(next_gen_digits);
            fuel.reserve(row_id_len)?;
            let mut row_id = String::new();
            row_id
                .try_reserve_exact(row_id_len)
                .map_err(|_| weavon_base::fuel::BudgetError::BytesExhausted)?;
            use core::fmt::Write as _;
            let _ = write!(&mut row_id, "srow_c{c}_g{next_gen}");
            let tie_break_offsets = tie_breaks_iter.next().unwrap_or_default();

            snapshots.push(
                ChapterIslandSnapshot {
                    island_id,
                    chapter_ref,
                    forced_break_before: true,
                    page_key,
                    entry_boundary: chapter_entry_bounds[c],
                    exit_boundary: chapter_exit_bounds[c],
                    state_row: WindowedStateRow {
                        row_id,
                        cut_id,
                        window_min_sp: norm_min,
                        window_max_sp: norm_max,
                        least_outside_sp,
                        least_outside_cost: outside_cost,
                        best_cost: ch_cost,
                        tie_break_offsets,
                        fallback_triggered: winner.chapter_fallbacks[c],
                    },
                },
                fuel,
            )?;
        }

        let mut target_digits = BTreeMap::new();
        for (&tid, &d) in &winner.assignment {
            reserve_map_entry::<u32, u8>(fuel)?;
            target_digits.insert(tid, d);
        }

        self.generation = next_gen;
        self.freshness = Freshness::Exact;
        self.pending = None;
        self.nominal_entry_pages = chapter_entry_pages.into_vec();
        self.committed = PaginationSolution {
            total_cost: winner.total_cost,
            break_ends: all_breaks.into_vec(),
            pages: all_pages.into_vec(),
            exit_state: final_exit_state,
            target_digits,
        };
        self.island_snapshots = snapshots.into_vec();
        self.width_cuts = width_cuts;

        Ok(IncrementalCommitReport {
            freshness: Freshness::Exact,
            generation: self.generation,
            edit_class: stats.edit_class,
            total_cost: self.committed.total_cost,
            page_count,
            chapter_cache_hits: stats.cache_hits,
            chapter_recomputes: stats.recomputes,
            window_fallbacks: stats.window_fallbacks,
            steps_executed: stats.steps_executed,
        })
    }

    fn reconstruct_chain_breaks(
        &self,
        links: &[ChainLink],
        assignment: &BTreeMap<u32, u8>,
    ) -> Vec<usize> {
        let c_len = self.chapters.len();
        let mut out = Vec::new();
        let mut offset = 0_usize;
        for (c, &(ep, ev, sp, exv)) in links.iter().enumerate() {
            let req = require_flush_for_chapter(c, c_len, &self.config);
            if let Some(tr) = self
                .get_cached_transfer_ref(c, ep, ev, req, assignment, false)
                .or_else(|| self.get_cached_transfer_ref(c, ep, ev, req, assignment, true))
                && let Some(ex) = tr.exits.get(&(sp, exv))
            {
                for &b in &ex.break_ends {
                    out.push(b + offset);
                }
            }
            offset += self.chapters[c].input.blocks.len();
        }
        out
    }

    fn compare_chains_lex(
        &self,
        a: &[ChainLink],
        b: &[ChainLink],
        assignment: &BTreeMap<u32, u8>,
    ) -> core::cmp::Ordering {
        let ba = self.reconstruct_chain_breaks(a, assignment);
        let bb = self.reconstruct_chain_breaks(b, assignment);
        ba.cmp(&bb)
    }

    fn lookup_transfer_any(
        &self,
        c: usize,
        entry_page: u64,
        entry_verso: Option<i64>,
        require_flush: bool,
        assignment: &BTreeMap<u32, u8>,
    ) -> Option<&ChapterTransfer> {
        let ch = &self.chapters[c];
        let local_sig = ch.local_signature(assignment);
        if let Some(tr) =
            ch.exact_cache
                .get(&(entry_page, entry_verso, require_flush, local_sig.clone()))
            && !tr.exits.is_empty()
        {
            return Some(tr);
        }
        if ch.is_class_eligible(&self.config, entry_page) {
            let side = PageSide::from_page(entry_page);
            let d_key = class_digit_key(self.config.is_digit_sensitive(), entry_page);
            if let Some(tr) =
                ch.class_cache
                    .get(&(side, d_key, entry_verso, require_flush, local_sig))
                && !tr.exits.is_empty()
            {
                return Some(tr);
            }
        }
        None
    }

    fn cached_transfer_kind(
        &self,
        c: usize,
        entry_page: u64,
        entry_verso: Option<i64>,
        require_flush: bool,
        assignment: &BTreeMap<u32, u8>,
        query_caps: [ExitCap; 2],
    ) -> Option<bool> {
        let ch = &self.chapters[c];
        let local_sig = ch.local_signature(assignment);
        if let Some(tr) =
            ch.exact_cache
                .get(&(entry_page, entry_verso, require_flush, local_sig.clone()))
            && tr.satisfies_caps(query_caps)
        {
            return Some(false);
        }
        if ch.is_class_eligible(&self.config, entry_page) {
            let side = PageSide::from_page(entry_page);
            let d_key = class_digit_key(self.config.is_digit_sensitive(), entry_page);
            if let Some(tr) =
                ch.class_cache
                    .get(&(side, d_key, entry_verso, require_flush, local_sig))
                && tr.satisfies_caps(query_caps)
            {
                return Some(true);
            }
        }
        None
    }

    fn get_cached_transfer_ref(
        &self,
        chapter_idx: usize,
        entry_page: u64,
        entry_verso: Option<i64>,
        require_flush: bool,
        assignment: &BTreeMap<u32, u8>,
        prefer_class: bool,
    ) -> Option<&ChapterTransfer> {
        let ch = &self.chapters[chapter_idx];
        let local_sig = ch.local_signature(assignment);
        let eligible_class = ch.is_class_eligible(&self.config, entry_page);
        let side = PageSide::from_page(entry_page);
        let d_key = class_digit_key(self.config.is_digit_sensitive(), entry_page);

        if prefer_class
            && eligible_class
            && let Some(tr) =
                ch.class_cache
                    .get(&(side, d_key, entry_verso, require_flush, local_sig.clone()))
        {
            return Some(tr);
        }
        if let Some(tr) =
            ch.exact_cache
                .get(&(entry_page, entry_verso, require_flush, local_sig.clone()))
        {
            return Some(tr);
        }
        if eligible_class
            && let Some(tr) =
                ch.class_cache
                    .get(&(side, d_key, entry_verso, require_flush, local_sig))
        {
            return Some(tr);
        }
        None
    }

    fn store_chapter_transfer(
        &mut self,
        c: usize,
        entry_page: u64,
        entry_verso: Option<i64>,
        require_flush: bool,
        assignment: &BTreeMap<u32, u8>,
        transfer: ChapterTransfer,
    ) -> bool {
        let digit_sensitive = self.config.is_digit_sensitive();
        let eligible = self.chapters[c].is_class_eligible(&self.config, entry_page);
        let ch = &mut self.chapters[c];
        let local_sig = ch.local_signature(assignment);
        if eligible {
            let side = PageSide::from_page(entry_page);
            let d_key = class_digit_key(digit_sensitive, entry_page);
            let key = (side, d_key, entry_verso, require_flush, local_sig);
            if let Some(old) = ch.class_cache.get_mut(&key) {
                old.merge_from(transfer);
            } else {
                ch.class_cache.insert(key, transfer);
            }
            true
        } else {
            let key = (entry_page, entry_verso, require_flush, local_sig);
            if let Some(old) = ch.exact_cache.get_mut(&key) {
                old.merge_from(transfer);
            } else {
                ch.exact_cache.insert(key, transfer);
            }
            false
        }
    }
}

struct CommitStats {
    edit_class: IncrementalEditClass,
    cache_hits: usize,
    recomputes: usize,
    window_fallbacks: usize,
    steps_executed: usize,
}

type ChainLink = (u64, Option<i64>, u64, Option<i64>);

struct OuterExpandArgs<'a> {
    chapter_idx: usize,
    entry_page: u64,
    entry_verso: Option<i64>,
    require_flush: bool,
    prefix: FrontierVal,
    used_class: bool,
    assignment: &'a BTreeMap<u32, u8>,
    next_book_lb: &'a [Option<u128>; 2],
    best_global_cost: Option<u128>,
}

fn validate_book_chapters_targets(chapters: &[ChapterInput]) -> Result<(), FlowError> {
    let mut defined = BTreeSet::new();
    for ch in chapters {
        for blk in &ch.blocks {
            if let Some(tid) = blk.target_id
                && !defined.insert(tid)
            {
                return Err(FlowError::InvalidInput(format!(
                    "duplicate target_id {tid}"
                )));
            }
        }
    }
    for ch in chapters {
        for blk in &ch.blocks {
            for xref in &blk.cross_refs {
                if !defined.contains(&xref.target_id) {
                    return Err(FlowError::InvalidInput(format!(
                        "unresolved cross-reference target_id {}",
                        xref.target_id
                    )));
                }
            }
        }
    }
    Ok(())
}

fn pick_best_probe_exit(
    tr: &ChapterTransfer,
    cur_page: u64,
    next_lb: &[Option<u128>; 2],
) -> Result<Option<(u128, u64, Option<i64>)>, FlowError> {
    let mut best: Option<(u128, u128, u64, Option<i64>)> = None;
    for (&(span, next_v), ex) in &tr.exits {
        let next_p = cur_page
            .checked_add(span)
            .ok_or(FlowError::ArithmeticOverflow)?;
        let next_s = side_index(PageSide::from_page(next_p));
        let Some(suf_lb) = next_lb[next_s] else {
            continue;
        };
        let est = ex
            .cost
            .checked_add(suf_lb)
            .ok_or(FlowError::ArithmeticOverflow)?;
        if best.is_none_or(|(be, _, _, _)| est < be) {
            best = Some((est, ex.cost, span, next_v));
        }
    }
    Ok(best.map(|(_, c, sp, nv)| (c, sp, nv)))
}

fn collect_chain_links(
    nodes: &[ChainNode],
    mut id: u32,
    extra: Option<ChainLink>,
) -> Vec<ChainLink> {
    let mut out = Vec::new();
    while id != u32::MAX {
        let nd = &nodes[id as usize];
        out.push((
            nd.entry_page,
            nd.entry_verso_slack,
            nd.span,
            nd.exit_verso_slack,
        ));
        id = nd.prev_node;
    }
    out.reverse();
    if let Some(e) = extra {
        out.push(e);
    }
    out
}

fn reconstruct_front_steps(nodes: &[EdgeNode], mut node_id: u32) -> Vec<PageStep> {
    let mut steps = Vec::new();
    while node_id != u32::MAX {
        let node = &nodes[node_id as usize];
        steps.push(node.step);
        node_id = node.prev_node;
    }
    steps.reverse();
    steps
}

/// Both paths reach the same page and block. Walk back to the shared prefix,
/// keeping the order of the first differing break. Identical breaks can
/// distribute notes differently. Order those paths by their first differing
/// boundary so that a tighter lower bound cannot change the chosen frame.
fn earlier_prefix(nodes: &[EdgeNode], mut a: u32, mut b: u32) -> bool {
    let mut earlier_break = None;
    let mut earlier_boundary = false;
    while a != b {
        let left = &nodes[a as usize];
        let right = &nodes[b as usize];
        if left.step.end_block != right.step.end_block {
            earlier_break = Some(left.step.end_block < right.step.end_block);
        } else if left.step.boundary_out != right.step.boundary_out {
            earlier_boundary = left.step.boundary_out < right.step.boundary_out;
        }
        a = left.prev_node;
        b = right.prev_node;
    }
    earlier_break.unwrap_or(earlier_boundary)
}

fn reconstruct_front_breaks(nodes: &[EdgeNode], node_id: u32) -> Vec<usize> {
    let mut breaks = Vec::new();
    let mut id = node_id;
    while id != u32::MAX {
        let node = &nodes[id as usize];
        breaks.push(node.step.end_block);
        id = node.prev_node;
    }
    breaks.reverse();
    breaks
}

fn reconstruct_back_steps(nodes: &[EdgeNode], mut node_id: u32) -> Vec<PageStep> {
    let mut steps = Vec::new();
    while node_id != u32::MAX {
        let node = &nodes[node_id as usize];
        steps.push(node.step);
        node_id = node.prev_node;
    }
    steps
}

fn slack_bounds_sp(pages: &[PageStep], line_height_sp: Sp) -> Result<(i64, i64), FlowError> {
    let mut mn = i64::MAX;
    let mut mx = 0_i64;
    for p in pages {
        let s = line_height_sp
            .checked_mul(i64::from(p.slack_lines))
            .ok_or(FlowError::ArithmeticOverflow)?
            .0;
        if s < mn {
            mn = s;
        }
        if s > mx {
            mx = s;
        }
    }
    if mn == i64::MAX {
        mn = 0;
    }
    Ok((mn, mx))
}

fn chapter_excluded_max_slack_lb_sp(
    ch: &ChapterRuntime,
    entry_page: u64,
    require_flush: bool,
    assignment: &BTreeMap<u32, u8>,
    config: &PageModelConfig,
) -> Result<i64, FlowError> {
    if entry_page == 0 || entry_page == u64::MAX {
        return Ok(0);
    }
    let d_entry = digits_base10(entry_page);
    let max_end_page = entry_page.saturating_add(ch.max_possible_span.saturating_sub(1));
    let d_end = digits_base10(max_end_page);
    let idx_lo = usize::from(d_entry.saturating_sub(1)).min(5);
    let idx_hi = usize::from(d_end.saturating_sub(1)).min(5);

    let mut c_r_min = u32::MAX;
    let mut c_v_min = u32::MAX;
    let mut c_max = 0_u32;
    for idx in idx_lo..=idx_hi {
        let extra = config.page_number_extra_slots_by_digits[idx];
        let rc = config.recto_capacity_lines.saturating_sub(extra);
        let vc = config.verso_capacity_lines.saturating_sub(extra);
        c_r_min = c_r_min.min(rc);
        c_v_min = c_v_min.min(vc);
        c_max = c_max.max(rc).max(vc);
    }
    if c_max == 0 {
        return Ok(0);
    }
    let c_max_u128 = u128::from(c_max);
    let fli = u128::from(config.float_lines_per_item);

    let n = ch.input.blocks.len();
    let mut body_sum = 0_u128;
    let mut note_sum = 0_u128;
    let mut tb_sum = 0_u128;
    let mut page_float_sum = 0_u128;
    let mut margin_sum = 0_u128;
    let mut cont_sum = 0_u128;
    let mut cur_bin = 0_u128;
    let mut greedy_body_pages = 0_u128;

    let first_page_cap = u128::from(config.capacity_lines_for_page(entry_page));
    for (i, blk) in ch.input.blocks.iter().enumerate() {
        let eff = u128::from(blk.effective_lines(assignment));
        body_sum = body_sum.saturating_add(eff);
        note_sum = note_sum.saturating_add(u128::from(blk.note_lines));
        tb_sum = tb_sum
            .saturating_add(u128::from(blk.floats.top))
            .saturating_add(u128::from(blk.floats.bottom));
        page_float_sum = page_float_sum.saturating_add(u128::from(blk.floats.page));
        margin_sum = margin_sum.saturating_add(u128::from(blk.floats.margin));
        if i + 1 < n {
            cont_sum = cont_sum.saturating_add(u128::from(blk.continuation_lines_on_next));
        }
        let page_cap = if greedy_body_pages <= 1 {
            first_page_cap
        } else {
            c_max_u128
        };
        if greedy_body_pages == 0 {
            greedy_body_pages = 1;
            cur_bin = eff;
        } else if cur_bin.saturating_add(eff) <= page_cap {
            cur_bin = cur_bin.saturating_add(eff);
        } else {
            greedy_body_pages = greedy_body_pages.saturating_add(1);
            cur_bin = eff;
        }
    }

    let mut k_min = greedy_body_pages.max(1);
    if require_flush {
        let total_req = body_sum
            .saturating_add(note_sum)
            .saturating_add(tb_sum.saturating_mul(fli));
        k_min = k_min.max(total_req.div_ceil(c_max_u128));
        if note_sum > 0 && config.max_note_lines_per_page > 0 {
            k_min = k_min.max(note_sum.div_ceil(u128::from(config.max_note_lines_per_page)));
        }
        if tb_sum > 0 && config.max_floats_per_page > 0 {
            k_min = k_min.max(tb_sum.div_ceil(u128::from(config.max_floats_per_page)));
        }
        if page_float_sum > 0 && config.allow_float_only_pages {
            k_min = k_min.max(page_float_sum.saturating_add(greedy_body_pages));
        }
        if margin_sum > 0 && config.max_margin_floats_per_page > 0 {
            k_min = k_min.max(margin_sum.div_ceil(u128::from(config.max_margin_floats_per_page)));
        }
    }

    let u_max = body_sum
        .saturating_add(note_sum)
        .saturating_add(tb_sum.saturating_mul(fli))
        .saturating_add(cont_sum);
    let pair_cap = u128::from(c_r_min).saturating_add(u128::from(c_v_min));
    let entry_cap = match PageSide::from_page(entry_page) {
        PageSide::Recto => u128::from(c_r_min),
        PageSide::Verso => u128::from(c_v_min),
    };

    let m_even = k_min.div_ceil(2);
    let even_cap = m_even.saturating_mul(pair_cap);
    let lb_even = if even_cap > u_max {
        (even_cap - u_max).div_ceil(m_even.saturating_mul(2))
    } else {
        0
    };

    let k_odd = if k_min % 2 == 1 { k_min } else { k_min + 1 };
    let m_odd = k_odd / 2;
    let odd_cap = m_odd.saturating_mul(pair_cap).saturating_add(entry_cap);
    let lb_odd_at_k0 = if odd_cap > u_max {
        (odd_cap - u_max).div_ceil(k_odd)
    } else {
        0
    };
    let lb_odd = if entry_cap.saturating_mul(2) > pair_cap.saturating_add(u_max.saturating_mul(2)) {
        lb_odd_at_k0.min(pair_cap / 2 + 1)
    } else {
        lb_odd_at_k0
    };

    let min_slack_lines = lb_even.min(lb_odd);
    let lines_i64 = i64::try_from(min_slack_lines).map_err(|_| FlowError::ArithmeticOverflow)?;
    let sp = config
        .line_height_sp
        .checked_mul(lines_i64)
        .ok_or(FlowError::ArithmeticOverflow)?;
    Ok(sp.0.max(0))
}

fn chapter_min_pages_1d(
    blocks: &[FlowBlock],
    config: &PageModelConfig,
    assignment: &BTreeMap<u32, u8>,
    require_flush: bool,
    max_cap: u64,
    fuel: &mut Fuel,
) -> Result<Option<u64>, FlowError> {
    let n = blocks.len();
    if n == 0 {
        return Ok(Some(0));
    }
    let fli = u128::from(config.float_lines_per_item);
    let mut eff_bv: BoundedVec<u64> = BoundedVec::new();
    eff_bv.try_reserve_exact(n, fuel)?;
    let mut extra_bv: BoundedVec<u128> = BoundedVec::new();
    extra_bv.try_reserve_exact(n, fuel)?;

    let mut ch_body_lines: u128 = 0;
    let mut ch_note_lines: u128 = 0;
    let mut ch_tb_floats: u128 = 0;
    let mut ch_page_floats: u128 = 0;
    let mut ch_margin_floats: u128 = 0;
    let mut cur_bin: u64 = 0;
    let mut greedy_body_pages: u64 = 0;

    for blk in blocks {
        let eff = u64::from(blk.effective_lines(assignment));
        if eff > max_cap {
            return Ok(None);
        }
        if greedy_body_pages == 0 {
            greedy_body_pages = 1;
            cur_bin = eff;
        } else if cur_bin.saturating_add(eff) <= max_cap {
            cur_bin = cur_bin.saturating_add(eff);
        } else {
            greedy_body_pages = greedy_body_pages.saturating_add(1);
            cur_bin = eff;
        }
        let tb = u128::from(blk.floats.top).saturating_add(u128::from(blk.floats.bottom));
        let blk_extra = u128::from(blk.note_lines).saturating_add(tb.saturating_mul(fli));
        eff_bv.push(eff, fuel)?;
        extra_bv.push(blk_extra, fuel)?;
        ch_body_lines = ch_body_lines.saturating_add(u128::from(eff));
        ch_note_lines = ch_note_lines.saturating_add(u128::from(blk.note_lines));
        ch_tb_floats = ch_tb_floats.saturating_add(tb);
        ch_page_floats = ch_page_floats.saturating_add(u128::from(blk.floats.page));
        ch_margin_floats = ch_margin_floats.saturating_add(u128::from(blk.floats.margin));
    }

    if !require_flush {
        return Ok(Some(greedy_body_pages));
    }
    if ch_note_lines > 0 && config.max_note_lines_per_page == 0 {
        return Ok(None);
    }
    if ch_tb_floats > 0 && (config.max_floats_per_page == 0 || config.float_lines_per_item == 0) {
        return Ok(None);
    }
    if ch_page_floats > 0 && !config.allow_float_only_pages {
        return Ok(None);
    }
    if ch_margin_floats > 0 && config.max_margin_floats_per_page == 0 {
        return Ok(None);
    }

    let page_float_pages: u64 = if config.allow_float_only_pages {
        ch_page_floats.min(u128::from(u64::MAX)) as u64
    } else {
        0
    };
    let total_lines = ch_body_lines
        .saturating_add(ch_note_lines)
        .saturating_add(ch_tb_floats.saturating_mul(fli));
    let mut lb: u64 = greedy_body_pages
        .max(
            total_lines
                .div_ceil(u128::from(max_cap))
                .min(u128::from(u64::MAX)) as u64,
        )
        .max(greedy_body_pages.saturating_add(page_float_pages));
    if ch_note_lines > 0 && config.max_note_lines_per_page > 0 {
        lb = lb.max(
            ch_note_lines
                .div_ceil(u128::from(config.max_note_lines_per_page))
                .min(u128::from(u64::MAX)) as u64,
        );
    }
    if ch_tb_floats > 0 && config.max_floats_per_page > 0 {
        lb = lb.max(
            ch_tb_floats
                .div_ceil(u128::from(config.max_floats_per_page))
                .min(u128::from(u64::MAX)) as u64,
        );
    }
    if ch_margin_floats > 0 && config.max_margin_floats_per_page > 0 {
        lb = lb.max(
            ch_margin_floats
                .div_ceil(u128::from(config.max_margin_floats_per_page))
                .min(u128::from(u64::MAX)) as u64,
        );
    }

    if ch_note_lines == 0 && ch_tb_floats == 0 {
        return Ok(Some(lb));
    }

    let eff = eff_bv.into_vec();
    let blk_extra = extra_bv.into_vec();
    let max_note_cap = if ch_note_lines > 0 {
        u128::from(config.max_note_lines_per_page)
    } else {
        0
    };
    let max_tb_lines_cap = if ch_tb_floats > 0 {
        u128::from(config.max_floats_per_page).saturating_mul(fli)
    } else {
        0
    };
    let extra_cap_sum = max_note_cap.saturating_add(max_tb_lines_cap);
    let flush_abs = u128::from(max_cap).min(extra_cap_sum);

    let mut next_e_bv: BoundedVec<u128> = BoundedVec::new();
    next_e_bv.try_reserve_exact(n + 1, fuel)?;
    let mut next_e = next_e_bv.into_vec();
    next_e.resize(n + 1, u128::MAX);

    let mut frontier_bv: BoundedVec<(usize, u128)> = BoundedVec::new();
    frontier_bv.try_reserve_exact(n + 1, fuel)?;
    frontier_bv.push((0, 0), fuel)?;
    let mut frontier = frontier_bv.into_vec();

    let mut next_frontier_bv: BoundedVec<(usize, u128)> = BoundedVec::new();
    next_frontier_bv.try_reserve_exact(n + 1, fuel)?;
    let mut next_frontier = next_frontier_bv.into_vec();

    let mut best_finish: Option<u64> = None;
    let mut pages: u64 = 0;

    while !frontier.is_empty() {
        pages = pages.saturating_add(1);
        if best_finish.is_some_and(|bf| pages >= bf) {
            break;
        }
        fuel.step(1)?;
        let mut min_j = usize::MAX;
        let mut max_j = 0_usize;

        for &(i, e_in) in &frontier {
            let mut body: u64 = 0;
            let mut add_e: u128 = 0;
            for j in (i + 1)..=n {
                let Some(nb) = body.checked_add(eff[j - 1]) else {
                    break;
                };
                if nb > max_cap {
                    break;
                }
                body = nb;
                add_e = add_e.saturating_add(blk_extra[j - 1]);
                let room = u128::from(max_cap - body);
                let abs_cap = room.min(extra_cap_sum);
                let e_out = e_in.saturating_add(add_e).saturating_sub(abs_cap);
                if j == n {
                    let flush_for_e = if e_out == 0 {
                        0_u64
                    } else if flush_abs == 0 {
                        continue;
                    } else {
                        e_out.div_ceil(flush_abs).min(u128::from(u64::MAX)) as u64
                    };
                    let finish = pages.saturating_add(flush_for_e.max(page_float_pages));
                    best_finish = Some(best_finish.map_or(finish, |cur| cur.min(finish)));
                } else if e_out < next_e[j] {
                    next_e[j] = e_out;
                    if j < min_j {
                        min_j = j;
                    }
                    if j > max_j {
                        max_j = j;
                    }
                }
            }
        }

        next_frontier.clear();
        if min_j <= max_j {
            let mut best_e = u128::MAX;
            for j in (min_j..=max_j).rev() {
                let e = next_e[j];
                next_e[j] = u128::MAX;
                if e < best_e {
                    best_e = e;
                    next_frontier.push((j, e));
                }
            }
        }
        core::mem::swap(&mut frontier, &mut next_frontier);
    }

    Ok(best_finish.map(|bf| bf.max(lb)))
}

fn assignment_min_pages_feasible(
    chapters: &[ChapterRuntime],
    config: &PageModelConfig,
    assignment: &BTreeMap<u32, u8>,
    max_cap: u64,
    caches: &mut [BTreeMap<(bool, LocalTargetSig), Option<u64>>],
    fuel: &mut Fuel,
) -> Result<bool, FlowError> {
    let c_len = chapters.len();
    let mut book_min_pages: u128 = 0;
    let mut forced_page = 1_u64;

    for (c, ch) in chapters.iter().enumerate() {
        if config.is_digit_sensitive() {
            let mut forced_lines = 0;
            for b in &ch.input.blocks {
                let lines = u64::from(b.effective_lines(assignment));
                if forced_lines + lines > max_cap {
                    forced_lines = 0;
                    forced_page = forced_page.saturating_add(1);
                }
                forced_lines += lines;
                if let Some(id) = b.target_id {
                    let width = assignment[&id];
                    let first = pow10_u64(width - 1).unwrap_or(u64::MAX);
                    if first > forced_page {
                        forced_page = first;
                        forced_lines = lines;
                    }
                    if digits_base10(forced_page) > width {
                        return Ok(false);
                    }
                }
            }
            forced_page = forced_page.saturating_add(1);
        }
        let req = require_flush_for_chapter(c, c_len, config);
        if ch.has_targets {
            let mut cur_bin: u64 = 0;
            let mut page_offset: u128 = 0;
            let mut has_started = false;
            for blk in &ch.input.blocks {
                let eff = u64::from(blk.effective_lines(assignment));
                if eff > max_cap {
                    return Ok(false);
                }
                if !has_started {
                    has_started = true;
                    cur_bin = eff;
                    page_offset = 0;
                } else if cur_bin.saturating_add(eff) <= max_cap {
                    cur_bin = cur_bin.saturating_add(eff);
                } else {
                    page_offset = page_offset.saturating_add(1);
                    cur_bin = eff;
                }
                if let Some(tid) = blk.target_id
                    && let Some(&expected_d) = assignment.get(&tid)
                {
                    let min_page = 1_u128
                        .saturating_add(book_min_pages)
                        .saturating_add(page_offset)
                        .min(u128::from(u64::MAX - 1)) as u64;
                    if digits_base10(min_page) > expected_d {
                        return Ok(false);
                    }
                }
            }
        }

        let sig = ch.local_signature(assignment);
        let key = (req, sig);
        let span_opt = if let Some(&cached) = caches[c].get(&key) {
            cached
        } else {
            let computed =
                chapter_min_pages_1d(&ch.input.blocks, config, assignment, req, max_cap, fuel)?;
            reserve_map_entry::<(bool, LocalTargetSig), Option<u64>>(fuel)?;
            fuel.reserve(
                key.1
                    .len()
                    .saturating_mul(core::mem::size_of::<(u32, u8)>()),
            )?;
            caches[c].insert(key, computed);
            computed
        };
        let Some(ch_min_span) = span_opt else {
            return Ok(false);
        };
        book_min_pages = book_min_pages.saturating_add(u128::from(ch_min_span));
    }
    Ok(true)
}

fn enumerate_book_digit_assignments_with_caches(
    chapters: &[ChapterRuntime],
    config: &PageModelConfig,
    caches: &mut [BTreeMap<(bool, LocalTargetSig), Option<u64>>],
    fuel: &mut Fuel,
) -> Result<Vec<BTreeMap<u32, u8>>, FlowError> {
    if !chapters.iter().any(|c| c.has_targets) {
        let mut single = BoundedVec::new();
        single.push(BTreeMap::new(), fuel)?;
        return Ok(single.into_vec());
    }
    let min_extra_slot = config
        .page_number_extra_slots_by_digits
        .iter()
        .copied()
        .min()
        .unwrap_or(0);
    let max_cap_u64 = u64::from(
        config
            .recto_capacity_lines
            .max(config.verso_capacity_lines)
            .saturating_sub(min_extra_slot)
            .max(1),
    );
    let max_cap = u128::from(max_cap_u64);
    let min_cap = config
        .recto_capacity_lines
        .min(config.verso_capacity_lines)
        .saturating_sub(
            *config
                .page_number_extra_slots_by_digits
                .iter()
                .max()
                .unwrap_or(&0),
        );
    let float_slots = min_cap
        .checked_div(config.float_lines_per_item)
        .unwrap_or(0)
        .min(config.max_floats_per_page);

    let mut target_ids: BoundedVec<u32> = BoundedVec::new();
    let mut min_digits: BoundedVec<u8> = BoundedVec::new();
    let mut max_digits: BoundedVec<u8> = BoundedVec::new();

    let c_len = chapters.len();
    let mut book_min_pages: u128 = 0;
    let mut book_max_pages: u128 = 0;

    for (c, ch) in chapters.iter().enumerate() {
        let req = require_flush_for_chapter(c, c_len, config);
        let mut ch_body_lines: u128 = 0;
        let mut ch_note_lines: u128 = 0;
        let mut ch_tb_floats: u128 = 0;
        let mut ch_page_floats: u128 = 0;
        let mut ch_margin_floats: u128 = 0;
        let mut ch_extra_pages: u128 = 0;
        let mut cur_bin: u128 = 0;
        let mut page_offset: u128 = 0;
        let mut has_started = false;

        for (idx, blk) in ch.input.blocks.iter().enumerate() {
            fuel.step(1)?;
            let mut min_extra = 0_u64;
            for xref in &blk.cross_refs {
                let mn = xref
                    .extra_lines_by_digits
                    .iter()
                    .copied()
                    .min()
                    .unwrap_or(0);
                min_extra = min_extra.saturating_add(u64::from(mn));
            }
            let blk_min = u128::from(blk.base_lines).saturating_add(u128::from(min_extra));
            if !has_started {
                has_started = true;
                cur_bin = blk_min;
                page_offset = 0;
            } else if cur_bin.saturating_add(blk_min) <= max_cap {
                cur_bin = cur_bin.saturating_add(blk_min);
            } else {
                page_offset = page_offset.saturating_add(1);
                cur_bin = blk_min;
            }

            if let Some(tid) = blk.target_id {
                let min_page = 1_u128
                    .saturating_add(book_min_pages)
                    .saturating_add(page_offset)
                    .min(u128::from(u64::MAX - 1)) as u64;
                let max_page = 1_u128
                    .saturating_add(book_max_pages)
                    .saturating_add(idx as u128)
                    .saturating_add(ch_extra_pages)
                    .min(u128::from(u64::MAX - 1)) as u64;
                target_ids.push(tid, fuel)?;
                min_digits.push(digits_base10(min_page), fuel)?;
                max_digits.push(digits_base10(max_page), fuel)?;
            }
            ch_body_lines = ch_body_lines.saturating_add(blk_min);
            ch_note_lines = ch_note_lines.saturating_add(u128::from(blk.note_lines));
            ch_tb_floats = ch_tb_floats
                .saturating_add(u128::from(blk.floats.top))
                .saturating_add(u128::from(blk.floats.bottom));
            ch_page_floats = ch_page_floats.saturating_add(u128::from(blk.floats.page));
            ch_margin_floats = ch_margin_floats.saturating_add(u128::from(blk.floats.margin));
            if config.allow_float_only_pages {
                ch_extra_pages = ch_extra_pages.saturating_add(u128::from(blk.floats.page));
            }
            if config.max_note_lines_per_page > 0 {
                ch_extra_pages = ch_extra_pages.saturating_add(u128::from(blk.note_lines));
            }
        }

        let greedy_body_pages = if has_started {
            page_offset.saturating_add(1)
        } else {
            0
        };
        let mut ch_min_span = greedy_body_pages;
        if req {
            let tb_lines = ch_tb_floats.saturating_mul(u128::from(config.float_lines_per_item));
            let total_lines = ch_body_lines
                .saturating_add(ch_note_lines)
                .saturating_add(tb_lines);
            ch_min_span = ch_min_span.max(total_lines.div_ceil(max_cap));
            if config.allow_float_only_pages {
                ch_min_span = ch_min_span.max(ch_page_floats.saturating_add(greedy_body_pages));
            }
            if ch_note_lines > 0 && config.max_note_lines_per_page > 0 {
                ch_min_span = ch_min_span
                    .max(ch_note_lines.div_ceil(u128::from(config.max_note_lines_per_page)));
            }
            if ch_tb_floats > 0 && config.max_floats_per_page > 0 {
                ch_min_span =
                    ch_min_span.max(ch_tb_floats.div_ceil(u128::from(config.max_floats_per_page)));
            }
            if ch_margin_floats > 0 && config.max_margin_floats_per_page > 0 {
                ch_min_span = ch_min_span
                    .max(ch_margin_floats.div_ceil(u128::from(config.max_margin_floats_per_page)));
            }
        }

        book_min_pages = book_min_pages.saturating_add(ch_min_span);
        let mut max_span = u128::from(ch.max_possible_span);
        if float_slots > 0 && config.max_margin_floats_per_page > 0 {
            let text_and_queues = ch.input.blocks.len() as u128 + ch_note_lines + ch_page_floats;
            let body_flushes = ch_tb_floats.div_ceil(u128::from(float_slots));
            let margin_flushes =
                ch_margin_floats.div_ceil(u128::from(config.max_margin_floats_per_page));
            max_span = max_span.min(text_and_queues + body_flushes.max(margin_flushes));
        }
        book_max_pages = book_max_pages.saturating_add(max_span);
    }

    let t_len = target_ids.len();
    let mut cur: BoundedVec<u8> = BoundedVec::new();
    cur.try_reserve_exact(t_len, fuel)?;
    for _ in 0..t_len {
        cur.push(1, fuel)?;
    }

    let mut stack: BoundedVec<(usize, u8)> = BoundedVec::new();
    stack.try_reserve_exact(t_len.saturating_add(1), fuel)?;
    stack.push((0, min_digits[0].max(1)), fuel)?;

    let mut out: BoundedVec<BTreeMap<u32, u8>> = BoundedVec::new();
    while let Some((pos, next_d)) = stack.pop() {
        fuel.step(1)?;
        if pos == t_len {
            let mut m = BTreeMap::new();
            for (&tid, &d) in target_ids.iter().zip(cur.iter()) {
                reserve_map_entry::<u32, u8>(fuel)?;
                m.insert(tid, d);
            }
            if assignment_min_pages_feasible(chapters, config, &m, max_cap_u64, caches, fuel)? {
                out.push(m, fuel)?;
            }
            continue;
        }
        if next_d > max_digits[pos] {
            continue;
        }
        if next_d < max_digits[pos] {
            stack.push((pos, next_d + 1), fuel)?;
        }
        cur[pos] = next_d;
        let child_lo = if pos + 1 < t_len {
            next_d.max(min_digits[pos + 1])
        } else {
            next_d
        };
        stack.push((pos + 1, child_lo), fuel)?;
    }
    Ok(out.into_vec())
}

fn chapter_targets_feasible_from_entry(
    blocks: &[FlowBlock],
    entry_page: u64,
    config: &PageModelConfig,
    target_digits: &BTreeMap<u32, u8>,
) -> bool {
    let min_extra_slot = config
        .page_number_extra_slots_by_digits
        .iter()
        .copied()
        .min()
        .unwrap_or(0);
    let max_cap = u128::from(
        config
            .recto_capacity_lines
            .max(config.verso_capacity_lines)
            .saturating_sub(min_extra_slot)
            .max(1),
    );

    let mut cur_bin: u128 = 0;
    let mut page_offset: u128 = 0;
    let mut has_started = false;
    let mut cum_extra_pages: u128 = 0;

    for (idx, blk) in blocks.iter().enumerate() {
        let eff = u128::from(blk.effective_lines(target_digits));
        if eff > max_cap {
            return false;
        }
        if !has_started {
            has_started = true;
            cur_bin = eff;
            page_offset = 0;
        } else if cur_bin.saturating_add(eff) <= max_cap {
            cur_bin = cur_bin.saturating_add(eff);
        } else {
            page_offset = page_offset.saturating_add(1);
            cur_bin = eff;
        }
        if let Some(tid) = blk.target_id
            && let Some(&expected_d) = target_digits.get(&tid)
        {
            let min_page = u128::from(entry_page)
                .saturating_add(page_offset)
                .min(u128::from(u64::MAX - 1)) as u64;
            let max_page = u128::from(entry_page)
                .saturating_add(idx as u128)
                .saturating_add(cum_extra_pages)
                .min(u128::from(u64::MAX - 1)) as u64;
            let min_d = digits_base10(min_page);
            let max_d = digits_base10(max_page);
            if expected_d < min_d || expected_d > max_d {
                return false;
            }
        }
        if config.allow_float_only_pages {
            cum_extra_pages = cum_extra_pages.saturating_add(u128::from(blk.floats.page));
        }
        if config.max_note_lines_per_page > 0 {
            cum_extra_pages = cum_extra_pages.saturating_add(u128::from(blk.note_lines));
        }
    }
    true
}

#[derive(Clone, Copy)]
struct ChapterDpCtx<'a> {
    blocks: &'a [FlowBlock],
    config: &'a PageModelConfig,
    target_digits: &'a BTreeMap<u32, u8>,
}

fn run_forward_dp_range(
    ctx: &ChapterDpCtx<'_>,
    range: core::ops::RangeInclusive<usize>,
    front: &mut [BTreeMap<PageDpState, (u128, u32)>],
    nodes: &mut Vec<EdgeNode>,
    scratch: &mut BoundedVec<EnumeratedPageStep>,
    fuel: &mut Fuel,
) -> Result<usize, FlowError> {
    let mut steps = 0_usize;
    let mut page_worklist: BTreeSet<(u64, PageDpState)> = BTreeSet::new();
    for i in range {
        page_worklist.clear();
        for &st in front[i].keys() {
            page_worklist.insert((st.boundary.page, st));
        }
        while let Some((_, state)) = page_worklist.pop_first() {
            let Some(&(cost, node_id)) = front[i].get(&state) else {
                continue;
            };
            if i == ctx.blocks.len()
                && (!ctx.config.require_final_flush || state.boundary.is_flushed())
            {
                continue;
            }
            while scratch.pop().is_some() {}
            enumerate_page_transitions_into(
                ctx.blocks,
                i,
                state,
                ctx.config,
                ctx.target_digits,
                scratch,
                fuel,
            )?;
            steps += 1;
            for tr in scratch.iter().copied() {
                let target_i = tr.step.end_block;
                let next_cost = cost
                    .checked_add(tr.step.page_cost)
                    .ok_or(FlowError::ArithmeticOverflow)?;
                let replace = match front[target_i].get(&tr.next_state) {
                    None => {
                        reserve_map_entry::<PageDpState, (u128, u32)>(fuel)?;
                        true
                    }
                    Some(&(cur_cost, cur_node)) => {
                        if next_cost < cur_cost {
                            true
                        } else if next_cost > cur_cost {
                            false
                        } else {
                            let mut cand_breaks = reconstruct_front_breaks(nodes, node_id);
                            cand_breaks.push(tr.step.end_block);
                            let cur_breaks = reconstruct_front_breaks(nodes, cur_node);
                            cand_breaks < cur_breaks
                        }
                    }
                };
                if replace {
                    fuel.reserve(core::mem::size_of::<EdgeNode>())?;
                    let new_id = nodes.len() as u32;
                    nodes.push(EdgeNode {
                        prev_node: node_id,
                        step: tr.step,
                    });
                    front[target_i].insert(tr.next_state, (next_cost, new_id));
                    if target_i == i {
                        page_worklist.insert((tr.next_state.boundary.page, tr.next_state));
                    }
                }
            }
        }
    }
    Ok(steps)
}

fn cmp_back_breaks(
    back_nodes: &[EdgeNode],
    cand_first_end: usize,
    mut cand_tail: u32,
    cur_head: u32,
) -> core::cmp::Ordering {
    if cur_head == u32::MAX {
        return core::cmp::Ordering::Greater;
    }
    let cur_e = &back_nodes[cur_head as usize];
    match cand_first_end.cmp(&cur_e.step.end_block) {
        core::cmp::Ordering::Equal => {}
        ord => return ord,
    }
    let mut cur_tail = cur_e.prev_node;
    while cand_tail != u32::MAX && cur_tail != u32::MAX {
        let a = &back_nodes[cand_tail as usize];
        let b = &back_nodes[cur_tail as usize];
        match a.step.end_block.cmp(&b.step.end_block) {
            core::cmp::Ordering::Equal => {
                cand_tail = a.prev_node;
                cur_tail = b.prev_node;
            }
            ord => return ord,
        }
    }
    match (cand_tail == u32::MAX, cur_tail == u32::MAX) {
        (true, true) => core::cmp::Ordering::Equal,
        (true, false) => core::cmp::Ordering::Less,
        (false, true) => core::cmp::Ordering::Greater,
        (false, false) => core::cmp::Ordering::Equal,
    }
}

fn canonical_back_state(state: PageDpState, side_only: bool) -> PageDpState {
    if side_only {
        let mut s = state;
        s.boundary.page = match PageSide::from_page(state.boundary.page) {
            PageSide::Recto => 1,
            PageSide::Verso => 2,
        };
        s
    } else {
        state
    }
}

fn eval_back_exits(
    ctx: &ChapterDpCtx<'_>,
    root_idx: usize,
    root_state: PageDpState,
    side_only: bool,
    back_nodes: &mut Vec<EdgeNode>,
    memo: &mut BackMemoMap,
    fuel: &mut Fuel,
) -> Result<BackMemoVal, FlowError> {
    let root_rem = ctx.blocks.len() - root_idx;
    let root_canon = canonical_back_state(root_state, side_only);
    if let Some(&hit) = memo.get(&(root_rem, root_canon)) {
        return Ok(hit);
    }
    if root_idx == ctx.blocks.len()
        && (!ctx.config.require_final_flush || root_canon.boundary.is_flushed())
    {
        let val = Some((0, u32::MAX, root_canon));
        reserve_map_entry::<(usize, PageDpState), BackMemoVal>(fuel)?;
        memo.insert((root_rem, root_canon), val);
        return Ok(val);
    }

    struct BackFrame {
        rem: usize,
        state: PageDpState,
        tr_start: usize,
        tr_end: usize,
        next_tr: usize,
        best: BackMemoVal,
    }

    let mut entered = 0_usize;
    let res = (|| -> Result<BackMemoVal, FlowError> {
        let mut stack: BoundedVec<BackFrame> = BoundedVec::new();
        let mut tr_pool: BoundedVec<EnumeratedPageStep> = BoundedVec::new();
        fuel.enter()?;
        entered += 1;
        let root_start = tr_pool.len();
        enumerate_page_transitions_into(
            ctx.blocks,
            root_idx,
            root_canon,
            ctx.config,
            ctx.target_digits,
            &mut tr_pool,
            fuel,
        )?;
        let root_end = tr_pool.len();
        stack.push(
            BackFrame {
                rem: root_rem,
                state: root_canon,
                tr_start: root_start,
                tr_end: root_end,
                next_tr: root_start,
                best: None,
            },
            fuel,
        )?;

        while let Some(frame) = stack.last_mut() {
            if frame.next_tr < frame.tr_end {
                let tr = tr_pool[frame.next_tr];
                let child_idx = tr.step.end_block;
                let child_rem = ctx.blocks.len() - child_idx;
                let child_state = canonical_back_state(tr.next_state, side_only);
                let child_key = (child_rem, child_state);
                if let Some(&tail_opt) = memo.get(&child_key) {
                    if let Some((tail_cost, tail_node, exit_st)) = tail_opt {
                        let total = tr
                            .step
                            .page_cost
                            .checked_add(tail_cost)
                            .ok_or(FlowError::ArithmeticOverflow)?;
                        let replace = match frame.best {
                            None => true,
                            Some((cur_cost, cur_node, _)) => match total.cmp(&cur_cost) {
                                core::cmp::Ordering::Less => true,
                                core::cmp::Ordering::Greater => false,
                                core::cmp::Ordering::Equal => {
                                    cmp_back_breaks(
                                        back_nodes,
                                        tr.step.end_block,
                                        tail_node,
                                        cur_node,
                                    ) == core::cmp::Ordering::Less
                                }
                            },
                        };
                        if replace {
                            fuel.reserve(core::mem::size_of::<EdgeNode>())?;
                            let edge_id = u32::try_from(back_nodes.len())
                                .map_err(|_| FlowError::ArithmeticOverflow)?;
                            back_nodes.push(EdgeNode {
                                prev_node: tail_node,
                                step: tr.step,
                            });
                            frame.best = Some((total, edge_id, exit_st));
                        }
                    }
                    frame.next_tr += 1;
                } else if child_idx == ctx.blocks.len()
                    && (!ctx.config.require_final_flush || child_state.boundary.is_flushed())
                {
                    reserve_map_entry::<(usize, PageDpState), BackMemoVal>(fuel)?;
                    memo.insert(child_key, Some((0, u32::MAX, child_state)));
                } else {
                    fuel.enter()?;
                    entered += 1;
                    let c_start = tr_pool.len();
                    enumerate_page_transitions_into(
                        ctx.blocks,
                        child_idx,
                        child_state,
                        ctx.config,
                        ctx.target_digits,
                        &mut tr_pool,
                        fuel,
                    )?;
                    let c_end = tr_pool.len();
                    stack.push(
                        BackFrame {
                            rem: child_rem,
                            state: child_state,
                            tr_start: c_start,
                            tr_end: c_end,
                            next_tr: c_start,
                            best: None,
                        },
                        fuel,
                    )?;
                }
            } else if let Some(done) = stack.pop() {
                while tr_pool.len() > done.tr_start {
                    let _ = tr_pool.pop();
                }
                fuel.leave()?;
                entered -= 1;
                reserve_map_entry::<(usize, PageDpState), BackMemoVal>(fuel)?;
                memo.insert((done.rem, done.state), done.best);
            }
        }

        memo.get(&(root_rem, root_canon))
            .copied()
            .ok_or_else(|| FlowError::InvalidInput("missing root back memo entry".to_string()))
    })();

    while entered > 0 {
        let _ = fuel.leave();
        entered -= 1;
    }
    res
}

/// Standalone two-table join helper exposing exact `F(cut, s) + G(cut, s)` joining over
/// a continuous block sequence (used for direct verification of `E13`, `E14`, `E15`, `E27`
/// against incomplete-state controls).
pub fn join_front_and_back_exact(
    blocks: &[FlowBlock],
    cut_index: usize,
    entry_page: u64,
    config: &PageModelConfig,
    target_digits: &BTreeMap<u32, u8>,
    window_radius: Option<u64>,
    fuel: &mut Fuel,
) -> Result<(PaginationSolution, bool), FlowError> {
    if cut_index > blocks.len() {
        return Err(FlowError::InvalidInput(
            "cut_index out of bounds".to_string(),
        ));
    }
    if entry_page == 0 {
        return Err(FlowError::InvalidInput(
            "entry_page must be >= 1".to_string(),
        ));
    }
    if entry_page == u64::MAX {
        return Err(FlowError::ArithmeticOverflow);
    }
    validate_blocks_targets(blocks, Some(target_digits))?;

    let n = blocks.len();
    let mut front: Vec<BTreeMap<PageDpState, (u128, u32)>> = vec![BTreeMap::new(); n + 1];
    let mut front_nodes: Vec<EdgeNode> = Vec::new();
    let mut scratch = BoundedVec::new();
    front[0].insert(PageDpState::flushed(entry_page), (0, u32::MAX));

    let ctx = ChapterDpCtx {
        blocks,
        config,
        target_digits,
    };

    if cut_index > 0 {
        let _ = run_forward_dp_range(
            &ctx,
            0..=(cut_index - 1),
            &mut front,
            &mut front_nodes,
            &mut scratch,
            fuel,
        )?;
    }

    let mut crossing_states: Vec<(usize, PageDpState, u128, u32)> = Vec::new();
    for (b, row) in front.iter().enumerate().skip(cut_index) {
        for (&st, &(cost, nid)) in row {
            crossing_states.push((b, st, cost, nid));
        }
    }

    let mut back_nodes: Vec<EdgeNode> = Vec::new();
    let mut back_memo: BackMemoMap = BTreeMap::new();

    let nominal_page = crossing_states
        .iter()
        .map(|(_, st, _, _)| st.boundary.page)
        .min()
        .unwrap_or(entry_page);

    let max_cap = config
        .recto_capacity_lines
        .max(config.verso_capacity_lines)
        .max(1);
    let min_page_cost = u128::from(config.base_page_cost)
        + u128::from(config.recto_page_cost.min(config.verso_page_cost));

    let has_targets = blocks.iter().any(|b| b.target_id.is_some());
    let side_only = !config.is_digit_sensitive() && !has_targets && entry_page < u64::MAX / 2;

    let eval_join = |allow_outside: bool,
                     back_nodes: &mut Vec<EdgeNode>,
                     back_memo: &mut BackMemoMap,
                     fuel: &mut Fuel|
     -> Result<(Option<PaginationSolution>, Option<u128>, bool), FlowError> {
        let mut best: Option<PaginationSolution> = None;
        let mut least_outside: Option<u128> = None;
        let mut saw_outside = false;

        for &(b, st, pref_cost, pref_nid) in &crossing_states {
            if !allow_outside
                && let Some(rad) = window_radius
                && st.boundary.page.abs_diff(nominal_page) > rad
            {
                saw_outside = true;
                let rem_lines: u64 = blocks[b..]
                    .iter()
                    .map(|blk| u64::from(blk.effective_lines(target_digits)))
                    .sum();
                let lb_pages = rem_lines.div_ceil(u64::from(max_cap));
                let lb = pref_cost
                    .checked_add(
                        u128::from(lb_pages)
                            .checked_mul(min_page_cost)
                            .ok_or(FlowError::ArithmeticOverflow)?,
                    )
                    .ok_or(FlowError::ArithmeticOverflow)?;
                least_outside = opt_min(least_outside, Some(lb));
                continue;
            }

            if let Some((suf_cost, suf_nid, mut exit_st)) =
                eval_back_exits(&ctx, b, st, side_only, back_nodes, back_memo, fuel)?
            {
                let total_cost = pref_cost
                    .checked_add(suf_cost)
                    .ok_or(FlowError::ArithmeticOverflow)?;
                let mut pages = reconstruct_front_steps(&front_nodes, pref_nid);
                let mut back_steps = reconstruct_back_steps(back_nodes, suf_nid);
                if side_only {
                    let mut cur_page = st.boundary.page;
                    for step in &mut back_steps {
                        let next_page = cur_page
                            .checked_add(1)
                            .ok_or(FlowError::ArithmeticOverflow)?;
                        step.page = cur_page;
                        step.boundary_in.page = cur_page;
                        step.boundary_out.page = next_page;
                        cur_page = next_page;
                    }
                    exit_st.boundary.page = cur_page;
                }
                pages.extend(back_steps);
                let break_ends: Vec<usize> = pages.iter().map(|p| p.end_block).collect();
                let replace = match &best {
                    None => true,
                    Some(cur) => (total_cost, &break_ends) < (cur.total_cost, &cur.break_ends),
                };
                if replace {
                    best = Some(PaginationSolution {
                        total_cost,
                        break_ends,
                        pages,
                        exit_state: exit_st,
                        target_digits: target_digits.clone(),
                    });
                }
            }
        }
        Ok((best, least_outside, saw_outside))
    };

    let (win_best, least_outside, saw_outside) = eval_join(
        window_radius.is_none(),
        &mut back_nodes,
        &mut back_memo,
        fuel,
    )?;
    let win_cost = win_best.as_ref().map(|b| b.total_cost);

    let need_fb = window_radius.is_some()
        && saw_outside
        && match (least_outside, win_cost) {
            (Some(lo), Some(wc)) => lo <= wc,
            (Some(_), None) => true,
            (None, _) => false,
        };

    let (final_best, triggered_fallback) = if need_fb {
        let (full_best, _, _) = eval_join(true, &mut back_nodes, &mut back_memo, fuel)?;
        (full_best, true)
    } else {
        (win_best, false)
    };

    let sol = final_best.unwrap_or_else(|| PaginationSolution {
        total_cost: COST_INF,
        break_ends: Vec::new(),
        pages: Vec::new(),
        exit_state: PageDpState::flushed(entry_page),
        target_digits: target_digits.clone(),
    });
    Ok((sol, triggered_fallback))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn m04_budget_one_bounds_dp_expansions_on_500_blocks_with_target() -> Result<(), FlowError> {
        let mut blocks: Vec<FlowBlock> = (0..500_u64).map(|i| FlowBlock::plain(i, 1)).collect();
        blocks[1].target_id = Some(1);
        let ch = ChapterInput {
            island_id: "isl_0".to_string(),
            chapter_ref: "0".to_string(),
            blocks,
        };
        let config = PageModelConfig {
            recto_capacity_lines: 10,
            verso_capacity_lines: 10,
            line_height_sp: Sp(1),
            ..PageModelConfig::default()
        };
        let mut fuel = Fuel::new(128 << 20, 500_000_000, 128);
        let mut book = IncrementalBook::new(vec![ch.clone()], config, 1, &mut fuel)?;

        let r1 = book.apply_local_edit(0, 0, FlowBlock::plain(0, 2), Some(1), &mut fuel)?;
        assert_eq!(r1.freshness, Freshness::Pending);
        assert_eq!(r1.steps_executed, 1);

        let pending_dp_steps = match book.pending.as_ref().map(|j| &j.phase) {
            Some(JobPhase::SideBounds {
                stage: SideBoundStage::Ch0Refine { cursor, .. },
                ..
            }) => cursor.active_dp.as_ref().map_or(0, |dp| dp.steps_done),
            _ => 0,
        };
        assert!(
            pending_dp_steps <= r1.steps_executed,
            "expanded {pending_dp_steps} states while reporting {}",
            r1.steps_executed
        );

        let mut prev_steps = pending_dp_steps;
        for _ in 0..32_usize {
            let r = book.continue_recompute(Some(1), &mut fuel)?;
            assert!(r.steps_executed <= 1);
            if r.freshness == Freshness::Exact {
                break;
            }
            if let Some(JobPhase::SideBounds {
                stage: SideBoundStage::Ch0Refine { cursor, .. },
                ..
            }) = book.pending.as_ref().map(|j| &j.phase)
            {
                let now = cursor.active_dp.as_ref().map_or(0, |dp| dp.steps_done);
                let delta = now.saturating_sub(prev_steps);
                prev_steps = now;
                assert!(
                    delta <= r.steps_executed,
                    "single budget-1 resume expanded {delta} states while reporting {}",
                    r.steps_executed
                );
            }
        }
        let final_r = book.continue_recompute(None, &mut fuel)?;
        assert_eq!(final_r.freshness, Freshness::Exact);

        let mut cold_book = IncrementalBook::new(vec![ch], config, 1, &mut fuel)?;
        let unbudgeted =
            cold_book.apply_local_edit(0, 0, FlowBlock::plain(0, 2), None, &mut fuel)?;
        assert_eq!(unbudgeted.freshness, Freshness::Exact);
        assert_eq!(
            book.committed_solution().total_cost,
            cold_book.committed_solution().total_cost
        );
        assert_eq!(
            book.committed_solution().break_ends,
            cold_book.committed_solution().break_ends
        );
        Ok(())
    }

    #[test]
    fn m05_excluded_max_slack_lower_bound_is_sound_across_500_cases() -> Result<(), FlowError> {
        use crate::optimize::OptimizeChooser;

        let mut fuel = Fuel::new(64 << 20, 200_000_000, 256);
        let width_sensitive = PageModelConfig {
            recto_capacity_lines: 10,
            verso_capacity_lines: 8,
            line_height_sp: Sp(1),
            verso_slack_balance_weight: 9,
            page_number_extra_slots_by_digits: [0, 1, 1, 1, 1, 1],
            ..PageModelConfig::default()
        };
        let mid_input = ChapterInput {
            island_id: "isl_1".to_string(),
            chapter_ref: "1".to_string(),
            blocks: [2_u32, 2, 6, 1]
                .iter()
                .enumerate()
                .map(|(i, &h)| FlowBlock::plain(100 + i as u64, h))
                .collect(),
        };
        let mid_rt = ChapterRuntime::from_input(mid_input.clone(), &width_sensitive);
        let lb_p6 =
            chapter_excluded_max_slack_lb_sp(&mid_rt, 6, true, &BTreeMap::new(), &width_sensitive)?;
        let exact_p6 = OptimizeChooser::default().paginate_cold_exact(
            &mid_input.blocks,
            PageDpState::flushed(6),
            &width_sensitive,
            &mut fuel,
        )?;
        let actual_max_p6 = exact_p6
            .pages
            .iter()
            .map(|p| i64::from(p.slack_lines))
            .max()
            .unwrap_or(0);
        assert_eq!(actual_max_p6, 4);
        assert_eq!(lb_p6, 4);

        let mut rng = 0x5EED_0505_u64;
        let mut next = |m: u64| -> u64 {
            rng = rng.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (rng >> 32) % m
        };
        let mut checked = 0_usize;
        for trial in 0..500_usize {
            let rc = 6 + next(8) as u32;
            let vc = 6 + next(8) as u32;
            let cfg = PageModelConfig {
                recto_capacity_lines: rc,
                verso_capacity_lines: vc,
                line_height_sp: Sp(1 + next(4) as i64),
                page_number_extra_slots_by_digits: [0, next(3) as u32, next(3) as u32, 2, 2, 2],
                max_note_lines_per_page: 4,
                float_lines_per_item: 2,
                verso_slack_balance_weight: if (trial & 1) == 0 { 0 } else { 7 },
                require_final_flush: (trial % 3) != 0,
                ..PageModelConfig::default()
            };
            let n_blks = 1 + next(5) as usize;
            let mut blks = Vec::with_capacity(n_blks);
            let max_h = rc.min(vc).saturating_sub(2).max(1);
            for b in 0..n_blks {
                let mut blk = FlowBlock::plain(b as u64, 1 + next(u64::from(max_h)) as u32);
                if next(3) == 0 {
                    blk.note_lines = next(5) as u32;
                }
                if next(4) == 0 {
                    blk.floats.top = 1;
                }
                if next(5) == 0 {
                    blk.floats.page = 1;
                }
                if next(5) == 0 {
                    blk.continuation_lines_on_next = 1;
                }
                blks.push(blk);
            }
            let entry_page = 1 + next(12);
            let ch_in = ChapterInput {
                island_id: format!("isl_{trial}"),
                chapter_ref: format!("{trial}"),
                blocks: blks.clone(),
            };
            let rt = ChapterRuntime::from_input(ch_in, &cfg);
            let lb = chapter_excluded_max_slack_lb_sp(
                &rt,
                entry_page,
                cfg.require_final_flush,
                &BTreeMap::new(),
                &cfg,
            )?;
            if let Ok(sol) = OptimizeChooser::default().paginate_cold_exact(
                &blks,
                PageDpState::flushed(entry_page),
                &cfg,
                &mut fuel,
            ) && !sol.pages.is_empty()
            {
                let (_, actual_max) = slack_bounds_sp(&sol.pages, cfg.line_height_sp)?;
                assert!(
                    lb <= actual_max,
                    "trial {trial} entry={entry_page}: slack lb {lb} > actual max {actual_max}"
                );
                checked += 1;
            }
        }
        assert!(
            checked >= 350,
            "expected >= 350 feasible slack checks, got {checked}"
        );
        Ok(())
    }

    #[test]
    fn m22_chapter_min_pages_1d_is_sound_across_500_cases() -> Result<(), FlowError> {
        use crate::optimize::OptimizeChooser;

        let mut fuel = Fuel::new(64 << 20, 200_000_000, 256);
        let mut rng = 0x2222_2026_u64;
        let mut next = |m: u64| -> u64 {
            rng = rng.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (rng >> 32) % m
        };
        let mut checked = 0_usize;
        for trial in 0..500_usize {
            let rc = 6 + next(8) as u32;
            let vc = 6 + next(8) as u32;
            let cfg = PageModelConfig {
                recto_capacity_lines: rc,
                verso_capacity_lines: vc,
                line_height_sp: Sp(1),
                page_number_extra_slots_by_digits: [0, next(3) as u32, next(3) as u32, 2, 2, 2],
                max_note_lines_per_page: if trial % 17 == 0 {
                    0
                } else {
                    1 + next(6) as u32
                },
                float_lines_per_item: if trial % 19 == 0 {
                    0
                } else {
                    1 + next(3) as u32
                },
                max_floats_per_page: if trial % 23 == 0 {
                    0
                } else {
                    1 + next(3) as u32
                },
                max_margin_floats_per_page: if trial % 29 == 0 {
                    0
                } else {
                    1 + next(3) as u32
                },
                allow_float_only_pages: (trial % 5) != 0,
                require_final_flush: (trial % 4) != 0,
                ..PageModelConfig::default()
            };
            let n_blks = 1 + next(6) as usize;
            let mut blks = Vec::with_capacity(n_blks);
            let max_h = rc.min(vc).saturating_sub(1).max(1);
            for b in 0..n_blks {
                let mut blk = FlowBlock::plain(b as u64, 1 + next(u64::from(max_h)) as u32);
                if next(2) == 0 {
                    blk.note_lines = next(7) as u32;
                }
                if next(3) == 0 {
                    blk.floats.top = next(2);
                    blk.floats.bottom = next(2);
                }
                if next(4) == 0 {
                    blk.floats.page = next(2);
                }
                if next(4) == 0 {
                    blk.floats.margin = next(2);
                }
                if next(5) == 0 {
                    blk.continuation_lines_on_next = 1;
                }
                blks.push(blk);
            }
            let min_extra = cfg
                .page_number_extra_slots_by_digits
                .iter()
                .copied()
                .min()
                .unwrap_or(0);
            let max_cap = u64::from(
                cfg.recto_capacity_lines
                    .max(cfg.verso_capacity_lines)
                    .saturating_sub(min_extra)
                    .max(1),
            );
            let lb = chapter_min_pages_1d(
                &blks,
                &cfg,
                &BTreeMap::new(),
                cfg.require_final_flush,
                max_cap,
                &mut fuel,
            )?;
            let entry_page = 1 + next(12);
            if let Ok(sol) = OptimizeChooser::default().paginate_cold_exact(
                &blks,
                PageDpState::flushed(entry_page),
                &cfg,
                &mut fuel,
            ) && !sol.pages.is_empty()
                && sol.total_cost < COST_INF
            {
                let actual_pages = sol.pages.len() as u64;
                assert!(
                    lb.is_some(),
                    "trial {trial}: chapter_min_pages_1d returned None for feasible chapter ({actual_pages} pages)"
                );
                if let Some(lb_val) = lb {
                    assert!(
                        lb_val <= actual_pages,
                        "trial {trial}: chapter_min_pages_1d lb {lb_val} > actual {actual_pages}"
                    );
                }
                checked += 1;
            }
        }
        assert!(
            checked >= 250,
            "expected >= 250 feasible 1D checks, got {checked}"
        );

        let huge_note_cfg = PageModelConfig {
            recto_capacity_lines: 10,
            verso_capacity_lines: 10,
            max_note_lines_per_page: 2,
            ..PageModelConfig::default()
        };
        let mut huge_blk = FlowBlock::plain(0, 10);
        huge_blk.note_lines = 100_000;
        let mut tight_fuel = Fuel::new(64 * 1024, 1_000, 64);
        let huge_lb = chapter_min_pages_1d(
            &[huge_blk],
            &huge_note_cfg,
            &BTreeMap::new(),
            true,
            10,
            &mut tight_fuel,
        )?;
        assert_eq!(huge_lb, Some(50_001));
        Ok(())
    }
}
