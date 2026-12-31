//! GC07 joint wording and bounded micro-typography Pareto frontier solver,
//! checked `TooFull` infeasibility witnesses, and RTL / CJK `kinsoku` fit contracts.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use weavon_base::fuel::{BoundedVec, Fuel, try_reserve_exact};
use weavon_base::hash::{Digest32, Sha256};

use crate::error::{FlowError, reserve_map_entry, reserve_string};
use crate::measure::{
    ExactMicroTypographyBounds, KinsokuClass, KinsokuMode, Sp, StreamItem, TextDirection,
};
use crate::optimize::{OptimizeChooser, ParagraphOptimizeConfig};

/// Authority of a wording candidate (RFC 13 & GC07 lock: caller-supplied only).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SourceAuthority {
    /// Wording variant explicitly authored and supplied by the caller.
    CallerSupplied,
}

impl SourceAuthority {
    /// Canonical RFC 13 wire string.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CallerSupplied => "caller_supplied",
        }
    }
}

/// One caller-supplied wording candidate for a named slot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FitWordingCandidate {
    /// Caller-defined slot identifier.
    pub slot_id: String,
    /// Unique candidate identifier within `slot_id`.
    pub candidate_id: String,
    /// Signed horizontal advance delta in scaled points relative to the block's base width.
    pub width_delta_sp: i64,
    /// Author preference penalty (`0` for primary wording, larger for alternate wording).
    pub penalty: u64,
    /// Authority marker (`CallerSupplied` only).
    pub source_authority: SourceAuthority,
    /// Optional SHA-256 digest of the candidate text.
    pub text_digest_sha256: Option<Digest32>,
    /// Optional explicit Knuth-Plass / CJK stream for exact line-break measurement.
    pub stream_override: Option<Vec<StreamItem>>,
}

/// One vertical block (paragraph) participating in a GC07 joint fit optimization.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FitBlock {
    /// Stable block identifier.
    pub id: u64,
    /// Base unwrapped advance width in scaled points (used when `base_stream` is `None`).
    pub base_advance_sp: Sp,
    /// Character count used for exact integer tracking adjustment.
    pub char_count: u64,
    /// Neutral line advance height in scaled points (`> 0`).
    pub base_line_height_sp: Sp,
    /// Vertical space after paragraph in scaled points (`>= 0`).
    pub space_after_sp: Sp,
    /// Optional wording slot attached to this block (at most one candidate chosen per slot).
    pub slot_id: Option<String>,
    /// Optional Knuth-Plass stream for exact line breaking (e.g. CJK `kinsoku`).
    pub base_stream: Option<Vec<StreamItem>>,
}

/// Concrete discrete micro-typography setting inside `ExactMicroTypographyBounds`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MicroTypographyChoice {
    /// Horizontal glyph scale in basis points (`9_500..=10_500`).
    pub hz_scale_bps: i32,
    /// Letter-spacing tracking in milli-em (`-50..=50`).
    pub tracking_milli_em: i32,
    /// Leading scale in basis points (`8_500..=12_000`).
    pub leading_bps: i32,
}

impl MicroTypographyChoice {
    /// Neutral unmodified typography (`100% hz`, `0 em tracking`, `100% leading`).
    pub const NEUTRAL: Self = Self {
        hz_scale_bps: 10_000,
        tracking_milli_em: 0,
        leading_bps: 10_000,
    };

    /// Tightest legal typography allowed by `bounds`.
    pub const fn tightest(bounds: ExactMicroTypographyBounds) -> Self {
        Self {
            hz_scale_bps: bounds.hz_scale_min_bps,
            tracking_milli_em: bounds.tracking_min_milli_em,
            leading_bps: bounds.leading_min_bps,
        }
    }

    /// Exact integer distortion penalty relative to neutral typography.
    pub const fn distortion_cost(self, weight: u64) -> u64 {
        let dh = self.hz_scale_bps.abs_diff(10_000) as u64;
        let dt = self.tracking_milli_em.unsigned_abs() as u64;
        let dl = self.leading_bps.abs_diff(10_000) as u64;
        weight.saturating_mul(dh + dt.saturating_mul(20) + dl)
    }

    const fn hz_tr_distortion(hz: i32, tr: i32, weight: u64) -> u128 {
        let dh = hz.abs_diff(10_000) as u128;
        let dt = tr.unsigned_abs() as u128;
        (weight as u128).saturating_mul(dh + dt * 20)
    }
}

/// Detailed measurement of one fit block under a concrete wording candidate and micro-typography
/// point, including horizontal `overflow_boxes`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FitBlockMeasure {
    /// Total vertical height in scaled points (`lines * line_height + space_after`).
    pub height_sp: i64,
    /// Realized line count (`>= 1`).
    pub line_count: u64,
    /// Count of horizontally overflowing lines (`0` required for feasible fit).
    pub overflow_boxes: u64,
}

/// Complete problem description for GC07 joint wording and micro-typography fit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FitProblem {
    /// Desired maximum page count (`1 <= target_page_count <= u64::MAX - 1`).
    pub target_page_count: u64,
    /// Usable text column width in scaled points (`> 0`).
    pub page_width_sp: Sp,
    /// Usable text frame height per page in scaled points (`> 0`).
    pub page_height_sp: Sp,
    /// Nominal 1-em advance in scaled points (`> 0`) for exact tracking calculations.
    pub em_width_sp: Sp,
    /// Script direction (`Rtl` requires `mirror_spreads == true`).
    pub script_direction: TextDirection,
    /// Whether spreads are mirrored horizontally.
    pub mirror_spreads: bool,
    /// CJK kinsoku enforcement mode.
    pub cjk_kinsoku_mode: KinsokuMode,
    /// Bounded micro-typography limits.
    pub micro_bounds: ExactMicroTypographyBounds,
    /// Penalty multiplier per micro-typography deviation unit.
    pub micro_penalty_weight: u64,
    /// Ordered blocks to pack.
    pub blocks: Vec<FitBlock>,
    /// Caller-supplied wording candidates across slots.
    pub candidates: Vec<FitWordingCandidate>,
}

/// One non-dominated point on the joint `(page_count, total_cost)` Pareto frontier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrontierPoint {
    /// Achieved page count (`>= 1`).
    pub page_count: u64,
    /// Exact total cost (sum of chosen candidate penalties + micro-typography distortion cost).
    pub total_cost: u128,
    /// Selected bounded micro-typography setting.
    pub micro_choice: MicroTypographyChoice,
    /// Selected candidate index into `FitProblem::candidates` per slot (`slot_id -> cand_idx`).
    pub chosen_candidates: BTreeMap<String, usize>,
    /// Line counts realized on each page.
    pub page_line_counts: Vec<u64>,
}

