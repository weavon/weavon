//! Knuth–Plass paragraph-wide optimal line breaking and microtypography.
//!
//! Implements the box/glue/penalty dynamic-programming algorithm of Knuth and
//! Plass (*Breaking Paragraphs into Lines*, 1981) integrated with:
//! - Language-aware Liang/Knuth hyphenation ([`super::hyphen`]) as flagged
//!   discretionary penalties (`penalty = 50`).
//! - Multi-pass tolerance & emergency stretch (tight pass without automatic
//!   hyphenation, hyphenated passes, emergency stretch pass, and clean
//!   fallback to greedy UAX #14 wrapping when no feasible break sequence exists).
//! - Optical margin alignment (character protrusion / hanging punctuation).
//! - Full justification with bounded subtle horizontal glyph expansion
//!   (`Tz` strictly clamped to `98.0..=102.0`, ±2% max).

use weavon_font::{LineBreakStrictness, WordBreak};

use super::cjk::{
    self, BoundarySide, CjkClass, CjkGlueKind, PunctMetrics, TextAutospace, TextSpacingTrim,
};
use super::graphics::{ImageView, fit};
use super::hyphen::{self, HyphenLang, Hyphens};
use super::layout::{
    Align, Checkbox, Line, Piece, RubyPiece, Seg, SegBox, SegImage, StyleId, Typeset,
    grapheme_clusters, is_rtl, wrap_with_soft_hyphens,
};

mod cjk_items;
mod cjk_lines;
mod cjk_runs;
mod items;
mod lines;
mod solve;

use cjk_items::build_items_cjk;
use cjk_lines::build_lines_cjk;
use cjk_runs::{CjkRunBreak, cjk_latin_run_breaks, emit_cjk_transition, mono_edge_class};
use items::{BuiltItems, build_items, peek_next_piece_char, push_space_glue, push_text_box};
use lines::{build_lines, payload_to_seg_take};
use solve::{line_left_protrusion, line_right_protrusion, solve_dp};

/// Penalty representing an impossible break (`+infinity`).
const INF_PENALTY: i32 = 10_000;
/// Penalty representing a forced break (`-infinity`).
const NEG_INF_PENALTY: i32 = -10_000;
/// Penalty for breaking at an automatic or soft hyphen.
const HYPHEN_PENALTY: i32 = 50;
/// Penalty for breaking after an explicit hyphen (`well-known`).
const EXPLICIT_HYPHEN_PENALTY: i32 = 50;
/// Penalty for breaking at a non-hyphen UAX #14 opportunity (e.g. `/` or CJK).
const SOFT_PENALTY: i32 = 10;
/// Infinite finishing stretchability for the last line of a paragraph.
const INF_STRETCH: f64 = 1.0e7;
/// Sentinel ratio when a line is infeasible.
const INF_RATIO: f64 = 1.0e6;
/// Base line penalty `l` in Knuth–Plass demerits `(l + b)^2`.
const LINE_PENALTY: f64 = 10.0;
/// Extra demerits for two consecutive flagged (hyphenated) lines.
const FLAGGED_DEMERITS: f64 = 3_000.0;
/// Extra demerits for adjacent lines whose fitness classes differ by > 1.
const FITNESS_DEMERITS: f64 = 3_000.0;
/// Maximum horizontal glyph expansion/compression ratio (±2%, i.e. `Tz` in 98..=102).
const MAX_EXPANSION: f64 = 0.02;
/// Minimum `Tz` percentage allowed by microtypography.
pub(crate) const MIN_TZ: f64 = 98.0;
/// Maximum `Tz` percentage allowed by microtypography.
pub(crate) const MAX_TZ: f64 = 102.0;
/// Hard cap on item stream length for Knuth–Plass before falling back to greedy
/// wrapping, ensuring adversarial paragraphs stay strictly linear.
const MAX_KP_ITEMS: usize = 16_384;
/// Hard cap on active-node inner-loop evaluations across all passes of one
/// paragraph before aborting and falling back to greedy wrapping.
const MAX_KP_WORK_BUDGET: usize = 250_000;

