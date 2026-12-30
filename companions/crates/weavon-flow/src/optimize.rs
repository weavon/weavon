//! Exact global `OptimizeChooser` (`ChooserKind::Optimize`):
//! - Knuth-Plass global paragraph line breaking with bounded Hz micro-typography and exact integer demerits.
//! - Exact global page breaking with complete `BoundaryState`, recto/verso side costs, split footnotes,
//!   float queues, spread balancing, and cross-reference digit-border `WidthCut` assignments.
//! - Compile-time profile locks (`BookIncrementalProfile`, `MultilingualFitProfile`).

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::format;
use alloc::string::ToString;
use alloc::vec::Vec;
use weavon_base::fuel::{BoundedVec, Fuel};

use crate::error::{FlowError, reserve_map_entry};
use crate::measure::{
    ExactMicroTypographyBounds, PENALTY_INF, PENALTY_NEG_INF, SP_PER_PT, Sp, StreamItem,
    digits_base10,
};
use crate::moves::{
    BoundaryState, FloatQueueCounts, LegalLineBreak, NoteTailState, PageSide, StreamPrefixSums,
    enumerate_legal_line_breaks, evaluate_line_fit,
};

/// Sentinel cost representing an infeasible layout path.
pub const COST_INF: u128 = u128::MAX / 4;

/// Knuth-Plass paragraph breaking parameters (all exact integers).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ParagraphOptimizeConfig {
    /// Base line penalty added to badness before squaring (TeX default is `10`).
    pub line_penalty: u64,
    /// Additional demerit when two consecutive lines end on flagged breaks (hyphens).
    pub flagged_demerit: u64,
    /// Additional demerit when consecutive lines differ by more than one fitness class.
    pub fitness_demerit: u64,
    /// Maximum acceptable badness on the primary pass (`0..=10_000`).
    pub tolerance_badness: u64,
    /// Desired line-count adjustment relative to the unconstrained optimum (`0` = unconstrained).
    pub looseness: i32,
    /// Bounded micro-typography limits (`Hz` stretch/shrink).
    pub micro_bounds: ExactMicroTypographyBounds,
}

impl Default for ParagraphOptimizeConfig {
    fn default() -> Self {
        Self {
            line_penalty: 10,
            flagged_demerit: 3_000,
            fitness_demerit: 3_000,
            tolerance_badness: 200,
            looseness: 0,
            micro_bounds: ExactMicroTypographyBounds::default(),
        }
    }
}

/// Optimal line-break output for one paragraph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParagraphBreakSolution {
    /// Item indices in the input `StreamItem` slice where lines end.
    pub break_indices: Vec<usize>,
    /// Exact integer total demerits of the chosen break sequence.
    pub total_demerits: u128,
    /// Number of lines produced.
    pub line_count: usize,
    /// Count of lines that overflowed even at maximum shrink + Hz shrink.
    pub overflow_boxes: u64,
}

/// Cross-reference specification inside a block pointing to a target in document order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CrossRefSpec {
    /// Target identifier defined by some block (`FlowBlock::target_id`).
    pub target_id: u32,
    /// Extra body lines added to this block when the referenced target sits on a page
    /// with `d` decimal digits (`extra_lines_by_digits[d - 1]` for `d in 1..=6`).
    pub extra_lines_by_digits: [u32; 6],
}

impl CrossRefSpec {
    /// Returns the extra lines induced when the referenced target has `digits` decimal digits.
    pub const fn extra_lines_for_digits(&self, digits: u8) -> u32 {
        let idx = if digits == 0 {
            0
        } else if digits > 6 {
            5
        } else {
            (digits - 1) as usize
        };
        self.extra_lines_by_digits[idx]
    }
}

/// Single vertical block (paragraph, heading, table band) in a book pagination stream.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FlowBlock {
    /// Stable block identifier.
    pub id: u64,
    /// Base number of body lines before cross-reference digit-width expansion.
    pub base_lines: u32,
    /// Footnote lines introduced by this block.
    pub note_lines: u32,
    /// Floats anchored in this block.
    pub floats: FloatQueueCounts,
    /// Optional cross-reference target defined on this block (strictly ordered in document).
    pub target_id: Option<u32>,
    /// Cross-references inside this block whose rendered line count depends on target digits.
    pub cross_refs: Vec<CrossRefSpec>,
    /// Continuation line slots reserved on the immediately following page if a page break
    /// occurs right after this block and another block follows.
    pub continuation_lines_on_next: u32,
    /// Optional break penalty incurred when ending a page immediately after this block.
    pub break_after_penalty: u64,
}

impl FlowBlock {
    /// Creates a plain text block with `base_lines` body lines and no notes, floats, or refs.
    pub const fn plain(id: u64, base_lines: u32) -> Self {
        Self {
            id,
            base_lines,
            note_lines: 0,
            floats: FloatQueueCounts::ZERO,
            target_id: None,
            cross_refs: Vec::new(),
            continuation_lines_on_next: 0,
            break_after_penalty: 0,
        }
    }

    /// Computes effective body lines of this block under a fixed target digit-width map.
    pub fn effective_lines(&self, target_digits: &BTreeMap<u32, u8>) -> u32 {
        let mut lines = self.base_lines;
        for xref in &self.cross_refs {
            let digits = target_digits.get(&xref.target_id).copied().unwrap_or(1);
            lines = lines.saturating_add(xref.extra_lines_for_digits(digits));
        }
        lines
    }
}

/// Exact integer page-breaking configuration shared by cold DP and GC11 incremental DP.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PageModelConfig {
    /// Page width in scaled points.
    pub page_width_sp: Sp,
    /// Nominal height of one line in scaled points.
    pub line_height_sp: Sp,
    /// Maximum vertical line slots on an odd (recto) page.
    pub recto_capacity_lines: u32,
    /// Maximum vertical line slots on an even (verso) page.
    pub verso_capacity_lines: u32,
    /// Extra line slots consumed by page-number/running-header field width for `1..=6` digits.
    pub page_number_extra_slots_by_digits: [u32; 6],
    /// Constant base cost per page.
    pub base_page_cost: u64,
    /// Additional cost for placing content on a recto (odd) page.
    pub recto_page_cost: u64,
    /// Additional cost for placing content on a verso (even) page.
    pub verso_page_cost: u64,
    /// Weight multiplied by `slack_lines^2` on each non-empty page.
    pub slack_quadratic_weight: u64,
    /// Extra linear slack weight on recto pages (for asymmetric side costs).
    pub recto_slack_linear_weight: u64,
    /// Extra linear slack weight on verso pages (for asymmetric side costs).
    pub verso_slack_linear_weight: u64,
    /// Maximum footnote lines that may be placed on a single page.
    pub max_note_lines_per_page: u32,
    /// Penalty for splitting a footnote across a page break.
    pub split_note_penalty: u64,
    /// Penalty for deferring an entire footnote to a subsequent page.
    pub deferred_note_penalty: u64,
    /// Penalty when a split footnote leaves or places a 1-line fragment.
    pub single_line_note_penalty: u64,
    /// Vertical lines consumed by each placed top or bottom float.
    pub float_lines_per_item: u32,
    /// Maximum combined top + bottom floats placed on one text page.
    pub max_floats_per_page: u32,
    /// Maximum margin floats placed on one page.
    pub max_margin_floats_per_page: u32,
    /// Penalty per waiting float deferred across a page break.
    pub float_defer_penalty: u64,
    /// Whether float-only pages (`page` float queue) are permitted.
    pub allow_float_only_pages: bool,
    /// Spread-balancing weight on `|verso_slack - recto_slack|` (`0` disables `verso_slack_sp`).
    pub verso_slack_balance_weight: u64,
    /// Whether the final page pays slack penalty.
    pub charge_last_page_slack: bool,
    /// Whether an incomplete `waiting_note_lines` / `waiting_floats` state must flush before document end.
    pub require_final_flush: bool,
}

