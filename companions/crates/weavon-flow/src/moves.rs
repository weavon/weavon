//! Shared legal line-break and page-break move enumeration used by both
//! `OptimizeChooser` and `ReplayChooser` without mixing chooser policy.

use alloc::string::ToString;
use alloc::vec::Vec;
use weavon_base::fuel::{BoundedVec, Fuel};

use crate::error::FlowError;
use crate::measure::{
    ExactMicroTypographyBounds, KinsokuClass, PENALTY_INF, PENALTY_NEG_INF, Sp, StreamItem,
};

/// Adjustment ratio representation in thousandths (`1_000 == 1.0`).
pub const RATIO_UNIT: i64 = 1_000;

/// Sentinel indicating an infeasible adjustment ratio.
pub const RATIO_INFEASIBLE: i64 = i64::MAX;

/// A single legal line-break candidate in a `StreamItem` sequence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LegalLineBreak {
    /// Index in the `StreamItem` slice where the break occurs.
    pub item_index: usize,
    /// Additional width appended at this breakpoint (for example a hyphen width).
    pub break_width: Sp,
    /// Penalty associated with breaking here.
    pub penalty: i64,
    /// Whether this break is flagged (for consecutive-hyphen demerits).
    pub flagged: bool,
    /// Whether breaking here is mandatory (`penalty <= PENALTY_NEG_INF`).
    pub is_forced: bool,
}

/// Prefix sums of box/glue widths and character counts for `O(1)` line measurement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamPrefixSums {
    total_width: Vec<Sp>,
    total_box_width: Vec<Sp>,
    total_stretch: Vec<Sp>,
    total_shrink: Vec<Sp>,
    total_chars: Vec<u64>,
    first_non_discardable_from: Vec<usize>,
    has_negative_step: bool,
}

impl StreamPrefixSums {
    /// Precomputes prefix sums over `items` in `O(n)` time and memory bounded by `fuel`.
    pub fn build(items: &[StreamItem], fuel: &mut Fuel) -> Result<Self, FlowError> {
        let n = items.len();
        fuel.step(n.max(1))?;
        let mut total_width = BoundedVec::new();
        let mut total_box_width = BoundedVec::new();
        let mut total_stretch = BoundedVec::new();
        let mut total_shrink = BoundedVec::new();
        let mut total_chars = BoundedVec::new();
        let mut first_non_discardable_from = BoundedVec::new();

        total_width.try_reserve_exact(n + 1, fuel)?;
        total_box_width.try_reserve_exact(n + 1, fuel)?;
        total_stretch.try_reserve_exact(n + 1, fuel)?;
        total_shrink.try_reserve_exact(n + 1, fuel)?;
        total_chars.try_reserve_exact(n + 1, fuel)?;
        first_non_discardable_from.try_reserve_exact(n + 1, fuel)?;

        let mut w = Sp::ZERO;
        let mut bw = Sp::ZERO;
        let mut st = Sp::ZERO;
        let mut sh = Sp::ZERO;
        let mut ch = 0_u64;
        let mut has_negative_step = false;

        total_width.push(w, fuel)?;
        total_box_width.push(bw, fuel)?;
        total_stretch.push(st, fuel)?;
        total_shrink.push(sh, fuel)?;
        total_chars.push(ch, fuel)?;

        for item in items {
            match *item {
                StreamItem::Box(b) => {
                    if b.width.0 < 0 {
                        has_negative_step = true;
                    }
                    w = w
                        .checked_add(b.width)
                        .ok_or(FlowError::ArithmeticOverflow)?;
                    bw = bw
                        .checked_add(b.width)
                        .ok_or(FlowError::ArithmeticOverflow)?;
                    ch = ch
                        .checked_add(u64::from(b.char_count))
                        .ok_or(FlowError::ArithmeticOverflow)?;
                }
                StreamItem::Glue(g) => {
                    let min_g = g
                        .width
                        .checked_sub(g.shrink)
                        .ok_or(FlowError::ArithmeticOverflow)?;
                    if min_g.0 < 0 {
                        has_negative_step = true;
                    }
                    w = w
                        .checked_add(g.width)
                        .ok_or(FlowError::ArithmeticOverflow)?;
                    st = st
                        .checked_add(g.stretch)
                        .ok_or(FlowError::ArithmeticOverflow)?;
                    sh = sh
                        .checked_add(g.shrink)
                        .ok_or(FlowError::ArithmeticOverflow)?;
                }
                StreamItem::Penalty(p) => {
                    if p.width.0 < 0 {
                        has_negative_step = true;
                    }
                }
            }
            total_width.push(w, fuel)?;
            total_box_width.push(bw, fuel)?;
            total_stretch.push(st, fuel)?;
            total_shrink.push(sh, fuel)?;
            total_chars.push(ch, fuel)?;
        }

        let mut next_content = n;
        let mut rev_after = BoundedVec::new();
        rev_after.try_reserve_exact(n + 1, fuel)?;
        rev_after.push(n, fuel)?;
        for idx in (0..n).rev() {
            match items[idx] {
                StreamItem::Box(_) => next_content = idx,
                StreamItem::Penalty(p) if p.penalty <= PENALTY_NEG_INF => next_content = idx,
                StreamItem::Glue(_) | StreamItem::Penalty(_) => {}
            }
            rev_after.push(next_content, fuel)?;
        }
        let mut rev_vec = rev_after.into_vec();
        rev_vec.reverse();
        for v in rev_vec {
            first_non_discardable_from.push(v, fuel)?;
        }

        Ok(Self {
            total_width: total_width.into_vec(),
            total_box_width: total_box_width.into_vec(),
            total_stretch: total_stretch.into_vec(),
            total_shrink: total_shrink.into_vec(),
            total_chars: total_chars.into_vec(),
            first_non_discardable_from: first_non_discardable_from.into_vec(),
            has_negative_step,
        })
    }