/// Configuration for breaking a prose paragraph into lines.
#[derive(Clone, Copy, Debug)]
pub(crate) struct BreakConfig {
    /// Available line width in points.
    pub(crate) width: f64,
    /// Paragraph base font size in points.
    pub(crate) base_size: f64,
    /// Target horizontal alignment.
    pub(crate) align: Align,
    /// Hyphenation mode (`None`, `Manual`, `Auto`).
    pub(crate) hyphens: Hyphens,
    /// Document hyphenation language (from BCP-47 `lang`).
    pub(crate) lang: Option<HyphenLang>,
    /// Enable optical margin alignment (hanging punctuation).
    pub(crate) protrusion: bool,
    /// Enable bounded horizontal glyph expansion (`Tz` in `98.0..=102.0`).
    pub(crate) expansion: bool,
    /// Maximum left protrusion permitted by available physical left page margin.
    pub(crate) max_left_protrusion: f64,
    /// Maximum right protrusion permitted by available physical right page margin.
    pub(crate) max_right_protrusion: f64,
    /// Automatic CJK–Latin and CJK–digit spacing policy (`text-autospace`).
    pub(crate) autospace: TextAutospace,
    /// Fullwidth CJK punctuation compression and line-edge trimming (`text-spacing-trim`).
    pub(crate) spacing_trim: TextSpacingTrim,
    /// CJK kinsoku strictness (`line-break`).
    pub(crate) line_break: LineBreakStrictness,
    /// CJK / Hangul word-breaking mode (`word-break`).
    pub(crate) word_break: WordBreak,
    /// First-line paragraph indentation in points (`text-indent`).
    pub(crate) text_indent: f64,
}

/// Returns the right-margin protrusion factor (fraction of the character's
/// advance width that may hang into the right margin).
pub(crate) fn right_protrusion_factor(ch: char) -> f64 {
    match ch {
        '-' | '\u{2010}' | '\u{00AD}' => 0.65,
        '.' | ',' => 0.60,
        '\'' | '\u{2019}' => 0.55,
        '"' | '\u{201D}' | '\u{00BB}' => 0.50,
        ';' | ':' => 0.40,
        ')' | ']' | '\u{2013}' | '\u{2014}' => 0.25,
        '!' | '?' => 0.15,
        _ => 0.0,
    }
}

/// Returns the left-margin protrusion factor (fraction of the character's
/// advance width that may hang into the left margin).
pub(crate) fn left_protrusion_factor(ch: char) -> f64 {
    match ch {
        '\'' | '\u{2018}' => 0.55,
        '"' | '\u{201C}' | '\u{00AB}' => 0.50,
        '(' | '[' => 0.25,
        _ => 0.0,
    }
}

/// One box fragment owned by the Knuth–Plass item stream.
enum BoxPayload {
    Text {
        text: String,
        style: StyleId,
        expandable: bool,
        left_prot: f64,
        right_prot: f64,
        /// Natural font advance width in points (equals box width unless trimmed).
        raw_width: f64,
        /// Visual x-origin offset in points (negative when leading punctuation
        /// side-bearing is trimmed).
        lead_shift: f64,
        /// `true` for CJK atoms so shared marks (`——`, `……`, `“”`, `‘’`, `·`)
        /// resolve from CJK fallback faces ahead of Latin primary faces.
        prefer_cjk_font: bool,
    },
    Image {
        image: ImageView,
        height: f64,
        alt: super::layout::ImageAlt,
        style: StyleId,
        align: Option<super::css::VerticalAlign>,
        /// The baseline that the image states for itself, scaled to `height`.
        baseline: Option<f64>,
    },
    Math(super::layout::MathPiece),
    Checkbox(Checkbox, StyleId),
    Ruby(RubyPiece),
}

/// Classification of one [`KpItem::Glue`] for line construction and
/// priority-tiered CJK justification.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GlueKind {
    /// Normal inter-word space drawing `" "` in `StyleId`.
    WordSpace(StyleId),
    /// Paragraph finishing glue (0 + inf - 0).
    Finishing,
    /// CJK inter-character, autospace, or punctuation spacing glue.
    Cjk(CjkGlueKind),
}

/// One item in the Knuth–Plass box/glue/penalty stream.
enum KpItem {
    Box {
        width: f64,
        expandable_width: f64,
        payload: BoxPayload,
    },
    Glue {
        width: f64,
        stretch: f64,
        shrink: f64,
        kind: GlueKind,
    },
    Penalty {
        width: f64,
        penalty: i32,
        flagged: bool,
        /// When `true`, this penalty came from automatic pattern hyphenation
        /// and is disabled during the tight no-hyphenation Pass 1.
        auto_hyphen: bool,
        /// If taken, append a hyphen in this style at the end of the line.
        insert_hyphen: Option<StyleId>,
        /// Right protrusion of the inserted hyphen (points).
        hyphen_right_prot: f64,
    },
}