impl Default for PageModelConfig {
    fn default() -> Self {
        Self {
            page_width_sp: Sp(40_108_032),
            line_height_sp: Sp(12 * SP_PER_PT),
            recto_capacity_lines: 42,
            verso_capacity_lines: 42,
            page_number_extra_slots_by_digits: [0; 6],
            base_page_cost: 100,
            recto_page_cost: 0,
            verso_page_cost: 0,
            slack_quadratic_weight: 4,
            recto_slack_linear_weight: 0,
            verso_slack_linear_weight: 0,
            max_note_lines_per_page: 20,
            split_note_penalty: 25,
            deferred_note_penalty: 60,
            single_line_note_penalty: 40,
            float_lines_per_item: 6,
            max_floats_per_page: 2,
            max_margin_floats_per_page: 2,
            float_defer_penalty: 30,
            allow_float_only_pages: true,
            verso_slack_balance_weight: 0,
            charge_last_page_slack: true,
            require_final_flush: true,
        }
    }
}

impl PageModelConfig {
    /// Returns true if page capacity depends on base-10 page-number digit width.
    pub const fn is_digit_sensitive(&self) -> bool {
        let base = self.page_number_extra_slots_by_digits[0];
        self.page_number_extra_slots_by_digits[1] != base
            || self.page_number_extra_slots_by_digits[2] != base
            || self.page_number_extra_slots_by_digits[3] != base
            || self.page_number_extra_slots_by_digits[4] != base
            || self.page_number_extra_slots_by_digits[5] != base
    }

    /// Returns the raw vertical capacity in lines for `page` after deducting any digit-width slot.
    pub const fn capacity_lines_for_page(&self, page: u64) -> u32 {
        let base = match PageSide::from_page(page) {
            PageSide::Recto => self.recto_capacity_lines,
            PageSide::Verso => self.verso_capacity_lines,
        };
        let digits = digits_base10(page);
        let idx = if digits == 0 {
            0
        } else if digits > 6 {
            5
        } else {
            (digits - 1) as usize
        };
        base.saturating_sub(self.page_number_extra_slots_by_digits[idx])
    }

    /// Computes page height in scaled points for `page`.
    pub fn page_height_sp_for_page(&self, page: u64) -> Result<Sp, FlowError> {
        let cap = i64::from(self.capacity_lines_for_page(page).max(1));
        self.line_height_sp
            .checked_mul(cap)
            .ok_or(FlowError::ArithmeticOverflow)
    }

    /// Width-sensitive model with a final-page slack penalty.
    pub const fn width_sensitive_model() -> Self {
        Self {
            page_width_sp: Sp(40_108_032),
            line_height_sp: Sp(12 * SP_PER_PT),
            recto_capacity_lines: 5,
            verso_capacity_lines: 4,
            page_number_extra_slots_by_digits: [0, 0, 1, 1, 1, 1],
            base_page_cost: 10,
            recto_page_cost: 0,
            verso_page_cost: 0,
            slack_quadratic_weight: 1,
            recto_slack_linear_weight: 0,
            verso_slack_linear_weight: 0,
            max_note_lines_per_page: 0,
            split_note_penalty: 0,
            deferred_note_penalty: 0,
            single_line_note_penalty: 0,
            float_lines_per_item: 0,
            max_floats_per_page: 0,
            max_margin_floats_per_page: 0,
            float_defer_penalty: 0,
            allow_float_only_pages: false,
            verso_slack_balance_weight: 0,
            charge_last_page_slack: true,
            require_final_flush: false,
        }
    }
}

/// Complete internal DP state at a cut between blocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PageDpState {
    /// Complete RFC 13 boundary state at the start of this page.
    pub boundary: BoundaryState,
    /// Mandatory continuation line slots carried from the immediately preceding page's final block.
    pub continuation_slots: u32,
}

impl PageDpState {
    /// Creates a clean flushed state entering `page`.
    pub const fn flushed(page: u64) -> Self {
        Self {
            boundary: BoundaryState::flushed(page),
            continuation_slots: 0,
        }
    }
}

/// Single step in an optimal page-break sequence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PageStep {
    /// 1-based page number of this page.
    pub page: u64,
    /// Inclusive start block index.
    pub start_block: usize,
    /// Exclusive end block index (equals `start_block` on note-only or float-only flush pages).
    pub end_block: usize,
    /// Number of body + note + float lines placed on this page.
    pub line_count: u64,
    /// Remaining slack lines on this page.
    pub slack_lines: u32,
    /// Boundary state entering this page.
    pub boundary_in: BoundaryState,
    /// Boundary state exiting this page (entering `page + 1`).
    pub boundary_out: BoundaryState,
    /// Exact integer cost incurred by this page.
    pub page_cost: u128,
}

/// Optimal pagination result for a block slice or whole book.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaginationSolution {
    /// Exact integer optimal total cost (`COST_INF` if infeasible).
    pub total_cost: u128,
    /// Exclusive end-block offsets per page (deterministic tie-break sequence).
    pub break_ends: Vec<usize>,
    /// Detailed per-page transitions.
    pub pages: Vec<PageStep>,
    /// Ending boundary state (`page == final_page + 1`).
    pub exit_state: PageDpState,
    /// Target digit assignments realized by this solution.
    pub target_digits: BTreeMap<u32, u8>,
}

impl PaginationSolution {
    /// Returns true if a feasible pagination was found.
    pub const fn is_feasible(&self) -> bool {
        !self.pages.is_empty() || self.total_cost == 0
    }
}

pub(crate) fn validate_blocks_targets(
    blocks: &[FlowBlock],
    fixed_digits: Option<&BTreeMap<u32, u8>>,
) -> Result<(), FlowError> {
    let mut defined = BTreeSet::new();
    for blk in blocks {
        if let Some(tid) = blk.target_id
            && !defined.insert(tid)
        {
            return Err(FlowError::InvalidInput(format!(
                "duplicate target_id {tid}"
            )));
        }
    }
    for blk in blocks {
        for xref in &blk.cross_refs {
            let valid = match fixed_digits {
                Some(map) => map.contains_key(&xref.target_id),
                None => defined.contains(&xref.target_id),
            };
            if !valid {
                return Err(FlowError::InvalidInput(format!(
                    "unresolved cross-reference target_id {}",
                    xref.target_id
                )));
            }
        }
    }
    Ok(())
}

/// Exact transition step produced by `enumerate_page_transitions`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnumeratedPageStep {
    /// Resulting `PageStep` metadata.
    pub step: PageStep,
    /// Next internal DP state entering `page + 1`.
    pub next_state: PageDpState,
}

/// Enumerates all legal single-page transitions from `(start_block, state)` under a fixed
/// `target_digits` assignment. Used identically by both cold full DP and GC11 incremental DP.
pub fn enumerate_page_transitions(
    blocks: &[FlowBlock],
    start_block: usize,
    state: PageDpState,
    config: &PageModelConfig,
    target_digits: &BTreeMap<u32, u8>,
    fuel: &mut Fuel,
) -> Result<Vec<EnumeratedPageStep>, FlowError> {
    let mut out = BoundedVec::new();
    enumerate_page_transitions_into(
        blocks,
        start_block,
        state,
        config,
        target_digits,
        &mut out,
        fuel,
    )?;
    Ok(out.into_vec())
}

pub(crate) struct TransitionQuery<'a> {
    pub blocks: &'a [FlowBlock],
    pub start_block: usize,
    pub state: PageDpState,
    pub config: &'a PageModelConfig,
    pub target_digits: &'a BTreeMap<u32, u8>,
    pub enforce_target_digits: bool,
    pub remaining_budget: Option<u128>,
    pub row_min_tail: Option<&'a [[u128; 2]]>,
}

/// Appends all legal single-page transitions from `(start_block, state)` into a caller-owned
/// `BoundedVec` buffer, avoiding per-node heap allocations inside hot DP loops.
pub fn enumerate_page_transitions_into(
    blocks: &[FlowBlock],
    start_block: usize,
    state: PageDpState,
    config: &PageModelConfig,
    target_digits: &BTreeMap<u32, u8>,
    out: &mut BoundedVec<EnumeratedPageStep>,
    fuel: &mut Fuel,
) -> Result<(), FlowError> {
    let _ = enumerate_page_transitions_with_query(
        &TransitionQuery {
            blocks,
            start_block,
            state,
            config,
            target_digits,
            enforce_target_digits: true,
            remaining_budget: None,
            row_min_tail: None,
        },
        out,
        fuel,
    )?;
    Ok(())
}