    /// Returns true if all later breakpoints from `end_idx` onward are guaranteed overfull
    /// relative to `target_width` under `micro_bounds`, excluding any breakpoint-specific width.
    pub(crate) fn later_candidates_guaranteed_overfull(
        &self,
        start_item: usize,
        end_idx: usize,
        target_width: Sp,
        micro_bounds: ExactMicroTypographyBounds,
    ) -> Result<bool, FlowError> {
        if self.has_negative_step || start_item > end_idx || end_idx >= self.total_width.len() {
            return Ok(false);
        }
        let base_w = self.total_width[end_idx]
            .checked_sub(self.total_width[start_item])
            .ok_or(FlowError::ArithmeticOverflow)?;
        let base_box = self.total_box_width[end_idx]
            .checked_sub(self.total_box_width[start_item])
            .ok_or(FlowError::ArithmeticOverflow)?;
        let base_shrink = self.total_shrink[end_idx]
            .checked_sub(self.total_shrink[start_item])
            .ok_or(FlowError::ArithmeticOverflow)?;
        let min_box = base_box
            .scale_bps(i64::from(micro_bounds.hz_scale_min_bps))
            .ok_or(FlowError::ArithmeticOverflow)?;
        let glue_w = base_w
            .checked_sub(base_box)
            .ok_or(FlowError::ArithmeticOverflow)?;
        let min_compressed = glue_w
            .checked_add(min_box)
            .and_then(|v| v.checked_sub(base_shrink))
            .ok_or(FlowError::ArithmeticOverflow)?;
        Ok(min_compressed.0 > target_width.0)
    }

    /// Returns the starting item index of the line beginning right after breakpoint `prev_break`.
    /// Passing `None` starts at item `0`.
    pub fn line_start_index(&self, prev_break: Option<usize>) -> usize {
        match prev_break {
            None => 0,
            Some(idx) => idx
                .checked_add(1)
                .and_then(|next| self.first_non_discardable_from.get(next).copied())
                .unwrap_or(self.total_width.len().saturating_sub(1)),
        }
    }

    /// Measures exact natural width, box width, stretch, shrink, and character count
    /// for a line starting at `start_item` and ending at `end_break`.
    pub fn measure_line(
        &self,
        start_item: usize,
        end_break: LegalLineBreak,
    ) -> Result<RawLineMeasure, FlowError> {
        let end_idx = end_break.item_index;
        if start_item > end_idx || end_idx >= self.total_width.len() {
            return Err(FlowError::InvalidInput(
                "line range out of stream bounds".to_string(),
            ));
        }
        let width = self.total_width[end_idx]
            .checked_sub(self.total_width[start_item])
            .and_then(|v| v.checked_add(end_break.break_width))
            .ok_or(FlowError::ArithmeticOverflow)?;
        let box_width = self.total_box_width[end_idx]
            .checked_sub(self.total_box_width[start_item])
            .and_then(|v| v.checked_add(end_break.break_width))
            .ok_or(FlowError::ArithmeticOverflow)?;
        let stretch = self.total_stretch[end_idx]
            .checked_sub(self.total_stretch[start_item])
            .ok_or(FlowError::ArithmeticOverflow)?;
        let shrink = self.total_shrink[end_idx]
            .checked_sub(self.total_shrink[start_item])
            .ok_or(FlowError::ArithmeticOverflow)?;
        let char_count = self.total_chars[end_idx]
            .checked_sub(self.total_chars[start_item])
            .ok_or(FlowError::ArithmeticOverflow)?;
        Ok(RawLineMeasure {
            natural_width: width,
            box_width,
            stretch,
            shrink,
            char_count,
        })
    }
}