/// Prefix sums up to (excluding) each item index, plus O(1) box navigation.
struct Prefix {
    w: Vec<f64>,
    y: Vec<f64>,
    z: Vec<f64>,
    exp: Vec<f64>,
    /// Index of the first `KpItem::Box` at or after index `i` (or `items.len()`).
    next_box: Vec<usize>,
    /// Index of the last `KpItem::Box` strictly before index `i` (or `None`).
    prev_box: Vec<Option<usize>>,
}

impl Prefix {
    fn build(items: &[KpItem]) -> Self {
        let n = items.len();
        let mut w = Vec::with_capacity(n + 1);
        let mut y = Vec::with_capacity(n + 1);
        let mut z = Vec::with_capacity(n + 1);
        let mut exp = Vec::with_capacity(n + 1);
        let mut prev_box = Vec::with_capacity(n + 1);
        let (mut cw, mut cy, mut cz, mut ce) = (0.0, 0.0, 0.0, 0.0);
        let mut last_box: Option<usize> = None;
        w.push(0.0);
        y.push(0.0);
        z.push(0.0);
        exp.push(0.0);
        prev_box.push(None);
        for (idx, item) in items.iter().enumerate() {
            match *item {
                KpItem::Box {
                    width,
                    expandable_width,
                    ..
                } => {
                    cw += width;
                    ce += expandable_width;
                    last_box = Some(idx);
                }
                KpItem::Glue {
                    width,
                    stretch,
                    shrink,
                    ..
                } => {
                    cw += width;
                    cy += stretch;
                    cz += shrink;
                }
                KpItem::Penalty { .. } => {}
            }
            w.push(cw);
            y.push(cy);
            z.push(cz);
            exp.push(ce);
            prev_box.push(last_box);
        }
        let mut next_box = vec![n; n + 1];
        let mut next = n;
        for idx in (0..n).rev() {
            if matches!(items.get(idx), Some(KpItem::Box { .. })) {
                next = idx;
            }
            if let Some(slot) = next_box.get_mut(idx) {
                *slot = next;
            }
        }
        Self {
            w,
            y,
            z,
            exp,
            next_box,
            prev_box,
        }
    }
}

/// A DP node representing an optimal break at `pos`.
#[derive(Clone, Copy)]
struct Node {
    /// Index in `items` where this line ended (`0` for the virtual start node).
    pos: usize,
    /// First non-discardable item index on the next line after `pos`.
    next_start: usize,
    /// Cached prefix sums at `next_start` to keep the DP inner loop hot.
    start_w: f64,
    start_y: f64,
    start_z: f64,
    start_exp: f64,
    /// Left protrusion (in points) of the line starting at `next_start`.
    next_left_prot: f64,
    /// Fitness class (`0..=3`) of the line ending at `pos`.
    fitness: u8,
    /// Whether the break at `pos` was flagged (hyphenated).
    flagged: bool,
    /// Minimum total demerits from paragraph start up to `pos`.
    demerits: f64,
    /// Parent node index in the node pool (`None` for root).
    prev: Option<usize>,
    /// Line index (1-based for real breaks, 0 for root).
    line_no: usize,
}

/// Returns `true` when `pieces` contains any unambiguous CJK character,
/// fullwidth CJK punctuation, or ruby annotation.
pub(crate) fn pieces_have_cjk(pieces: &[Piece]) -> bool {
    pieces.iter().any(|piece| match piece {
        Piece::Text(text, _) | Piece::TocPage(text, _, _) => cjk::has_cjk(text),
        Piece::Ruby(_) => true,
        _ => false,
    })
}

/// Measures the natural (single-line) and minimum (widest indivisible run)
/// widths of a table cell's pieces, applying CJK autospace, punctuation
/// compression, line-edge trimming, and kinsoku boundaries when CJK text is
/// present.
pub(crate) fn measure_cell_bounds(
    pieces: &[Piece],
    config: BreakConfig,
    ts: &mut Typeset,
) -> (f64, f64) {
    if !pieces_have_cjk(pieces) {
        let lines = super::layout::wrap(pieces, f64::INFINITY, ts);
        let natural = lines.iter().map(|line| line.width).fold(0.0, f64::max);
        let minimum = super::layout::widest_word(pieces, ts);
        return (natural, minimum);
    }
    let mut max_natural = 0.0f64;
    let mut max_minimum = 0.0f64;
    let mut start = 0usize;
    for (idx, piece) in pieces.iter().enumerate() {
        if matches!(piece, Piece::Break) {
            let sub = pieces.get(start..idx).unwrap_or_default();
            let (nat, min_w) = measure_cjk_subparagraph_bounds(sub, config, ts);
            max_natural = max_natural.max(nat);
            max_minimum = max_minimum.max(min_w);
            start = idx + 1;
        }
    }
    let tail = pieces.get(start..).unwrap_or_default();
    if !tail.is_empty() {
        let (nat, min_w) = measure_cjk_subparagraph_bounds(tail, config, ts);
        max_natural = max_natural.max(nat);
        max_minimum = max_minimum.max(min_w);
    }
    (max_natural, max_minimum)
}