pub(crate) fn enumerate_page_transitions_with_query(
    q: &TransitionQuery<'_>,
    out: &mut BoundedVec<EnumeratedPageStep>,
    fuel: &mut Fuel,
) -> Result<bool, FlowError> {
    let blocks = q.blocks;
    let start_block = q.start_block;
    let state = q.state;
    let config = q.config;
    let target_digits = q.target_digits;
    let mut pruned_any = false;
    fuel.step(1)?;
    let page = state.boundary.page;
    if page == 0 {
        return Err(FlowError::InvalidInput(
            "page number must be >= 1".to_string(),
        ));
    }
    let next_page = page.checked_add(1).ok_or(FlowError::ArithmeticOverflow)?;
    let raw_cap = config.capacity_lines_for_page(page);
    if raw_cap < state.continuation_slots {
        return Ok(false);
    }
    let avail_after_cont = raw_cap - state.continuation_slots;
    let page_digits = digits_base10(page);
    let page_side = PageSide::from_page(page);
    let next_side_idx = match page_side {
        PageSide::Recto => 1_usize,
        PageSide::Verso => 0_usize,
    };
    let base_plus_side = u128::from(config.base_page_cost)
        .checked_add(u128::from(match page_side {
            PageSide::Recto => config.recto_page_cost,
            PageSide::Verso => config.verso_page_cost,
        }))
        .ok_or(FlowError::ArithmeticOverflow)?;
    let side_linear_w = u128::from(match page_side {
        PageSide::Recto => config.recto_slack_linear_weight,
        PageSide::Verso => config.verso_slack_linear_weight,
    });
    let step_budget_for = |end_blk: usize, pruned: &mut bool| -> Option<u128> {
        let rem = q.remaining_budget?;
        let tail = q.row_min_tail.map_or(0, |t| t[end_blk][next_side_idx]);
        if tail == u128::MAX || tail > rem {
            *pruned = true;
            return None;
        }
        Some(rem - tail)
    };

    if state.boundary.waiting_note_lines > 0 || !state.boundary.waiting_floats.is_empty() {
        let mut pushed_flush = false;
        if config.allow_float_only_pages && state.boundary.waiting_floats.page > 0 {
            let mut next_floats = state.boundary.waiting_floats;
            next_floats.page -= 1;
            let max_note_fit = if config.max_note_lines_per_page > 0 {
                state
                    .boundary
                    .waiting_note_lines
                    .min(u64::from(avail_after_cont))
                    .min(u64::from(config.max_note_lines_per_page))
            } else {
                0
            };
            for placed_notes in 0..=max_note_fit {
                fuel.step(1)?;
                let rem_notes = state.boundary.waiting_note_lines - placed_notes;
                let next_tail = if rem_notes == 0 {
                    NoteTailState::None
                } else {
                    NoteTailState::SplitContinued
                };
                let used_lines = u64::from(state.continuation_slots) + placed_notes;
                let slack_lines = raw_cap.saturating_sub(used_lines as u32);
                let page_cost = compute_page_cost(
                    config,
                    &PageCostInput {
                        page,
                        slack_lines,
                        break_after_penalty: 0,
                        rem_notes,
                        placed_notes,
                        total_avail_notes: state.boundary.waiting_note_lines,
                        next_tail,
                        rem_floats: next_floats,
                        incoming_verso_slack_sp: state.boundary.verso_slack_sp,
                        is_last_page: start_block == blocks.len()
                            && rem_notes == 0
                            && next_floats.is_empty(),
                    },
                )?;
                let next_verso = next_verso_slack(config, page, slack_lines)?;
                let next_boundary = BoundaryState {
                    page: next_page,
                    waiting_note_lines: rem_notes,
                    note_tail_state: next_tail,
                    waiting_floats: next_floats,
                    verso_slack_sp: next_verso,
                };
                out.push(
                    EnumeratedPageStep {
                        step: PageStep {
                            page,
                            start_block,
                            end_block: start_block,
                            line_count: used_lines,
                            slack_lines,
                            boundary_in: state.boundary,
                            boundary_out: next_boundary,
                            page_cost,
                        },
                        next_state: PageDpState {
                            boundary: next_boundary,
                            continuation_slots: 0,
                        },
                    },
                    fuel,
                )?;
            }
            pushed_flush = true;
        }

        if state.boundary.waiting_note_lines > 0 && config.max_note_lines_per_page > 0 {
            let max_fit = state
                .boundary
                .waiting_note_lines
                .min(u64::from(avail_after_cont))
                .min(u64::from(config.max_note_lines_per_page));
            for placed_notes in 1..=max_fit {
                fuel.step(1)?;
                let rem_notes = state.boundary.waiting_note_lines - placed_notes;
                let next_tail = if rem_notes == 0 {
                    NoteTailState::None
                } else {
                    NoteTailState::SplitContinued
                };
                let (placed_tb, rem_floats) = place_floats_greedy(
                    state.boundary.waiting_floats,
                    avail_after_cont.saturating_sub(placed_notes as u32),
                    config,
                );
                let used_lines = u64::from(state.continuation_slots)
                    + placed_notes
                    + u64::from(placed_tb) * u64::from(config.float_lines_per_item);
                let slack_lines = raw_cap.saturating_sub(used_lines as u32);
                let is_last =
                    start_block == blocks.len() && rem_notes == 0 && rem_floats.is_empty();
                let page_cost = compute_page_cost(
                    config,
                    &PageCostInput {
                        page,
                        slack_lines,
                        break_after_penalty: 0,
                        rem_notes,
                        placed_notes,
                        total_avail_notes: state.boundary.waiting_note_lines,
                        next_tail,
                        rem_floats,
                        incoming_verso_slack_sp: state.boundary.verso_slack_sp,
                        is_last_page: is_last,
                    },
                )?;
                let next_verso = next_verso_slack(config, page, slack_lines)?;
                let next_boundary = BoundaryState {
                    page: next_page,
                    waiting_note_lines: rem_notes,
                    note_tail_state: next_tail,
                    waiting_floats: rem_floats,
                    verso_slack_sp: next_verso,
                };
                out.push(
                    EnumeratedPageStep {
                        step: PageStep {
                            page,
                            start_block,
                            end_block: start_block,
                            line_count: used_lines,
                            slack_lines,
                            boundary_in: state.boundary,
                            boundary_out: next_boundary,
                            page_cost,
                        },
                        next_state: PageDpState {
                            boundary: next_boundary,
                            continuation_slots: 0,
                        },
                    },
                    fuel,
                )?;
                pushed_flush = true;
            }
        }

        if !pushed_flush && start_block == blocks.len() && !state.boundary.waiting_floats.is_empty()
        {
            let (placed_tb, rem_floats) =
                place_floats_greedy(state.boundary.waiting_floats, avail_after_cont, config);
            if rem_floats != state.boundary.waiting_floats {
                let used_lines = u64::from(state.continuation_slots)
                    + u64::from(placed_tb) * u64::from(config.float_lines_per_item);
                let slack_lines = raw_cap.saturating_sub(used_lines as u32);
                let is_last = state.boundary.waiting_note_lines == 0 && rem_floats.is_empty();
                let page_cost = compute_page_cost(
                    config,
                    &PageCostInput {
                        page,
                        slack_lines,
                        break_after_penalty: 0,
                        rem_notes: state.boundary.waiting_note_lines,
                        placed_notes: 0,
                        total_avail_notes: state.boundary.waiting_note_lines,
                        next_tail: state.boundary.note_tail_state,
                        rem_floats,
                        incoming_verso_slack_sp: state.boundary.verso_slack_sp,
                        is_last_page: is_last,
                    },
                )?;
                let next_verso = next_verso_slack(config, page, slack_lines)?;
                let next_boundary = BoundaryState {
                    page: next_page,
                    waiting_note_lines: state.boundary.waiting_note_lines,
                    note_tail_state: state.boundary.note_tail_state,
                    waiting_floats: rem_floats,
                    verso_slack_sp: next_verso,
                };
                out.push(
                    EnumeratedPageStep {
                        step: PageStep {
                            page,
                            start_block,
                            end_block: start_block,
                            line_count: used_lines,
                            slack_lines,
                            boundary_in: state.boundary,
                            boundary_out: next_boundary,
                            page_cost,
                        },
                        next_state: PageDpState {
                            boundary: next_boundary,
                            continuation_slots: 0,
                        },
                    },
                    fuel,
                )?;
            }
        }
    }

    let mut body_lines: u32 = 0;
    let mut new_notes: u64 = 0;
    let mut new_floats = FloatQueueCounts::ZERO;

    for end_block in (start_block + 1)..=blocks.len() {
        fuel.step(1)?;
        let blk = &blocks[end_block - 1];

        if q.enforce_target_digits
            && let Some(tid) = blk.target_id
            && let Some(&expected_digits) = target_digits.get(&tid)
            && page_digits != expected_digits
        {
            break;
        }

        let blk_lines = blk.effective_lines(target_digits);
        let Some(next_body) = body_lines.checked_add(blk_lines) else {
            break;
        };
        if next_body > avail_after_cont {
            break;
        }
        body_lines = next_body;
        new_notes = new_notes
            .checked_add(u64::from(blk.note_lines))
            .ok_or(FlowError::ArithmeticOverflow)?;
        new_floats = FloatQueueCounts {
            top: new_floats
                .top
                .checked_add(blk.floats.top)
                .ok_or(FlowError::ArithmeticOverflow)?,
            bottom: new_floats
                .bottom
                .checked_add(blk.floats.bottom)
                .ok_or(FlowError::ArithmeticOverflow)?,
            page: new_floats
                .page
                .checked_add(blk.floats.page)
                .ok_or(FlowError::ArithmeticOverflow)?,
            margin: new_floats
                .margin
                .checked_add(blk.floats.margin)
                .ok_or(FlowError::ArithmeticOverflow)?,
        };

        let total_avail_notes = state
            .boundary
            .waiting_note_lines
            .checked_add(new_notes)
            .ok_or(FlowError::ArithmeticOverflow)?;
        let total_avail_floats = FloatQueueCounts {
            top: state
                .boundary
                .waiting_floats
                .top
                .checked_add(new_floats.top)
                .ok_or(FlowError::ArithmeticOverflow)?,
            bottom: state
                .boundary
                .waiting_floats
                .bottom
                .checked_add(new_floats.bottom)
                .ok_or(FlowError::ArithmeticOverflow)?,
            page: state
                .boundary
                .waiting_floats
                .page
                .checked_add(new_floats.page)
                .ok_or(FlowError::ArithmeticOverflow)?,
            margin: state
                .boundary
                .waiting_floats
                .margin
                .checked_add(new_floats.margin)
                .ok_or(FlowError::ArithmeticOverflow)?,
        };

        let rem_for_extras = avail_after_cont - body_lines;
        let max_note_fit = if config.max_note_lines_per_page > 0 {
            total_avail_notes
                .min(u64::from(rem_for_extras))
                .min(u64::from(config.max_note_lines_per_page))
        } else {
            0
        };

        let break_pen = if end_block < blocks.len() {
            blk.break_after_penalty
        } else {
            0
        };

        let max_step_cost = if q.remaining_budget.is_some() {
            match step_budget_for(end_block, &mut pruned_any) {
                Some(b) => Some(b),
                None => continue,
            }
        } else {
            None
        };

        if let Some(limit) = max_step_cost {
            let mut min_step = base_plus_side
                .checked_add(u128::from(break_pen))
                .ok_or(FlowError::ArithmeticOverflow)?;
            if end_block < blocks.len() || config.charge_last_page_slack {
                let max_tb_items = total_avail_floats
                    .top
                    .saturating_add(total_avail_floats.bottom)
                    .min(u64::from(config.max_floats_per_page));
                let max_tb_lines =
                    max_tb_items.saturating_mul(u64::from(config.float_lines_per_item));
                let max_extra = max_note_fit
                    .saturating_add(max_tb_lines)
                    .min(u64::from(rem_for_extras));
                let min_sl = u128::from(rem_for_extras.saturating_sub(max_extra as u32));
                let sl_quad = min_sl
                    .checked_mul(min_sl)
                    .and_then(|v| v.checked_mul(u128::from(config.slack_quadratic_weight)))
                    .ok_or(FlowError::ArithmeticOverflow)?;
                let sl_lin = min_sl
                    .checked_mul(side_linear_w)
                    .ok_or(FlowError::ArithmeticOverflow)?;
                min_step = min_step
                    .checked_add(sl_quad)
                    .and_then(|v| v.checked_add(sl_lin))
                    .ok_or(FlowError::ArithmeticOverflow)?;
            }
            if min_step > limit {
                pruned_any = true;
                continue;
            }
        }

        let include_zero =
            total_avail_notes == 0 || max_note_fit == 0 || state.boundary.waiting_note_lines == 0;
        let first_note: u64 = if include_zero { 0 } else { 1 };
        let last_note: u64 = if total_avail_notes == 0 {
            0
        } else {
            max_note_fit
        };

        let next_cont = if end_block < blocks.len() {
            blk.continuation_lines_on_next
        } else {
            0
        };

        for placed_notes in first_note..=last_note {
            fuel.step(1)?;
            let rem_notes = total_avail_notes - placed_notes;
            let next_tail = if rem_notes == 0 {
                NoteTailState::None
            } else if placed_notes == 0 && state.boundary.waiting_note_lines == 0 {
                NoteTailState::DeferredOverflow
            } else {
                NoteTailState::SplitContinued
            };
            let rem_for_floats = rem_for_extras.saturating_sub(placed_notes as u32);
            let (placed_tb, rem_floats) =
                place_floats_greedy(total_avail_floats, rem_for_floats, config);
            let used_lines = u64::from(state.continuation_slots)
                + u64::from(body_lines)
                + placed_notes
                + u64::from(placed_tb) * u64::from(config.float_lines_per_item);
            let slack_lines = raw_cap.saturating_sub(used_lines as u32);
            let is_last = end_block == blocks.len() && rem_notes == 0 && rem_floats.is_empty();
            let page_cost = compute_page_cost(
                config,
                &PageCostInput {
                    page,
                    slack_lines,
                    break_after_penalty: break_pen,
                    rem_notes,
                    placed_notes,
                    total_avail_notes,
                    next_tail,
                    rem_floats,
                    incoming_verso_slack_sp: state.boundary.verso_slack_sp,
                    is_last_page: is_last,
                },
            )?;
            if let Some(limit) = max_step_cost
                && page_cost > limit
            {
                pruned_any = true;
                continue;
            }
            let next_verso = next_verso_slack(config, page, slack_lines)?;
            let next_boundary = BoundaryState {
                page: next_page,
                waiting_note_lines: rem_notes,
                note_tail_state: next_tail,
                waiting_floats: rem_floats,
                verso_slack_sp: next_verso,
            };
            out.push(
                EnumeratedPageStep {
                    step: PageStep {
                        page,
                        start_block,
                        end_block,
                        line_count: used_lines,
                        slack_lines,
                        boundary_in: state.boundary,
                        boundary_out: next_boundary,
                        page_cost,
                    },
                    next_state: PageDpState {
                        boundary: next_boundary,
                        continuation_slots: next_cont,
                    },
                },
                fuel,
            )?;
        }
    }

    Ok(pruned_any)
}