/// Self-contained deterministic lower-bound proof witness for `FitOutcome::TooFull`.
///
/// `certificate_digest_sha256` is the internal domain-separated binary digest of the witness
/// fields. External RFC 13 `infeasibility_certificate_digest_sha256` pins MUST instead hash the
/// canonical RFC 7 `weavon.certificate` JSON envelope bytes verified via
/// `LayoutDocument::verify_paired_certificate`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TooFullWitness {
    /// Requested target page count.
    pub target_page_count: u64,
    /// Tight minimum achievable page count across all legal candidates and micro-typography.
    pub minimum_achievable_pages: u64,
    /// Usable height per page in scaled points.
    pub page_height_sp: Sp,
    /// Tightest legal micro-typography point evaluated.
    pub tightest_micro: MicroTypographyChoice,
    /// Exact minimum height in scaled points for each block under its narrowest zero-overflow candidate.
    pub per_block_min_heights_sp: Vec<i64>,
    /// Sum of `per_block_min_heights_sp`.
    pub sum_min_heights_sp: i128,
    /// Total vertical capacity `target_page_count * page_height_sp`.
    pub target_capacity_sp: i128,
    /// Exact minimum total vertical reduction in scaled points needed across all legal
    /// `target_page_count`-page contiguous partitions.
    pub required_reduction_sp: i64,
    /// Internal domain-separated SHA-256 digest of this witness's binary fields.
    pub certificate_digest_sha256: Digest32,
}

impl TooFullWitness {
    /// Computes the canonical domain-separated SHA-256 digest of this witness's binary fields.
    pub fn compute_digest(
        target_page_count: u64,
        minimum_achievable_pages: u64,
        page_height_sp: Sp,
        tightest_micro: MicroTypographyChoice,
        per_block_min_heights_sp: &[i64],
        required_reduction_sp: i64,
    ) -> Digest32 {
        let mut h = Sha256::new();
        h.update(b"weavon.flow.too_full.v1\0");
        h.update(&target_page_count.to_le_bytes());
        h.update(&minimum_achievable_pages.to_le_bytes());
        h.update(&page_height_sp.0.to_le_bytes());
        h.update(&tightest_micro.hz_scale_bps.to_le_bytes());
        h.update(&tightest_micro.tracking_milli_em.to_le_bytes());
        h.update(&tightest_micro.leading_bps.to_le_bytes());
        h.update(&(per_block_min_heights_sp.len() as u64).to_le_bytes());
        for &bh in per_block_min_heights_sp {
            h.update(&bh.to_le_bytes());
        }
        h.update(&required_reduction_sp.to_le_bytes());
        h.finalize()
    }

    /// Independently validates `problem` and verifies that this `TooFullWitness` proves
    /// infeasibility for `problem`.
    pub fn verify(&self, problem: &FitProblem, fuel: &mut Fuel) -> Result<bool, FlowError> {
        let slot_map = validate_fit_problem(problem, fuel)?;
        if self.target_page_count != problem.target_page_count
            || self.page_height_sp != problem.page_height_sp
            || self.minimum_achievable_pages <= problem.target_page_count
            || self.required_reduction_sp <= 0
            || self.per_block_min_heights_sp.len() != problem.blocks.len()
        {
            return Ok(false);
        }
        let tight = MicroTypographyChoice::tightest(problem.micro_bounds);
        if self.tightest_micro != tight {
            return Ok(false);
        }
        let expected_digest = Self::compute_digest(
            self.target_page_count,
            self.minimum_achievable_pages,
            self.page_height_sp,
            self.tightest_micro,
            &self.per_block_min_heights_sp,
            self.required_reduction_sp,
        );
        if expected_digest != self.certificate_digest_sha256 {
            return Ok(false);
        }

        let mut recomputed_sum: i128 = 0;
        let mut min_heights = BoundedVec::new();
        min_heights.try_reserve_exact(problem.blocks.len(), fuel)?;
        for (idx, blk) in problem.blocks.iter().enumerate() {
            let Some(best_h) = min_block_height_at_micro(blk, &slot_map, problem, tight, fuel)?
            else {
                return Ok(false);
            };
            if best_h != self.per_block_min_heights_sp[idx] {
                return Ok(false);
            }
            let Some(next_sum) = recomputed_sum.checked_add(i128::from(best_h)) else {
                return Ok(false);
            };
            recomputed_sum = next_sum;
            min_heights.push(best_h, fuel)?;
        }
        if recomputed_sum != self.sum_min_heights_sp {
            return Ok(false);
        }
        let Some(expected_cap) =
            i128::from(problem.target_page_count).checked_mul(i128::from(problem.page_height_sp.0))
        else {
            return Ok(false);
        };
        if self.target_capacity_sp != expected_cap {
            return Ok(false);
        }
        let packed_pages = pack_heights_pages(&min_heights, problem.page_height_sp)?;
        if packed_pages != self.minimum_achievable_pages
            || packed_pages <= problem.target_page_count
        {
            return Ok(false);
        }
        let expected_reduction = min_required_reduction_sp(
            &min_heights,
            problem.target_page_count,
            problem.page_height_sp,
            fuel,
        )?;
        Ok(self.required_reduction_sp == expected_reduction)
    }
}

/// Fit decision emitted by `solve_fit_frontier`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FitResolution {
    /// Feasible fit matching `target_page_count` (with explicit empty trailing pages if content
    /// finishes earlier) and zero overflow boxes.
    Feasible {
        /// Optimal selected frontier point sized to exact `target_page_count`.
        selected: FrontierPoint,
        /// Zero overflow boxes guaranteed.
        overflow_boxes: u64,
        /// Internal deterministic SHA-256 digest of the selected choice.
        cost_certificate_digest_sha256: Digest32,
    },
    /// Proven infeasible under all caller-supplied candidates and bounded micro-typography.
    TooFull {
        /// Best achievable point at `minimum_achievable_pages`.
        best_min_page_point: FrontierPoint,
        /// Self-contained lower-bound infeasibility witness.
        witness: TooFullWitness,
    },
}

/// Complete output of GC07 joint fit optimization.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FitFrontierResult {
    /// Exact Pareto frontier of non-dominated `(page_count, total_cost)` points across the full
    /// integer micro-typography domain, sorted by ascending `page_count` and strictly decreasing
    /// `total_cost`.
    pub frontier: Vec<FrontierPoint>,
    /// Feasible optimum or checked `TooFull` witness.
    pub resolution: FitResolution,
}