fn measure_cjk_subparagraph_bounds(
    pieces: &[Piece],
    config: BreakConfig,
    ts: &mut Typeset,
) -> (f64, f64) {
    if let Some(BuiltItems { items, .. }) = build_items_cjk(pieces, config, ts) {
        // Trim finishing glue + forced break penalty when measuring natural width.
        let content_end = items.len().saturating_sub(2);
        let slice = items.get(..content_end).unwrap_or_default();
        let mut natural = 0.0f64;
        let mut max_run = 0.0f64;
        let mut cur_run = 0.0f64;
        for (idx, item) in slice.iter().enumerate() {
            match *item {
                KpItem::Box { width, .. } => {
                    natural += width;
                    cur_run += width;
                }
                KpItem::Glue { width, .. } => {
                    natural += width;
                    let legal_break =
                        idx > 0 && matches!(slice.get(idx - 1), Some(KpItem::Box { .. }));
                    if legal_break {
                        max_run = max_run.max(cur_run);
                        cur_run = 0.0;
                    } else {
                        cur_run += width;
                    }
                }
                KpItem::Penalty { penalty, .. } => {
                    if penalty < INF_PENALTY {
                        max_run = max_run.max(cur_run);
                        cur_run = 0.0;
                    }
                }
            }
        }
        let mut minimum = max_run.max(cur_run);
        // Keep short CJK labels (<= 3.2 em, e.g. 2–3 character row/column
        // headers like "华东区") unbroken whenever the table has room, instead
        // of starving them to a 1-character minimum against spanned prose rows.
        if natural > 0.0 && natural <= config.base_size * 3.2 {
            minimum = minimum.max(natural);
        }
        return (natural, minimum);
    }
    let lines = super::layout::wrap(pieces, f64::INFINITY, ts);
    let natural = lines.iter().map(|line| line.width).fold(0.0, f64::max);
    let minimum = super::layout::widest_word(pieces, ts);
    (natural, minimum)
}

/// Wraps a paragraph's `pieces` using Knuth–Plass optimal line breaking,
/// hyphenation, and microtypography. Falls back cleanly to greedy UAX #14
/// wrapping if any sub-paragraph cannot be feasibly broken (for example, an
/// unbreakable URL wider than `config.width`).
pub(crate) fn break_paragraph(
    pieces: &[Piece],
    config: BreakConfig,
    ts: &mut Typeset,
) -> Vec<Line> {
    let allow_soft_hyphens = config.hyphens != Hyphens::None;
    if !config.width.is_finite() || config.width <= 0.0 {
        return wrap_with_soft_hyphens(pieces, config.width, allow_soft_hyphens, ts);
    }

    // Clamp first-line indentation safely so narrow columns never collapse.
    let clamped_indent = if config.text_indent.is_finite() {
        config
            .text_indent
            .max(-config.width)
            .min(config.width * 0.45)
    } else {
        0.0
    };

    // In degenerate ultra-narrow columns (< 6 em, e.g. 36pt clamped columns),
    // avoid justifying or automatically chopping short words; keep ragged-left
    // breaking while still honoring explicit soft hyphens.
    let config = if config.width < 6.0 * config.base_size {
        BreakConfig {
            align: if config.align == Align::Justify {
                Align::Left
            } else {
                config.align
            },
            hyphens: match config.hyphens {
                Hyphens::Auto => Hyphens::Manual,
                other => other,
            },
            protrusion: false,
            expansion: false,
            text_indent: clamped_indent,
            ..config
        }
    } else {
        BreakConfig {
            text_indent: clamped_indent,
            ..config
        }
    };

    let mut work_budget = MAX_KP_WORK_BUDGET;
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut is_first_sub = true;
    for (idx, piece) in pieces.iter().enumerate() {
        if matches!(piece, Piece::Break) {
            let sub = pieces.get(start..idx).unwrap_or_default();
            let sub_cfg = if is_first_sub {
                config
            } else {
                BreakConfig {
                    text_indent: 0.0,
                    ..config
                }
            };
            let mut sub_lines = break_subparagraph(sub, sub_cfg, &mut work_budget, ts);
            if sub_lines.is_empty() {
                sub_lines.push(Line::default());
            }
            if let Some(last) = sub_lines.last_mut() {
                last.hard_break_after = true;
            }
            out.extend(sub_lines);
            start = idx + 1;
            is_first_sub = false;
        }
    }
    let tail = pieces.get(start..).unwrap_or_default();
    if !tail.is_empty() {
        let sub_cfg = if is_first_sub {
            config
        } else {
            BreakConfig {
                text_indent: 0.0,
                ..config
            }
        };
        out.extend(break_subparagraph(tail, sub_cfg, &mut work_budget, ts));
    }
    out
}