/// Raw line dimensions prior to glue/Hz stretching or shrinking.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RawLineMeasure {
    /// Total natural width of boxes, glue, and breakpoint width.
    pub natural_width: Sp,
    /// Total width of boxes and breakpoint width (eligible for bounded Hz scaling).
    pub box_width: Sp,
    /// Available elastic glue stretch.
    pub stretch: Sp,
    /// Available elastic glue shrink.
    pub shrink: Sp,
    /// Number of characters on the line.
    pub char_count: u64,
}

/// Exact integer fit evaluation for one candidate line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LineFitMetrics {
    /// Natural width before stretch/shrink.
    pub natural_width: Sp,
    /// Target measure for this line.
    pub target_width: Sp,
    /// Exact integer adjustment ratio in thousandths (`1_000 == 1.0`, `RATIO_INFEASIBLE` if impossible).
    pub adjustment_ratio_milli: i64,
    /// TeX cubic badness in `0..=10_000`.
    pub badness: u64,
    /// TeX fitness class (`0` tight, `1` normal, `2` loose, `3` very loose).
    pub fitness_class: u8,
    /// Whether the line overflows even at maximum shrink + Hz shrink.
    pub is_overfull: bool,
    /// Whether this candidate line is feasible under the given tolerance.
    pub is_feasible: bool,
}

/// Evaluates exact integer fit metrics for a candidate line, incorporating bounded `Hz`
/// horizontal glyph scaling when permitted by `micro_bounds`.
pub fn evaluate_line_fit(
    raw: RawLineMeasure,
    target_width: Sp,
    micro_bounds: ExactMicroTypographyBounds,
    tolerance_badness: u64,
) -> Result<LineFitMetrics, FlowError> {
    if target_width.0 <= 0 {
        return Err(FlowError::InvalidInput(
            "target line width must be positive".to_string(),
        ));
    }
    if !micro_bounds.is_valid() {
        return Err(FlowError::InvalidInput(
            "micro_bounds outside RFC 13 micro-typography limits".to_string(),
        ));
    }
    let base_hz_bps = if micro_bounds.hz_scale_min_bps > 10_000 {
        micro_bounds.hz_scale_min_bps
    } else if micro_bounds.hz_scale_max_bps < 10_000 {
        micro_bounds.hz_scale_max_bps
    } else {
        10_000
    };
    let min_box = raw
        .box_width
        .scale_bps(i64::from(micro_bounds.hz_scale_min_bps))
        .ok_or(FlowError::ArithmeticOverflow)?;
    let base_box = raw
        .box_width
        .scale_bps(i64::from(base_hz_bps))
        .ok_or(FlowError::ArithmeticOverflow)?;
    let max_box = raw
        .box_width
        .scale_bps(i64::from(micro_bounds.hz_scale_max_bps))
        .ok_or(FlowError::ArithmeticOverflow)?;
    let effective_natural = raw
        .natural_width
        .checked_sub(raw.box_width)
        .and_then(|g| g.checked_add(base_box))
        .ok_or(FlowError::ArithmeticOverflow)?;
    let hz_stretch = max_box
        .checked_sub(base_box)
        .ok_or(FlowError::ArithmeticOverflow)?;
    let hz_shrink = base_box
        .checked_sub(min_box)
        .ok_or(FlowError::ArithmeticOverflow)?;

    let total_stretch = raw
        .stretch
        .checked_add(hz_stretch)
        .ok_or(FlowError::ArithmeticOverflow)?;
    let total_shrink = raw
        .shrink
        .checked_add(hz_shrink)
        .ok_or(FlowError::ArithmeticOverflow)?;

    let diff = target_width
        .checked_sub(effective_natural)
        .ok_or(FlowError::ArithmeticOverflow)?;

    let (ratio_milli, is_overfull) = if diff.0 == 0 {
        (0_i64, false)
    } else if diff.0 > 0 {
        if total_stretch.0 <= 0 {
            (RATIO_INFEASIBLE, false)
        } else {
            let num = (diff.0 as i128) * (RATIO_UNIT as i128);
            let r = (num + (total_stretch.0 as i128) / 2) / (total_stretch.0 as i128);
            let clamped = r.min(i64::MAX as i128) as i64;
            (clamped, false)
        }
    } else {
        let need_shrink = diff.0.checked_neg().ok_or(FlowError::ArithmeticOverflow)?;
        if total_shrink.0 <= 0 || need_shrink > total_shrink.0 {
            (RATIO_INFEASIBLE, true)
        } else {
            let num = (diff.0 as i128) * (RATIO_UNIT as i128);
            let r = (num - (total_shrink.0 as i128) / 2) / (total_shrink.0 as i128);
            (r as i64, false)
        }
    };

    let badness = if ratio_milli == RATIO_INFEASIBLE {
        10_000_u64
    } else {
        let abs_r = (ratio_milli as i128).unsigned_abs();
        if abs_r >= 5_000 {
            10_000_u64
        } else {
            let cube = abs_r * abs_r * abs_r;
            let b = (100_u128 * cube + 500_000_000_u128) / 1_000_000_000_u128;
            b.min(10_000) as u64
        }
    };

    let fitness_class = if ratio_milli == RATIO_INFEASIBLE {
        if is_overfull { 0 } else { 3 }
    } else if ratio_milli < -500 {
        0
    } else if ratio_milli <= 500 {
        1
    } else if ratio_milli <= 1_000 {
        2
    } else {
        3
    };

    let is_feasible =
        !is_overfull && ratio_milli != RATIO_INFEASIBLE && badness <= tolerance_badness;

    Ok(LineFitMetrics {
        natural_width: effective_natural,
        target_width,
        adjustment_ratio_milli: ratio_milli,
        badness,
        fitness_class,
        is_overfull,
        is_feasible,
    })
}