fn place_floats_greedy(
    avail: FloatQueueCounts,
    rem_lines: u32,
    config: &PageModelConfig,
) -> (u32, FloatQueueCounts) {
    let mut rem = avail;
    let margin_placed = rem.margin.min(u64::from(config.max_margin_floats_per_page));
    rem.margin -= margin_placed;

    let mut placed_tb: u32 = 0;
    if config.float_lines_per_item > 0 && config.max_floats_per_page > 0 {
        let cap_by_lines = rem_lines / config.float_lines_per_item;
        let max_tb = cap_by_lines.min(config.max_floats_per_page);
        let take_top = rem.top.min(u64::from(max_tb)) as u32;
        rem.top -= u64::from(take_top);
        placed_tb += take_top;
        let left_tb = max_tb - placed_tb;
        let take_bottom = rem.bottom.min(u64::from(left_tb)) as u32;
        rem.bottom -= u64::from(take_bottom);
        placed_tb += take_bottom;
    }
    (placed_tb, rem)
}

fn next_verso_slack(
    config: &PageModelConfig,
    page: u64,
    slack_lines: u32,
) -> Result<Option<i64>, FlowError> {
    if config.verso_slack_balance_weight == 0 {
        return Ok(None);
    }
    if matches!(PageSide::from_page(page), PageSide::Verso) {
        let slack_sp = config
            .line_height_sp
            .checked_mul(i64::from(slack_lines))
            .ok_or(FlowError::ArithmeticOverflow)?;
        Ok(Some(slack_sp.0))
    } else {
        Ok(None)
    }
}