/// Generates a deterministic discrete anchor grid strictly inside `bounds` (never inserting
/// neutral values outside one-sided intervals).
pub fn build_micro_typography_grid(
    bounds: ExactMicroTypographyBounds,
) -> Vec<MicroTypographyChoice> {
    let build_axis = |lo: i32, hi: i32, neutral: i32| -> BTreeSet<i32> {
        let mut vals = BTreeSet::new();
        vals.insert(lo);
        vals.insert(hi);
        if lo < neutral && neutral < hi {
            vals.insert(neutral);
            vals.insert(lo + (neutral - lo) / 2);
        } else if lo < hi {
            vals.insert(lo + (hi - lo) / 2);
        }
        vals
    };

    let hz_vals = build_axis(bounds.hz_scale_min_bps, bounds.hz_scale_max_bps, 10_000);
    let tr_vals = build_axis(
        bounds.tracking_min_milli_em,
        bounds.tracking_max_milli_em,
        0,
    );
    let ld_vals = build_axis(bounds.leading_min_bps, bounds.leading_max_bps, 10_000);

    let mut grid = Vec::new();
    for &hz in &hz_vals {
        for &tr in &tr_vals {
            for &ld in &ld_vals {
                grid.push(MicroTypographyChoice {
                    hz_scale_bps: hz,
                    tracking_milli_em: tr,
                    leading_bps: ld,
                });
            }
        }
    }
    grid
}

fn checked_tracking_delta(
    char_count: u64,
    em_width_sp: i64,
    tracking_milli_em: i32,
) -> Result<i64, FlowError> {
    let prod = i128::from(char_count)
        .checked_mul(i128::from(em_width_sp))
        .and_then(|v| v.checked_mul(i128::from(tracking_milli_em)))
        .ok_or(FlowError::ArithmeticOverflow)?;
    i64::try_from(prod / 1_000).map_err(|_| FlowError::ArithmeticOverflow)
}

fn measure_stream_lines(
    stream: &[StreamItem],
    problem: &FitProblem,
    hz_scale_bps: i32,
    tracking_milli_em: i32,
    fuel: &mut Fuel,
) -> Result<(u64, u64), FlowError> {
    let mut scaled = BoundedVec::new();
    scaled.try_reserve_exact(stream.len(), fuel)?;
    for &item in stream {
        fuel.step(1)?;
        let out_item = match item {
            StreamItem::Box(mut b) => {
                let hz_w = b
                    .width
                    .scale_bps(i64::from(hz_scale_bps))
                    .ok_or(FlowError::ArithmeticOverflow)?;
                let tr_d = checked_tracking_delta(
                    u64::from(b.char_count),
                    problem.em_width_sp.0,
                    tracking_milli_em,
                )?;
                let adj = hz_w
                    .0
                    .checked_add(tr_d)
                    .ok_or(FlowError::ArithmeticOverflow)?;
                b.width = Sp(if b.width.0 > 0 {
                    adj.max(1)
                } else {
                    adj.max(0)
                });
                if matches!(problem.cjk_kinsoku_mode, KinsokuMode::None) {
                    b.kinsoku_start = KinsokuClass::Normal;
                    b.kinsoku_end = KinsokuClass::Normal;
                }
                StreamItem::Box(b)
            }
            StreamItem::Penalty(mut p) => {
                if p.width.0 > 0 {
                    p.width = p
                        .width
                        .scale_bps(i64::from(hz_scale_bps))
                        .ok_or(FlowError::ArithmeticOverflow)?;
                }
                StreamItem::Penalty(p)
            }
            StreamItem::Glue(g) => StreamItem::Glue(g),
        };
        scaled.push(out_item, fuel)?;
    }
    let chooser = OptimizeChooser::new(ParagraphOptimizeConfig {
        micro_bounds: ExactMicroTypographyBounds::default(),
        ..ParagraphOptimizeConfig::default()
    });
    let sol = chooser.break_paragraph_optimal(&scaled, &[problem.page_width_sp], fuel)?;
    Ok((sol.line_count as u64, sol.overflow_boxes))
}

fn measure_option_lines(
    block: &FitBlock,
    candidate: Option<&FitWordingCandidate>,
    problem: &FitProblem,
    hz_scale_bps: i32,
    tracking_milli_em: i32,
    fuel: &mut Fuel,
) -> Result<(u64, u64), FlowError> {
    fuel.step(1)?;
    let active_stream = candidate
        .and_then(|c| c.stream_override.as_deref())
        .or(block.base_stream.as_deref());

    if let Some(stream) = active_stream {
        measure_stream_lines(stream, problem, hz_scale_bps, tracking_milli_em, fuel)
    } else {
        let delta = candidate.map_or(0, |c| c.width_delta_sp);
        let raw_adv = block
            .base_advance_sp
            .0
            .checked_add(delta)
            .ok_or(FlowError::ArithmeticOverflow)?
            .max(1);
        let hz_adv = Sp(raw_adv)
            .scale_bps(i64::from(hz_scale_bps))
            .ok_or(FlowError::ArithmeticOverflow)?
            .0;
        let track_delta =
            checked_tracking_delta(block.char_count, problem.em_width_sp.0, tracking_milli_em)?;
        let eff_adv = hz_adv
            .checked_add(track_delta)
            .ok_or(FlowError::ArithmeticOverflow)?
            .max(1);
        let w = problem.page_width_sp.0;
        if w <= 0 {
            return Err(FlowError::InvalidInput(
                "page_width_sp must be positive".to_string(),
            ));
        }
        let lines = ((eff_adv as u64).div_ceil(w as u64)).max(1);
        Ok((lines, 0))
    }
}

/// Computes exact `(height_sp, line_count, overflow_boxes)` of one block under a specific
/// candidate (if any) and micro-typography setting.
pub fn measure_fit_block_detailed(
    block: &FitBlock,
    candidate: Option<&FitWordingCandidate>,
    problem: &FitProblem,
    micro: MicroTypographyChoice,
    fuel: &mut Fuel,
) -> Result<FitBlockMeasure, FlowError> {
    if problem.page_width_sp.0 <= 0 || problem.page_height_sp.0 <= 0 || problem.em_width_sp.0 <= 0 {
        return Err(FlowError::InvalidInput(
            "page dimensions and em width must be positive".to_string(),
        ));
    }
    if block.base_line_height_sp.0 <= 0 || block.space_after_sp.0 < 0 {
        return Err(FlowError::InvalidInput(
            "block line height must be positive and space_after non-negative".to_string(),
        ));
    }
    let line_h = block
        .base_line_height_sp
        .scale_bps(i64::from(micro.leading_bps))
        .ok_or(FlowError::ArithmeticOverflow)?
        .0
        .max(1);
    let (line_count, overflow_boxes) = measure_option_lines(
        block,
        candidate,
        problem,
        micro.hz_scale_bps,
        micro.tracking_milli_em,
        fuel,
    )?;
    let lc_i64 = i64::try_from(line_count).map_err(|_| FlowError::ArithmeticOverflow)?;
    let body_h = lc_i64
        .checked_mul(line_h)
        .and_then(|v| v.checked_add(block.space_after_sp.0))
        .ok_or(FlowError::ArithmeticOverflow)?;
    Ok(FitBlockMeasure {
        height_sp: body_h,
        line_count,
        overflow_boxes,
    })
}

