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
use super::hyphen::{self, HyphenLang, Hyphens};
use super::image::fit;
use super::layout::{
    Align, Checkbox, Line, Piece, RubyPiece, Seg, SegBox, SegImage, StyleId, Typeset,
    grapheme_clusters, is_rtl, wrap_with_soft_hyphens,
};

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
pub(super) const MIN_TZ: f64 = 98.0;
/// Maximum `Tz` percentage allowed by microtypography.
pub(super) const MAX_TZ: f64 = 102.0;
/// Hard cap on item stream length for Knuth–Plass before falling back to greedy
/// wrapping, ensuring adversarial paragraphs stay strictly linear.
const MAX_KP_ITEMS: usize = 16_384;
/// Hard cap on active-node inner-loop evaluations across all passes of one
/// paragraph before aborting and falling back to greedy wrapping.
const MAX_KP_WORK_BUDGET: usize = 250_000;

/// Configuration for breaking a prose paragraph into lines.
#[derive(Clone, Copy, Debug)]
pub(super) struct BreakConfig {
    /// Available line width in points.
    pub(super) width: f64,
    /// Paragraph base font size in points.
    pub(super) base_size: f64,
    /// Target horizontal alignment.
    pub(super) align: Align,
    /// Hyphenation mode (`None`, `Manual`, `Auto`).
    pub(super) hyphens: Hyphens,
    /// Document hyphenation language (from BCP-47 `lang`).
    pub(super) lang: Option<HyphenLang>,
    /// Enable optical margin alignment (hanging punctuation).
    pub(super) protrusion: bool,
    /// Enable bounded horizontal glyph expansion (`Tz` in `98.0..=102.0`).
    pub(super) expansion: bool,
    /// Maximum left protrusion permitted by available physical left page margin.
    pub(super) max_left_protrusion: f64,
    /// Maximum right protrusion permitted by available physical right page margin.
    pub(super) max_right_protrusion: f64,
    /// Automatic CJK–Latin and CJK–digit spacing policy (`text-autospace`).
    pub(super) autospace: TextAutospace,
    /// Fullwidth CJK punctuation compression and line-edge trimming (`text-spacing-trim`).
    pub(super) spacing_trim: TextSpacingTrim,
    /// CJK kinsoku strictness (`line-break`).
    pub(super) line_break: LineBreakStrictness,
    /// CJK / Hangul word-breaking mode (`word-break`).
    pub(super) word_break: WordBreak,
    /// First-line paragraph indentation in points (`text-indent`).
    pub(super) text_indent: f64,
}

