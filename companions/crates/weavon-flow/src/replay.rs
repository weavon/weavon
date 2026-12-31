//! Strictly separated deterministic single-pass Word replay chooser (`ChooserKind::Replay`).
//!
//! Shares ONLY measurements (`measure.rs`) and legal move enumeration (`moves.rs`) with
//! `OptimizeChooser`, never running global backtracking or iterative optical fixed-point loops
//! over anchored drawings (`E18`, `N4a`).

use alloc::string::String;
use alloc::string::ToString;
use alloc::vec::Vec;
use weavon_base::fuel::{BoundedVec, Fuel};
use weavon_base::hash::Digest32;

use crate::error::FlowError;
use crate::measure::{
    BboxSp, ExactMicroTypographyBounds, SP_PER_PT, Sp, StreamItem, available_wrap_intervals,
};
use crate::moves::{
    BoundaryState, StreamPrefixSums, enumerate_legal_line_breaks, evaluate_line_fit,
};

/// Supported Microsoft Word compatibility modes (matching RFC 13 `WordReplayConfig`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WordCompatVersion {
    /// Word 2007 layout compatibility mode.
    Word2007,
    /// Word 2010 layout compatibility mode.
    Word2010,
    /// Word 2013 layout compatibility mode.
    Word2013,
    /// Word 2016 layout compatibility mode.
    Word2016,
    /// Microsoft 365 / Word 365 layout compatibility mode.
    Word365,
}

impl WordCompatVersion {
    /// Canonical RFC 13 wire string.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Word2007 => "word_2007",
            Self::Word2010 => "word_2010",
            Self::Word2013 => "word_2013",
            Self::Word2016 => "word_2016",
            Self::Word365 => "word_365",
        }
    }
}

/// Configuration for deterministic single-pass Word compatibility replay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplayPolicy {
    /// Word compatibility version.
    pub compat_version: WordCompatVersion,
    /// Explicit Word compatibility flags (`RuleId` format when serialized to RFC 13).
    pub compat_flags: Vec<String>,
    /// SHA-256 digest of the active font-metrics snapshot.
    pub font_metrics_digest_sha256: Digest32,
}

impl Default for ReplayPolicy {
    fn default() -> Self {
        Self {
            compat_version: WordCompatVersion::Word365,
            compat_flags: Vec::new(),
            font_metrics_digest_sha256: Digest32::from_bytes([0_u8; 32]),
        }
    }
}

/// Text wrapping policy for an anchored Word drawing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AnchorWrapMode {
    /// Text wraps tightly around the square bounding box on left and/or right.
    Square,
    /// Text clears the full horizontal band above and below the drawing.
    TopAndBottom,
    /// Drawing sits behind or in front of text without displacing lines.
    None,
}

/// An anchored drawing positioned relative to a paragraph block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AnchoredDrawing {
    /// Stable drawing identifier.
    pub id: u64,
    /// 0-based index of the paragraph block anchoring this drawing.
    pub anchor_block: usize,
    /// Signed vertical offset relative to the anchor paragraph's top `y` in scaled points.
    pub relative_y_offset_sp: Sp,
    /// Horizontal left position in scaled points.
    pub x_left_sp: Sp,
    /// Drawing width in scaled points (`> 0`).
    pub width_sp: Sp,
    /// Drawing height in scaled points (`> 0`).
    pub height_sp: Sp,
    /// Text wrapping mode around this drawing.
    pub wrap_mode: AnchorWrapMode,
    /// Whether this drawing may overlap previously committed drawings on the same page.
    pub allow_overlap: bool,
}

/// Single paragraph input to `word_single_pass_replay`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplayParagraph {
    /// Stable paragraph identifier.
    pub id: u64,
    /// Shared Knuth-Plass stream items (boxes, glue, penalties).
    pub items: Vec<StreamItem>,
    /// Fixed line advance height in scaled points (`> 0`).
    pub line_height_sp: Sp,
    /// Space after paragraph in scaled points (`>= 0`).
    pub space_after_sp: Sp,
}

/// Placed position of a single greedy line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PlacedReplayLine {
    /// 1-based page number.
    pub page: u64,
    /// Paragraph index.
    pub block_index: usize,
    /// Top coordinate on page.
    pub y_top_sp: Sp,
    /// Left horizontal coordinate of the chosen wrap interval.
    pub x_left_sp: Sp,
    /// Width of the chosen wrap interval.
    pub measure_sp: Sp,
    /// Exclusive ending breakpoint item index in the paragraph stream.
    pub end_item_index: usize,
    /// True if this line overflowed its available measure.
    pub is_overfull: bool,
}