/// Computes exact `(height_sp, line_count)` of one block under a specific candidate (if any)
/// and micro-typography setting.
pub fn measure_fit_block(
    block: &FitBlock,
    candidate: Option<&FitWordingCandidate>,
    problem: &FitProblem,
    micro: MicroTypographyChoice,
    fuel: &mut Fuel,
) -> Result<(i64, u64), FlowError> {
    let m = measure_fit_block_detailed(block, candidate, problem, micro, fuel)?;
    Ok((m.height_sp, m.line_count))
}

fn validate_fit_problem(
    problem: &FitProblem,
    fuel: &mut Fuel,
) -> Result<BTreeMap<String, Vec<usize>>, FlowError> {
    if problem.target_page_count == 0 {
        return Err(FlowError::InvalidInput(
            "target_page_count must be >= 1".to_string(),
        ));
    }
    if problem.target_page_count == u64::MAX {
        return Err(FlowError::ArithmeticOverflow);
    }
    if problem.page_width_sp.0 <= 0 || problem.page_height_sp.0 <= 0 || problem.em_width_sp.0 <= 0 {
        return Err(FlowError::InvalidInput(
            "page dimensions and em width must be positive".to_string(),
        ));
    }
    if matches!(problem.script_direction, TextDirection::Rtl) && !problem.mirror_spreads {
        return Err(FlowError::InvalidInput(
            "script_direction Rtl requires mirror_spreads == true".to_string(),
        ));
    }
    if !problem.micro_bounds.is_valid() {
        return Err(FlowError::InvalidInput(
            "micro_bounds outside RFC 13 micro-typography limits".to_string(),
        ));
    }
    if problem.blocks.is_empty() {
        return Err(FlowError::InvalidInput(
            "fit problem must contain at least one block".to_string(),
        ));
    }
    for blk in &problem.blocks {
        fuel.step(1)?;
        if blk.base_line_height_sp.0 <= 0 || blk.space_after_sp.0 < 0 {
            return Err(FlowError::InvalidInput(
                "block line height must be positive and space_after non-negative".to_string(),
            ));
        }
    }
    index_candidates_by_slot(problem, fuel)
}

fn index_candidates_by_slot(
    problem: &FitProblem,
    fuel: &mut Fuel,
) -> Result<BTreeMap<String, Vec<usize>>, FlowError> {
    let mut seen_pairs: BTreeSet<(&str, &str)> = BTreeSet::new();
    let mut by_slot: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (idx, cand) in problem.candidates.iter().enumerate() {
        fuel.step(1)?;
        if !matches!(cand.source_authority, SourceAuthority::CallerSupplied) {
            return Err(FlowError::InvalidInput(
                "wording candidates must be caller_supplied".to_string(),
            ));
        }
        if !seen_pairs.insert((cand.slot_id.as_str(), cand.candidate_id.as_str())) {
            return Err(FlowError::InvalidInput(
                "duplicate (slot_id, candidate_id) in wording candidates".to_string(),
            ));
        }
        if !by_slot.contains_key(&cand.slot_id) {
            reserve_map_entry::<String, Vec<usize>>(fuel)?;
            fuel.reserve(cand.slot_id.len())?;
        }
        fuel.reserve(core::mem::size_of::<usize>())?;
        by_slot.entry(cand.slot_id.clone()).or_default().push(idx);
    }
    let mut used_slots: BTreeSet<&str> = BTreeSet::new();
    for blk in &problem.blocks {
        if let Some(slot) = &blk.slot_id {
            if !used_slots.insert(slot.as_str()) {
                return Err(FlowError::InvalidInput(
                    "duplicate slot_id referenced by multiple blocks".to_string(),
                ));
            }
            if by_slot.get(slot).is_none_or(Vec::is_empty) {
                return Err(FlowError::InvalidInput(
                    "block slot_id has no caller-supplied candidates".to_string(),
                ));
            }
        }
    }
    Ok(by_slot)
}

fn min_block_height_at_micro(
    blk: &FitBlock,
    by_slot: &BTreeMap<String, Vec<usize>>,
    problem: &FitProblem,
    micro: MicroTypographyChoice,
    fuel: &mut Fuel,
) -> Result<Option<i64>, FlowError> {
    if let Some(slot) = &blk.slot_id {
        let mut best: Option<i64> = None;
        if let Some(indices) = by_slot.get(slot) {
            for &cidx in indices {
                let m = measure_fit_block_detailed(
                    blk,
                    Some(&problem.candidates[cidx]),
                    problem,
                    micro,
                    fuel,
                )?;
                if m.overflow_boxes == 0 && best.is_none_or(|b| m.height_sp < b) {
                    best = Some(m.height_sp);
                }
            }
        }
        Ok(best)
    } else {
        let m = measure_fit_block_detailed(blk, None, problem, micro, fuel)?;
        if m.overflow_boxes == 0 {
            Ok(Some(m.height_sp))
        } else {
            Ok(None)
        }
    }
}

fn pack_heights_pages(heights: &[i64], page_height_sp: Sp) -> Result<u64, FlowError> {
    let cap = page_height_sp.0;
    let mut pages: u64 = 1;
    let mut used: i64 = 0;
    for &h in heights {
        if h > cap {
            return Err(FlowError::InvalidInput(
                "single block height exceeds page_height_sp".to_string(),
            ));
        }
        if used > 0 && h > cap - used {
            if pages >= u64::MAX - 1 {
                return Err(FlowError::ArithmeticOverflow);
            }
            pages += 1;
            used = h;
        } else {
            used = used.checked_add(h).ok_or(FlowError::ArithmeticOverflow)?;
        }
    }
    Ok(pages)
}