struct PageCostInput {
    page: u64,
    slack_lines: u32,
    break_after_penalty: u64,
    rem_notes: u64,
    placed_notes: u64,
    total_avail_notes: u64,
    next_tail: NoteTailState,
    rem_floats: FloatQueueCounts,
    incoming_verso_slack_sp: Option<i64>,
    is_last_page: bool,
}

fn compute_page_cost(config: &PageModelConfig, input: &PageCostInput) -> Result<u128, FlowError> {
    let side = PageSide::from_page(input.page);
    let side_cost = match side {
        PageSide::Recto => u128::from(config.recto_page_cost),
        PageSide::Verso => u128::from(config.verso_page_cost),
    };
    let mut cost = u128::from(config.base_page_cost)
        .checked_add(side_cost)
        .and_then(|v| v.checked_add(u128::from(input.break_after_penalty)))
        .ok_or(FlowError::ArithmeticOverflow)?;

    if !input.is_last_page || config.charge_last_page_slack {
        let s = u128::from(input.slack_lines);
        let s_sq = s.checked_mul(s).ok_or(FlowError::ArithmeticOverflow)?;
        let quad = u128::from(config.slack_quadratic_weight)
            .checked_mul(s_sq)
            .ok_or(FlowError::ArithmeticOverflow)?;
        cost = cost
            .checked_add(quad)
            .ok_or(FlowError::ArithmeticOverflow)?;
        let linear_w = match side {
            PageSide::Recto => u128::from(config.recto_slack_linear_weight),
            PageSide::Verso => u128::from(config.verso_slack_linear_weight),
        };
        let lin = linear_w
            .checked_mul(s)
            .ok_or(FlowError::ArithmeticOverflow)?;
        cost = cost.checked_add(lin).ok_or(FlowError::ArithmeticOverflow)?;
    }

    if input.rem_notes > 0 {
        let note_pen = match input.next_tail {
            NoteTailState::DeferredOverflow => u128::from(config.deferred_note_penalty),
            NoteTailState::SplitContinued => u128::from(config.split_note_penalty),
            NoteTailState::None => 0,
        };
        cost = cost
            .checked_add(note_pen)
            .ok_or(FlowError::ArithmeticOverflow)?;
        if input.total_avail_notes > 1 && (input.placed_notes == 1 || input.rem_notes == 1) {
            cost = cost
                .checked_add(u128::from(config.single_line_note_penalty))
                .ok_or(FlowError::ArithmeticOverflow)?;
        }
    }

    let waiting_float_total = input
        .rem_floats
        .total()
        .ok_or(FlowError::ArithmeticOverflow)?;
    if waiting_float_total > 0 {
        let float_pen = u128::from(config.float_defer_penalty)
            .checked_mul(u128::from(waiting_float_total))
            .ok_or(FlowError::ArithmeticOverflow)?;
        cost = cost
            .checked_add(float_pen)
            .ok_or(FlowError::ArithmeticOverflow)?;
    }

    if config.verso_slack_balance_weight > 0
        && matches!(side, PageSide::Recto)
        && let Some(verso_sp) = input.incoming_verso_slack_sp
    {
        if config.line_height_sp.0 <= 0 {
            return Err(FlowError::InvalidInput(
                "line_height_sp must be positive".to_string(),
            ));
        }
        let recto_sp = i128::from(config.line_height_sp.0) * i128::from(input.slack_lines);
        let diff_lines =
            (recto_sp - i128::from(verso_sp)).unsigned_abs() / (config.line_height_sp.0 as u128);
        let bal = u128::from(config.verso_slack_balance_weight)
            .checked_mul(diff_lines)
            .ok_or(FlowError::ArithmeticOverflow)?;
        cost = cost.checked_add(bal).ok_or(FlowError::ArithmeticOverflow)?;
    }

    Ok(cost)
}

/// Strictly separated global optimization chooser (`ChooserKind::Optimize`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct OptimizeChooser {
    /// Paragraph Knuth-Plass parameters.
    pub paragraph: ParagraphOptimizeConfig,
}

impl OptimizeChooser {
    /// Creates an `OptimizeChooser` with explicit paragraph parameters.
    pub const fn new(paragraph: ParagraphOptimizeConfig) -> Self {
        Self { paragraph }
    }

    /// Exact Knuth-Plass global line breaking over a shared `StreamItem` slice.
    pub fn break_paragraph_optimal(
        &self,
        items: &[StreamItem],
        line_widths: &[Sp],
        fuel: &mut Fuel,
    ) -> Result<ParagraphBreakSolution, FlowError> {
        if line_widths.is_empty() || line_widths.iter().any(|w| w.0 <= 0) {
            return Err(FlowError::InvalidInput(
                "line_widths must be non-empty with positive scaled-point widths".to_string(),
            ));
        }
        let breaks = enumerate_legal_line_breaks(items, fuel)?;
        if breaks.is_empty() {
            return Err(FlowError::InvalidInput(
                "stream must contain at least one legal terminating breakpoint".to_string(),
            ));
        }
        let sums = StreamPrefixSums::build(items, fuel)?;

        if let Some(sol) = self.solve_kp_pass(
            &breaks,
            &sums,
            line_widths,
            self.paragraph.tolerance_badness,
            false,
            fuel,
        )? {
            return Ok(sol);
        }

        self.solve_kp_pass(&breaks, &sums, line_widths, 10_000, true, fuel)?
            .ok_or_else(|| {
                FlowError::InvalidInput("no legal line-breaking path exists".to_string())
            })
    }