/// Final committed placement of an anchored drawing after single-pass replay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PlacedAnchor {
    /// Drawing identifier.
    pub id: u64,
    /// 1-based page number where the drawing was committed.
    pub page: u64,
    /// Final committed bounding box on that page.
    pub bbox: BboxSp,
}

/// Per-page summary emitted by `word_single_pass_replay`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ReplayPageSummary {
    /// 1-based page number.
    pub page: u64,
    /// Page width in scaled points.
    pub width_sp: Sp,
    /// Page height in scaled points.
    pub height_sp: Sp,
    /// Total placed lines on this page.
    pub line_count: u64,
    /// Total overflowing lines on this page.
    pub overflow_boxes: u64,
    /// Entry boundary state.
    pub boundary_in: BoundaryState,
    /// Exit boundary state.
    pub boundary_out: BoundaryState,
}

/// Complete output of `ReplayChooser::word_single_pass_replay`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WordReplayOutput {
    /// Placed lines across all pages.
    pub lines: Vec<PlacedReplayLine>,
    /// Committed anchored drawing placements.
    pub anchors: Vec<PlacedAnchor>,
    /// Per-page summaries.
    pub pages: Vec<ReplayPageSummary>,
    /// Total single-pass placement steps executed (bounded strictly linearly).
    pub steps_executed: usize,
}

/// Strictly separated deterministic Word replay chooser (`ChooserKind::Replay`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ReplayChooser {
    /// Active Word compatibility policy.
    pub policy: ReplayPolicy,
}

impl ReplayChooser {
    /// Creates a `ReplayChooser` with an explicit Word compatibility policy.
    pub const fn new(policy: ReplayPolicy) -> Self {
        Self { policy }
    }

    /// Greedy single-pass line breaking using the shared `moves.rs` legal breakpoint stream.
    pub fn break_paragraph_greedy(
        &self,
        items: &[StreamItem],
        line_widths: &[Sp],
        fuel: &mut Fuel,
    ) -> Result<(Vec<usize>, u64), FlowError> {
        if line_widths.is_empty() || line_widths.iter().any(|w| w.0 <= 0) {
            return Err(FlowError::InvalidInput(
                "line_widths must be non-empty with positive widths".to_string(),
            ));
        }
        let breaks = enumerate_legal_line_breaks(items, fuel)?;
        if breaks.is_empty() {
            return Err(FlowError::InvalidInput(
                "stream must contain at least one legal breakpoint".to_string(),
            ));
        }
        let sums = StreamPrefixSums::build(items, fuel)?;
        let no_hz = ExactMicroTypographyBounds::default();

        let mut chosen = BoundedVec::new();
        let mut overflow_boxes: u64 = 0;
        let mut pos = 0_usize;
        let mut line_idx = 0_usize;

        while pos < breaks.len() {
            fuel.step(1)?;
            let prev_break = if pos == 0 {
                None
            } else {
                Some(breaks[pos - 1].item_index)
            };
            let line_start = sums.line_start_index(prev_break);
            let target_w = line_widths
                .get(line_idx)
                .copied()
                .unwrap_or(line_widths[line_widths.len() - 1]);

            let mut best_fit_idx: Option<usize> = None;
            let mut forced_idx: Option<usize> = None;

            for (cand_idx, &cand) in breaks.iter().enumerate().skip(pos) {
                fuel.step(1)?;
                if cand.item_index < line_start {
                    continue;
                }
                let raw = sums.measure_line(line_start, cand)?;
                let fit = evaluate_line_fit(raw, target_w, no_hz, 10_000)?;
                if !fit.is_overfull {
                    best_fit_idx = Some(cand_idx);
                    if cand.is_forced {
                        forced_idx = Some(cand_idx);
                        break;
                    }
                } else if cand.is_forced
                    || sums.later_candidates_guaranteed_overfull(
                        line_start,
                        cand.item_index,
                        target_w,
                        no_hz,
                    )?
                {
                    break;
                }
            }

            let pick = if let Some(fi) = forced_idx {
                fi
            } else if let Some(bi) = best_fit_idx {
                bi
            } else {
                overflow_boxes += 1;
                pos
            };

            chosen.push(breaks[pick].item_index, fuel)?;
            pos = pick + 1;
            line_idx += 1;
        }

        Ok((chosen.into_vec(), overflow_boxes))
    }