/// Computes the exact minimum total vertical reduction (in `Sp`) needed so that `heights` can be
/// partitioned contiguously into at most `target_pages` pages of height `page_height_sp`.
///
/// Runs in `O(target_pages * heights.len())` time using exact `i128` arithmetic.
pub(crate) fn min_required_reduction_sp(
    heights: &[i64],
    target_pages: u64,
    page_height_sp: Sp,
    fuel: &mut Fuel,
) -> Result<i64, FlowError> {
    let n = heights.len();
    if target_pages >= n as u64 {
        let mut excess: i128 = 0;
        let cap = i128::from(page_height_sp.0);
        for &h in heights {
            if i128::from(h) > cap {
                excess += i128::from(h) - cap;
            }
        }
        return i64::try_from(excess).map_err(|_| FlowError::ArithmeticOverflow);
    }
    let t = target_pages as usize;
    let cap = i128::from(page_height_sp.0);

    let mut prefix = BoundedVec::new();
    prefix.try_reserve_exact(n + 1, fuel)?;
    prefix.push(0_i128, fuel)?;
    let mut acc = 0_i128;
    for &h in heights {
        fuel.step(1)?;
        acc += i128::from(h);
        prefix.push(acc, fuel)?;
    }

    let mut prev = BoundedVec::new();
    prev.try_reserve_exact(n + 1, fuel)?;
    for &p_val in prefix.iter() {
        prev.push((p_val - cap).max(0), fuel)?;
    }

    for _page in 2..=t {
        let mut cur = BoundedVec::new();
        cur.try_reserve_exact(n + 1, fuel)?;
        let mut ptr = 0_usize;
        let mut best_over: Option<i128> = None;

        for i in 0..=n {
            fuel.step(1)?;
            while ptr < i && prefix[i] - prefix[ptr] > cap {
                let cand = prev[ptr] - prefix[ptr];
                best_over = Some(match best_over {
                    None => cand,
                    Some(b) => b.min(cand),
                });
                ptr += 1;
            }
            let mut best = prev[ptr];
            if let Some(bo) = best_over {
                let over_cand = bo + prefix[i] - cap;
                if over_cand < best {
                    best = over_cand;
                }
            }
            cur.push(best, fuel)?;
        }
        prev = cur;
    }

    i64::try_from(prev[n]).map_err(|_| FlowError::ArithmeticOverflow)
}

#[derive(Clone, Copy)]
struct OptionLines {
    slot_cand_idx: Option<usize>,
    lines: u64,
    penalty: u64,
    zero_overflow: bool,
}

fn collect_critical_hz_for_tr(
    problem: &FitProblem,
    by_slot: &BTreeMap<String, Vec<usize>>,
    hz_lo: i32,
    hz_hi: i32,
    tr: i32,
    fuel: &mut Fuel,
) -> Result<Vec<i32>, FlowError> {
    let mut pts = BTreeSet::new();
    pts.insert(hz_lo);
    pts.insert(hz_hi);
    if hz_lo == hz_hi {
        return Ok(pts.into_iter().collect());
    }
    let w = i128::from(problem.page_width_sp.0);

    for blk in &problem.blocks {
        let mut cand_list: BoundedVec<Option<&FitWordingCandidate>> = BoundedVec::new();
        if let Some(slot) = &blk.slot_id {
            if let Some(indices) = by_slot.get(slot) {
                for &cidx in indices {
                    cand_list.push(Some(&problem.candidates[cidx]), fuel)?;
                }
            }
        } else {
            cand_list.push(None, fuel)?;
        }

        for &cand in cand_list.iter() {
            fuel.step(1)?;
            let active_stream = cand
                .and_then(|c| c.stream_override.as_deref())
                .or(blk.base_stream.as_deref());

            if let Some(stream) = active_stream {
                let (l_lo, ov_lo) = measure_stream_lines(stream, problem, hz_lo, tr, fuel)?;
                let (l_hi, ov_hi) = measure_stream_lines(stream, problem, hz_hi, tr, fuel)?;
                let v_lo = (ov_lo > 0, l_lo);
                let v_hi = (ov_hi > 0, l_hi);
                if v_lo != v_hi {
                    let mut stack = BoundedVec::new();
                    stack.push((hz_lo, hz_hi, v_lo, v_hi), fuel)?;
                    while let Some((a, b, va, vb)) = stack.pop() {
                        fuel.step(1)?;
                        if b - a <= 1 {
                            pts.insert(a);
                            pts.insert(b);
                            continue;
                        }
                        let mid = a + (b - a) / 2;
                        let (lm, ovm) = measure_stream_lines(stream, problem, mid, tr, fuel)?;
                        let vm = (ovm > 0, lm);
                        if va != vm {
                            stack.push((a, mid, va, vm), fuel)?;
                        }
                        if vm != vb {
                            stack.push((mid, b, vm, vb), fuel)?;
                        }
                    }
                }
            } else {
                let delta = cand.map_or(0, |c| c.width_delta_sp);
                let raw_adv = blk
                    .base_advance_sp
                    .0
                    .checked_add(delta)
                    .ok_or(FlowError::ArithmeticOverflow)?
                    .max(1);
                let track_delta =
                    checked_tracking_delta(blk.char_count, problem.em_width_sp.0, tr)?;
                let (l_lo, _) = measure_option_lines(blk, cand, problem, hz_lo, tr, fuel)?;
                let (l_hi, _) = measure_option_lines(blk, cand, problem, hz_hi, tr, fuel)?;
                let raw_i128 = i128::from(raw_adv);
                let tr_i128 = i128::from(track_delta);

                for target_l in l_lo..l_hi {
                    fuel.step(1)?;
                    let max_eff = i128::from(target_l)
                        .checked_mul(w)
                        .ok_or(FlowError::ArithmeticOverflow)?;
                    let max_hz_adv = max_eff - tr_i128;
                    if max_hz_adv < 0 {
                        continue;
                    }
                    let num = (max_hz_adv + 1)
                        .checked_mul(10_000)
                        .and_then(|v| v.checked_sub(5_001))
                        .ok_or(FlowError::ArithmeticOverflow)?;
                    if num < 0 {
                        continue;
                    }
                    let hz_star =
                        (num / raw_i128).clamp(i128::from(hz_lo), i128::from(hz_hi)) as i32;
                    pts.insert(hz_star);
                    if hz_star > hz_lo {
                        pts.insert(hz_star - 1);
                    }
                    if hz_star < hz_hi {
                        pts.insert(hz_star + 1);
                    }
                }
            }
        }
    }

    Ok(pts.into_iter().collect())
}