    fn solve_kp_pass(
        &self,
        breaks: &[LegalLineBreak],
        sums: &StreamPrefixSums,
        line_widths: &[Sp],
        tolerance: u64,
        allow_overfull: bool,
        fuel: &mut Fuel,
    ) -> Result<Option<ParagraphBreakSolution>, FlowError> {
        let m = breaks.len();
        #[derive(Clone)]
        struct KpNode {
            demerits: u128,
            overflow: u64,
            breaks_seq: Vec<usize>,
        }

        let mut layers_buf: BoundedVec<BTreeMap<(usize, u8), KpNode>> = BoundedVec::new();
        layers_buf.try_reserve_exact(m + 1, fuel)?;
        for _ in 0..=m {
            layers_buf.push(BTreeMap::new(), fuel)?;
        }
        let mut layers = layers_buf.into_vec();
        reserve_map_entry::<(usize, u8), KpNode>(fuel)?;
        layers[0].insert(
            (0, 1),
            KpNode {
                demerits: 0,
                overflow: 0,
                breaks_seq: Vec::new(),
            },
        );

        let mut best_finals: BTreeMap<usize, KpNode> = BTreeMap::new();

        for pos in 0..m {
            let current = core::mem::take(&mut layers[pos]);
            if current.is_empty() {
                continue;
            }
            let prev_break = if pos == 0 {
                None
            } else {
                Some(breaks[pos - 1])
            };
            let line_start = sums.line_start_index(prev_break.map(|b| b.item_index));
            let prev_flagged = prev_break.is_some_and(|b| b.flagged);

            for ((line_idx, prev_fitness), node) in current {
                let target_w = line_widths
                    .get(line_idx)
                    .copied()
                    .unwrap_or(line_widths[line_widths.len() - 1]);

                for next_idx in pos..m {
                    fuel.step(1)?;
                    let cand = breaks[next_idx];
                    if cand.item_index < line_start {
                        continue;
                    }
                    let raw = sums.measure_line(line_start, cand)?;
                    let fit =
                        evaluate_line_fit(raw, target_w, self.paragraph.micro_bounds, tolerance)?;

                    let feasible_here = if fit.is_feasible {
                        true
                    } else if allow_overfull {
                        !fit.is_overfull || next_idx == pos
                    } else {
                        false
                    };

                    if feasible_here {
                        let line_base = u128::from(self.paragraph.line_penalty)
                            .checked_add(u128::from(fit.badness))
                            .ok_or(FlowError::ArithmeticOverflow)?;
                        let mut line_dem = line_base
                            .checked_mul(line_base)
                            .ok_or(FlowError::ArithmeticOverflow)?;
                        if cand.penalty >= 0 && cand.penalty < PENALTY_INF {
                            let p = cand.penalty as u128;
                            let p_sq = p.checked_mul(p).ok_or(FlowError::ArithmeticOverflow)?;
                            line_dem = line_dem
                                .checked_add(p_sq)
                                .ok_or(FlowError::ArithmeticOverflow)?;
                        } else if cand.penalty > PENALTY_NEG_INF && cand.penalty < 0 {
                            let p = cand.penalty.unsigned_abs() as u128;
                            let p_sq = p.checked_mul(p).ok_or(FlowError::ArithmeticOverflow)?;
                            line_dem = line_dem.saturating_sub(p_sq);
                        }
                        if prev_flagged && cand.flagged {
                            line_dem = line_dem
                                .checked_add(u128::from(self.paragraph.flagged_demerit))
                                .ok_or(FlowError::ArithmeticOverflow)?;
                        }
                        if prev_fitness.abs_diff(fit.fitness_class) > 1 {
                            line_dem = line_dem
                                .checked_add(u128::from(self.paragraph.fitness_demerit))
                                .ok_or(FlowError::ArithmeticOverflow)?;
                        }
                        if fit.is_overfull {
                            line_dem = line_dem
                                .checked_add(1_000_000_000_u128)
                                .ok_or(FlowError::ArithmeticOverflow)?;
                        }

                        let new_dem = node
                            .demerits
                            .checked_add(line_dem)
                            .ok_or(FlowError::ArithmeticOverflow)?;
                        let new_overflow = node
                            .overflow
                            .checked_add(u64::from(fit.is_overfull))
                            .ok_or(FlowError::ArithmeticOverflow)?;
                        let next_line_count = line_idx + 1;

                        let mut seq = BoundedVec::new();
                        seq.try_reserve_exact(node.breaks_seq.len() + 1, fuel)?;
                        for &b in &node.breaks_seq {
                            seq.push(b, fuel)?;
                        }
                        seq.push(cand.item_index, fuel)?;
                        let next_node = KpNode {
                            demerits: new_dem,
                            overflow: new_overflow,
                            breaks_seq: seq.into_vec(),
                        };

                        if next_idx + 1 == m {
                            let replace = match best_finals.get(&next_line_count) {
                                None => {
                                    reserve_map_entry::<usize, KpNode>(fuel)?;
                                    true
                                }
                                Some(existing) => {
                                    (
                                        next_node.overflow,
                                        next_node.demerits,
                                        &next_node.breaks_seq,
                                    ) < (existing.overflow, existing.demerits, &existing.breaks_seq)
                                }
                            };
                            if replace {
                                best_finals.insert(next_line_count, next_node);
                            }
                        } else {
                            let key = (next_line_count, fit.fitness_class);
                            let replace = match layers[next_idx + 1].get(&key) {
                                None => {
                                    reserve_map_entry::<(usize, u8), KpNode>(fuel)?;
                                    true
                                }
                                Some(existing) => {
                                    (
                                        next_node.overflow,
                                        next_node.demerits,
                                        &next_node.breaks_seq,
                                    ) < (existing.overflow, existing.demerits, &existing.breaks_seq)
                                }
                            };
                            if replace {
                                layers[next_idx + 1].insert(key, next_node);
                            }
                        }
                    }

                    if cand.is_forced {
                        break;
                    }
                    if fit.is_overfull
                        && next_idx > pos
                        && sums.later_candidates_guaranteed_overfull(
                            line_start,
                            cand.item_index,
                            target_w,
                            self.paragraph.micro_bounds,
                        )?
                    {
                        break;
                    }
                }
            }
        }

        if best_finals.is_empty() {
            return Ok(None);
        }

        let mut opt_lines = 0_usize;
        let mut opt_key: Option<(u64, u128, &[usize])> = None;
        for (&lc, node) in &best_finals {
            let key = (node.overflow, node.demerits, node.breaks_seq.as_slice());
            if opt_key.is_none_or(|best| key < best) {
                opt_key = Some(key);
                opt_lines = lc;
            }
        }

        let chosen_lines = if self.paragraph.looseness == 0 {
            opt_lines
        } else {
            let desired = (opt_lines as i64 + i64::from(self.paragraph.looseness)).max(1) as usize;
            let mut best_lc = opt_lines;
            let mut best_dist = usize::MAX;
            for &lc in best_finals.keys() {
                let dist = lc.abs_diff(desired);
                if dist < best_dist {
                    best_dist = dist;
                    best_lc = lc;
                }
            }
            best_lc
        };

        let winner = best_finals.remove(&chosen_lines).ok_or_else(|| {
            FlowError::InvalidInput("missing selected looseness line count".to_string())
        })?;
        Ok(Some(ParagraphBreakSolution {
            line_count: winner.breaks_seq.len(),
            break_indices: winner.breaks_seq,
            total_demerits: winner.demerits,
            overflow_boxes: winner.overflow,
        }))
    }

    /// Cold exact global page breaking under a FIXED `target_digits` map from a starting state.
    pub fn paginate_fixed_digits_cold(
        &self,
        blocks: &[FlowBlock],
        start_state: PageDpState,
        config: &PageModelConfig,
        target_digits: &BTreeMap<u32, u8>,
        fuel: &mut Fuel,
    ) -> Result<PaginationSolution, FlowError> {
        if start_state.boundary.page == 0 {
            return Err(FlowError::InvalidInput(
                "start page must be >= 1".to_string(),
            ));
        }
        if start_state.boundary.page == u64::MAX {
            return Err(FlowError::ArithmeticOverflow);
        }
        validate_blocks_targets(blocks, Some(target_digits))?;
        let has_targets = blocks.iter().any(|b| b.target_id.is_some());
        let side_only = !config.is_digit_sensitive()
            && !has_targets
            && start_state.boundary.page < u64::MAX / 2;
        let mut memo: BTreeMap<SuffixMemoKey, SuffixMemoVal> = BTreeMap::new();
        let mut edges: Vec<SuffixEdge> = Vec::new();
        let ctx = SuffixMemoCtx {
            blocks,
            config,
            target_digits,
            side_only,
        };
        let entry = solve_suffix_memo(&ctx, 0, start_state, &mut memo, &mut edges, fuel)?;
        match entry {
            Some((cost, root_edge, mut exit_state)) => {
                let mut pages = BoundedVec::new();
                let mut break_ends = BoundedVec::new();
                let mut cur = root_edge;
                let mut cur_page = start_state.boundary.page;
                while cur != u32::MAX {
                    let e = edges[cur as usize];
                    let mut step = e.step;
                    if side_only {
                        let next_page = cur_page
                            .checked_add(1)
                            .ok_or(FlowError::ArithmeticOverflow)?;
                        step.page = cur_page;
                        step.boundary_in.page = cur_page;
                        step.boundary_out.page = next_page;
                        cur_page = next_page;
                    }
                    pages.push(step, fuel)?;
                    break_ends.push(step.end_block, fuel)?;
                    cur = e.next_edge;
                }
                if side_only {
                    exit_state.boundary.page = cur_page;
                }
                Ok(PaginationSolution {
                    total_cost: cost,
                    break_ends: break_ends.into_vec(),
                    pages: pages.into_vec(),
                    exit_state,
                    target_digits: target_digits.clone(),
                })
            }
            None => Ok(PaginationSolution {
                total_cost: COST_INF,
                break_ends: Vec::new(),
                pages: Vec::new(),
                exit_state: start_state,
                target_digits: target_digits.clone(),
            }),
        }
    }