    /// Deterministic single-pass Microsoft Word anchored-drawing wrap replay.
    ///
    /// Commits each paragraph and its anchored drawings monotonically in document order
    /// without ever rewinding prior blocks, guaranteeing deterministic finite termination
    /// even on oscillating no-fixed-point wrap configurations (`E18`, `N4a`).
    pub fn word_single_pass_replay(
        &self,
        paragraphs: &[ReplayParagraph],
        anchors: &[AnchoredDrawing],
        page_width_sp: Sp,
        page_height_sp: Sp,
        fuel: &mut Fuel,
    ) -> Result<WordReplayOutput, FlowError> {
        if page_width_sp.0 <= 0 || page_height_sp.0 <= 0 {
            return Err(FlowError::InvalidInput(
                "page dimensions must be positive".to_string(),
            ));
        }

        let mut anchors_by_block: BoundedVec<BoundedVec<AnchoredDrawing>> = BoundedVec::new();
        anchors_by_block.try_reserve_exact(paragraphs.len(), fuel)?;
        for _ in 0..paragraphs.len() {
            fuel.step(1)?;
            anchors_by_block.push(BoundedVec::new(), fuel)?;
        }
        for &anc in anchors {
            fuel.step(1)?;
            if anc.width_sp.0 <= 0 || anc.height_sp.0 <= 0 {
                return Err(FlowError::InvalidInput(
                    "anchored drawing dimensions must be positive".to_string(),
                ));
            }
            if anc.anchor_block >= paragraphs.len() {
                return Err(FlowError::InvalidInput(
                    "anchored drawing references out-of-range block".to_string(),
                ));
            }
            anchors_by_block[anc.anchor_block].push(anc, fuel)?;
        }
        for list in anchors_by_block.iter_mut() {
            if list.len() > 1 {
                let rounds = (list.len().ilog2() as usize) + 1;
                fuel.step(list.len().saturating_mul(rounds))?;
                list.sort_by_key(|a| a.id);
            }
        }

        let no_hz = ExactMicroTypographyBounds::default();
        let min_usable_interval = Sp(12 * SP_PER_PT).min(page_width_sp);

        let mut placed_lines = BoundedVec::new();
        let mut placed_anchors = BoundedVec::new();
        let mut page_stats: BoundedVec<(u64, u64)> = BoundedVec::new();
        page_stats.push((0, 0), fuel)?;
        let mut page_occupied: BoundedVec<BboxSp> = BoundedVec::new();
        let mut page_text_exclusions: BoundedVec<BboxSp> = BoundedVec::new();

        let mut current_page: u64 = 1;
        let mut cursor_y = Sp::ZERO;
        let mut steps_executed: usize = 0;

        for (block_idx, para) in paragraphs.iter().enumerate() {
            if para.line_height_sp.0 <= 0 || para.space_after_sp.0 < 0 {
                return Err(FlowError::InvalidInput(
                    "paragraph line height must be positive and space_after non-negative"
                        .to_string(),
                ));
            }
            fuel.step(1)?;
            steps_executed += 1;

            for anc in anchors_by_block[block_idx].iter() {
                steps_executed += 1;
                fuel.step(1)?;
                let raw_y = cursor_y
                    .checked_add(anc.relative_y_offset_sp)
                    .ok_or(FlowError::ArithmeticOverflow)?;
                let mut placed_y = Sp(raw_y.0.max(0));
                let mut target_page = current_page;

                let clamped_x = Sp(anc.x_left_sp.0.clamp(0, page_width_sp.0.saturating_sub(1)));
                let clamped_w = Sp(anc.width_sp.0.min(page_width_sp.0 - clamped_x.0).max(1));
                let clamped_h = Sp(anc.height_sp.0.min(page_height_sp.0).max(1));
                let clamped_r = clamped_x
                    .checked_add(clamped_w)
                    .ok_or(FlowError::ArithmeticOverflow)?;

                if !anc.allow_overlap && !page_occupied.is_empty() {
                    let mut conflicting: BoundedVec<(Sp, Sp)> = BoundedVec::new();
                    for obs in page_occupied.iter() {
                        fuel.step(1)?;
                        let obs_r = obs.right().ok_or(FlowError::ArithmeticOverflow)?;
                        let obs_b = obs.bottom().ok_or(FlowError::ArithmeticOverflow)?;
                        if clamped_x < obs_r && clamped_r > obs.x {
                            conflicting.push((obs.y, obs_b), fuel)?;
                        }
                    }
                    if conflicting.len() > 1 {
                        let rounds = (conflicting.len().ilog2() as usize) + 1;
                        fuel.step(conflicting.len().saturating_mul(rounds))?;
                        conflicting.sort_unstable_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
                    }
                    for &(obs_y, obs_b) in conflicting.iter() {
                        fuel.step(1)?;
                        let placed_b = placed_y
                            .checked_add(clamped_h)
                            .ok_or(FlowError::ArithmeticOverflow)?;
                        if placed_b <= obs_y {
                            break;
                        }
                        if placed_y < obs_b {
                            placed_y = obs_b;
                        }
                    }
                }

                if placed_y
                    .checked_add(clamped_h)
                    .ok_or(FlowError::ArithmeticOverflow)?
                    > page_height_sp
                    && placed_y.0 > 0
                {
                    if current_page >= u64::MAX - 1 {
                        return Err(FlowError::ArithmeticOverflow);
                    }
                    current_page += 1;
                    cursor_y = Sp::ZERO;
                    while page_occupied.pop().is_some() {}
                    while page_text_exclusions.pop().is_some() {}
                    page_stats.push((0, 0), fuel)?;
                    target_page = current_page;
                    placed_y = Sp::ZERO;
                }

                let bbox = BboxSp::new(clamped_x, placed_y, clamped_w, clamped_h)?;
                placed_anchors.push(
                    PlacedAnchor {
                        id: anc.id,
                        page: target_page,
                        bbox,
                    },
                    fuel,
                )?;
                page_occupied.push(bbox, fuel)?;

                match anc.wrap_mode {
                    AnchorWrapMode::None => {}
                    AnchorWrapMode::Square => {
                        page_text_exclusions.push(bbox, fuel)?;
                    }
                    AnchorWrapMode::TopAndBottom => {
                        let full_band = BboxSp::new(Sp::ZERO, placed_y, page_width_sp, clamped_h)?;
                        page_text_exclusions.push(full_band, fuel)?;
                    }
                }
            }

            let breaks = enumerate_legal_line_breaks(&para.items, fuel)?;
            if breaks.is_empty() {
                continue;
            }
            let sums = StreamPrefixSums::build(&para.items, fuel)?;
            let mut pos = 0_usize;

            while pos < breaks.len() {
                steps_executed += 1;
                fuel.step(1)?;

                let (chosen_interval, vertical_overflow) = loop {
                    fuel.step(1)?;
                    let line_bottom_opt = cursor_y.checked_add(para.line_height_sp);
                    if line_bottom_opt.is_none_or(|b| b > page_height_sp) {
                        if cursor_y.0 > 0 {
                            if current_page >= u64::MAX - 1 {
                                return Err(FlowError::ArithmeticOverflow);
                            }
                            current_page += 1;
                            cursor_y = Sp::ZERO;
                            while page_occupied.pop().is_some() {}
                            while page_text_exclusions.pop().is_some() {}
                            page_stats.push((0, 0), fuel)?;
                            continue;
                        }
                        let intervals = available_wrap_intervals(
                            Sp::ZERO,
                            page_height_sp,
                            Sp::ZERO,
                            page_width_sp,
                            &page_text_exclusions,
                            fuel,
                        )?;
                        let iv = intervals
                            .iter()
                            .copied()
                            .filter(|iv| iv.width().is_some_and(|w| w >= min_usable_interval))
                            .max_by_key(|iv| iv.width().unwrap_or(Sp::ZERO))
                            .unwrap_or(crate::measure::WrapInterval {
                                start_x: Sp::ZERO,
                                end_x: page_width_sp,
                            });
                        break (iv, true);
                    }
                    let line_bottom = line_bottom_opt.ok_or(FlowError::ArithmeticOverflow)?;
                    let intervals = available_wrap_intervals(
                        cursor_y,
                        line_bottom,
                        Sp::ZERO,
                        page_width_sp,
                        &page_text_exclusions,
                        fuel,
                    )?;
                    if let Some(best_iv) = intervals
                        .iter()
                        .copied()
                        .filter(|iv| iv.width().is_some_and(|w| w >= min_usable_interval))
                        .max_by_key(|iv| iv.width().unwrap_or(Sp::ZERO))
                    {
                        break (best_iv, false);
                    }
                    let next_y = page_text_exclusions
                        .iter()
                        .filter_map(|obs| {
                            let ob = obs.bottom()?;
                            if ob > cursor_y && obs.y < line_bottom {
                                Some(ob)
                            } else {
                                None
                            }
                        })
                        .min()
                        .unwrap_or(line_bottom);
                    cursor_y = if next_y > cursor_y {
                        next_y
                    } else {
                        line_bottom
                    };
                };

                let measure = chosen_interval
                    .width()
                    .ok_or(FlowError::ArithmeticOverflow)?;
                let prev_break = if pos == 0 {
                    None
                } else {
                    Some(breaks[pos - 1].item_index)
                };
                let line_start = sums.line_start_index(prev_break);

                let mut best_fit_idx: Option<usize> = None;
                let mut forced_idx: Option<usize> = None;
                for (cand_idx, &cand) in breaks.iter().enumerate().skip(pos) {
                    fuel.step(1)?;
                    if cand.item_index < line_start {
                        continue;
                    }
                    let raw = sums.measure_line(line_start, cand)?;
                    let fit = evaluate_line_fit(raw, measure, no_hz, 10_000)?;
                    if !fit.is_overfull {
                        best_fit_idx = Some(cand_idx);
                        if cand.is_forced {
                            forced_idx = Some(cand_idx);
                            break;
                        }
                    } else if cand.is_forced
                        || sums.later_candidates_guaranteed_overfull(
                            line_start,
                            cand.item_index,
                            measure,
                            no_hz,
                        )?
                    {
                        break;
                    }
                }

                let (pick, horiz_overfull) = if let Some(fi) = forced_idx {
                    (fi, false)
                } else if let Some(bi) = best_fit_idx {
                    (bi, false)
                } else {
                    (pos, true)
                };
                let is_overfull = vertical_overflow || horiz_overfull;

                placed_lines.push(
                    PlacedReplayLine {
                        page: current_page,
                        block_index: block_idx,
                        y_top_sp: cursor_y,
                        x_left_sp: chosen_interval.start_x,
                        measure_sp: measure,
                        end_item_index: breaks[pick].item_index,
                        is_overfull,
                    },
                    fuel,
                )?;

                let stats = &mut page_stats[(current_page - 1) as usize];
                stats.0 += 1;
                if is_overfull {
                    stats.1 += 1;
                }

                cursor_y = cursor_y
                    .checked_add(para.line_height_sp)
                    .ok_or(FlowError::ArithmeticOverflow)?;
                pos = pick + 1;
            }

            cursor_y = cursor_y
                .checked_add(para.space_after_sp)
                .ok_or(FlowError::ArithmeticOverflow)?;
        }

        let mut pages = BoundedVec::new();
        pages.try_reserve_exact(page_stats.len(), fuel)?;
        for (idx, &(line_count, overflow_boxes)) in page_stats.iter().enumerate() {
            let p = (idx as u64) + 1;
            pages.push(
                ReplayPageSummary {
                    page: p,
                    width_sp: page_width_sp,
                    height_sp: page_height_sp,
                    line_count,
                    overflow_boxes,
                    boundary_in: BoundaryState::flushed(p),
                    boundary_out: BoundaryState::flushed(p + 1),
                },
                fuel,
            )?;
        }

        Ok(WordReplayOutput {
            lines: placed_lines.into_vec(),
            anchors: placed_anchors.into_vec(),
            pages: pages.into_vec(),
            steps_executed,
        })
    }
}

/// Compile-time profile lock for `word_replay` (`GC02`).
///
/// Accepts ONLY `ReplayChooser`; passing `OptimizeChooser` fails to compile.
///
/// ```compile_fail
/// use weavon_flow::optimize::OptimizeChooser;
/// use weavon_flow::replay::WordReplayProfile;
/// let _bad = WordReplayProfile::new(OptimizeChooser::default());
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WordReplayProfile {
    chooser: ReplayChooser,
}

impl WordReplayProfile {
    /// Creates a `word_replay` profile bound statically to `ReplayChooser`.
    pub const fn new(chooser: ReplayChooser) -> Self {
        Self { chooser }
    }

    /// Returns the bound `ReplayChooser`.
    pub const fn chooser(&self) -> &ReplayChooser {
        &self.chooser
    }
}