/// Enumerates all legal line-break candidates in `items` according to shared Knuth-Plass
/// and CJK `kinsoku` legality rules.
pub fn enumerate_legal_line_breaks(
    items: &[StreamItem],
    fuel: &mut Fuel,
) -> Result<Vec<LegalLineBreak>, FlowError> {
    fuel.step(items.len().max(1))?;
    let mut breaks = BoundedVec::new();
    let mut last_box_idx: Option<usize> = None;
    for (idx, item) in items.iter().enumerate() {
        match *item {
            StreamItem::Glue(_) => {
                if idx > 0
                    && let StreamItem::Box(prev_box) = items[idx - 1]
                {
                    let next_box_start = items[idx + 1..].iter().find_map(|it| match *it {
                        StreamItem::Box(b) => Some(b.kinsoku_start),
                        StreamItem::Glue(_) | StreamItem::Penalty(_) => None,
                    });
                    let kinsoku_blocked =
                        matches!(prev_box.kinsoku_end, KinsokuClass::LineEndForbidden)
                            || matches!(next_box_start, Some(KinsokuClass::LineStartForbidden));
                    if !kinsoku_blocked {
                        breaks.push(
                            LegalLineBreak {
                                item_index: idx,
                                break_width: Sp::ZERO,
                                penalty: 0,
                                flagged: false,
                                is_forced: false,
                            },
                            fuel,
                        )?;
                    }
                }
            }
            StreamItem::Penalty(p) => {
                if p.penalty < PENALTY_INF {
                    breaks.push(
                        LegalLineBreak {
                            item_index: idx,
                            break_width: p.width,
                            penalty: p.penalty,
                            flagged: p.flagged,
                            is_forced: p.penalty <= PENALTY_NEG_INF,
                        },
                        fuel,
                    )?;
                }
            }
            StreamItem::Box(_) => {
                last_box_idx = Some(idx);
            }
        }
    }
    if let Some(box_idx) = last_box_idx {
        let covered = breaks.last().is_some_and(|b| b.item_index > box_idx);
        if !covered {
            breaks.push(
                LegalLineBreak {
                    item_index: items.len(),
                    break_width: Sp::ZERO,
                    penalty: PENALTY_NEG_INF,
                    flagged: false,
                    is_forced: true,
                },
                fuel,
            )?;
        }
    }
    Ok(breaks.into_vec())
}