    /// Cold exact global page breaking over all self-consistent cross-reference `WidthCut`
    /// digit assignments (`9 -> 10`, `99 -> 100`, `999 -> 1,000`, etc.).
    pub fn paginate_cold_exact(
        &self,
        blocks: &[FlowBlock],
        start_state: PageDpState,
        config: &PageModelConfig,
        fuel: &mut Fuel,
    ) -> Result<PaginationSolution, FlowError> {
        if start_state.boundary.page == 0 {
            return Err(FlowError::InvalidInput(
                "start page must be >= 1".to_string(),
            ));
        }
        if start_state.boundary.page == u64::MAX {
            return Err(FlowError::ArithmeticOverflow);
        }
        validate_blocks_targets(blocks, None)?;
        let targets = collect_ordered_targets(blocks);
        if targets.is_empty() {
            let empty_map = BTreeMap::new();
            return self.paginate_fixed_digits_cold(blocks, start_state, config, &empty_map, fuel);
        }

        let assignments = enumerate_monotonic_digit_assignments_for_state(
            blocks,
            &targets,
            start_state,
            config,
            fuel,
        )?;

        let mut best: Option<PaginationSolution> = None;
        for assignment in assignments {
            let sol =
                self.paginate_fixed_digits_cold(blocks, start_state, config, &assignment, fuel)?;
            if !sol.is_feasible() {
                continue;
            }
            let replace = match &best {
                None => true,
                Some(cur) => (sol.total_cost, &sol.break_ends) < (cur.total_cost, &cur.break_ends),
            };
            if replace {
                best = Some(sol);
            }
        }

        Ok(best.unwrap_or_else(|| PaginationSolution {
            total_cost: COST_INF,
            break_ends: Vec::new(),
            pages: Vec::new(),
            exit_state: start_state,
            target_digits: BTreeMap::new(),
        }))
    }
}

#[derive(Clone, Copy)]
struct SuffixEdge {
    step: PageStep,
    next_edge: u32,
}