/// Returns the right-margin protrusion factor (fraction of the character's
/// advance width that may hang into the right margin).
pub(super) fn right_protrusion_factor(ch: char) -> f64 {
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
pub(super) fn left_protrusion_factor(ch: char) -> f64 {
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
        index: usize,
        height: f64,
        alt: String,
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
pub(super) fn pieces_have_cjk(pieces: &[Piece]) -> bool {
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
pub(super) fn measure_cell_bounds(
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
pub(super) fn break_paragraph(
    pieces: &[Piece],
    config: BreakConfig,
    ts: &mut Typeset,
) -> Vec<Line> {
    let allow_soft_hyphens = config.hyphens != Hyphens::None;
    if !config.width.is_finite() || config.width <= 0.0 {
        return wrap_with_soft_hyphens(pieces, config.width, allow_soft_hyphens, ts);
    }

    // Clamp first-line indentation safely so narrow columns never collapse.
    let clamped_indent = if config.text_indent.is_finite() && config.text_indent > 0.0 {
        config.text_indent.min((config.width * 0.45).max(0.0))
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

/// Scans forward from `start` through the current whitespace-delimited token
/// once (O(token length)), returning `Some((token_end, forbids_auto_hyphen))`,
/// or `None` if the token is already guaranteed to push `items` past
/// [`MAX_KP_ITEMS`].
fn scan_token_forbids_auto_hyphen(
    pieces: &[Piece],
    start: usize,
    current_items: usize,
) -> Option<(usize, bool)> {
    let mut end = start;
    let mut forbids = false;
    let mut min_new_boxes = 0usize;
    while end < pieces.len() && !matches!(pieces[end], Piece::Space(_) | Piece::Break) {
        match &pieces[end] {
            Piece::Text(text, _) => {
                if !forbids
                    && (text.contains("://")
                        || text.contains("www.")
                        || text.contains(['@', '/', '\\', '_']))
                {
                    forbids = true;
                }
                if text.chars().any(|c| c != '\u{00AD}') {
                    min_new_boxes += 1;
                }
            }
            Piece::Image(_)
            | Piece::Math(_)
            | Piece::Checkbox(..)
            | Piece::Ruby(_)
            | Piece::TocPage(..) => {
                min_new_boxes += 1;
            }
            Piece::Soft | Piece::Anchor(_) | Piece::Space(_) | Piece::Break => {}
        }
        if current_items + min_new_boxes > MAX_KP_ITEMS {
            return None;
        }
        end += 1;
    }
    Some((end, forbids))
}

/// Output of [`build_items`] / [`build_items_cjk`]: the Knuth–Plass item
/// stream, anchor attachment points, an RTL flag, and whether CJK glue /
/// punctuation rules are active.
struct BuiltItems {
    items: Vec<KpItem>,
    anchors: Vec<(usize, String)>,
    has_rtl: bool,
    has_cjk_items: bool,
}

/// Converts a `Piece::Break`-free slice into a Knuth–Plass item stream plus
/// anchor attachment points and an RTL flag, returning `None` immediately when
/// the item stream exceeds [`MAX_KP_ITEMS`].
fn build_items(pieces: &[Piece], config: BreakConfig, ts: &mut Typeset) -> Option<BuiltItems> {
    let cap = pieces
        .len()
        .saturating_mul(2)
        .saturating_add(2)
        .min(MAX_KP_ITEMS + 2);
    let mut items: Vec<KpItem> = Vec::with_capacity(cap);
    let mut anchors: Vec<(usize, String)> = Vec::new();
    let mut has_rtl = false;
    let mut has_box = false;
    let mut pending_space: Option<StyleId> = None;
    let mut token_end = 0usize;
    let mut token_forbids_auto = false;

    for (piece_idx, piece) in pieces.iter().enumerate() {
        if items.len() > MAX_KP_ITEMS {
            return None;
        }
        match piece {
            Piece::Anchor(id) => {
                anchors.push((items.len(), id.clone()));
            }
            Piece::Space(style) => {
                if has_box && pending_space.is_none() {
                    pending_space = Some(*style);
                }
            }
            Piece::Soft => {
                if has_box && pending_space.is_none() {
                    let after_non_hyphen_penalty = matches!(
                        items.last(),
                        Some(KpItem::Penalty {
                            insert_hyphen: None,
                            ..
                        })
                    );
                    if !after_non_hyphen_penalty {
                        let after_hyphen = matches!(
                            items.last(),
                            Some(KpItem::Box {
                                payload: BoxPayload::Text { text, .. },
                                ..
                            }) if text.ends_with(['-', '\u{2010}'])
                        );
                        items.push(KpItem::Penalty {
                            width: 0.0,
                            penalty: if after_hyphen {
                                EXPLICIT_HYPHEN_PENALTY
                            } else {
                                SOFT_PENALTY
                            },
                            flagged: after_hyphen,
                            auto_hyphen: false,
                            insert_hyphen: None,
                            hyphen_right_prot: 0.0,
                        });
                    }
                }
            }
            Piece::Break => {}
            Piece::Text(raw_text, style_id) => {
                if config.hyphens == Hyphens::Auto && piece_idx >= token_end {
                    let (end, forbids) =
                        scan_token_forbids_auto_hyphen(pieces, piece_idx, items.len())?;
                    token_end = end;
                    token_forbids_auto = forbids;
                }
                if let Some(space_style) = pending_space.take() {
                    push_space_glue(&mut items, space_style, ts);
                }
                let (clean, soft_offsets) = hyphen::strip_soft_hyphens(raw_text);
                if clean.is_empty() {
                    continue;
                }
                if clean.chars().any(is_rtl) {
                    has_rtl = true;
                }
                let style = ts.style(*style_id).clone();
                let expandable = !style.mono;
                let allow_auto = config.hyphens == Hyphens::Auto
                    && !style.mono
                    && !style.caps
                    && style.scale >= 0.85
                    && soft_offsets.is_empty()
                    && !token_forbids_auto;

                let (breaks, is_auto) = if !soft_offsets.is_empty() {
                    if config.hyphens == Hyphens::None {
                        (Vec::new(), false)
                    } else {
                        (soft_offsets, false)
                    }
                } else if allow_auto {
                    (
                        hyphen::opportunities(&clean, &[], config.lang, Hyphens::Auto),
                        true,
                    )
                } else {
                    (Vec::new(), false)
                };

                let hyphen_w = if breaks.is_empty() {
                    0.0
                } else {
                    ts.measure("-", *style_id)
                };
                let hyphen_rp = hyphen_w * right_protrusion_factor('-');

                let mut prev = 0usize;
                for &offset in &breaks {
                    if offset <= prev || offset >= clean.len() || !clean.is_char_boundary(offset) {
                        continue;
                    }
                    push_text_box(
                        &mut items,
                        clean.get(prev..offset).unwrap_or(""),
                        *style_id,
                        expandable,
                        ts,
                    );
                    items.push(KpItem::Penalty {
                        width: hyphen_w,
                        penalty: HYPHEN_PENALTY,
                        flagged: true,
                        auto_hyphen: is_auto,
                        insert_hyphen: Some(*style_id),
                        hyphen_right_prot: hyphen_rp,
                    });
                    if items.len() > MAX_KP_ITEMS {
                        return None;
                    }
                    prev = offset;
                }
                push_text_box(
                    &mut items,
                    clean.get(prev..).unwrap_or(""),
                    *style_id,
                    expandable,
                    ts,
                );
                has_box = true;
            }
            Piece::Image(image) => {
                if let Some(space_style) = pending_space.take() {
                    push_space_glue(&mut items, space_style, ts);
                }
                let (w, h) = fit(
                    (image.width, image.height),
                    config.width,
                    image.inline_cap(),
                );
                items.push(KpItem::Box {
                    width: w,
                    expandable_width: 0.0,
                    payload: BoxPayload::Image {
                        index: image.index,
                        height: h,
                        alt: image.alt.clone(),
                        style: image.style,
                        align: image.align,
                        baseline: image.baseline_at(h),
                    },
                });
                has_box = true;
            }
            Piece::Math(math) => {
                if let Some(space_style) = pending_space.take() {
                    push_space_glue(&mut items, space_style, ts);
                }
                items.push(KpItem::Box {
                    width: math.width,
                    expandable_width: 0.0,
                    payload: BoxPayload::Math(*math),
                });
                has_box = true;
            }
            Piece::Checkbox(kind, style_id) => {
                if let Some(space_style) = pending_space.take() {
                    push_space_glue(&mut items, space_style, ts);
                }
                let size = ts.style(*style_id).font_size();
                items.push(KpItem::Box {
                    width: Checkbox::advance(size),
                    expandable_width: 0.0,
                    payload: BoxPayload::Checkbox(*kind, *style_id),
                });
                has_box = true;
            }
            Piece::Ruby(ruby) => {
                if let Some(space_style) = pending_space.take() {
                    push_space_glue(&mut items, space_style, ts);
                }
                items.push(KpItem::Box {
                    width: ruby.width,
                    expandable_width: 0.0,
                    payload: BoxPayload::Ruby(ruby.clone()),
                });
                has_box = true;
            }
            // A table of contents page number breaks like text. The leader that
            // fills the gap is sized after the lines are built.
            Piece::TocPage(text, style_id, _) => {
                if let Some(space_style) = pending_space.take() {
                    push_space_glue(&mut items, space_style, ts);
                }
                let expandable = !ts.style(*style_id).mono;
                push_text_box(&mut items, text, *style_id, expandable, ts);
                has_box = true;
            }
        }
        if items.len() > MAX_KP_ITEMS {
            return None;
        }
    }

    // Trim any trailing non-box items before adding the finishing glue/penalty.
    while matches!(
        items.last(),
        Some(KpItem::Glue { .. } | KpItem::Penalty { .. })
    ) {
        items.pop();
    }
    if items.is_empty() {
        return Some(BuiltItems {
            items,
            anchors,
            has_rtl,
            has_cjk_items: false,
        });
    }

    // Classic Knuth–Plass paragraph finishing glue (0 + inf - 0) and forced break.
    items.push(KpItem::Glue {
        width: 0.0,
        stretch: INF_STRETCH,
        shrink: 0.0,
        kind: GlueKind::Finishing,
    });
    items.push(KpItem::Penalty {
        width: 0.0,
        penalty: NEG_INF_PENALTY,
        flagged: false,
        auto_hyphen: false,
        insert_hyphen: None,
        hyphen_right_prot: 0.0,
    });
    if items.len() > MAX_KP_ITEMS {
        return None;
    }

    Some(BuiltItems {
        items,
        anchors,
        has_rtl,
        has_cjk_items: false,
    })
}

/// Returns the first visible character of the next text piece at or after
/// `start`, stopping at spaces, breaks, or non-text boxes (including adjacent
/// ruby annotations) so ruby overhang never crosses a box boundary.
fn peek_next_piece_char(pieces: &[Piece], start: usize) -> Option<char> {
    for piece in pieces.get(start..)? {
        match piece {
            Piece::Anchor(_) | Piece::Soft => continue,
            Piece::Text(text, _) | Piece::TocPage(text, _, _) => {
                if let Some(ch) = text.chars().find(|&c| c != '\u{00AD}') {
                    return Some(ch);
                }
            }
            Piece::Space(_)
            | Piece::Break
            | Piece::Image(_)
            | Piece::Math(_)
            | Piece::Checkbox(..)
            | Piece::Ruby(_) => return None,
        }
    }
    None
}

/// Converts a CJK-bearing `Piece::Break`-free slice into a Knuth–Plass item
/// stream with stretchable/shrinkable inter-character glue (`kanjiskip`),
/// automatic CJK–Latin/digit spacing (`text-autospace`), adjacent fullwidth
/// punctuation compression and line-edge trimming (`text-spacing-trim`), and
/// full CLReq/JLReq/KLReq kinsoku rules across inline boundaries.
fn build_items_cjk(pieces: &[Piece], config: BreakConfig, ts: &mut Typeset) -> Option<BuiltItems> {
    // Fast linear pre-check so adversarial 100,000-char CJK paragraphs bail
    // out before building an oversized item stream.
    let mut est_atoms = 0usize;
    for piece in pieces {
        match piece {
            Piece::Text(text, _) => {
                est_atoms += if text.len() <= 4 {
                    1
                } else {
                    text.chars().count()
                };
            }
            Piece::Image(_)
            | Piece::Math(_)
            | Piece::Checkbox(..)
            | Piece::Ruby(_)
            | Piece::TocPage(..) => {
                est_atoms += 1;
            }
            Piece::Space(_) | Piece::Soft | Piece::Break | Piece::Anchor(_) => {}
        }
        if est_atoms * 2 > MAX_KP_ITEMS {
            return None;
        }
    }

    let has_cjk_fallback = ts.fonts_mut().has_cjk_fallback();
    let cap = (est_atoms * 2 + 4).min(MAX_KP_ITEMS + 2);
    let mut items: Vec<KpItem> = Vec::with_capacity(cap);
    let mut anchors: Vec<(usize, String)> = Vec::new();
    let mut has_rtl = false;
    let mut prev_side: Option<BoundarySide> = None;
    let mut prev_was_ruby = false;
    let mut pending_space: Option<StyleId> = None;
    let mut pending_soft = false;

    for (piece_idx, piece) in pieces.iter().enumerate() {
        if items.len() > MAX_KP_ITEMS {
            return None;
        }
        match piece {
            Piece::Anchor(id) => anchors.push((items.len(), id.clone())),
            Piece::Space(style) => {
                if prev_side.is_some() && pending_space.is_none() {
                    pending_space = Some(*style);
                    pending_soft = false;
                }
            }
            Piece::Soft => {
                if prev_side.is_some() && pending_space.is_none() {
                    pending_soft = true;
                }
            }
            Piece::Break => {}
            Piece::Text(raw_text, style_id) => {
                // Fast zero-allocation path for single-character CJK atoms
                // (the common case after `words()` splits CJK text at UAX #14
                // break points): skips `strip_soft_hyphens`, `RunStyle::clone`,
                // and `grapheme_clusters`.
                let mut fast_chars = raw_text.chars();
                if let (Some(first_ch), None) = (fast_chars.next(), fast_chars.next())
                    && first_ch != '\u{00AD}'
                    && first_ch != '’'
                    && cjk::is_cjk_atom(first_ch)
                    && !is_rtl(first_ch)
                {
                    prev_was_ruby = false;
                    let (size, font, expandable, is_sup_sub) = {
                        let st = ts.style(*style_id);
                        (
                            st.font_size(),
                            st.font(),
                            !st.mono,
                            st.rise.abs() > 0.05 && st.scale < 0.85,
                        )
                    };
                    let class = cjk::classify_char(first_ch);
                    let mut pm = if class.is_fullwidth_punct() {
                        cjk::measure_punct(
                            first_ch,
                            class,
                            font,
                            size,
                            config.spacing_trim,
                            ts.fonts_mut(),
                        )
                    } else {
                        let w = ts.measure_prefer_cjk(raw_text, *style_id);
                        PunctMetrics {
                            raw_width: w,
                            left_trim: 0.0,
                            right_trim: 0.0,
                        }
                    };
                    if prev_side.is_none()
                        && pm.left_trim > 0.0
                        && !config.spacing_trim.trims_para_start()
                    {
                        pm.left_trim = 0.0;
                    }
                    emit_cjk_transition(
                        &mut items,
                        prev_side,
                        BoundarySide {
                            ch: first_ch,
                            class,
                            trim: pm.left_trim,
                            size,
                            is_sup_sub,
                        },
                        &mut pending_space,
                        &mut pending_soft,
                        config,
                        ts,
                    );
                    let ink_w = pm.ink_width();
                    items.push(KpItem::Box {
                        width: ink_w,
                        expandable_width: if expandable { ink_w } else { 0.0 },
                        payload: BoxPayload::Text {
                            text: raw_text.clone(),
                            style: *style_id,
                            expandable,
                            left_prot: 0.0,
                            right_prot: 0.0,
                            raw_width: pm.raw_width,
                            lead_shift: -pm.left_trim,
                            prefer_cjk_font: has_cjk_fallback,
                        },
                    });
                    prev_side = Some(BoundarySide {
                        ch: first_ch,
                        class,
                        trim: pm.right_trim,
                        size,
                        is_sup_sub,
                    });
                    continue;
                }

                let (clean, soft_offsets) = hyphen::strip_soft_hyphens(raw_text);
                if clean.is_empty() {
                    continue;
                }
                prev_was_ruby = false;
                if clean.chars().any(is_rtl) {
                    has_rtl = true;
                }
                let style = ts.style(*style_id).clone();
                let size = style.font_size();
                let font = style.font();
                let expandable = !style.mono;
                let is_sup_sub = style.rise.abs() > 0.05 && style.scale < 0.85;

                if style.mono && !cjk::has_cjk(&clean) {
                    let first_ch = clean.chars().next().unwrap_or(' ');
                    let last_ch = clean.chars().next_back().unwrap_or(' ');
                    let first_class = mono_edge_class(first_ch);
                    let last_class = mono_edge_class(last_ch);
                    emit_cjk_transition(
                        &mut items,
                        prev_side,
                        BoundarySide {
                            ch: first_ch,
                            class: first_class,
                            trim: 0.0,
                            size,
                            is_sup_sub,
                        },
                        &mut pending_space,
                        &mut pending_soft,
                        config,
                        ts,
                    );
                    push_text_box(&mut items, &clean, *style_id, expandable, ts);
                    prev_side = Some(BoundarySide {
                        ch: last_ch,
                        class: last_class,
                        trim: 0.0,
                        size,
                        is_sup_sub,
                    });
                    continue;
                }

                // Walk grapheme clusters, splitting CJK atoms individually and
                // keeping contiguous non-CJK words intact for Latin hyphenation.
                let clusters = grapheme_clusters(&clean);
                let mut ci = 0usize;
                while ci < clusters.len() {
                    if items.len() > MAX_KP_ITEMS {
                        return None;
                    }
                    let cluster = clusters[ci];
                    let first_ch = cluster.chars().next().unwrap_or(' ');
                    let is_latin_apostrophe = first_ch == '’'
                        && ci > 0
                        && ci + 1 < clusters.len()
                        && clusters[ci - 1]
                            .chars()
                            .last()
                            .is_some_and(|c| c.is_ascii_alphanumeric())
                        && clusters[ci + 1]
                            .chars()
                            .next()
                            .is_some_and(|c| c.is_ascii_alphanumeric());
                    if cjk::is_cjk_atom(first_ch) && !is_latin_apostrophe {
                        let class = cjk::classify_char(first_ch);
                        let mut pm = if cluster.chars().count() == 1 && class.is_fullwidth_punct() {
                            cjk::measure_punct(
                                first_ch,
                                class,
                                font,
                                size,
                                config.spacing_trim,
                                ts.fonts_mut(),
                            )
                        } else {
                            let w = ts.measure_prefer_cjk(cluster, *style_id);
                            PunctMetrics {
                                raw_width: w,
                                left_trim: 0.0,
                                right_trim: 0.0,
                            }
                        };
                        if prev_side.is_none()
                            && pm.left_trim > 0.0
                            && !config.spacing_trim.trims_para_start()
                        {
                            pm.left_trim = 0.0;
                        }
                        emit_cjk_transition(
                            &mut items,
                            prev_side,
                            BoundarySide {
                                ch: first_ch,
                                class,
                                trim: pm.left_trim,
                                size,
                                is_sup_sub,
                            },
                            &mut pending_space,
                            &mut pending_soft,
                            config,
                            ts,
                        );
                        let ink_w = pm.ink_width();
                        items.push(KpItem::Box {
                            width: ink_w,
                            expandable_width: if expandable { ink_w } else { 0.0 },
                            payload: BoxPayload::Text {
                                text: cluster.to_owned(),
                                style: *style_id,
                                expandable,
                                left_prot: 0.0,
                                right_prot: 0.0,
                                raw_width: pm.raw_width,
                                lead_shift: -pm.left_trim,
                                prefer_cjk_font: has_cjk_fallback,
                            },
                        });
                        prev_side = Some(BoundarySide {
                            ch: first_ch,
                            class,
                            trim: pm.right_trim,
                            size,
                            is_sup_sub,
                        });
                        ci += 1;
                    } else {
                        let run_start_ptr = cluster.as_ptr() as usize;
                        let base_ptr = clean.as_ptr() as usize;
                        let run_byte_start = run_start_ptr.saturating_sub(base_ptr);
                        let mut run_byte_end = run_byte_start + cluster.len();
                        ci += 1;
                        while ci < clusters.len() {
                            let next_c = clusters[ci].chars().next().unwrap_or(' ');
                            let next_is_latin_apos = next_c == '’'
                                && ci + 1 < clusters.len()
                                && clusters[ci - 1]
                                    .chars()
                                    .last()
                                    .is_some_and(|c| c.is_ascii_alphanumeric())
                                && clusters[ci + 1]
                                    .chars()
                                    .next()
                                    .is_some_and(|c| c.is_ascii_alphanumeric());
                            if cjk::is_cjk_atom(next_c) && !next_is_latin_apos {
                                break;
                            }
                            run_byte_end += clusters[ci].len();
                            ci += 1;
                        }
                        let run = clean.get(run_byte_start..run_byte_end).unwrap_or("");
                        if run.is_empty() {
                            continue;
                        }
                        let r_first = run.chars().next().unwrap_or(' ');
                        let r_last = run.chars().next_back().unwrap_or(' ');
                        let r_first_class = if style.mono {
                            mono_edge_class(r_first)
                        } else {
                            cjk::classify_char(r_first)
                        };
                        let r_last_class = if style.mono {
                            mono_edge_class(r_last)
                        } else {
                            cjk::classify_char(r_last)
                        };
                        emit_cjk_transition(
                            &mut items,
                            prev_side,
                            BoundarySide {
                                ch: r_first,
                                class: r_first_class,
                                trim: 0.0,
                                size,
                                is_sup_sub,
                            },
                            &mut pending_space,
                            &mut pending_soft,
                            config,
                            ts,
                        );

                        // Apply soft-hyphen, UAX #14 non-hyphen breaks, or
                        // automatic Liang hyphenation to Latin runs inside
                        // mixed CJK paragraphs (including long identifiers and
                        // URLs). Never emit a non-hyphen break except where
                        // UAX #14 permits one.
                        let rel_soft: Vec<usize> = soft_offsets
                            .iter()
                            .copied()
                            .filter(|&o| o > run_byte_start && o < run_byte_end)
                            .map(|o| o - run_byte_start)
                            .collect();
                        let allow_auto = config.hyphens == Hyphens::Auto
                            && !style.mono
                            && !style.caps
                            && style.scale >= 0.85
                            && rel_soft.is_empty();
                        let hyph_lang = config.lang.or(Some(HyphenLang::EnUs));
                        let run_breaks = if !rel_soft.is_empty() {
                            if config.hyphens == Hyphens::None {
                                Vec::new()
                            } else {
                                rel_soft
                                    .into_iter()
                                    .map(|o| (o, CjkRunBreak::ExplicitHyphen))
                                    .collect()
                            }
                        } else {
                            cjk_latin_run_breaks(
                                run,
                                hyph_lang,
                                allow_auto,
                                config.width,
                                *style_id,
                                ts,
                            )
                        };
                        let needs_hyphen_w = run_breaks.iter().any(|(_, kind)| {
                            matches!(
                                kind,
                                CjkRunBreak::ExplicitHyphen
                                    | CjkRunBreak::AutoHyphen
                                    | CjkRunBreak::EmergencyHyphen
                            )
                        });
                        let hyphen_w = if needs_hyphen_w {
                            ts.measure("-", *style_id)
                        } else {
                            0.0
                        };
                        let hyphen_rp = hyphen_w * right_protrusion_factor('-');
                        let mut prev_off = 0usize;
                        for (offset, kind) in run_breaks {
                            if offset <= prev_off
                                || offset >= run.len()
                                || !run.is_char_boundary(offset)
                            {
                                continue;
                            }
                            push_text_box(
                                &mut items,
                                run.get(prev_off..offset).unwrap_or(""),
                                *style_id,
                                expandable,
                                ts,
                            );
                            match kind {
                                CjkRunBreak::Uax14 => {
                                    items.push(KpItem::Penalty {
                                        width: 0.0,
                                        penalty: 30,
                                        flagged: false,
                                        auto_hyphen: false,
                                        insert_hyphen: None,
                                        hyphen_right_prot: 0.0,
                                    });
                                }
                                CjkRunBreak::ExplicitHyphen => {
                                    items.push(KpItem::Penalty {
                                        width: hyphen_w,
                                        penalty: HYPHEN_PENALTY,
                                        flagged: true,
                                        auto_hyphen: false,
                                        insert_hyphen: Some(*style_id),
                                        hyphen_right_prot: hyphen_rp,
                                    });
                                }
                                CjkRunBreak::AutoHyphen => {
                                    items.push(KpItem::Penalty {
                                        width: hyphen_w,
                                        penalty: HYPHEN_PENALTY,
                                        flagged: true,
                                        auto_hyphen: true,
                                        insert_hyphen: Some(*style_id),
                                        hyphen_right_prot: hyphen_rp,
                                    });
                                }
                                CjkRunBreak::EmergencyHyphen => {
                                    items.push(KpItem::Penalty {
                                        width: hyphen_w,
                                        penalty: HYPHEN_PENALTY + 200,
                                        flagged: true,
                                        auto_hyphen: true,
                                        insert_hyphen: Some(*style_id),
                                        hyphen_right_prot: hyphen_rp,
                                    });
                                }
                            }
                            if items.len() > MAX_KP_ITEMS {
                                return None;
                            }
                            prev_off = offset;
                        }
                        push_text_box(
                            &mut items,
                            run.get(prev_off..).unwrap_or(""),
                            *style_id,
                            expandable,
                            ts,
                        );
                        prev_side = Some(BoundarySide {
                            ch: r_last,
                            class: r_last_class,
                            trim: 0.0,
                            size,
                            is_sup_sub,
                        });
                    }
                }
            }
            Piece::Image(image) => {
                prev_was_ruby = false;
                let size = ts.style(image.style).font_size();
                emit_cjk_transition(
                    &mut items,
                    prev_side,
                    BoundarySide {
                        ch: '\u{FFFC}',
                        class: CjkClass::Other,
                        trim: 0.0,
                        size,
                        is_sup_sub: false,
                    },
                    &mut pending_space,
                    &mut pending_soft,
                    config,
                    ts,
                );
                let (w, h) = fit(
                    (image.width, image.height),
                    config.width,
                    image.inline_cap(),
                );
                items.push(KpItem::Box {
                    width: w,
                    expandable_width: 0.0,
                    payload: BoxPayload::Image {
                        index: image.index,
                        height: h,
                        alt: image.alt.clone(),
                        style: image.style,
                        align: image.align,
                        baseline: image.baseline_at(h),
                    },
                });
                prev_side = Some(BoundarySide {
                    ch: '\u{FFFC}',
                    class: CjkClass::Other,
                    trim: 0.0,
                    size,
                    is_sup_sub: false,
                });
            }
            Piece::Math(math) => {
                prev_was_ruby = false;
                let size = ts.style(math.style).font_size();
                let side = BoundarySide {
                    ch: 'x',
                    class: CjkClass::Alpha,
                    trim: 0.0,
                    size,
                    is_sup_sub: false,
                };
                emit_cjk_transition(
                    &mut items,
                    prev_side,
                    side,
                    &mut pending_space,
                    &mut pending_soft,
                    config,
                    ts,
                );
                items.push(KpItem::Box {
                    width: math.width,
                    expandable_width: 0.0,
                    payload: BoxPayload::Math(*math),
                });
                prev_side = Some(side);
            }
            Piece::Checkbox(kind, style_id) => {
                prev_was_ruby = false;
                let size = ts.style(*style_id).font_size();
                let side = BoundarySide {
                    ch: '\u{2610}',
                    class: CjkClass::Other,
                    trim: 0.0,
                    size,
                    is_sup_sub: false,
                };
                emit_cjk_transition(
                    &mut items,
                    prev_side,
                    side,
                    &mut pending_space,
                    &mut pending_soft,
                    config,
                    ts,
                );
                items.push(KpItem::Box {
                    width: Checkbox::advance(size),
                    expandable_width: 0.0,
                    payload: BoxPayload::Checkbox(*kind, *style_id),
                });
                prev_side = Some(side);
            }
            Piece::Ruby(ruby) => {
                let size = ts.style(ruby.style).font_size();
                let first_ch = ruby.base.chars().next().unwrap_or('漢');
                let last_ch = ruby.base.chars().next_back().unwrap_or('漢');
                // JLReq §3.3.3: ruby wider than its base may overhang adjacent
                // kana or fullwidth punctuation by up to half the ruby size,
                // but never into kanji, another ruby box, or Latin text.
                let mut adj_ruby = ruby.clone();
                let max_oh = adj_ruby.ruby_size * 0.5;
                let half_excess = ((adj_ruby.ruby_width - adj_ruby.base_width) * 0.5).max(0.0);
                if half_excess > 1e-4 {
                    let left_ok = !prev_was_ruby
                        && pending_space.is_none()
                        && prev_side.is_some_and(|p| cjk::allows_ruby_overhang(p.ch));
                    let right_ok = peek_next_piece_char(pieces, piece_idx + 1)
                        .is_some_and(cjk::allows_ruby_overhang);
                    if left_ok {
                        adj_ruby.left_overhang = half_excess.min(max_oh);
                    }
                    if right_ok {
                        adj_ruby.right_overhang = half_excess.min(max_oh);
                    }
                    adj_ruby.width =
                        (adj_ruby.ruby_width - adj_ruby.left_overhang - adj_ruby.right_overhang)
                            .max(adj_ruby.base_width);
                }
                emit_cjk_transition(
                    &mut items,
                    prev_side,
                    BoundarySide {
                        ch: first_ch,
                        class: CjkClass::Ideograph,
                        trim: 0.0,
                        size,
                        is_sup_sub: false,
                    },
                    &mut pending_space,
                    &mut pending_soft,
                    config,
                    ts,
                );
                let eff_width = adj_ruby.width;
                items.push(KpItem::Box {
                    width: eff_width,
                    expandable_width: 0.0,
                    payload: BoxPayload::Ruby(adj_ruby),
                });
                prev_side = Some(BoundarySide {
                    ch: last_ch,
                    class: CjkClass::Ideograph,
                    trim: 0.0,
                    size,
                    is_sup_sub: false,
                });
                prev_was_ruby = true;
            }
            Piece::TocPage(text, style_id, _) => {
                prev_was_ruby = false;
                let size = ts.style(*style_id).font_size();
                let side = BoundarySide {
                    ch: '0',
                    class: CjkClass::Numeric,
                    trim: 0.0,
                    size,
                    is_sup_sub: false,
                };
                emit_cjk_transition(
                    &mut items,
                    prev_side,
                    side,
                    &mut pending_space,
                    &mut pending_soft,
                    config,
                    ts,
                );
                let expandable = !ts.style(*style_id).mono;
                push_text_box(&mut items, text, *style_id, expandable, ts);
                prev_side = Some(side);
            }
        }
        if items.len() > MAX_KP_ITEMS {
            return None;
        }
    }

    while matches!(
        items.last(),
        Some(KpItem::Glue { .. } | KpItem::Penalty { .. })
    ) {
        items.pop();
    }
    if items.is_empty() {
        return Some(BuiltItems {
            items,
            anchors,
            has_rtl,
            has_cjk_items: true,
        });
    }

    items.push(KpItem::Glue {
        width: 0.0,
        stretch: INF_STRETCH,
        shrink: 0.0,
        kind: GlueKind::Finishing,
    });
    items.push(KpItem::Penalty {
        width: 0.0,
        penalty: NEG_INF_PENALTY,
        flagged: false,
        auto_hyphen: false,
        insert_hyphen: None,
        hyphen_right_prot: 0.0,
    });
    if items.len() > MAX_KP_ITEMS {
        return None;
    }

    Some(BuiltItems {
        items,
        anchors,
        has_rtl,
        has_cjk_items: true,
    })
}

fn mono_edge_class(c: char) -> CjkClass {
    let class = cjk::classify_char(c);
    if class == CjkClass::Other && c.is_ascii_graphic() {
        CjkClass::Alpha
    } else {
        class
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CjkRunBreak {
    Uax14,
    ExplicitHyphen,
    AutoHyphen,
    EmergencyHyphen,
}

/// Computes legal line-break opportunities inside a non-CJK run belonging to a
/// CJK paragraph.
///
/// - Non-hyphen breaks are emitted ONLY where Unicode UAX #14 explicitly allows
///   breaking (e.g. after `/` in URLs or after an explicit `-`).
/// - Automatic hyphenation (with a discretionary `-`) runs Liang patterns on
///   each contiguous alphabetic sub-slice (and CamelCase words inside long
///   identifiers like `TaiwanSemiconductor...2024Roadmap` or
///   `Electroencephalographically_Measured_...`), keeping digit runs intact.
/// - If an alphabetic sub-slice with no Liang opportunities still exceeds
///   `line_width`, emergency hyphenation points are added so the line neither
///   overflows nor breaks without a hyphen.
fn cjk_latin_run_breaks(
    run: &str,
    hyph_lang: Option<HyphenLang>,
    allow_auto: bool,
    line_width: f64,
    style_id: StyleId,
    ts: &mut Typeset,
) -> Vec<(usize, CjkRunBreak)> {
    let is_url_or_path =
        run.contains("://") || run.contains("www.") || run.contains(['@', '/', '\\']);
    let mut out: Vec<(usize, CjkRunBreak)> = Vec::new();

    // 1. UAX #14 non-hyphen break opportunities (e.g. after `/`, `-`).
    for opp in weavon_font::line_break_opportunities(run) {
        if opp.offset > 0 && opp.offset < run.len() && !opp.mandatory {
            out.push((opp.offset, CjkRunBreak::Uax14));
        }
    }

    // 2. Liang hyphenation on alphabetic sub-slices inside non-URL runs.
    if allow_auto && !is_url_or_path {
        let mut idx = 0usize;
        let bytes = run.as_bytes();
        while idx < run.len() {
            let Some(ch) = run.get(idx..).and_then(|s| s.chars().next()) else {
                break;
            };
            if !ch.is_alphabetic() {
                idx += ch.len_utf8();
                continue;
            }
            let sub_start = idx;
            while idx < run.len() {
                let Some(c) = run.get(idx..).and_then(|s| s.chars().next()) else {
                    break;
                };
                if !c.is_alphabetic() {
                    break;
                }
                idx += c.len_utf8();
            }
            let sub_end = idx;
            let Some(sub) = run.get(sub_start..sub_end) else {
                continue;
            };
            let char_count = sub.chars().count();
            let has_lower = sub.chars().any(char::is_lowercase);
            if char_count < 5 || !has_lower {
                continue;
            }
            // Split CamelCase identifiers into word segments (`lower -> UPPER`)
            // while avoiding 1-character stubs (e.g. keep `CoWoS` intact).
            let mut seg_starts: Vec<usize> = vec![0];
            let mut prev_lower = false;
            for (off, c) in sub.char_indices() {
                if prev_lower && c.is_ascii_uppercase() && off >= 2 && sub.len() - off >= 2 {
                    let last_start = *seg_starts.last().unwrap_or(&0);
                    if off - last_start >= 2 {
                        seg_starts.push(off);
                    }
                }
                prev_lower = c.is_ascii_lowercase();
            }
            // Merge any trailing 1-char segment back into the previous segment.
            while seg_starts.len() > 1 {
                let last = *seg_starts.last().unwrap_or(&0);
                if sub.get(last..).is_some_and(|tail| tail.chars().count() < 2) {
                    seg_starts.pop();
                } else {
                    break;
                }
            }
            for w_idx in 0..seg_starts.len() {
                let ws = seg_starts[w_idx];
                let we = seg_starts.get(w_idx + 1).copied().unwrap_or(sub.len());
                if ws >= 2 && sub.len() - ws >= 2 {
                    out.push((sub_start + ws, CjkRunBreak::AutoHyphen));
                }
                if let Some(word) = sub.get(ws..we)
                    && word.chars().count() >= 5
                    && word.chars().any(char::is_lowercase)
                {
                    for h in hyphen::opportunities(word, &[], hyph_lang, Hyphens::Auto) {
                        if h > 0 && h < word.len() {
                            out.push((sub_start + ws + h, CjkRunBreak::AutoHyphen));
                        }
                    }
                }
            }
        }
        let _ = bytes;
    }

    // Sort by offset, keeping Uax14 ahead of AutoHyphen on ties.
    out.sort_by_key(|&(off, kind)| {
        let rank = match kind {
            CjkRunBreak::Uax14 => 0u8,
            CjkRunBreak::ExplicitHyphen => 1,
            CjkRunBreak::AutoHyphen => 2,
            CjkRunBreak::EmergencyHyphen => 3,
        };
        (off, rank)
    });
    out.dedup_by_key(|(off, _)| *off);

    // 3. Emergency hyphenation ONLY if an unbroken alphabetic chunk alone
    // exceeds `line_width` (never breaks inside digit sequences and never
    // inserts a non-hyphen break where UAX #14 forbids one).
    if allow_auto && !is_url_or_path && line_width > 24.0 {
        let mut extra: Vec<(usize, CjkRunBreak)> = Vec::new();
        let mut prev = 0usize;
        let total_breaks = out.len();
        for idx in 0..=total_breaks {
            let next = out.get(idx).map_or(run.len(), |&(o, _)| o);
            if let Some(chunk) = run.get(prev..next)
                && chunk.len() > 8
                && ts.measure(chunk, style_id) > line_width * 0.92
            {
                let mut acc_w = 0.0f64;
                let max_piece = (line_width * 0.45).max(36.0);
                let mut since_break = 0usize;
                let mut prev_ch: Option<char> = None;
                for (rel_off, ch) in chunk.char_indices() {
                    let mut buf = [0u8; 4];
                    let cw = ts.measure(ch.encode_utf8(&mut buf), style_id);
                    if since_break >= 3
                        && acc_w + cw > max_piece
                        && prev_ch.is_some_and(char::is_alphabetic)
                        && ch.is_alphabetic()
                        && chunk.get(rel_off..).is_some_and(|t| t.chars().count() >= 3)
                    {
                        extra.push((prev + rel_off, CjkRunBreak::EmergencyHyphen));
                        acc_w = cw;
                        since_break = 1;
                    } else {
                        acc_w += cw;
                        since_break += 1;
                    }
                    prev_ch = Some(ch);
                }
            }
            prev = next;
        }
        if !extra.is_empty() {
            out.extend(extra);
            out.sort_by_key(|&(off, _)| off);
            out.dedup_by_key(|(off, _)| *off);
        }
    }

    out
}

fn emit_cjk_transition(
    items: &mut Vec<KpItem>,
    prev_side: Option<BoundarySide>,
    next_side: BoundarySide,
    pending_space: &mut Option<StyleId>,
    pending_soft: &mut bool,
    config: BreakConfig,
    ts: &mut Typeset,
) {
    if let Some(space_style) = pending_space.take() {
        push_space_glue(items, space_style, ts);
        *pending_soft = false;
        return;
    }
    let Some(prev) = prev_side else {
        *pending_soft = false;
        return;
    };
    let mut trans = cjk::pair_transition(
        prev,
        next_side,
        config.autospace,
        config.spacing_trim,
        config.line_break,
        config.word_break,
    );
    // Honor OpenType `GPOS` `chws` pair adjustments when both glyphs are
    // fullwidth punctuation and the active face defines `chws` for the pair.
    if config.spacing_trim.enabled()
        && prev.class.is_fullwidth_punct()
        && next_side.class.is_fullwidth_punct()
        && let Some(ref mut g) = trans.glue
        && g.kind == CjkGlueKind::PunctCompressed
        && let Some(chws_em) = ts.fonts_mut().pair_chws_em(
            prev.ch,
            next_side.ch,
            super::font::Font::REGULAR,
            cjk::is_shared_cjk_punct(prev.ch),
        )
        && chws_em < 0.0
    {
        let em = prev.size.max(next_side.size);
        let desired_trim = (-chws_em * em).clamp(0.0, 0.50 * em);
        let current_trim = (prev.trim + next_side.trim - g.width).max(0.0);
        if (desired_trim - current_trim).abs() > 0.05 {
            g.width = (prev.trim + next_side.trim - desired_trim).max(0.0);
        }
    }
    if !trans.breakable {
        if let Some(g) = trans.glue {
            items.push(KpItem::Penalty {
                width: 0.0,
                penalty: INF_PENALTY,
                flagged: false,
                auto_hyphen: false,
                insert_hyphen: None,
                hyphen_right_prot: 0.0,
            });
            items.push(KpItem::Glue {
                width: g.width,
                stretch: g.stretch,
                shrink: g.shrink,
                kind: GlueKind::Cjk(g.kind),
            });
        } else if *pending_soft && !prev.class.is_cjk() && !next_side.class.is_cjk() {
            let after_hyphen = matches!(prev.ch, '-' | '\u{2010}');
            items.push(KpItem::Penalty {
                width: 0.0,
                penalty: if after_hyphen {
                    EXPLICIT_HYPHEN_PENALTY
                } else {
                    SOFT_PENALTY
                },
                flagged: after_hyphen,
                auto_hyphen: false,
                insert_hyphen: None,
                hyphen_right_prot: 0.0,
            });
        }
    } else if let Some(g) = trans.glue {
        if trans.penalty > 0 {
            items.push(KpItem::Penalty {
                width: 0.0,
                penalty: trans.penalty,
                flagged: false,
                auto_hyphen: false,
                insert_hyphen: None,
                hyphen_right_prot: 0.0,
            });
        }
        items.push(KpItem::Glue {
            width: g.width,
            stretch: g.stretch,
            shrink: g.shrink,
            kind: GlueKind::Cjk(g.kind),
        });
    } else if *pending_soft {
        let after_hyphen = matches!(prev.ch, '-' | '\u{2010}');
        items.push(KpItem::Penalty {
            width: 0.0,
            penalty: if after_hyphen {
                EXPLICIT_HYPHEN_PENALTY
            } else {
                SOFT_PENALTY
            },
            flagged: after_hyphen,
            auto_hyphen: false,
            insert_hyphen: None,
            hyphen_right_prot: 0.0,
        });
    }
    *pending_soft = false;
}

fn push_space_glue(items: &mut Vec<KpItem>, style: StyleId, ts: &mut Typeset) {
    let sw = ts.measure(" ", style);
    items.push(KpItem::Glue {
        width: sw,
        stretch: sw * 0.5,
        shrink: sw * (1.0 / 3.0),
        kind: GlueKind::WordSpace(style),
    });
}

fn push_text_box(
    items: &mut Vec<KpItem>,
    slice: &str,
    style: StyleId,
    expandable: bool,
    ts: &mut Typeset,
) {
    let w = ts.measure(slice, style);
    let left_prot = slice.chars().next().map_or(0.0, |c| {
        let factor = left_protrusion_factor(c);
        if factor > 0.0 {
            let mut buf = [0u8; 4];
            ts.measure(c.encode_utf8(&mut buf), style) * factor
        } else {
            0.0
        }
    });
    let right_prot = slice.chars().next_back().map_or(0.0, |c| {
        let factor = right_protrusion_factor(c);
        if factor > 0.0 {
            let mut buf = [0u8; 4];
            ts.measure(c.encode_utf8(&mut buf), style) * factor
        } else {
            0.0
        }
    });
    items.push(KpItem::Box {
        width: w,
        expandable_width: if expandable { w } else { 0.0 },
        payload: BoxPayload::Text {
            text: slice.to_owned(),
            style,
            expandable,
            left_prot,
            right_prot,
            raw_width: w,
            lead_shift: 0.0,
            prefer_cjk_font: false,
        },
    });
}

/// Returns the left protrusion in points of the line beginning at `start`,
/// clamped to the available physical left margin.
fn line_left_protrusion(items: &[KpItem], start: usize, config: BreakConfig) -> f64 {
    if !config.protrusion || !matches!(config.align, Align::Left | Align::Justify) {
        return 0.0;
    }
    let max_left = config.max_left_protrusion.max(0.0);
    if max_left <= 0.0 {
        return 0.0;
    }
    match items.get(start) {
        Some(KpItem::Box {
            payload: BoxPayload::Text { left_prot, .. },
            ..
        }) => left_prot.min(max_left),
        _ => 0.0,
    }
}

/// Returns the right protrusion in points of a line ending at break index `b`,
/// clamped to the available physical right margin.
fn line_right_protrusion(
    items: &[KpItem],
    prefix: &Prefix,
    start: usize,
    b: usize,
    is_final: bool,
    config: BreakConfig,
) -> f64 {
    if !config.protrusion || is_final || !matches!(config.align, Align::Justify | Align::Right) {
        return 0.0;
    }
    let max_right = config.max_right_protrusion.max(0.0);
    if max_right <= 0.0 {
        return 0.0;
    }
    if let Some(KpItem::Penalty {
        insert_hyphen: Some(_),
        hyphen_right_prot,
        ..
    }) = items.get(b)
    {
        return hyphen_right_prot.min(max_right);
    }
    if let Some(idx) = prefix
        .prev_box
        .get(b.min(items.len()))
        .copied()
        .flatten()
        .filter(|&idx| idx >= start)
        && let Some(KpItem::Box {
            payload: BoxPayload::Text { right_prot, .. },
            ..
        }) = items.get(idx)
    {
        return right_prot.min(max_right);
    }
    0.0
}

/// Returns `true` when the final line `items[start..end]` of a multi-line CJK
/// paragraph contains only a single content character (ignoring punctuation and
/// trailing superscript note markers such as `件。¹`).
fn is_cjk_widow_last_line(items: &[KpItem], start: usize, end: usize, base_size: f64) -> bool {
    let mut content_chars = 0usize;
    let mut saw_cjk_or_punct = false;
    for item in items.get(start..end).unwrap_or_default() {
        let KpItem::Box { width, payload, .. } = item else {
            continue;
        };
        match payload {
            BoxPayload::Text { text, .. } => {
                // Skip trailing tiny superscript footnote markers like `1` or `a`
                // after a CJK sentence stop (`件。¹`).
                if saw_cjk_or_punct
                    && *width < base_size * 0.72
                    && text.chars().all(|c| c.is_ascii_digit())
                {
                    continue;
                }
                for c in text.chars() {
                    if c.is_whitespace() {
                        continue;
                    }
                    let class = cjk::classify_char(c);
                    if class.is_fullwidth_punct() || c.is_ascii_punctuation() {
                        saw_cjk_or_punct = true;
                        continue;
                    }
                    saw_cjk_or_punct = true;
                    content_chars += 1;
                    if content_chars >= 2 {
                        return false;
                    }
                }
            }
            BoxPayload::Ruby(ruby) => {
                content_chars += ruby.base.chars().count().max(1);
                if content_chars >= 2 {
                    return false;
                }
            }
            BoxPayload::Image { .. } | BoxPayload::Math { .. } | BoxPayload::Checkbox(..) => {
                return false;
            }
        }
    }
    content_chars == 1
}

/// Maps an adjustment ratio `r` to its Knuth–Plass fitness class (`0..=3`).
fn fitness_class(r: f64) -> u8 {
    if r < -0.5 {
        0
    } else if r <= 0.5 {
        1
    } else if r <= 1.0 {
        2
    } else {
        3
    }
}

/// Core Knuth–Plass dynamic-programming solver.
///
/// Returns the ordered list of break indices in `items` (ending with the
/// finishing forced break `items.len() - 1`), or `None` if no feasible break
/// sequence exists under `(allow_auto, max_r, emergency_stretch)` or if
/// `work_budget` is exhausted.
#[expect(
    clippy::too_many_arguments,
    reason = "Knuth-Plass DP pass needs items, prefix sums, config, mode, tolerances, and work budget"
)]
fn solve_dp(
    items: &[KpItem],
    prefix: &Prefix,
    config: BreakConfig,
    has_cjk_items: bool,
    allow_auto: bool,
    max_r: f64,
    emergency_stretch: f64,
    work_budget: &mut usize,
) -> Option<Vec<usize>> {
    let first_start = prefix.next_box.first().copied().unwrap_or(items.len());
    if first_start >= items.len() {
        return None;
    }

    let mut nodes: Vec<Node> = Vec::with_capacity(items.len().min(1024) + 16);
    nodes.push(Node {
        pos: 0,
        next_start: first_start,
        start_w: prefix.w.get(first_start).copied().unwrap_or(0.0),
        start_y: prefix.y.get(first_start).copied().unwrap_or(0.0),
        start_z: prefix.z.get(first_start).copied().unwrap_or(0.0),
        start_exp: prefix.exp.get(first_start).copied().unwrap_or(0.0),
        next_left_prot: line_left_protrusion(items, first_start, config),
        fitness: 1,
        flagged: false,
        demerits: 0.0,
        prev: None,
        line_no: 0,
    });
    let mut active: Vec<usize> = vec![0];
    let mut next_active: Vec<usize> = Vec::new();
    let max_right_prot_slack = if config.protrusion {
        config.base_size.min(config.max_right_protrusion.max(0.0))
    } else {
        0.0
    };
    let allow_exp_stretch = !has_cjk_items && config.expansion && config.align == Align::Justify;
    let allow_exp_shrink = allow_exp_stretch;
    let ragged_slack_body = (3.0 * config.base_size).max(config.width * 0.25) + emergency_stretch;

    for b in 0..items.len() {
        // Determine whether item `b` is a legal break point.
        let (pen_w, penalty, flagged) = match items[b] {
            KpItem::Box { .. } => continue,
            KpItem::Glue { .. } => {
                // Legal break at glue only if immediately preceded by a box.
                if b == 0 || !matches!(items[b - 1], KpItem::Box { .. }) {
                    continue;
                }
                (0.0, 0, false)
            }
            KpItem::Penalty {
                width,
                penalty,
                flagged,
                auto_hyphen,
                ..
            } => {
                if penalty >= INF_PENALTY || (auto_hyphen && !allow_auto) {
                    continue;
                }
                (width, penalty, flagged)
            }
        };

        let is_final = penalty <= NEG_INF_PENALTY;
        let b_w = prefix.w.get(b).copied().unwrap_or(0.0) + pen_w;
        let b_y = prefix.y.get(b).copied().unwrap_or(0.0);
        let b_z = prefix.z.get(b).copied().unwrap_or(0.0);
        let b_exp = prefix.exp.get(b).copied().unwrap_or(0.0);
        let all_active_started = active
            .last()
            .and_then(|&idx| nodes.get(idx))
            .is_some_and(|n| n.next_start <= b && n.next_start < items.len());
        // Best candidate predecessor for each of the 4 fitness classes.
        let mut best: [Option<(usize, f64)>; 4] = [None; 4];
        next_active.clear();

        for (pos_in_active, &a_idx) in active.iter().enumerate() {
            if *work_budget == 0 {
                return None;
            }
            *work_budget -= 1;

            let Some(&a) = nodes.get(a_idx) else {
                continue;
            };
            let start = a.next_start;
            if start >= items.len() || b < start {
                continue;
            }

            let actual_w = b_w - a.start_w;
            let y = b_y - a.start_y;
            let exp_w = b_exp - a.start_exp;
            let exp_budget_stretch = if allow_exp_stretch {
                MAX_EXPANSION * exp_w
            } else {
                0.0
            };

            // Monotonicity early-break: `active` is ordered by ascending
            // `next_start`, so `actual_w`, `y`, and `exp_w` are monotonically
            // non-increasing along `active`. Once a body line (`line_no > 0`)
            // cannot reach `config.width` even at `max_r`, every later active
            // node is also strictly too short and cannot be feasible or overfull.
            if !is_final && a.line_no > 0 && all_active_started {
                let max_stretch = if config.align == Align::Justify {
                    (y + exp_budget_stretch + emergency_stretch) * max_r
                } else {
                    ragged_slack_body * max_r
                };
                if actual_w + max_stretch < config.width - 0.01 {
                    next_active.extend_from_slice(&active[pos_in_active..]);
                    break;
                }
            }

            let z = b_z - a.start_z;
            let right_prot = line_right_protrusion(items, prefix, start, b, is_final, config);
            let line_w = if a.line_no == 0 && config.text_indent > 0.0 {
                (config.width - config.text_indent).max(1.0)
            } else {
                config.width
            };
            let left_prot = if a.line_no == 0 && config.text_indent > 0.0 {
                0.0
            } else {
                a.next_left_prot
            };
            let target_w = line_w + left_prot + right_prot;

            let exp_budget_shrink = if allow_exp_shrink {
                MAX_EXPANSION * exp_w
            } else {
                0.0
            };

            let r = if is_final {
                // Final un-justified line is always rendered unshrunk/flush-left;
                // never accept a line wider than `target_w`.
                if actual_w <= target_w + 0.01 {
                    0.0
                } else {
                    -INF_RATIO
                }
            } else if config.align == Align::Justify {
                if actual_w < target_w {
                    let avail_stretch = y + exp_budget_stretch + emergency_stretch;
                    if avail_stretch > 1e-6 {
                        (target_w - actual_w) / avail_stretch
                    } else {
                        INF_RATIO
                    }
                } else if actual_w > target_w {
                    let avail_shrink = z + exp_budget_shrink;
                    if avail_shrink > 1e-6 {
                        (target_w - actual_w) / avail_shrink
                    } else {
                        -INF_RATIO
                    }
                } else {
                    0.0
                }
            } else {
                // Ragged-right / center / right: never compress spaces past width;
                // penalize short lines smoothly via ragged slack.
                if actual_w > target_w + 0.01 {
                    -INF_RATIO
                } else {
                    let ragged_slack =
                        (3.0 * config.base_size).max(line_w * 0.25) + emergency_stretch;
                    (target_w - actual_w) / ragged_slack
                }
            };

            // Keep active node alive unless it is irreversibly overfull (even
            // allowing for right-margin protrusion at a future break) or we
            // hit a forced break.
            let shrink_allowance = if config.align == Align::Justify {
                z + exp_budget_shrink
            } else {
                0.0
            };
            let overfull_beyond_slack =
                actual_w - shrink_allowance > line_w + left_prot + max_right_prot_slack + 0.01;
            if !is_final && !overfull_beyond_slack {
                next_active.push(a_idx);
            }

            if r >= -1.0 && r <= max_r {
                let badness = (100.0 * r.abs().powi(3)).min(10_000.0);
                let pen = f64::from(penalty);
                let mut demerits = if penalty >= 0 {
                    (LINE_PENALTY + badness + pen).powi(2)
                } else if penalty > NEG_INF_PENALTY {
                    (LINE_PENALTY + badness).powi(2) - pen * pen
                } else {
                    (LINE_PENALTY + badness).powi(2)
                };
                if a.flagged && flagged {
                    demerits += FLAGGED_DEMERITS;
                }
                let class = fitness_class(r);
                if a.line_no > 0 && (i32::from(a.fitness) - i32::from(class)).abs() > 1 {
                    demerits += FITNESS_DEMERITS;
                }
                if has_cjk_items
                    && is_final
                    && a.line_no > 0
                    && is_cjk_widow_last_line(items, start, b, config.base_size)
                {
                    // JLReq §3.9 / CLReq §3.4.3: strongly discourage leaving a
                    // lone single CJK character (+ punctuation/note marker) on
                    // the final line of a multi-line paragraph.
                    demerits += 200_000.0;
                }
                let total = a.demerits + demerits;
                let slot = &mut best[usize::from(class)];
                if slot.is_none_or(|(_, prev_best)| total < prev_best) {
                    *slot = Some((a_idx, total));
                }
            }
        }

        // Insert up to 4 best nodes (one per fitness class) at break `b`.
        let next_start = prefix
            .next_box
            .get((b + 1).min(items.len()))
            .copied()
            .unwrap_or(items.len());
        let next_start_w = prefix.w.get(next_start).copied().unwrap_or(0.0);
        let next_start_y = prefix.y.get(next_start).copied().unwrap_or(0.0);
        let next_start_z = prefix.z.get(next_start).copied().unwrap_or(0.0);
        let next_start_exp = prefix.exp.get(next_start).copied().unwrap_or(0.0);
        let next_left_prot = line_left_protrusion(items, next_start, config);
        for (class, candidate) in best.into_iter().enumerate() {
            if let Some((prev_idx, total_demerits)) = candidate {
                let new_idx = nodes.len();
                let prev_line_no = nodes.get(prev_idx).map_or(0, |n| n.line_no);
                nodes.push(Node {
                    pos: b,
                    next_start,
                    start_w: next_start_w,
                    start_y: next_start_y,
                    start_z: next_start_z,
                    start_exp: next_start_exp,
                    next_left_prot,
                    fitness: class as u8,
                    flagged,
                    demerits: total_demerits,
                    prev: Some(prev_idx),
                    line_no: prev_line_no + 1,
                });
                next_active.push(new_idx);
            }
        }

        std::mem::swap(&mut active, &mut next_active);
        if active.is_empty() {
            return None;
        }
    }

    // Pick minimum-demerit path ending at the final forced break.
    let final_pos = items.len().saturating_sub(1);
    let best_end = active
        .iter()
        .copied()
        .filter(|&idx| nodes.get(idx).is_some_and(|n| n.pos == final_pos))
        .min_by(|&a, &b| {
            let da = nodes.get(a).map_or(f64::INFINITY, |n| n.demerits);
            let db = nodes.get(b).map_or(f64::INFINITY, |n| n.demerits);
            da.total_cmp(&db)
        })?;

    let mut breaks = Vec::new();
    let mut cur = Some(best_end);
    while let Some(idx) = cur {
        let Some(&node) = nodes.get(idx) else {
            break;
        };
        if node.line_no > 0 {
            breaks.push(node.pos);
        }
        cur = node.prev;
    }
    breaks.reverse();
    Some(breaks)
}

/// Converts the chosen Knuth–Plass break indices into rendered [`Line`]s with
/// exact interword justification, optical margin alignment, and bounded `Tz`.
fn build_lines(
    items: &[KpItem],
    prefix: &Prefix,
    breaks: &[usize],
    anchors: &[(usize, String)],
    config: BreakConfig,
    has_rtl: bool,
    ts: &mut Typeset,
) -> Vec<Line> {
    let mut lines = Vec::with_capacity(breaks.len());
    let mut line_start_search = 0usize;
    let mut anchor_cursor = 0usize;

    for (line_idx, &brk) in breaks.iter().enumerate() {
        let is_final = line_idx + 1 == breaks.len();
        let start = prefix
            .next_box
            .get(line_start_search.min(items.len()))
            .copied()
            .unwrap_or(items.len());
        line_start_search = brk + 1;

        let mut line = Line::default();
        // Attach any anchors whose item index falls before this break.
        while let Some((idx, name)) = anchors.get(anchor_cursor) {
            if *idx > brk && !is_final {
                break;
            }
            line.anchors.push(name.clone());
            anchor_cursor += 1;
        }
        if start >= items.len() || brk < start {
            if !line.anchors.is_empty() {
                lines.push(line);
            }
            continue;
        }

        // Trim trailing glue/penalties before `brk`.
        let mut end = brk;
        while end > start
            && matches!(
                items.get(end - 1),
                Some(KpItem::Glue { .. } | KpItem::Penalty { .. })
            )
        {
            end -= 1;
        }

        let insert_hyphen = match items.get(brk) {
            Some(KpItem::Penalty {
                insert_hyphen: Some(style),
                ..
            }) => Some(*style),
            _ => None,
        };
        line.join_without_space =
            !is_final && matches!(items.get(brk), Some(KpItem::Penalty { .. }));

        let indent = if line_idx == 0 {
            config.text_indent
        } else {
            0.0
        };
        let left_prot = if indent > 0.0 {
            0.0
        } else {
            line_left_protrusion(items, start, config)
        };
        let right_prot = line_right_protrusion(items, prefix, start, brk, is_final, config);
        let justify = config.align == Align::Justify && !is_final;
        let line_items = items.get(start..end).unwrap_or_default();

        if !justify {
            // Non-justified line (or flush-left final line): merge consecutive
            // same-style text runs cleanly via `Line::push`.
            for item in line_items {
                match item {
                    KpItem::Box { payload, width, .. } => {
                        push_payload(&mut line, payload, *width, ts);
                    }
                    KpItem::Glue {
                        kind: GlueKind::WordSpace(style),
                        ..
                    } => {
                        line.push(Seg::text(" ".to_owned(), *style, ts));
                    }
                    KpItem::Glue { .. } | KpItem::Penalty { .. } => {}
                }
            }
            if let Some(style) = insert_hyphen {
                line.push(Seg::discretionary_hyphen(style, ts));
            }
            // Re-measure merged text segments for exact width accounting.
            recompute_line_width(&mut line, ts);
            line.left_protrusion = left_prot;
            line.indent = indent;
            line.tz = 100.0;
            line.justified = false;
            lines.push(line);
            continue;
        }

        // Justified non-final line:
        // 1. Collect runs, merging adjacent same-style non-space text fragments
        //    (e.g. unsplit hyphenation syllables) into whole words.
        let mut raw_segs: Vec<(Seg, bool)> = Vec::new(); // (seg, is_space)
        for item in line_items {
            match item {
                KpItem::Box { payload, width, .. } => {
                    push_justified_payload(&mut raw_segs, payload, *width);
                }
                KpItem::Glue {
                    kind: GlueKind::WordSpace(style),
                    ..
                } => {
                    let sw = ts.measure(" ", *style);
                    raw_segs.push((
                        Seg {
                            text: " ".to_owned(),
                            style: *style,
                            width: sw,
                            raw_width: sw,
                            lead_shift: 0.0,
                            extra_advance: 0.0,
                            expandable: !ts.style(*style).mono,
                            boxed: None,
                            discretionary_hyphen: false,
                            prefer_cjk_font: false,
                        },
                        true,
                    ));
                }
                KpItem::Glue { .. } | KpItem::Penalty { .. } => {}
            }
        }
        if let Some(style) = insert_hyphen {
            raw_segs.push((Seg::discretionary_hyphen(style, ts), false));
        }

        // Optionally fold each space onto the end of its preceding same-style
        // non-RTL text segment to halve PDF text objects while preserving exact
        // `ToUnicode` spaces and continuous link/underline hitboxes.
        let mut segs: Vec<(Seg, bool, f64)> = Vec::with_capacity(raw_segs.len());
        // tuple: (seg, has_adjustable_space, base_space_width)
        for (mut seg, is_space) in raw_segs {
            if seg.boxed.is_none() {
                seg.width = ts.measure(&seg.text, seg.style);
                seg.raw_width = seg.width;
            }
            if is_space {
                let base_sw = seg.width;
                if !has_rtl
                    && let Some((prev, prev_has_space, _)) = segs.last_mut()
                    && !*prev_has_space
                    && prev.boxed.is_none()
                    && prev.style == seg.style
                    && prev.expandable == seg.expandable
                {
                    prev.text.push(' ');
                    prev.width = ts.measure(&prev.text, prev.style);
                    prev.raw_width = prev.width;
                    *prev_has_space = true;
                    // Store natural space width as proportional weight.
                    if let Some((_, _, weight)) = segs.last_mut() {
                        *weight = base_sw;
                    }
                    continue;
                }
                segs.push((seg, true, base_sw));
            } else {
                segs.push((seg, false, 0.0));
            }
        }

        let space_weight_total: f64 = segs
            .iter()
            .filter(|(_, has_sp, _)| *has_sp)
            .map(|(_, _, sw)| *sw)
            .sum();
        let w_exp: f64 = segs
            .iter()
            .filter(|(s, _, _)| s.boxed.is_none() && s.expandable)
            .map(|(s, _, _)| s.width)
            .sum();
        let w_fixed: f64 = segs
            .iter()
            .filter(|(s, _, _)| s.boxed.is_some() || !s.expandable)
            .map(|(s, _, _)| s.width)
            .sum();
        let natural_w = w_exp + w_fixed;
        let target_w = (config.width - indent).max(1.0) + left_prot + right_prot;
        let delta = target_w - natural_w;

        // Compute bounded horizontal glyph expansion `Tz` (strictly 98.0..=102.0).
        let tz = if config.expansion && w_exp > 1.0 && delta.abs() > 0.25 {
            let desired_tz_delta = if space_weight_total > 0.0 {
                let share = delta * 0.30;
                let excess = if delta > 0.0 {
                    (delta - 0.35 * space_weight_total).max(0.0)
                } else {
                    (delta + 0.25 * space_weight_total).min(0.0)
                };
                if excess.abs() > share.abs() {
                    excess
                } else {
                    share
                }
            } else if delta < 0.0 {
                // Single unspaced long box slightly overfull: gentle compression only.
                delta
            } else {
                0.0
            };
            let raw = 100.0 * (1.0 + desired_tz_delta / w_exp);
            let rounded = (raw.clamp(MIN_TZ, MAX_TZ) * 100.0).round() / 100.0;
            if (rounded - 100.0).abs() < 0.05 {
                100.0
            } else {
                rounded
            }
        } else {
            100.0
        };

        let tz_factor = tz / 100.0;
        let scaled_natural_w = w_exp * tz_factor + w_fixed;
        let rem_delta = target_w - scaled_natural_w;

        if space_weight_total > 1e-6 {
            for (seg, has_sp, sw) in &mut segs {
                if *has_sp {
                    seg.extra_advance = rem_delta * (*sw / space_weight_total);
                }
            }
            line.justified = true;
            line.width = target_w;
        } else {
            // No interword space on this line: render flush-left (with bounded Tz if shrunk).
            line.justified = false;
            line.width = scaled_natural_w;
        }

        line.left_protrusion = left_prot;
        line.indent = indent;
        line.tz = tz;
        line.segs = segs.into_iter().map(|(seg, _, _)| seg).collect();
        lines.push(line);
    }

    lines
}

/// One glue slot attached to the trailing edge of a segment in [`build_lines_cjk`].
#[derive(Clone, Copy)]
struct CjkLineGlue {
    natural: f64,
    stretch: f64,
    shrink: f64,
    kind: GlueKind,
}

/// Converts Knuth–Plass break indices of a CJK-bearing paragraph into [`Line`]s
/// with exact autospace, adjacent punctuation compression, line-edge trimming,
/// and CLReq §3.4.2 / JLReq §3.8.2–3.8.3 / KLReq §2.6 priority-tiered
/// justification.
fn build_lines_cjk(
    items: &mut [KpItem],
    prefix: &Prefix,
    breaks: &[usize],
    anchors: &[(usize, String)],
    config: BreakConfig,
    _has_rtl: bool,
    ts: &mut Typeset,
) -> Vec<Line> {
    let mut lines = Vec::with_capacity(breaks.len());
    let mut line_start_search = 0usize;
    let mut anchor_cursor = 0usize;

    for (line_idx, &brk) in breaks.iter().enumerate() {
        let is_final = line_idx + 1 == breaks.len();
        let start = prefix
            .next_box
            .get(line_start_search.min(items.len()))
            .copied()
            .unwrap_or(items.len());
        line_start_search = brk + 1;

        let mut line = Line::default();
        while let Some((idx, name)) = anchors.get(anchor_cursor) {
            if *idx > brk && !is_final {
                break;
            }
            line.anchors.push(name.clone());
            anchor_cursor += 1;
        }
        if start >= items.len() || brk < start {
            if !line.anchors.is_empty() {
                lines.push(line);
            }
            continue;
        }

        let mut end = brk;
        while end > start
            && matches!(
                items.get(end - 1),
                Some(KpItem::Glue { .. } | KpItem::Penalty { .. })
            )
        {
            end -= 1;
        }

        let insert_hyphen = match items.get(brk) {
            Some(KpItem::Penalty {
                insert_hyphen: Some(style),
                ..
            }) => Some(*style),
            _ => None,
        };
        line.join_without_space = !is_final
            && matches!(
                items.get(brk),
                Some(
                    KpItem::Penalty { .. }
                        | KpItem::Glue {
                            kind: GlueKind::Cjk(_),
                            ..
                        }
                )
            );

        let indent = if line_idx == 0 {
            config.text_indent
        } else {
            0.0
        };
        let left_prot = if indent > 0.0 {
            0.0
        } else {
            line_left_protrusion(items, start, config)
        };
        let right_prot = line_right_protrusion(items, prefix, start, brk, is_final, config);
        let justify = config.align == Align::Justify && !is_final;
        let line_items = items.get_mut(start..end).unwrap_or_default();

        // Collect every box and its following glue slot on this line.
        let mut entries: Vec<(Seg, Option<CjkLineGlue>)> = Vec::with_capacity(line_items.len());
        for item in line_items {
            match item {
                KpItem::Box { payload, width, .. } => {
                    entries.push((payload_to_seg_take(payload, *width, ts), None));
                }
                KpItem::Glue {
                    width,
                    stretch,
                    shrink,
                    kind,
                } => match *kind {
                    GlueKind::WordSpace(style) => {
                        let sw = ts.measure(" ", style);
                        entries.push((
                            Seg {
                                text: " ".to_owned(),
                                style,
                                width: sw,
                                raw_width: sw,
                                lead_shift: 0.0,
                                extra_advance: 0.0,
                                expandable: !ts.style(style).mono,
                                boxed: None,
                                discretionary_hyphen: false,
                                prefer_cjk_font: false,
                            },
                            Some(CjkLineGlue {
                                natural: 0.0,
                                stretch: *stretch,
                                shrink: *shrink,
                                kind: GlueKind::WordSpace(style),
                            }),
                        ));
                    }
                    GlueKind::Cjk(ck) => {
                        if let Some((_, slot)) = entries.last_mut() {
                            match slot {
                                Some(existing) => {
                                    existing.natural += *width;
                                    existing.stretch += *stretch;
                                    existing.shrink += *shrink;
                                }
                                None => {
                                    *slot = Some(CjkLineGlue {
                                        natural: *width,
                                        stretch: *stretch,
                                        shrink: *shrink,
                                        kind: GlueKind::Cjk(ck),
                                    });
                                }
                            }
                        }
                    }
                    GlueKind::Finishing => {}
                },
                KpItem::Penalty { .. } => {}
            }
        }
        if let Some(style) = insert_hyphen {
            entries.push((Seg::discretionary_hyphen(style, ts), None));
        }

        // Never let ruby overhang past the left or right edge of a line.
        if let Some((first_seg, _)) = entries.first_mut()
            && let Some(SegBox::Ruby(ruby)) = first_seg.boxed.as_mut()
            && ruby.left_overhang > 0.0
        {
            let restored = ruby.left_overhang;
            ruby.left_overhang = 0.0;
            ruby.width += restored;
            first_seg.width = ruby.width;
            first_seg.raw_width = ruby.width;
        }
        if let Some((last_seg, _)) = entries.last_mut()
            && let Some(SegBox::Ruby(ruby)) = last_seg.boxed.as_mut()
            && ruby.right_overhang > 0.0
        {
            let restored = ruby.right_overhang;
            ruby.right_overhang = 0.0;
            ruby.width += restored;
            last_seg.width = ruby.width;
            last_seg.raw_width = ruby.width;
        }

        if !justify {
            for (mut seg, glue) in entries {
                if let Some(g) = glue {
                    seg.extra_advance += g.natural;
                }
                push_cjk_seg(&mut line, seg, ts);
            }
            line.has_cjk_spacing = true;
            line.width = line.segs.iter().map(|s| s.width + s.extra_advance).sum();
            line.left_protrusion = left_prot;
            line.indent = indent;
            line.tz = 100.0;
            line.justified = false;
            lines.push(line);
            continue;
        }

        let target_w = (config.width - indent).max(1.0) + left_prot + right_prot;
        let w_exp: f64 = entries
            .iter()
            .filter(|(s, _)| s.boxed.is_none() && s.expandable)
            .map(|(s, _)| s.width)
            .sum();
        let w_fixed: f64 = entries
            .iter()
            .filter(|(s, _)| s.boxed.is_some() || !s.expandable)
            .map(|(s, _)| s.width)
            .sum();
        let glue_natural: f64 = entries
            .iter()
            .filter_map(|(_, g)| *g)
            .map(|g| g.natural)
            .sum();
        let total_stretch: f64 = entries
            .iter()
            .filter_map(|(_, g)| *g)
            .map(|g| g.stretch)
            .sum();
        let total_shrink: f64 = entries
            .iter()
            .filter_map(|(_, g)| *g)
            .map(|g| g.shrink)
            .sum();
        let natural_w = w_exp + w_fixed + glue_natural;
        let delta = target_w - natural_w;

        // Avoid distorting square CJK glyphs whenever glues can absorb `delta`.
        // Fall back to bounded Tz compression (98..=100) only when an overfull
        // line exceeds all available glue shrink.
        let tz = if config.expansion && w_exp > 1.0 && delta < -total_shrink - 0.01 {
            let need_compress = delta + total_shrink;
            let raw = 100.0 * (1.0 + need_compress / w_exp);
            let rounded = (raw.clamp(MIN_TZ, 100.0) * 100.0).round() / 100.0;
            if (rounded - 100.0).abs() < 0.05 {
                100.0
            } else {
                rounded
            }
        } else {
            100.0
        };
        let tz_factor = tz / 100.0;
        let scaled_natural_w = w_exp * tz_factor + w_fixed + glue_natural;
        let mut rem = target_w - scaled_natural_w;

        let mut adjusts = vec![0.0f64; entries.len()];
        let mut force_ragged = false;
        let has_elastic = (rem > 0.0 && total_stretch > 1e-6)
            || (rem < 0.0 && total_shrink > 1e-6)
            || rem.abs() <= 1e-6;
        let has_hangul = entries.iter().any(|(seg, _)| {
            seg.text
                .chars()
                .any(|c| cjk::classify_char(c) == CjkClass::Hangul)
        });
        let has_word_space = entries.iter().any(|(_, g)| {
            matches!(
                g,
                Some(CjkLineGlue {
                    kind: GlueKind::WordSpace(_),
                    ..
                })
            )
        });

        if rem > 1e-6 && total_stretch > 1e-6 {
            if has_hangul {
                // KLReq §2.6 + verified xeCJK/Word behavior for Korean:
                // 1. Word spaces absorb justification slack first (up to 2x stretch).
                // 2. Hangul syllables accept at most 0.03 em extra spacing.
                // 3. Remaining slack goes to word spaces up to 4x stretch.
                // 4. If an abnormally short line still exceeds those limits,
                //    set that line flush-left rather than letter-spacing Hangul.
                let syl_cap = 0.03 * config.base_size;
                if has_word_space {
                    distribute_scaled_tier(&entries, &mut adjusts, &mut rem, 2.0, |k| {
                        matches!(
                            k,
                            GlueKind::WordSpace(_)
                                | GlueKind::Cjk(
                                    CjkGlueKind::PunctOuter | CjkGlueKind::PunctCompressed
                                )
                        )
                    });
                }
                if rem > 1e-6 {
                    distribute_capped_tier(&entries, &mut adjusts, &mut rem, syl_cap, |k| {
                        matches!(
                            k,
                            GlueKind::Cjk(CjkGlueKind::InterChar | CjkGlueKind::Autospace)
                        )
                    });
                }
                if rem > 1e-6 && has_word_space {
                    distribute_scaled_tier(&entries, &mut adjusts, &mut rem, 2.0, |k| {
                        matches!(k, GlueKind::WordSpace(_))
                    });
                }
                if rem > 0.5 {
                    adjusts.fill(0.0);
                    force_ragged = true;
                }
            } else {
                // Match xeCJK: spread positive justification slack evenly across
                // all inter-character, autospace, word-space, and punctuation glues
                // proportionally so single commas and stops (`，`, `。`, `、`) do
                // not open wide holes while ideograph gaps stay unstretched.
                distribute_glue_tier(&entries, &mut adjusts, &mut rem, true, |k| {
                    matches!(
                        k,
                        GlueKind::Cjk(
                            CjkGlueKind::InterChar
                                | CjkGlueKind::Autospace
                                | CjkGlueKind::PunctOuter
                                | CjkGlueKind::PunctCompressed
                        ) | GlueKind::WordSpace(_)
                    )
                });
                // Overflow beyond r = 1.0: distribute proportionally across all stretchable glues.
                if rem > 1e-6 {
                    let scale = rem / total_stretch;
                    for ((_, g), adj) in entries.iter().zip(&mut adjusts) {
                        if let Some(g) = g
                            && g.stretch > 0.0
                        {
                            *adj += g.stretch * scale;
                        }
                    }
                }
            }
        } else if rem < -1e-6 && total_shrink > 1e-6 {
            // Tier 1: outer and compressed fullwidth punctuation spaces shrink first (JLReq §3.8.2).
            distribute_glue_tier(&entries, &mut adjusts, &mut rem, false, |k| {
                matches!(
                    k,
                    GlueKind::Cjk(CjkGlueKind::PunctOuter | CjkGlueKind::PunctCompressed)
                )
            });
            // Tier 2: word spaces and CJK–Latin autospace.
            distribute_glue_tier(&entries, &mut adjusts, &mut rem, false, |k| {
                matches!(
                    k,
                    GlueKind::WordSpace(_) | GlueKind::Cjk(CjkGlueKind::Autospace)
                )
            });
            // Tier 3: inter-character CJK glue.
            distribute_glue_tier(&entries, &mut adjusts, &mut rem, false, |k| {
                matches!(k, GlueKind::Cjk(CjkGlueKind::InterChar))
            });
            if rem < -1e-6 {
                let scale = rem / total_shrink;
                for ((_, g), adj) in entries.iter().zip(&mut adjusts) {
                    if let Some(g) = g
                        && g.shrink > 0.0
                    {
                        *adj += g.shrink * scale;
                    }
                }
            }
        }

        for ((mut seg, glue), adj) in entries.into_iter().zip(adjusts) {
            if let Some(g) = glue {
                seg.extra_advance += g.natural + adj;
            }
            push_cjk_seg(&mut line, seg, ts);
        }

        line.justified = has_elastic && !force_ragged;
        line.has_cjk_spacing = true;
        line.left_protrusion = left_prot;
        line.indent = indent;
        line.tz = if force_ragged { 100.0 } else { tz };
        line.width = if has_elastic && !force_ragged {
            target_w
        } else {
            scaled_natural_w
        };
        lines.push(line);
    }

    lines
}

/// Pushes one segment onto a CJK line, merging it with the preceding segment
/// only when the seam pair `(last_char, first_char)` has zero pairwise kerning.
/// This prevents GPOS kana kerning in CFF fonts (such as Hiragino Mincho ProN)
/// from silently shrinking a merged run after Knuth-Plass computed line widths
/// and leaving a phantom gap before a following punctuation mark.
fn push_cjk_seg(line: &mut Line, seg: Seg, ts: &mut Typeset) {
    if let Some(last) = line.segs.last()
        && last.style == seg.style
        && last.boxed.is_none()
        && seg.boxed.is_none()
        && !last.discretionary_hyphen
        && !seg.discretionary_hyphen
        && last.extra_advance == 0.0
        && seg.extra_advance == 0.0
        && last.lead_shift == 0.0
        && seg.lead_shift == 0.0
        && (last.raw_width - last.width).abs() < 1e-6
        && (seg.raw_width - seg.width).abs() < 1e-6
        && last.expandable == seg.expandable
        && last.prefer_cjk_font == seg.prefer_cjk_font
        && let (Some(a), Some(b)) = (last.text.chars().next_back(), seg.text.chars().next())
    {
        let (font, family) = (ts.style(seg.style).font(), ts.style(seg.style).family);
        if ts
            .fonts_mut()
            .pair_has_zero_kern_in_family(a, b, font, seg.prefer_cjk_font, family)
        {
            line.push(seg);
            return;
        }
    }
    line.width += seg.width + seg.extra_advance;
    line.segs.push(seg);
}

fn distribute_glue_tier(
    entries: &[(Seg, Option<CjkLineGlue>)],
    adjusts: &mut [f64],
    rem: &mut f64,
    stretch: bool,
    matches_kind: impl Fn(GlueKind) -> bool,
) {
    if rem.abs() <= 1e-9 {
        return;
    }
    let cap: f64 = entries
        .iter()
        .filter_map(|(_, g)| *g)
        .filter(|g| matches_kind(g.kind))
        .map(|g| if stretch { g.stretch } else { g.shrink })
        .sum();
    if cap <= 1e-9 {
        return;
    }
    let take = if stretch {
        (*rem).min(cap)
    } else {
        (*rem).max(-cap)
    };
    let ratio = take / cap;
    for ((_, g), adj) in entries.iter().zip(adjusts.iter_mut()) {
        if let Some(g) = g
            && matches_kind(g.kind)
        {
            let w = if stretch { g.stretch } else { g.shrink };
            if w > 0.0 {
                *adj += w * ratio;
            }
        }
    }
    *rem -= take;
}

/// Distributes positive slack proportionally across matching glues up to
/// `factor * g.stretch` per glue.
fn distribute_scaled_tier(
    entries: &[(Seg, Option<CjkLineGlue>)],
    adjusts: &mut [f64],
    rem: &mut f64,
    factor: f64,
    matches_kind: impl Fn(GlueKind) -> bool,
) {
    if *rem <= 1e-9 || factor <= 0.0 {
        return;
    }
    let cap: f64 = entries
        .iter()
        .filter_map(|(_, g)| *g)
        .filter(|g| matches_kind(g.kind))
        .map(|g| g.stretch * factor)
        .sum();
    if cap <= 1e-9 {
        return;
    }
    let take = (*rem).min(cap);
    let ratio = take / cap;
    for ((_, g), adj) in entries.iter().zip(adjusts.iter_mut()) {
        if let Some(g) = g
            && matches_kind(g.kind)
            && g.stretch > 0.0
        {
            *adj += g.stretch * factor * ratio;
        }
    }
    *rem -= take;
}

/// Distributes positive slack proportionally across matching glues, capping
/// each glue's contribution at `max_per_glue`.
fn distribute_capped_tier(
    entries: &[(Seg, Option<CjkLineGlue>)],
    adjusts: &mut [f64],
    rem: &mut f64,
    max_per_glue: f64,
    matches_kind: impl Fn(GlueKind) -> bool,
) {
    if *rem <= 1e-9 || max_per_glue <= 0.0 {
        return;
    }
    let cap: f64 = entries
        .iter()
        .filter_map(|(_, g)| *g)
        .filter(|g| matches_kind(g.kind) && g.stretch > 0.0)
        .map(|g| g.stretch.min(max_per_glue))
        .sum();
    if cap <= 1e-9 {
        return;
    }
    let take = (*rem).min(cap);
    let ratio = take / cap;
    for ((_, g), adj) in entries.iter().zip(adjusts.iter_mut()) {
        if let Some(g) = g
            && matches_kind(g.kind)
            && g.stretch > 0.0
        {
            *adj += g.stretch.min(max_per_glue) * ratio;
        }
    }
    *rem -= take;
}

fn payload_to_seg_take(payload: &mut BoxPayload, width: f64, ts: &Typeset) -> Seg {
    match payload {
        BoxPayload::Text {
            text,
            style,
            expandable,
            raw_width,
            lead_shift,
            prefer_cjk_font,
            ..
        } => Seg {
            text: std::mem::take(text),
            style: *style,
            width,
            raw_width: *raw_width,
            lead_shift: *lead_shift,
            extra_advance: 0.0,
            expandable: *expandable,
            boxed: None,
            discretionary_hyphen: false,
            prefer_cjk_font: *prefer_cjk_font,
        },
        other => payload_to_seg(other, width, ts),
    }
}

fn payload_to_seg(payload: &BoxPayload, width: f64, ts: &Typeset) -> Seg {
    match payload {
        BoxPayload::Text {
            text,
            style,
            expandable,
            raw_width,
            lead_shift,
            prefer_cjk_font,
            ..
        } => Seg {
            text: text.clone(),
            style: *style,
            width,
            raw_width: *raw_width,
            lead_shift: *lead_shift,
            extra_advance: 0.0,
            expandable: *expandable,
            boxed: None,
            discretionary_hyphen: false,
            prefer_cjk_font: *prefer_cjk_font,
        },
        BoxPayload::Image {
            index,
            height,
            alt,
            style,
            align,
            baseline,
        } => Seg {
            text: String::new(),
            style: *style,
            width,
            raw_width: width,
            lead_shift: 0.0,
            extra_advance: 0.0,
            expandable: false,
            boxed: Some(SegBox::Image(SegImage {
                index: *index,
                height: *height,
                alt: alt.clone(),
                align: *align,
                baseline: *baseline,
            })),
            discretionary_hyphen: false,
            prefer_cjk_font: false,
        },
        BoxPayload::Math(math) => Seg {
            text: String::new(),
            style: math.style,
            width,
            raw_width: width,
            lead_shift: 0.0,
            extra_advance: 0.0,
            expandable: false,
            boxed: Some(SegBox::Math(*math)),
            discretionary_hyphen: false,
            prefer_cjk_font: false,
        },
        BoxPayload::Checkbox(kind, style) => Seg::checkbox(*kind, *style, ts),
        BoxPayload::Ruby(ruby) => Seg {
            text: ruby.base.clone(),
            style: ruby.style,
            width,
            raw_width: width,
            lead_shift: 0.0,
            extra_advance: 0.0,
            expandable: false,
            boxed: Some(SegBox::Ruby(ruby.clone())),
            discretionary_hyphen: false,
            prefer_cjk_font: false,
        },
    }
}

fn push_payload(line: &mut Line, payload: &BoxPayload, width: f64, ts: &mut Typeset) {
    line.push(payload_to_seg(payload, width, ts));
}

fn push_justified_payload(out: &mut Vec<(Seg, bool)>, payload: &BoxPayload, width: f64) {
    match payload {
        BoxPayload::Text {
            text,
            style,
            expandable,
            raw_width,
            lead_shift,
            prefer_cjk_font,
            ..
        } => {
            if *lead_shift == 0.0
                && (*raw_width - width).abs() < 1e-6
                && let Some((last, false)) = out.last_mut()
                && last.boxed.is_none()
                && !last.discretionary_hyphen
                && last.lead_shift == 0.0
                && (last.raw_width - last.width).abs() < 1e-6
                && last.style == *style
                && last.expandable == *expandable
                && last.prefer_cjk_font == *prefer_cjk_font
            {
                last.text.push_str(text);
                last.width += width;
                last.raw_width += *raw_width;
                return;
            }
            out.push((
                Seg {
                    text: text.clone(),
                    style: *style,
                    width,
                    raw_width: *raw_width,
                    lead_shift: *lead_shift,
                    extra_advance: 0.0,
                    expandable: *expandable,
                    boxed: None,
                    discretionary_hyphen: false,
                    prefer_cjk_font: *prefer_cjk_font,
                },
                false,
            ));
        }
        BoxPayload::Image {
            index,
            height,
            alt,
            style,
            align,
            baseline,
        } => {
            out.push((
                Seg {
                    text: String::new(),
                    style: *style,
                    width,
                    raw_width: width,
                    lead_shift: 0.0,
                    extra_advance: 0.0,
                    expandable: false,
                    boxed: Some(SegBox::Image(SegImage {
                        index: *index,
                        height: *height,
                        alt: alt.clone(),
                        align: *align,
                        baseline: *baseline,
                    })),
                    discretionary_hyphen: false,
                    prefer_cjk_font: false,
                },
                false,
            ));
        }
        BoxPayload::Math(math) => {
            out.push((
                Seg {
                    text: String::new(),
                    style: math.style,
                    width,
                    raw_width: width,
                    lead_shift: 0.0,
                    extra_advance: 0.0,
                    expandable: false,
                    boxed: Some(SegBox::Math(*math)),
                    discretionary_hyphen: false,
                    prefer_cjk_font: false,
                },
                false,
            ));
        }
        BoxPayload::Checkbox(kind, style) => {
            out.push((Seg::checkbox_with_width(*kind, *style, width), false));
        }
        BoxPayload::Ruby(ruby) => {
            out.push((
                Seg {
                    text: ruby.base.clone(),
                    style: ruby.style,
                    width,
                    raw_width: width,
                    lead_shift: 0.0,
                    extra_advance: 0.0,
                    expandable: false,
                    boxed: Some(SegBox::Ruby(ruby.clone())),
                    discretionary_hyphen: false,
                    prefer_cjk_font: false,
                },
                false,
            ));
        }
    }
}

fn recompute_line_width(line: &mut Line, ts: &mut Typeset) {
    let mut total = 0.0;
    for seg in &mut line.segs {
        if seg.boxed.is_none() {
            seg.width = if seg.prefer_cjk_font {
                ts.measure_prefer_cjk(&seg.text, seg.style)
            } else {
                ts.measure(&seg.text, seg.style)
            };
            seg.raw_width = seg.width;
        }
        total += seg.width + seg.extra_advance;
    }
    line.width = total;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::embedded::font::Fonts;
    use crate::embedded::layout::{RunStyle, TEXT, push_words, wrap};
    use std::time::Instant;
    use weavon_core::{Context, Result};

    fn test_typeset() -> Result<(Typeset, StyleId)> {
        let mut ctx = Context::pure();
        let fonts = Fonts::load(&mut ctx, &[], None)?;
        let mut ts = Typeset::new(fonts);
        let style = RunStyle {
            cjk: 0,
            size: 11.0,
            bold: false,
            italic: false,
            mono: false,
            family: None,
            caps: false,
            color: TEXT,
            underline: false,
            strike: false,
            bg: None,
            scale: 1.0,
            rise: 0.0,
            link: None,
            emphasis: None,
        };
        let id = ts.intern(&style)?;
        Ok((ts, id))
    }

    fn line_text(line: &Line) -> String {
        line.segs.iter().map(|s| s.text.as_str()).collect()
    }

    /// Computes sum of squared slacks across non-final lines (a direct measure
    /// of line-length unevenness).
    fn line_variance(lines: &[Line], width: f64, ts: &mut Typeset) -> f64 {
        if lines.len() <= 1 {
            return 0.0;
        }
        lines[..lines.len() - 1]
            .iter()
            .map(|line| {
                let natural: f64 = line.segs.iter().map(|s| ts.measure(&s.text, s.style)).sum();
                let slack = (width - natural).max(0.0);
                slack * slack
            })
            .sum()
    }

    #[test]
    fn knuth_plass_beats_greedy_variance_on_classic_paragraph() -> Result<()> {
        let (mut ts, id) = test_typeset()?;
        // Carefully chosen paragraph where greedy packs early lines tightly and
        // leaves a very loose penultimate line before a long word.
        let sample = "In olden times when wishing still helped one, there lived a king whose daughters were all beautiful, and the youngest was so extraordinary that the sun itself wondered whenever it shone upon her face.";
        let mut pieces = Vec::new();
        push_words(&mut pieces, sample, id, false);

        let width = 190.0;
        let greedy = wrap(&pieces, width, &mut ts);
        let kp = break_paragraph(
            &pieces,
            BreakConfig {
                width,
                base_size: 11.0,
                align: Align::Justify,
                hyphens: Hyphens::None,
                lang: Some(HyphenLang::EnUs),
                protrusion: false,
                expansion: false,
                max_left_protrusion: 40.0,
                max_right_protrusion: 40.0,
                autospace: TextAutospace::Normal,
                spacing_trim: TextSpacingTrim::Normal,
                line_break: LineBreakStrictness::Normal,
                word_break: WordBreak::Normal,
                text_indent: 0.0,
            },
            &mut ts,
        );

        assert!(kp.len() >= 3);
        let greedy_var = line_variance(&greedy, width, &mut ts);
        let kp_var = line_variance(&kp, width, &mut ts);
        assert!(
            kp_var < greedy_var,
            "expected Knuth-Plass variance ({kp_var:.1}) < greedy variance ({greedy_var:.1})\ngreedy: {:?}\nkp: {:?}",
            greedy.iter().map(line_text).collect::<Vec<_>>(),
            kp.iter().map(line_text).collect::<Vec<_>>(),
        );
        Ok(())
    }

    #[test]
    fn hyphenation_inserts_discretionary_hyphen_and_respects_none() -> Result<()> {
        let (mut ts, id) = test_typeset()?;
        let sample = "Optimal internationalization algorithms prevent extraordinarily loose justification rivers across narrow columns.";
        let mut pieces = Vec::new();
        push_words(&mut pieces, sample, id, false);

        let with_hyph = break_paragraph(
            &pieces,
            BreakConfig {
                width: 145.0,
                base_size: 11.0,
                align: Align::Justify,
                hyphens: Hyphens::Auto,
                lang: Some(HyphenLang::EnUs),
                protrusion: true,
                expansion: true,
                max_left_protrusion: 40.0,
                max_right_protrusion: 40.0,
                autospace: TextAutospace::Normal,
                spacing_trim: TextSpacingTrim::Normal,
                line_break: LineBreakStrictness::Normal,
                word_break: WordBreak::Normal,
                text_indent: 0.0,
            },
            &mut ts,
        );
        let without_hyph = break_paragraph(
            &pieces,
            BreakConfig {
                width: 145.0,
                base_size: 11.0,
                align: Align::Justify,
                hyphens: Hyphens::None,
                lang: Some(HyphenLang::EnUs),
                protrusion: true,
                expansion: true,
                max_left_protrusion: 40.0,
                max_right_protrusion: 40.0,
                autospace: TextAutospace::Normal,
                spacing_trim: TextSpacingTrim::Normal,
                line_break: LineBreakStrictness::Normal,
                word_break: WordBreak::Normal,
                text_indent: 0.0,
            },
            &mut ts,
        );

        assert!(
            with_hyph
                .iter()
                .any(|l| l.segs.last().is_some_and(|s| s.discretionary_hyphen)),
            "expected at least one line ending in a discretionary hyphen: {:?}",
            with_hyph.iter().map(line_text).collect::<Vec<_>>()
        );
        assert!(
            !without_hyph.iter().any(|l| line_text(l).ends_with('-')),
            "hyphens: none must not insert hyphens"
        );
        Ok(())
    }

    #[test]
    fn justified_lines_fill_width_with_bounded_tz_and_flush_left_last_line() -> Result<()> {
        let (mut ts, id) = test_typeset()?;
        let sample = "\u{201C}Typography exists to honor content,\u{201D} wrote Robert Bringhurst in his celebrated guide to the elements of typographic style and proportion across printed pages.";
        let mut pieces = Vec::new();
        push_words(&mut pieces, sample, id, false);

        let width = 200.0;
        let lines = break_paragraph(
            &pieces,
            BreakConfig {
                width,
                base_size: 11.0,
                align: Align::Justify,
                hyphens: Hyphens::Auto,
                lang: Some(HyphenLang::EnUs),
                protrusion: true,
                expansion: true,
                max_left_protrusion: 40.0,
                max_right_protrusion: 40.0,
                autospace: TextAutospace::Normal,
                spacing_trim: TextSpacingTrim::Normal,
                line_break: LineBreakStrictness::Normal,
                word_break: WordBreak::Normal,
                text_indent: 0.0,
            },
            &mut ts,
        );
        assert!(lines.len() >= 3);
        // First line starts with left double quote -> hangs slightly into left margin.
        assert!(
            lines[0].left_protrusion > 0.5,
            "expected opening-quote left protrusion, got {}",
            lines[0].left_protrusion
        );
        // Every non-final line is justified with Tz strictly in [98, 102].
        for line in &lines[..lines.len() - 1] {
            assert!(line.justified);
            assert!(
                (MIN_TZ..=MAX_TZ).contains(&line.tz),
                "Tz out of bounds: {}",
                line.tz
            );
            let drawn: f64 = line
                .segs
                .iter()
                .map(|s| {
                    let scale = if s.boxed.is_none() && s.expandable {
                        line.tz / 100.0
                    } else {
                        1.0
                    };
                    s.width * scale + s.extra_advance
                })
                .sum();
            // Drawn width must equal `width + left_protrusion + right_protrusion`.
            assert!(
                drawn >= width - 0.02,
                "justified line did not reach margin: drawn={drawn:.2}, width={width:.2}"
            );
        }
        // Final line is flush-left with unscaled Tz = 100.
        let last = &lines[lines.len() - 1];
        assert!(!last.justified);
        assert_eq!(last.tz, 100.0);
        assert!(last.segs.iter().all(|s| s.extra_advance == 0.0));
        Ok(())
    }

    #[test]
    fn falls_back_cleanly_on_unbreakable_overlong_url() -> Result<()> {
        let (mut ts, id) = test_typeset()?;
        let sample = "Visit https://example.org/very/long/unbreakable/path/segment/with/many/characters/that/exceeds/width now.";
        let mut pieces = Vec::new();
        push_words(&mut pieces, sample, id, false);

        let lines = break_paragraph(
            &pieces,
            BreakConfig {
                width: 90.0,
                base_size: 11.0,
                align: Align::Justify,
                hyphens: Hyphens::Auto,
                lang: Some(HyphenLang::EnUs),
                protrusion: true,
                expansion: true,
                max_left_protrusion: 40.0,
                max_right_protrusion: 40.0,
                autospace: TextAutospace::Normal,
                spacing_trim: TextSpacingTrim::Normal,
                line_break: LineBreakStrictness::Normal,
                word_break: WordBreak::Normal,
                text_indent: 0.0,
            },
            &mut ts,
        );
        assert!(lines.len() >= 2);
        let joined: String = lines.iter().map(line_text).collect();
        assert!(joined.contains("https://example.org"));
        assert!(joined.contains("now."));
        Ok(())
    }

    #[test]
    fn bounds_item_construction_and_solver_budget_on_adversarial_inputs() -> Result<()> {
        let (mut ts, id) = test_typeset()?;

        // 1. Single whitespace-free token with 20,000 fragments must abort early
        //    during `build_items` in linear time (no O(N^2) token rescanning).
        let mut huge_token = Vec::with_capacity(40_000);
        for _ in 0..20_000 {
            huge_token.push(Piece::Text("a".to_owned(), id));
            huge_token.push(Piece::Soft);
        }
        let cfg = BreakConfig {
            width: 200.0,
            base_size: 11.0,
            align: Align::Justify,
            hyphens: Hyphens::Auto,
            lang: Some(HyphenLang::EnUs),
            protrusion: true,
            expansion: true,
            max_left_protrusion: 40.0,
            max_right_protrusion: 40.0,
            autospace: TextAutospace::Normal,
            spacing_trim: TextSpacingTrim::Normal,
            line_break: LineBreakStrictness::Normal,
            word_break: WordBreak::Normal,
            text_indent: 0.0,
        };
        let t0 = Instant::now();
        assert!(
            build_items(&huge_token, cfg, &mut ts).is_none(),
            "oversized token must abort incrementally during build_items"
        );
        let lines = break_paragraph(&huge_token, cfg, &mut ts);
        assert!(!lines.is_empty());
        if std::env::var_os("WEAVON_TIMING").is_some() {
            assert!(
                t0.elapsed().as_secs_f64() < 2.0,
                "oversized token took too long: {:?}",
                t0.elapsed()
            );
        }

        // 2. Wide line with thousands of tiny 1-char space-separated tokens
        //    creates a large active set; the solver work budget must cap work
        //    and cleanly fall back to greedy wrapping.
        let mut dense_active = Vec::with_capacity(12_000);
        for i in 0..6_000 {
            if i > 0 {
                dense_active.push(Piece::Space(id));
            }
            dense_active.push(Piece::Text("i".to_owned(), id));
        }
        let wide_cfg = BreakConfig {
            width: 2_000.0,
            ..cfg
        };
        let t1 = Instant::now();
        let BuiltItems { items, .. } = build_items(&dense_active, wide_cfg, &mut ts)
            .expect("6000 1-char words fit under MAX_KP_ITEMS");
        let prefix = Prefix::build(&items);
        let mut budget = MAX_KP_WORK_BUDGET;
        let solved = solve_dp(
            &items,
            &prefix,
            wide_cfg,
            false,
            false,
            10.0,
            0.0,
            &mut budget,
        );
        assert!(
            solved.is_none() && budget == 0,
            "pathological active-node fan-out must exhaust work budget and return None"
        );
        let fallback_lines = break_paragraph(&dense_active, wide_cfg, &mut ts);
        assert!(!fallback_lines.is_empty());
        if std::env::var_os("WEAVON_TIMING").is_some() {
            assert!(
                t1.elapsed().as_secs_f64() < 2.0,
                "pathological active-node paragraph took too long: {:?}",
                t1.elapsed()
            );
        }
        Ok(())
    }

    #[test]
    fn final_line_never_overflows_by_relying_on_unapplied_shrink() -> Result<()> {
        let (mut ts, id) = test_typeset()?;
        // `abcdefghijklmn` at 11pt Arimo is ~73.36pt — slightly wider than 72pt,
        // within 2% expansion tolerance, so a solver that allowed shrinking on
        // the un-justified final line would accept it and overflow 72pt.
        let mut pieces = Vec::new();
        push_words(&mut pieces, "abcdefghijklmn", id, false);
        let width = 72.0;
        let lines = break_paragraph(
            &pieces,
            BreakConfig {
                width,
                base_size: 11.0,
                align: Align::Justify,
                hyphens: Hyphens::None,
                lang: Some(HyphenLang::EnUs),
                protrusion: true,
                expansion: true,
                max_left_protrusion: 0.0,
                max_right_protrusion: 0.0,
                autospace: TextAutospace::Normal,
                spacing_trim: TextSpacingTrim::Normal,
                line_break: LineBreakStrictness::Normal,
                word_break: WordBreak::Normal,
                text_indent: 0.0,
            },
            &mut ts,
        );
        assert!(
            lines.len() >= 2,
            "73.36pt unhyphenated word on 72pt width must break across lines"
        );
        for line in &lines {
            assert!(
                line.width <= width + 0.02,
                "line {:?} overflowed 72pt width: {:.2}pt",
                line_text(line),
                line.width
            );
        }
        Ok(())
    }

    #[test]
    fn greedy_fallback_preserves_explicit_soft_hyphens() -> Result<()> {
        let (mut ts, id) = test_typeset()?;
        // Overlong unbreakable token forces fallback from Knuth–Plass to greedy
        // `wrap_with_soft_hyphens`; explicit U+00AD in the neighboring word must
        // still produce a discretionary hyphen break, and unused U+00AD must be stripped.
        let sample = "super\u{00AD}cali\u{00AD}fragilistic\u{00AD}expialidocious https://example.org/unbreakable/overlong/segment/exceeding/width re\u{00AD}use";
        let mut pieces = Vec::new();
        push_words(&mut pieces, sample, id, false);

        let lines = break_paragraph(
            &pieces,
            BreakConfig {
                width: 90.0,
                base_size: 11.0,
                align: Align::Justify,
                hyphens: Hyphens::Manual,
                lang: Some(HyphenLang::EnUs),
                protrusion: false,
                expansion: false,
                max_left_protrusion: 0.0,
                max_right_protrusion: 0.0,
                autospace: TextAutospace::Normal,
                spacing_trim: TextSpacingTrim::Normal,
                line_break: LineBreakStrictness::Normal,
                word_break: WordBreak::Normal,
                text_indent: 0.0,
            },
            &mut ts,
        );
        assert!(
            lines
                .iter()
                .any(|l| l.segs.last().is_some_and(|s| s.discretionary_hyphen)),
            "greedy fallback under hyphens: manual must break at U+00AD with a discretionary hyphen: {:?}",
            lines.iter().map(line_text).collect::<Vec<_>>()
        );
        for line in &lines {
            assert!(
                !line_text(line).contains('\u{00AD}'),
                "unused U+00AD must be stripped from rendered text"
            );
        }
        let joined: String = lines.iter().map(line_text).collect();
        assert!(
            joined.contains("reuse"),
            "unbroken soft hyphen in `re\\u{{00AD}}use` must render cleanly as `reuse`: {joined:?}"
        );
        Ok(())
    }

    fn build_synthetic_cjk_ttf(chars: &str, centered_tc: bool) -> Vec<u8> {
        let mut uniq: Vec<char> = chars.chars().filter(|c| !c.is_ascii()).collect();
        uniq.sort_unstable();
        uniq.dedup();
        let n = (1 + uniq.len()) as u16;

        let make_rect = |x0: i16, y0: i16, x1: i16, y1: i16| -> Vec<u8> {
            let pts = [(x0, y0), (x0, y1), (x1, y1), (x1, y0)];
            let mut g = Vec::new();
            g.extend(1i16.to_be_bytes());
            for v in [x0, y0, x1, y1] {
                g.extend(v.to_be_bytes());
            }
            g.extend(3u16.to_be_bytes());
            g.extend(0u16.to_be_bytes());
            g.extend([1u8; 4]);
            let mut px = 0i16;
            for &(x, _) in &pts {
                g.extend((x - px).to_be_bytes());
                px = x;
            }
            let mut py = 0i16;
            for &(_, y) in &pts {
                g.extend((y - py).to_be_bytes());
                py = y;
            }
            g
        };

        let mut glyf = Vec::new();
        let mut loca = Vec::new();
        let mut hmtx = Vec::new();
        let mut push_glyph = |adv: u16, x0: i16, y0: i16, x1: i16, y1: i16| {
            loca.extend((glyf.len() as u32).to_be_bytes());
            glyf.extend(make_rect(x0, y0, x1, y1));
            while glyf.len() % 4 != 0 {
                glyf.push(0);
            }
            hmtx.extend(adv.to_be_bytes());
            hmtx.extend(x0.to_be_bytes());
        };
        push_glyph(500, 50, 0, 450, 700); // GID 0: .notdef
        for &c in &uniq {
            let cls = cjk::classify_char(c);
            let (x0, x1) = match cls {
                CjkClass::OpenPunct => (500, 920),
                CjkClass::Stop | CjkClass::Comma | CjkClass::ColonSemi if centered_tc => (360, 640),
                CjkClass::ClosePunct
                | CjkClass::Stop
                | CjkClass::Comma
                | CjkClass::ColonSemi
                | CjkClass::Dividing => (60, 460),
                CjkClass::MiddleDot => (380, 620),
                _ => (50, 950),
            };
            push_glyph(1000, x0, 0, x1, 800);
        }
        loca.extend((glyf.len() as u32).to_be_bytes());

        // Format 12 cmap: one group per char for exact 1:1 GID mapping.
        let mut sub = Vec::new();
        sub.extend(12u16.to_be_bytes());
        sub.extend(0u16.to_be_bytes());
        let sub_len = (16 + uniq.len() * 12) as u32;
        sub.extend(sub_len.to_be_bytes());
        sub.extend(0u32.to_be_bytes());
        sub.extend((uniq.len() as u32).to_be_bytes());
        for (i, &c) in uniq.iter().enumerate() {
            let cp = u32::from(c);
            sub.extend(cp.to_be_bytes());
            sub.extend(cp.to_be_bytes());
            sub.extend(((i + 1) as u32).to_be_bytes());
        }
        let mut cmap = Vec::new();
        cmap.extend([0u16, 1, 3, 10].iter().flat_map(|v| v.to_be_bytes()));
        cmap.extend(12u32.to_be_bytes());
        cmap.extend(sub);

        let mut head = vec![0u8; 54];
        head[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
        head[12..16].copy_from_slice(&0x5F0F_3CF5u32.to_be_bytes());
        head[18..20].copy_from_slice(&1000u16.to_be_bytes());
        head[36..38].copy_from_slice(&0i16.to_be_bytes());
        head[38..40].copy_from_slice(&(-120i16).to_be_bytes());
        head[40..42].copy_from_slice(&1000i16.to_be_bytes());
        head[42..44].copy_from_slice(&880i16.to_be_bytes());
        head[50..52].copy_from_slice(&1u16.to_be_bytes());

        let mut hhea = vec![0u8; 36];
        hhea[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
        hhea[4..6].copy_from_slice(&880i16.to_be_bytes());
        hhea[6..8].copy_from_slice(&(-120i16).to_be_bytes());
        hhea[34..36].copy_from_slice(&n.to_be_bytes());

        let mut maxp = vec![0u8; 32];
        maxp[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
        maxp[4..6].copy_from_slice(&n.to_be_bytes());

        let mut os2 = vec![0u8; 96];
        os2[0..2].copy_from_slice(&4u16.to_be_bytes());
        os2[4..6].copy_from_slice(&400u16.to_be_bytes());
        os2[68..70].copy_from_slice(&880i16.to_be_bytes());
        os2[70..72].copy_from_slice(&(-120i16).to_be_bytes());
        os2[74..76].copy_from_slice(&880u16.to_be_bytes());
        os2[76..78].copy_from_slice(&120u16.to_be_bytes());

        let mut post = vec![0u8; 32];
        post[0..4].copy_from_slice(&0x0003_0000u32.to_be_bytes());

        let mut tables: Vec<([u8; 4], Vec<u8>)> = vec![
            (*b"OS/2", os2),
            (*b"cmap", cmap),
            (*b"glyf", glyf),
            (*b"head", head),
            (*b"hhea", hhea),
            (*b"hmtx", hmtx),
            (*b"loca", loca),
            (*b"maxp", maxp),
            (*b"post", post),
        ];
        tables.sort_by_key(|(tag, _)| *tag);
        let num_tables = tables.len() as u16;
        let mut out = Vec::new();
        out.extend(0x0001_0000u32.to_be_bytes());
        out.extend(num_tables.to_be_bytes());
        out.extend(128u16.to_be_bytes());
        out.extend(3u16.to_be_bytes());
        out.extend(((num_tables * 16).saturating_sub(128)).to_be_bytes());
        let mut offset = 12usize + tables.len() * 16;
        let mut body = Vec::new();
        for (tag, data) in tables {
            let len = data.len() as u32;
            let mut sum = 0u32;
            for chunk in data.chunks(4) {
                let mut b = [0u8; 4];
                b[..chunk.len()].copy_from_slice(chunk);
                sum = sum.wrapping_add(u32::from_be_bytes(b));
            }
            out.extend(tag);
            out.extend(sum.to_be_bytes());
            out.extend((offset as u32).to_be_bytes());
            out.extend(len.to_be_bytes());
            body.extend(&data);
            while body.len() % 4 != 0 {
                body.push(0);
            }
            offset = 12 + num_tables as usize * 16 + body.len();
        }
        out.extend(body);
        out
    }

    fn cjk_test_typeset(chars: &str, centered_tc: bool) -> Result<(Typeset, StyleId)> {
        use crate::embedded::font::{FontFile, Role};
        use weavon_core::{CompatMode, PureHost};

        let mut host = PureHost::default();
        host.files.insert(
            "/fonts/synth_cjk.ttf".into(),
            build_synthetic_cjk_ttf(chars, centered_tc),
        );
        let mut ctx = Context::new(Box::new(host)).with_compat(CompatMode::Native);
        let fonts = Fonts::load(
            &mut ctx,
            &[(
                Role::Fallback,
                FontFile {
                    path: "/fonts/synth_cjk.ttf".into(),
                    index: None,
                    lang: None,
                },
            )],
            None,
        )?;
        let mut ts = Typeset::new(fonts);
        let style = RunStyle {
            cjk: 0,
            size: 10.0,
            bold: false,
            italic: false,
            mono: false,
            family: None,
            caps: false,
            color: TEXT,
            underline: false,
            strike: false,
            bg: None,
            scale: 1.0,
            rise: 0.0,
            link: None,
            emphasis: None,
        };
        let id = ts.intern(&style)?;
        Ok((ts, id))
    }

    fn cjk_cfg(width: f64) -> BreakConfig {
        BreakConfig {
            width,
            base_size: 10.0,
            align: Align::Justify,
            hyphens: Hyphens::Auto,
            lang: Some(HyphenLang::EnUs),
            protrusion: false,
            expansion: true,
            max_left_protrusion: 0.0,
            max_right_protrusion: 0.0,
            autospace: TextAutospace::Normal,
            spacing_trim: TextSpacingTrim::Normal,
            line_break: LineBreakStrictness::Normal,
            word_break: WordBreak::Normal,
            text_indent: 0.0,
        }
    }

    #[test]
    fn cjk_spaceless_justified_uses_knuth_plass_not_greedy_and_hits_measure() -> Result<()> {
        let text = "中文排版系统在无空格段落中通过汉字之间的可伸缩弹性间距实现均匀两端对齐，\
                    不再退化为贪心断行，也不会通过横向拉伸方块字形来勉强填满行宽，\
                    同时严格遵守行首行尾禁则并保持整段视觉节奏平稳清晰。";
        let (mut ts, id) = cjk_test_typeset(text, false)?;
        let pieces = vec![Piece::Text(text.to_owned(), id)];
        // Measure = 154pt (15.4 em, NOT an integer multiple of 10pt!).
        // Without CJK inter-char glue, 15 chars = 150pt cannot expand to 154pt
        // under 2% Tz (max 153pt) and would fall back to unjustified greedy wrap.
        let measure = 154.0;
        let lines = break_paragraph(&pieces, cjk_cfg(measure), &mut ts);
        assert!(lines.len() >= 5, "expected multi-line CJK paragraph");
        for (idx, line) in lines[..lines.len() - 1].iter().enumerate() {
            assert!(
                line.justified,
                "line {idx} fell back to unjustified greedy wrapping: {:?}",
                line_text(line)
            );
            assert!(
                (line.width - measure).abs() < 0.02,
                "line {idx} width {:.3}pt != measure {measure}pt: {:?}",
                line.width,
                line_text(line)
            );
            assert!(
                (line.tz - 100.0).abs() < 0.01,
                "line {idx} distorted square CJK glyphs with Tz={}",
                line.tz
            );
            let actual_sum: f64 = line.segs.iter().map(|s| s.width + s.extra_advance).sum();
            assert!(
                (actual_sum - measure).abs() < 0.02,
                "line {idx} summed segment advance {actual_sum:.3}pt != {measure}pt"
            );
            assert!(
                line.join_without_space,
                "CJK line break must set join_without_space"
            );
        }
        Ok(())
    }

    #[test]
    fn cjk_autospace_rules_edges_punct_spaces_supsub_and_hangul() -> Result<()> {
        let sample = "中文Rust开发2026年，中文 Rust 2026，中文，ABC中文123한국어PDF를2026년에";
        let (mut ts, id) = cjk_test_typeset(sample, false)?;
        let mut sup_style = ts.style(id).clone();
        sup_style.scale = 0.7;
        sup_style.rise = 4.0;
        let sup_id = ts.intern(&sup_style)?;

        let cfg = BreakConfig {
            align: Align::Left,
            ..cjk_cfg(500.0)
        };
        let measure_single = |pieces: &[Piece], ts: &mut Typeset| -> Line {
            let lines = break_paragraph(pieces, cfg, ts);
            assert_eq!(lines.len(), 1);
            lines.into_iter().next().expect("single line")
        };

        // 1. Mid-line CJK <-> Latin and CJK <-> digit get 0.25em = 2.5pt.
        let l1 = measure_single(&[Piece::Text("中文Rust2026年".into(), id)], &mut ts);
        let seg_文 = l1.segs.iter().find(|s| s.text == "文").expect("文");
        assert!(
            (seg_文.extra_advance - 2.5).abs() < 0.01,
            "expected 2.5pt autospace between 文 and Rust, got {}",
            seg_文.extra_advance
        );
        let seg_2026 = l1
            .segs
            .iter()
            .find(|s| s.text == "Rust2026")
            .expect("Rust2026");
        assert!(
            (seg_2026.extra_advance - 2.5).abs() < 0.01,
            "expected 2.5pt autospace between 2026 and 年, got {}",
            seg_2026.extra_advance
        );

        // 2. Explicit source space suppresses autospace (no double gap).
        let l2 = measure_single(
            &[
                Piece::Text("中文".into(), id),
                Piece::Space(id),
                Piece::Text("Rust".into(), id),
            ],
            &mut ts,
        );
        assert!(
            l2.segs.iter().all(|s| s.extra_advance.abs() < 1e-6),
            "explicit space must not add extra autospace: {:?}",
            l2.segs
                .iter()
                .map(|s| (&s.text, s.extra_advance))
                .collect::<Vec<_>>()
        );
        let expected_w2 = ts.measure("中文", id) + ts.measure(" ", id) + ts.measure("Rust", id);
        assert!(
            (l2.width - expected_w2).abs() < 0.02,
            "explicit space width mismatch: got {:.3}, expected {:.3}",
            l2.width,
            expected_w2
        );

        // 3. Adjacent to fullwidth punctuation: no autospace added on top of punct space.
        let l3 = measure_single(&[Piece::Text("中文，ABC".into(), id)], &mut ts);
        let seg_comma = l3.segs.iter().find(|s| s.text == "，").expect("，");
        assert!(
            (seg_comma.extra_advance - 5.0).abs() < 0.01,
            "comma outer space should be 0.5em (5.0pt), not 7.5pt: {}",
            seg_comma.extra_advance
        );

        // 4. Superscript footnote marker after CJK gets NO autospace.
        let l4 = measure_single(
            &[
                Piece::Text("中文".into(), id),
                Piece::Text("1".into(), sup_id),
            ],
            &mut ts,
        );
        assert!(
            l4.segs.iter().all(|s| s.extra_advance.abs() < 1e-6),
            "superscript footnote marker must not receive autospace: {:?}",
            l4.segs
                .iter()
                .map(|s| (&s.text, s.extra_advance))
                .collect::<Vec<_>>()
        );

        // 5. Korean Hangul <-> Latin/digit gets NO autospace (KLReq & CSS Text 4).
        let l5 = measure_single(&[Piece::Text("한국어PDF를2026년에".into(), id)], &mut ts);
        for seg in &l5.segs {
            assert!(
                seg.extra_advance.abs() < 1e-6,
                "Hangul transition `{}` must not insert autospace, got {}",
                seg.text,
                seg.extra_advance
            );
        }

        // 6. Line break between CJK and Latin discards autospace glue at line edges.
        let narrow = BreakConfig {
            align: Align::Left,
            ..cjk_cfg(25.0)
        };
        let wrapped = break_paragraph(&[Piece::Text("中文Rust".into(), id)], narrow, &mut ts);
        assert_eq!(wrapped.len(), 2);
        let end_seg = wrapped[0].segs.last().expect("last seg on line 0");
        assert!(
            end_seg.extra_advance.abs() < 1e-6,
            "discarded autospace at line end must be 0, got {}",
            end_seg.extra_advance
        );
        assert!(wrapped[1].segs[0].lead_shift.abs() < 1e-6);
        Ok(())
    }

    #[test]
    fn cjk_punctuation_compression_freed_stretch_and_line_edge_trimming() -> Result<()> {
        let sample = "中文（「测试」），下一句。「引言」中文中文中文中文。";
        let (mut ts, id) = cjk_test_typeset(sample, false)?;

        // 1. Natural single-line measurement: adjacent punctuation compresses!
        let left_cfg = BreakConfig {
            align: Align::Left,
            ..cjk_cfg(500.0)
        };
        let lines = break_paragraph(
            &[Piece::Text("中文（「测试」），下一句。".into(), id)],
            left_cfg,
            &mut ts,
        );
        assert_eq!(lines.len(), 1);
        let line = &lines[0];
        // Uncompressed 13 chars = 130pt.
        // Compressed:
        //   中(10) 文(10) + outer 5 + （(5) + comp 0 + 「(5) + 测(10) 试(10)
        //   + 」(5) + comp 0 + ）(5) + comp 0 + ，(5) + outer 5 + 下(10) 一(10) 句(10) + 。(5)
        //   = 110pt (1.5em saved from （「, 」）, ）, plus 0.5em trailing trim on 。).
        assert!(
            (line.width - 110.0).abs() < 0.05,
            "expected compressed width 110.0pt (vs 130pt uncompressed), got {:.3}pt",
            line.width
        );

        // 2. Justification spreads slack evenly across character gaps and freed
        //    punctuation space (as xeCJK does) instead of opening wide holes
        //    after single commas or stops, while NEVER opening space before
        //    closing marks/commas (`）」`, `），`) or inside nested openers (`（「`).
        let just_text = "「测」「试」「文中文中文中文中文中文中文。";
        let measure = 98.0;
        let jlines = break_paragraph(
            &[Piece::Text(just_text.into(), id)],
            cjk_cfg(measure),
            &mut ts,
        );
        assert!(jlines.len() >= 2);
        let line0 = &jlines[0];
        assert!(line0.justified && (line0.width - measure).abs() < 0.02);
        let close_q = line0.segs.iter().find(|s| s.text == "」").expect("」");
        assert!(
            close_q.extra_advance >= 5.0 && close_q.extra_advance <= 6.2,
            "compressed pair 」「 should share slack gently without opening a wide hole, got {}",
            close_q.extra_advance
        );
        let inter_char_stretched = line0
            .segs
            .iter()
            .any(|s| s.text == "文" && s.extra_advance > 0.05);
        assert!(
            inter_char_stretched,
            "even xeCJK-style justification must spread slack across inter-character CJK gaps"
        );
        // Verify nested openers `（「` and closing+comma `），` NEVER stretch before `「`/`）`/`，`.
        let nested_just = break_paragraph(
            &[Piece::Text(
                "中（「测」），文中文中文中文中文中文。".into(),
                id,
            )],
            cjk_cfg(98.0),
            &mut ts,
        );
        let nl0 = &nested_just[0];
        for mark in ["（", "」", "）"] {
            let seg = nl0.segs.iter().find(|s| s.text == mark).expect(mark);
            assert!(
                seg.extra_advance.abs() < 1e-6,
                "compressed tight pair after {mark:?} must never stretch, got {}",
                seg.extra_advance
            );
        }

        // 3. Wrapped line start `「` trims lead_shift = -5.0pt flush to left margin,
        //    and line-end `。` trims trailing half-em so ink sits flush at right margin.
        let wrap_sample = "中文中文中文。「新行引言」结束。";
        let wlines = break_paragraph(
            &[Piece::Text(wrap_sample.into(), id)],
            BreakConfig {
                align: Align::Left,
                ..cjk_cfg(70.0)
            },
            &mut ts,
        );
        assert!(wlines.len() >= 2, "expected break after 。 before 「");
        let last_l0 = wlines[0].segs.last().expect("line 0 end");
        assert_eq!(last_l0.text, "。");
        assert!(
            (last_l0.width - 5.0).abs() < 0.01 && last_l0.extra_advance.abs() < 0.01,
            "line-end 。 must trim trailing half-em to 5.0pt: width={} extra={}",
            last_l0.width,
            last_l0.extra_advance
        );
        let first_l1 = &wlines[1].segs[0];
        assert_eq!(first_l1.text, "「");
        assert!(
            (first_l1.lead_shift + 5.0).abs() < 0.01 && (first_l1.width - 5.0).abs() < 0.01,
            "wrapped line-start 「 must trim left half-em (lead_shift=-5.0): shift={} width={}",
            first_l1.lead_shift,
            first_l1.width
        );

        // 4. Paragraph-start `「`: fullwidth in SpaceFirst mode, trimmed in Normal / TrimStart mode.
        let para_open = vec![Piece::Text("「引言」测试。".into(), id)];
        let space_first_p = break_paragraph(
            &para_open,
            BreakConfig {
                spacing_trim: TextSpacingTrim::SpaceFirst,
                ..left_cfg
            },
            &mut ts,
        );
        assert!(
            space_first_p[0].segs[0].lead_shift.abs() < 1e-6,
            "SpaceFirst mode preserves fullwidth 「 at paragraph start"
        );
        let normal_p = break_paragraph(&para_open, left_cfg, &mut ts);
        assert!(
            (normal_p[0].segs[0].lead_shift + 5.0).abs() < 0.01,
            "Normal mode trims 「 at paragraph start"
        );

        // 5. Traditional Chinese centered punctuation trims <= 0.25em per side.
        let (mut tc_ts, tc_id) = cjk_test_typeset("繁體中文，測試。", true)?;
        let tc_lines = break_paragraph(
            &[Piece::Text("繁體中文，測試。".into(), tc_id)],
            left_cfg,
            &mut tc_ts,
        );
        let tc_comma = tc_lines[0]
            .segs
            .iter()
            .find(|s| s.text == "，")
            .expect("，");
        assert!(
            tc_comma.lead_shift < -1.5 && tc_comma.lead_shift >= -2.51,
            "TC centered ， should have balanced ~0.25em left trim, got lead_shift={}",
            tc_comma.lead_shift
        );
        Ok(())
    }

    #[test]
    fn cjk_text_indent_and_word_break_keep_all() -> Result<()> {
        let text = "中文首行缩进两字宽测试段落，其余各行回到版心左边界对齐。";
        let (mut ts, id) = cjk_test_typeset(text, false)?;
        let lines = break_paragraph(
            &[Piece::Text(text.into(), id)],
            BreakConfig {
                text_indent: 20.0,
                ..cjk_cfg(100.0)
            },
            &mut ts,
        );
        assert!(lines.len() >= 3);
        assert!((lines[0].indent - 20.0).abs() < 0.01);
        assert!((lines[0].width - 80.0).abs() < 0.05);
        assert!(lines[1].indent.abs() < 1e-6);
        assert!((lines[1].width - 100.0).abs() < 0.05);

        // word-break: keep-all prevents mid-word Korean syllable splits.
        let ko = "대한민국 한글레이아웃 테스트";
        let (mut ko_ts, ko_id) = cjk_test_typeset(ko, false)?;
        let pieces = vec![
            Piece::Text("대한민국".into(), ko_id),
            Piece::Space(ko_id),
            Piece::Text("한글레이아웃".into(), ko_id),
            Piece::Space(ko_id),
            Piece::Text("테스트".into(), ko_id),
        ];
        let keep_lines = break_paragraph(
            &pieces,
            BreakConfig {
                align: Align::Left,
                word_break: WordBreak::KeepAll,
                ..cjk_cfg(75.0)
            },
            &mut ko_ts,
        );
        let rendered: Vec<String> = keep_lines.iter().map(line_text).collect();
        assert!(
            rendered.iter().any(|l| l.trim() == "한글레이아웃"),
            "word-break: keep-all must keep 한글레이아웃 intact across lines: {rendered:?}"
        );
        Ok(())
    }
}