/// Page side in a recto/verso spread.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PageSide {
    /// Odd-numbered right-hand page.
    Recto,
    /// Even-numbered left-hand page.
    Verso,
}

impl PageSide {
    /// Determines page side from a 1-based page number (`odd => Recto`, `even => Verso`).
    pub const fn from_page(page: u64) -> Self {
        if page % 2 == 1 {
            Self::Recto
        } else {
            Self::Verso
        }
    }
}

/// Continuation status of a footnote stream crossing a page boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum NoteTailState {
    /// No note lines waiting (`waiting_note_lines == 0`).
    #[default]
    None,
    /// An in-progress split footnote continues onto the next page (`waiting_note_lines > 0`).
    SplitContinued,
    /// A footnote was deferred past the current page (`waiting_note_lines > 0`).
    DeferredOverflow,
}

/// Pending float counts across the four canonical float queues.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct FloatQueueCounts {
    /// Top-of-page float queue length.
    pub top: u64,
    /// Bottom-of-page float queue length.
    pub bottom: u64,
    /// Float-only page queue length.
    pub page: u64,
    /// Margin float queue length.
    pub margin: u64,
}

impl FloatQueueCounts {
    /// Zero waiting floats across all four queues.
    pub const ZERO: Self = Self {
        top: 0,
        bottom: 0,
        page: 0,
        margin: 0,
    };

    /// Returns true iff all four float queues are empty.
    pub const fn is_empty(self) -> bool {
        self.top == 0 && self.bottom == 0 && self.page == 0 && self.margin == 0
    }

    /// Total number of waiting floats across all queues.
    pub const fn total(self) -> Option<u64> {
        let Some(a) = self.top.checked_add(self.bottom) else {
            return None;
        };
        let Some(b) = a.checked_add(self.page) else {
            return None;
        };
        b.checked_add(self.margin)
    }
}

/// Complete observable state at a page boundary (RFC 13 & GC11 locked contract).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BoundaryState {
    /// 1-based page number starting at this boundary (`>= 1`).
    pub page: u64,
    /// Remaining split-footnote lines waiting to be placed (counted from the end of the note stream).
    pub waiting_note_lines: u64,
    /// Tail state of the waiting footnote stream (`None` iff `waiting_note_lines == 0`).
    pub note_tail_state: NoteTailState,
    /// Waiting floats across top, bottom, page, and margin queues.
    pub waiting_floats: FloatQueueCounts,
    /// Optional verso spread-balancing slack carried from the verso page to the facing recto page.
    pub verso_slack_sp: Option<i64>,
}

impl BoundaryState {
    /// Creates a flushed page boundary with zero waiting notes and floats.
    pub const fn flushed(page: u64) -> Self {
        Self {
            page,
            waiting_note_lines: 0,
            note_tail_state: NoteTailState::None,
            waiting_floats: FloatQueueCounts::ZERO,
            verso_slack_sp: None,
        }
    }

    /// Returns true iff this boundary has zero waiting note lines, `NoteTailState::None`,
    /// and zero waiting floats.
    pub const fn is_flushed(&self) -> bool {
        self.waiting_note_lines == 0
            && matches!(self.note_tail_state, NoteTailState::None)
            && self.waiting_floats.is_empty()
    }

    /// Validates the RFC 13 internal invariants on this boundary state.
    pub const fn is_valid(&self) -> bool {
        if self.page == 0 {
            return false;
        }
        match self.note_tail_state {
            NoteTailState::None => self.waiting_note_lines == 0,
            NoteTailState::SplitContinued | NoteTailState::DeferredOverflow => {
                self.waiting_note_lines > 0
            }
        }
    }

    /// Page side derived from `page`.
    pub const fn side(&self) -> PageSide {
        PageSide::from_page(self.page)
    }
}

/// A single legal page-break transition enumerated from a block index and boundary state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LegalPageTransition {
    /// Exclusive end block index placed on this page (`end_block >= start_block`).
    pub end_block: usize,
    /// Number of footnote lines placed on this page.
    pub placed_note_lines: u64,
    /// Number of floats placed on this page.
    pub placed_floats: FloatQueueCounts,
    /// Unused vertical slack remaining on this page in scaled points.
    pub slack_sp: Sp,
    /// Resulting boundary state entering `page + 1`.
    pub next_boundary: BoundaryState,
}