/// Breaks one `Piece::Break`-free sub-paragraph via Knuth–Plass multi-pass DP,
/// falling back to `wrap_with_soft_hyphens()` when infeasible or over budget.
fn break_subparagraph(
    pieces: &[Piece],
    config: BreakConfig,
    work_budget: &mut usize,
    ts: &mut Typeset,
) -> Vec<Line> {
    let allow_soft_hyphens = config.hyphens != Hyphens::None;
    // Empty or single display math stays untouched.
    if pieces.is_empty() {
        return Vec::new();
    }
    if matches!(pieces, [Piece::Math(m)] if m.display) {
        return wrap_with_soft_hyphens(pieces, config.width, allow_soft_hyphens, ts);
    }
    if *work_budget == 0 {
        return wrap_with_soft_hyphens(pieces, config.width, allow_soft_hyphens, ts);
    }

    let is_cjk = pieces_have_cjk(pieces);
    let built = if is_cjk {
        build_items_cjk(pieces, config, ts)
    } else {
        build_items(pieces, config, ts)
    };
    let Some(BuiltItems {
        mut items,
        anchors,
        has_rtl,
        has_cjk_items,
    }) = built
    else {
        return wrap_with_soft_hyphens(pieces, config.width, allow_soft_hyphens, ts);
    };
    if items.is_empty() {
        if anchors.is_empty() {
            return Vec::new();
        }
        let mut line = Line::default();
        line.anchors.extend(anchors.into_iter().map(|(_, id)| id));
        return vec![line];
    }

    // Disable optical protrusion on RTL/bidi paragraphs to avoid shifting
    // visual edges across reordered directional runs.
    let eff_config = BreakConfig {
        protrusion: config.protrusion && !has_rtl,
        ..config
    };

    let prefix = Prefix::build(&items);
    let has_auto_hyps = items.iter().any(|it| {
        matches!(
            it,
            KpItem::Penalty {
                auto_hyphen: true,
                ..
            }
        )
    });

    // Multi-pass strategy (matching TeX's pretolerance -> tolerance -> emergencystretch):
    // Pass 1: tight tolerance without automatic hyphenation.
    // Pass 2: normal tolerance with automatic hyphenation (if available).
    // Pass 3: looser tolerance with automatic hyphenation.
    // Pass 4: emergency stretch pass.
    let passes: &[(bool, f64, f64)] = if has_auto_hyps {
        let pass1_max_r = if has_cjk_items { 0.65 } else { 1.0 };
        if has_cjk_items {
            &[
                (false, pass1_max_r, 0.0),
                (true, 1.5, 0.0),
                (true, 2.5, 0.0),
                (true, 10.0, 3.0 * eff_config.base_size),
            ]
        } else {
            &[
                (false, 1.0, 0.0),
                (true, 1.5, 0.0),
                (true, 2.5, 0.0),
                (true, 10.0, 3.0 * eff_config.base_size),
            ]
        }
    } else {
        &[
            (false, 1.5, 0.0),
            (false, 2.5, 0.0),
            (false, 10.0, 3.0 * eff_config.base_size),
        ]
    };

    let breaks = passes.iter().find_map(|&(allow_auto, max_r, emergency)| {
        if *work_budget == 0 {
            return None;
        }
        solve_dp(
            &items,
            &prefix,
            eff_config,
            has_cjk_items,
            allow_auto,
            max_r,
            emergency,
            work_budget,
        )
    });

    let Some(breaks) = breaks else {
        return wrap_with_soft_hyphens(pieces, config.width, allow_soft_hyphens, ts);
    };

    if has_cjk_items {
        build_lines_cjk(
            &mut items, &prefix, &breaks, &anchors, eff_config, has_rtl, ts,
        )
    } else {
        build_lines(&items, &prefix, &breaks, &anchors, eff_config, has_rtl, ts)
    }
}

#[cfg(test)]
mod tests;