fn solve_packing_at_leading(
    problem: &FitProblem,
    per_block_opts: &[Vec<OptionLines>],
    hz: i32,
    tr: i32,
    ld: i32,
    fuel: &mut Fuel,
) -> Result<BTreeMap<u64, FrontierPoint>, FlowError> {
    let page_cap = problem.page_height_sp.0;
    let micro = MicroTypographyChoice {
        hz_scale_bps: hz,
        tracking_milli_em: tr,
        leading_bps: ld,
    };
    let micro_cost = u128::from(micro.distortion_cost(problem.micro_penalty_weight));

    #[derive(Clone)]
    struct DpVal {
        wording_cost: u128,
        choices: Vec<(usize, usize)>,
        page_lines: Vec<u64>,
    }

    let mut states: BTreeMap<(u64, i64), DpVal> = BTreeMap::new();
    reserve_map_entry::<(u64, i64), DpVal>(fuel)?;
    fuel.reserve(core::mem::size_of::<u64>())?;
    states.insert(
        (1, 0),
        DpVal {
            wording_cost: 0,
            choices: Vec::new(),
            page_lines: vec![0],
        },
    );

    for (blk_idx, (blk, raw_opts)) in problem.blocks.iter().zip(per_block_opts.iter()).enumerate() {
        let line_h = blk
            .base_line_height_sp
            .scale_bps(i64::from(ld))
            .ok_or(FlowError::ArithmeticOverflow)?
            .0
            .max(1);

        struct BlockOpt {
            slot_pick: Option<(usize, usize)>,
            height_sp: i64,
            lines: u64,
            penalty: u64,
        }
        let mut options: BoundedVec<BlockOpt> = BoundedVec::new();
        for opt in raw_opts {
            if !opt.zero_overflow {
                continue;
            }
            let lc_i64 = i64::try_from(opt.lines).map_err(|_| FlowError::ArithmeticOverflow)?;
            let h = lc_i64
                .checked_mul(line_h)
                .and_then(|v| v.checked_add(blk.space_after_sp.0))
                .ok_or(FlowError::ArithmeticOverflow)?;
            if h <= page_cap {
                let slot_pick = match (&blk.slot_id, opt.slot_cand_idx) {
                    (Some(_), Some(cidx)) => Some((blk_idx, cidx)),
                    _ => None,
                };
                options.push(
                    BlockOpt {
                        slot_pick,
                        height_sp: h,
                        lines: opt.lines,
                        penalty: opt.penalty,
                    },
                    fuel,
                )?;
            }
        }

        if options.is_empty() {
            return Ok(BTreeMap::new());
        }

        let mut next_raw: BTreeMap<(u64, i64), DpVal> = BTreeMap::new();
        for (&(pages, used), val) in &states {
            for opt in options.iter() {
                fuel.step(1)?;
                let (new_pages, new_used, spilled) = if used > 0 && opt.height_sp > page_cap - used
                {
                    if pages >= u64::MAX - 1 {
                        return Err(FlowError::ArithmeticOverflow);
                    }
                    (pages + 1, opt.height_sp, true)
                } else {
                    let nu = used
                        .checked_add(opt.height_sp)
                        .ok_or(FlowError::ArithmeticOverflow)?;
                    (pages, nu, false)
                };
                let new_wording_cost = val
                    .wording_cost
                    .checked_add(u128::from(opt.penalty))
                    .ok_or(FlowError::ArithmeticOverflow)?;
                let new_choices_len = val
                    .choices
                    .len()
                    .saturating_add(usize::from(opt.slot_pick.is_some()));
                let mut new_choices = BoundedVec::new();
                new_choices.try_reserve_exact(new_choices_len, fuel)?;
                for &ch in &val.choices {
                    new_choices.push(ch, fuel)?;
                }
                if let Some(pick) = opt.slot_pick {
                    new_choices.push(pick, fuel)?;
                }
                let new_choices = new_choices.into_vec();

                let replace = match next_raw.get(&(new_pages, new_used)) {
                    None => {
                        reserve_map_entry::<(u64, i64), DpVal>(fuel)?;
                        true
                    }
                    Some(cur) => {
                        (new_wording_cost, &new_choices) < (cur.wording_cost, &cur.choices)
                    }
                };
                if replace {
                    let mut new_pl = BoundedVec::new();
                    new_pl.try_reserve_exact(
                        val.page_lines.len().saturating_add(usize::from(spilled)),
                        fuel,
                    )?;
                    for &pl in &val.page_lines {
                        new_pl.push(pl, fuel)?;
                    }
                    if spilled {
                        new_pl.push(opt.lines, fuel)?;
                    } else if let Some(last) = new_pl.last_mut() {
                        *last = last
                            .checked_add(opt.lines)
                            .ok_or(FlowError::ArithmeticOverflow)?;
                    }
                    next_raw.insert(
                        (new_pages, new_used),
                        DpVal {
                            wording_cost: new_wording_cost,
                            choices: new_choices,
                            page_lines: new_pl.into_vec(),
                        },
                    );
                }
            }
        }

        let mut pruned: BTreeMap<(u64, i64), DpVal> = BTreeMap::new();
        let mut min_cost_so_far: Option<(u128, Vec<(usize, usize)>)> = None;
        for (key, val) in next_raw {
            let keep = match &min_cost_so_far {
                None => true,
                Some((best_c, best_ch)) => {
                    val.wording_cost < *best_c
                        || (val.wording_cost == *best_c && val.choices < *best_ch)
                }
            };
            if keep {
                min_cost_so_far = Some((val.wording_cost, val.choices.clone()));
                pruned.insert(key, val);
            }
        }
        states = pruned;
    }

    let mut by_pages: BTreeMap<u64, FrontierPoint> = BTreeMap::new();
    for ((pages, _), val) in states {
        let total_cost = val
            .wording_cost
            .checked_add(micro_cost)
            .ok_or(FlowError::ArithmeticOverflow)?;
        let mut chosen_map = BTreeMap::new();
        for (bidx, cidx) in val.choices {
            if let Some(sid) = problem.blocks[bidx].slot_id.as_deref() {
                reserve_map_entry::<String, usize>(fuel)?;
                let sid_owned = reserve_string(sid, fuel)?;
                chosen_map.insert(sid_owned, cidx);
            }
        }
        let cand_pt = FrontierPoint {
            page_count: pages,
            total_cost,
            micro_choice: micro,
            chosen_candidates: chosen_map,
            page_line_counts: val.page_lines,
        };
        let replace = match by_pages.get(&pages) {
            None => {
                reserve_map_entry::<u64, FrontierPoint>(fuel)?;
                true
            }
            Some(cur) => {
                (
                    cand_pt.total_cost,
                    cand_pt.micro_choice,
                    &cand_pt.chosen_candidates,
                ) < (cur.total_cost, cur.micro_choice, &cur.chosen_candidates)
            }
        };
        if replace {
            by_pages.insert(pages, cand_pt);
        }
    }

    Ok(by_pages)
}