fn cmp_suffix_breaks(
    edges: &[SuffixEdge],
    cand_first_end: usize,
    mut cand_tail: u32,
    cur_head: u32,
) -> core::cmp::Ordering {
    if cur_head == u32::MAX {
        return core::cmp::Ordering::Greater;
    }
    let cur_e = edges[cur_head as usize];
    match cand_first_end.cmp(&cur_e.step.end_block) {
        core::cmp::Ordering::Equal => {}
        ord => return ord,
    }
    let mut cur_tail = cur_e.next_edge;
    while cand_tail != u32::MAX && cur_tail != u32::MAX {
        let a = edges[cand_tail as usize];
        let b = edges[cur_tail as usize];
        match a.step.end_block.cmp(&b.step.end_block) {
            core::cmp::Ordering::Equal => {
                cand_tail = a.next_edge;
                cur_tail = b.next_edge;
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

type SuffixMemoVal = Option<(u128, u32, PageDpState)>;
type SuffixMemoKey = (usize, PageDpState);

fn canonical_suffix_state(state: PageDpState, side_only: bool) -> PageDpState {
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

struct SuffixMemoCtx<'a> {
    blocks: &'a [FlowBlock],
    config: &'a PageModelConfig,
    target_digits: &'a BTreeMap<u32, u8>,
    side_only: bool,
}

fn solve_suffix_memo(
    ctx: &SuffixMemoCtx<'_>,
    root_idx: usize,
    root_state: PageDpState,
    memo: &mut BTreeMap<SuffixMemoKey, SuffixMemoVal>,
    edges: &mut Vec<SuffixEdge>,
    fuel: &mut Fuel,
) -> Result<SuffixMemoVal, FlowError> {
    let blocks = ctx.blocks;
    let config = ctx.config;
    let target_digits = ctx.target_digits;
    let side_only = ctx.side_only;
    let root_canon = canonical_suffix_state(root_state, side_only);
    if let Some(&cached) = memo.get(&(root_idx, root_canon)) {
        return Ok(cached);
    }
    if root_idx == blocks.len() && (!config.require_final_flush || root_canon.boundary.is_flushed())
    {
        let entry = Some((0, u32::MAX, root_canon));
        reserve_map_entry::<SuffixMemoKey, SuffixMemoVal>(fuel)?;
        memo.insert((root_idx, root_canon), entry);
        return Ok(entry);
    }

    struct SuffixFrame {
        idx: usize,
        state: PageDpState,
        tr_start: usize,
        tr_end: usize,
        next_tr: usize,
        best: SuffixMemoVal,
    }

    let mut entered = 0_usize;
    let res = (|| -> Result<SuffixMemoVal, FlowError> {
        let mut stack: BoundedVec<SuffixFrame> = BoundedVec::new();
        let mut tr_pool: BoundedVec<EnumeratedPageStep> = BoundedVec::new();
        fuel.enter()?;
        entered += 1;
        let root_start = tr_pool.len();
        enumerate_page_transitions_into(
            blocks,
            root_idx,
            root_canon,
            config,
            target_digits,
            &mut tr_pool,
            fuel,
        )?;
        let root_end = tr_pool.len();
        stack.push(
            SuffixFrame {
                idx: root_idx,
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
                let child_state = canonical_suffix_state(tr.next_state, side_only);
                let child_key = (tr.step.end_block, child_state);
                if let Some(&tail_opt) = memo.get(&child_key) {
                    if let Some((tail_cost, tail_edge, exit_state)) = tail_opt {
                        let total = tr
                            .step
                            .page_cost
                            .checked_add(tail_cost)
                            .ok_or(FlowError::ArithmeticOverflow)?;
                        let replace = match frame.best {
                            None => true,
                            Some((cur_cost, cur_edge, _)) => match total.cmp(&cur_cost) {
                                core::cmp::Ordering::Less => true,
                                core::cmp::Ordering::Greater => false,
                                core::cmp::Ordering::Equal => {
                                    cmp_suffix_breaks(edges, tr.step.end_block, tail_edge, cur_edge)
                                        == core::cmp::Ordering::Less
                                }
                            },
                        };
                        if replace {
                            fuel.reserve(core::mem::size_of::<SuffixEdge>())?;
                            let edge_id = u32::try_from(edges.len())
                                .map_err(|_| FlowError::ArithmeticOverflow)?;
                            edges.push(SuffixEdge {
                                step: tr.step,
                                next_edge: tail_edge,
                            });
                            frame.best = Some((total, edge_id, exit_state));
                        }
                    }
                    frame.next_tr += 1;
                } else if child_key.0 == blocks.len()
                    && (!config.require_final_flush || child_key.1.boundary.is_flushed())
                {
                    reserve_map_entry::<SuffixMemoKey, SuffixMemoVal>(fuel)?;
                    memo.insert(child_key, Some((0, u32::MAX, child_key.1)));
                } else {
                    fuel.enter()?;
                    entered += 1;
                    let c_start = tr_pool.len();
                    enumerate_page_transitions_into(
                        blocks,
                        child_key.0,
                        child_key.1,
                        config,
                        target_digits,
                        &mut tr_pool,
                        fuel,
                    )?;
                    let c_end = tr_pool.len();
                    stack.push(
                        SuffixFrame {
                            idx: child_key.0,
                            state: child_key.1,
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
                reserve_map_entry::<SuffixMemoKey, SuffixMemoVal>(fuel)?;
                memo.insert((done.idx, done.state), done.best);
            }
        }

        memo.get(&(root_idx, root_canon))
            .copied()
            .ok_or_else(|| FlowError::InvalidInput("missing root memo entry".to_string()))
    })();

    while entered > 0 {
        let _ = fuel.leave();
        entered -= 1;
    }
    res
}

/// Ordered target descriptor extracted from a block stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OrderedTarget {
    /// Target identifier.
    pub target_id: u32,
    /// Block index where this target resides.
    pub block_index: usize,
}

/// Collects all cross-reference targets in document order.
pub fn collect_ordered_targets(blocks: &[FlowBlock]) -> Vec<OrderedTarget> {
    let mut out = Vec::new();
    for (idx, b) in blocks.iter().enumerate() {
        if let Some(tid) = b.target_id {
            out.push(OrderedTarget {
                target_id: tid,
                block_index: idx,
            });
        }
    }
    out
}

/// Enumerates all monotonic target digit-width assignments compatible with feasible
/// page bounds of each target from a flushed `start_page`.
pub fn enumerate_monotonic_digit_assignments(
    blocks: &[FlowBlock],
    targets: &[OrderedTarget],
    start_page: u64,
    config: &PageModelConfig,
    fuel: &mut Fuel,
) -> Result<Vec<BTreeMap<u32, u8>>, FlowError> {
    enumerate_monotonic_digit_assignments_for_state(
        blocks,
        targets,
        PageDpState::flushed(start_page),
        config,
        fuel,
    )
}

/// Enumerates all monotonic target digit-width assignments compatible with feasible
/// page bounds of each target, accounting for incoming queues and continuation slots in
/// `start_state`.
pub fn enumerate_monotonic_digit_assignments_for_state(
    blocks: &[FlowBlock],
    targets: &[OrderedTarget],
    start_state: PageDpState,
    config: &PageModelConfig,
    fuel: &mut Fuel,
) -> Result<Vec<BTreeMap<u32, u8>>, FlowError> {
    let start_page = start_state.boundary.page;
    if start_page == 0 {
        return Err(FlowError::InvalidInput(
            "start_page must be >= 1".to_string(),
        ));
    }
    if start_page == u64::MAX {
        return Err(FlowError::ArithmeticOverflow);
    }
    if targets.is_empty() {
        let mut results = BoundedVec::new();
        results.push(BTreeMap::new(), fuel)?;
        return Ok(results.into_vec());
    }
    let min_extra_slot = config
        .page_number_extra_slots_by_digits
        .iter()
        .copied()
        .min()
        .unwrap_or(0);
    let max_cap = config
        .recto_capacity_lines
        .max(config.verso_capacity_lines)
        .saturating_sub(min_extra_slot)
        .max(1);

    let mut min_digits: BoundedVec<u8> = BoundedVec::new();
    let mut max_digits: BoundedVec<u8> = BoundedVec::new();
    min_digits.try_reserve_exact(targets.len(), fuel)?;
    max_digits.try_reserve_exact(targets.len(), fuel)?;

    let mut cum_min_lines: u128 = u128::from(start_state.continuation_slots);
    let mut cum_extra_pages: u128 = 0;
    if config.allow_float_only_pages {
        cum_extra_pages =
            cum_extra_pages.saturating_add(u128::from(start_state.boundary.waiting_floats.page));
    }
    if config.max_note_lines_per_page > 0 {
        cum_extra_pages =
            cum_extra_pages.saturating_add(u128::from(start_state.boundary.waiting_note_lines));
    }
    let mut t_cursor = 0_usize;

    for (idx, blk) in blocks.iter().enumerate() {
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
        if t_cursor < targets.len() && targets[t_cursor].block_index == idx {
            let min_pages_offset = cum_min_lines
                .saturating_add(blk_min)
                .div_ceil(u128::from(max_cap))
                .saturating_sub(1);
            let min_page = u128::from(start_page)
                .saturating_add(min_pages_offset)
                .min(u128::from(u64::MAX - 1)) as u64;
            let max_page = u128::from(start_page)
                .saturating_add(idx as u128)
                .saturating_add(cum_extra_pages)
                .min(u128::from(u64::MAX - 1)) as u64;
            min_digits.push(digits_base10(min_page), fuel)?;
            max_digits.push(digits_base10(max_page), fuel)?;
            t_cursor += 1;
        }
        cum_min_lines = cum_min_lines.saturating_add(blk_min);
        if config.allow_float_only_pages {
            cum_extra_pages = cum_extra_pages.saturating_add(u128::from(blk.floats.page));
        }
        if config.max_note_lines_per_page > 0 {
            cum_extra_pages = cum_extra_pages.saturating_add(u128::from(blk.note_lines));
        }
    }

    let mut current: BoundedVec<u8> = BoundedVec::new();
    current.try_reserve_exact(targets.len(), fuel)?;
    for _ in 0..targets.len() {
        current.push(1, fuel)?;
    }

    let mut stack: BoundedVec<(usize, u8)> = BoundedVec::new();
    stack.try_reserve_exact(targets.len().saturating_add(1), fuel)?;
    let init_lo = min_digits[0].max(1);
    stack.push((0, init_lo), fuel)?;

    let mut results: BoundedVec<BTreeMap<u32, u8>> = BoundedVec::new();

    while let Some((pos, next_d)) = stack.pop() {
        fuel.step(1)?;
        if pos == targets.len() {
            let mut map = BTreeMap::new();
            for (t, &d) in targets.iter().zip(current.iter()) {
                reserve_map_entry::<u32, u8>(fuel)?;
                map.insert(t.target_id, d);
            }
            results.push(map, fuel)?;
            continue;
        }
        if next_d > max_digits[pos] {
            continue;
        }
        if next_d < max_digits[pos] {
            stack.push((pos, next_d + 1), fuel)?;
        }
        current[pos] = next_d;
        let child_lo = if pos + 1 < targets.len() {
            next_d.max(min_digits[pos + 1])
        } else {
            next_d
        };
        stack.push((pos + 1, child_lo), fuel)?;
    }

    Ok(results.into_vec())
}

/// Compile-time profile lock for `book_incremental` (`GC11`).
///
/// Accepts ONLY `OptimizeChooser`; passing `ReplayChooser` fails to compile.
///
/// ```compile_fail
/// use weavon_flow::optimize::BookIncrementalProfile;
/// use weavon_flow::replay::ReplayChooser;
/// let _bad = BookIncrementalProfile::new(ReplayChooser::default());
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BookIncrementalProfile {
    chooser: OptimizeChooser,
}

impl BookIncrementalProfile {
    /// Creates a `book_incremental` profile bound statically to `OptimizeChooser`.
    pub const fn new(chooser: OptimizeChooser) -> Self {
        Self { chooser }
    }

    /// Returns the bound `OptimizeChooser`.
    pub const fn chooser(&self) -> &OptimizeChooser {
        &self.chooser
    }
}

/// Compile-time profile lock for `multilingual_fit` (`GC07`).
///
/// Accepts ONLY `OptimizeChooser`; passing `ReplayChooser` fails to compile.
///
/// ```compile_fail
/// use weavon_flow::optimize::MultilingualFitProfile;
/// use weavon_flow::replay::ReplayChooser;
/// let _bad = MultilingualFitProfile::new(ReplayChooser::default());
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MultilingualFitProfile {
    chooser: OptimizeChooser,
}

impl MultilingualFitProfile {
    /// Creates a `multilingual_fit` profile bound statically to `OptimizeChooser`.
    pub const fn new(chooser: OptimizeChooser) -> Self {
        Self { chooser }
    }

    /// Returns the bound `OptimizeChooser`.
    pub const fn chooser(&self) -> &OptimizeChooser {
        &self.chooser
    }
}