fn pareto_wording_signature(
    by_pages: &BTreeMap<u64, FrontierPoint>,
    micro_cost: u128,
) -> Vec<(u64, u128)> {
    let mut out = Vec::new();
    let mut best = u128::MAX;
    for (&p, pt) in by_pages {
        let w = pt.total_cost.saturating_sub(micro_cost);
        if w < best {
            best = w;
            out.push((p, w));
        }
    }
    out
}

fn clone_frontier_point(pt: &FrontierPoint, fuel: &mut Fuel) -> Result<FrontierPoint, FlowError> {
    let mut chosen_candidates = BTreeMap::new();
    for (sid, &cidx) in &pt.chosen_candidates {
        reserve_map_entry::<String, usize>(fuel)?;
        let owned = reserve_string(sid, fuel)?;
        chosen_candidates.insert(owned, cidx);
    }
    let mut page_line_counts = BoundedVec::new();
    page_line_counts.try_reserve_exact(pt.page_line_counts.len(), fuel)?;
    for &lc in &pt.page_line_counts {
        page_line_counts.push(lc, fuel)?;
    }
    Ok(FrontierPoint {
        page_count: pt.page_count,
        total_cost: pt.total_cost,
        micro_choice: pt.micro_choice,
        chosen_candidates,
        page_line_counts: page_line_counts.into_vec(),
    })
}

fn merge_frontier_map(
    best_by_pages: &mut BTreeMap<u64, FrontierPoint>,
    cand_map: BTreeMap<u64, FrontierPoint>,
) {
    for (pages, cand_pt) in cand_map {
        let replace = match best_by_pages.get(&pages) {
            None => true,
            Some(cur) => {
                (
                    cand_pt.total_cost,
                    cand_pt.micro_choice,
                    &cand_pt.chosen_candidates,
                ) < (cur.total_cost, cur.micro_choice, &cur.chosen_candidates)
            }
        };
        if replace {
            best_by_pages.insert(pages, cand_pt);
        }
    }
}

/// Computes the exact Pareto frontier over caller-supplied wording candidates AND the entire
/// bounded integer micro-typography domain (`hz_scale_bps`, `tracking_milli_em`, `leading_bps`)
/// using critical-threshold enumeration and monotone divide-and-conquer.
pub fn solve_fit_frontier(
    problem: &FitProblem,
    fuel: &mut Fuel,
) -> Result<FitFrontierResult, FlowError> {
    let by_slot = validate_fit_problem(problem, fuel)?;
    let bounds = problem.micro_bounds;

    let hz_lo = bounds.hz_scale_min_bps;
    let hz_hi_eff = if hz_lo >= 10_000 {
        hz_lo
    } else {
        bounds.hz_scale_max_bps.min(10_000)
    };
    let tr_lo = bounds.tracking_min_milli_em;
    let tr_hi_eff = if tr_lo >= 0 {
        tr_lo
    } else {
        bounds.tracking_max_milli_em.min(0)
    };
    let ld_lo = bounds.leading_min_bps;
    let ld_hi_eff = if ld_lo >= 10_000 {
        ld_lo
    } else {
        bounds.leading_max_bps.min(10_000)
    };

    type LineSig = Vec<(u64, bool)>;
    struct HtEntry {
        dist: u128,
        hz: i32,
        tr: i32,
        per_block_opts: Vec<Vec<OptionLines>>,
    }
    let mut best_ht_by_sig: BTreeMap<LineSig, HtEntry> = BTreeMap::new();

    for tr in tr_lo..=tr_hi_eff {
        let hz_pts = collect_critical_hz_for_tr(problem, &by_slot, hz_lo, hz_hi_eff, tr, fuel)?;
        for hz in hz_pts {
            let mut sig: Vec<(u64, bool)> = Vec::new();
            let mut per_block_opts: Vec<Vec<OptionLines>> =
                Vec::with_capacity(problem.blocks.len());
            let mut all_blocks_have_zero_ov = true;

            for blk in &problem.blocks {
                let mut opts_for_blk = Vec::new();
                let mut blk_has_zero_ov = false;
                if let Some(slot) = &blk.slot_id {
                    if let Some(indices) = by_slot.get(slot) {
                        for &cidx in indices {
                            let cand = &problem.candidates[cidx];
                            let (lc, ov) =
                                measure_option_lines(blk, Some(cand), problem, hz, tr, fuel)?;
                            let z = ov == 0;
                            if z {
                                blk_has_zero_ov = true;
                            }
                            sig.push((lc, z));
                            opts_for_blk.push(OptionLines {
                                slot_cand_idx: Some(cidx),
                                lines: lc,
                                penalty: cand.penalty,
                                zero_overflow: z,
                            });
                        }
                    }
                } else {
                    let (lc, ov) = measure_option_lines(blk, None, problem, hz, tr, fuel)?;
                    let z = ov == 0;
                    if z {
                        blk_has_zero_ov = true;
                    }
                    sig.push((lc, z));
                    opts_for_blk.push(OptionLines {
                        slot_cand_idx: None,
                        lines: lc,
                        penalty: 0,
                        zero_overflow: z,
                    });
                }
                if !blk_has_zero_ov {
                    all_blocks_have_zero_ov = false;
                    break;
                }
                per_block_opts.push(opts_for_blk);
            }

            if !all_blocks_have_zero_ov {
                continue;
            }

            let dist =
                MicroTypographyChoice::hz_tr_distortion(hz, tr, problem.micro_penalty_weight);
            let replace = match best_ht_by_sig.get(&sig) {
                None => {
                    reserve_map_entry::<LineSig, HtEntry>(fuel)?;
                    true
                }
                Some(cur) => (dist, hz, tr) < (cur.dist, cur.hz, cur.tr),
            };
            if replace {
                best_ht_by_sig.insert(
                    sig,
                    HtEntry {
                        dist,
                        hz,
                        tr,
                        per_block_opts,
                    },
                );
            }
        }
    }

    let mut best_by_pages: BTreeMap<u64, FrontierPoint> = BTreeMap::new();

    for entry in best_ht_by_sig.values() {
        let f_lo = solve_packing_at_leading(
            problem,
            &entry.per_block_opts,
            entry.hz,
            entry.tr,
            ld_lo,
            fuel,
        )?;
        let sig_lo = pareto_wording_signature(
            &f_lo,
            u128::from(
                MicroTypographyChoice {
                    hz_scale_bps: entry.hz,
                    tracking_milli_em: entry.tr,
                    leading_bps: ld_lo,
                }
                .distortion_cost(problem.micro_penalty_weight),
            ),
        );
        merge_frontier_map(&mut best_by_pages, f_lo);

        if ld_lo < ld_hi_eff {
            let f_hi = solve_packing_at_leading(
                problem,
                &entry.per_block_opts,
                entry.hz,
                entry.tr,
                ld_hi_eff,
                fuel,
            )?;
            let sig_hi = pareto_wording_signature(
                &f_hi,
                u128::from(
                    MicroTypographyChoice {
                        hz_scale_bps: entry.hz,
                        tracking_milli_em: entry.tr,
                        leading_bps: ld_hi_eff,
                    }
                    .distortion_cost(problem.micro_penalty_weight),
                ),
            );
            merge_frontier_map(&mut best_by_pages, f_hi);

            if problem.micro_penalty_weight > 0 && sig_lo != sig_hi {
                let mut stack = BoundedVec::new();
                stack.push((ld_lo, ld_hi_eff, sig_lo, sig_hi), fuel)?;
                while let Some((a, b, sa, sb)) = stack.pop() {
                    fuel.step(1)?;
                    if b - a <= 1 {
                        continue;
                    }
                    let mid = a + (b - a) / 2;
                    let f_mid = solve_packing_at_leading(
                        problem,
                        &entry.per_block_opts,
                        entry.hz,
                        entry.tr,
                        mid,
                        fuel,
                    )?;
                    let sig_mid = pareto_wording_signature(
                        &f_mid,
                        u128::from(
                            MicroTypographyChoice {
                                hz_scale_bps: entry.hz,
                                tracking_milli_em: entry.tr,
                                leading_bps: mid,
                            }
                            .distortion_cost(problem.micro_penalty_weight),
                        ),
                    );
                    merge_frontier_map(&mut best_by_pages, f_mid);
                    if sa != sig_mid {
                        stack.push((a, mid, sa, sig_mid.clone()), fuel)?;
                    }
                    if sig_mid != sb {
                        stack.push((mid, b, sig_mid, sb), fuel)?;
                    }
                }
            }
        }
    }

    if best_by_pages.is_empty() {
        return Err(FlowError::InvalidInput(
            "no zero-overflow legal fit solution exists within page dimensions and micro-typography bounds".to_string(),
        ));
    }

    let mut frontier = BoundedVec::new();
    let mut best_cost_seen = u128::MAX;
    for (_, pt) in best_by_pages {
        if pt.total_cost < best_cost_seen {
            best_cost_seen = pt.total_cost;
            frontier.push(pt, fuel)?;
        }
    }
    let frontier_vec = frontier.into_vec();
    let min_point = &frontier_vec[0];

    let resolution = if min_point.page_count <= problem.target_page_count {
        let selected_ref = frontier_vec
            .iter()
            .filter(|pt| pt.page_count <= problem.target_page_count)
            .min_by(|a, b| {
                (a.total_cost, a.page_count, a.micro_choice).cmp(&(
                    b.total_cost,
                    b.page_count,
                    b.micro_choice,
                ))
            })
            .unwrap_or(min_point);
        let mut selected = clone_frontier_point(selected_ref, fuel)?;

        if selected.page_count < problem.target_page_count {
            let pad_u64 = problem.target_page_count - selected.page_count;
            let pad = usize::try_from(pad_u64).map_err(|_| FlowError::ArithmeticOverflow)?;
            try_reserve_exact(&mut selected.page_line_counts, pad, fuel)?;
            for _ in 0..pad {
                fuel.step(1)?;
                selected.page_line_counts.push(0);
            }
            selected.page_count = problem.target_page_count;
        }

        let mut h = Sha256::new();
        h.update(b"weavon.flow.fit_feasible.v1\0");
        h.update(&selected.page_count.to_le_bytes());
        h.update(&selected.total_cost.to_le_bytes());
        h.update(&selected.micro_choice.hz_scale_bps.to_le_bytes());
        h.update(&selected.micro_choice.tracking_milli_em.to_le_bytes());
        h.update(&selected.micro_choice.leading_bps.to_le_bytes());
        for (slot, &cidx) in &selected.chosen_candidates {
            h.update(slot.as_bytes());
            h.update(b":");
            h.update(problem.candidates[cidx].candidate_id.as_bytes());
            h.update(b"\0");
        }
        FitResolution::Feasible {
            selected,
            overflow_boxes: 0,
            cost_certificate_digest_sha256: h.finalize(),
        }
    } else {
        let tight = MicroTypographyChoice::tightest(problem.micro_bounds);
        let mut per_block_min_heights = BoundedVec::new();
        per_block_min_heights.try_reserve_exact(problem.blocks.len(), fuel)?;
        let mut sum_min_heights: i128 = 0;
        for blk in &problem.blocks {
            let bh = min_block_height_at_micro(blk, &by_slot, problem, tight, fuel)?.ok_or_else(
                || {
                    FlowError::InvalidInput(
                        "block has no zero-overflow option at tightest typography".to_string(),
                    )
                },
            )?;
            per_block_min_heights.push(bh, fuel)?;
            sum_min_heights = sum_min_heights
                .checked_add(i128::from(bh))
                .ok_or(FlowError::ArithmeticOverflow)?;
        }
        let target_capacity_sp = i128::from(problem.target_page_count)
            .checked_mul(i128::from(problem.page_height_sp.0))
            .ok_or(FlowError::ArithmeticOverflow)?;
        let packed_pages = pack_heights_pages(&per_block_min_heights, problem.page_height_sp)?;
        let required_reduction_sp = min_required_reduction_sp(
            &per_block_min_heights,
            problem.target_page_count,
            problem.page_height_sp,
            fuel,
        )?;
        let cert_digest = TooFullWitness::compute_digest(
            problem.target_page_count,
            packed_pages,
            problem.page_height_sp,
            tight,
            &per_block_min_heights,
            required_reduction_sp,
        );
        let best_min_page_point = clone_frontier_point(min_point, fuel)?;
        FitResolution::TooFull {
            best_min_page_point,
            witness: TooFullWitness {
                target_page_count: problem.target_page_count,
                minimum_achievable_pages: packed_pages,
                page_height_sp: problem.page_height_sp,
                tightest_micro: tight,
                per_block_min_heights_sp: per_block_min_heights.into_vec(),
                sum_min_heights_sp: sum_min_heights,
                target_capacity_sp,
                required_reduction_sp,
                certificate_digest_sha256: cert_digest,
            },
        }
    };

    Ok(FitFrontierResult {
        frontier: frontier_vec,
        resolution,
    })
}
