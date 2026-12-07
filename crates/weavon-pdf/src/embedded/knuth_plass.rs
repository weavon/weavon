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

use super::hyphen::{self, HyphenLang, Hyphens};
use super::image::fit;
use super::layout::{
    Align, Checkbox, Line, Piece, Seg, SegBox, SegImage, StyleId, Typeset, is_rtl,
    wrap_with_soft_hyphens,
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
    },
    Image {
        index: usize,
        height: f64,
        alt: String,
        style: StyleId,
    },
    Math(super::layout::MathPiece),
    Checkbox(Checkbox, StyleId),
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
        space_style: Option<StyleId>,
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
            ..config
        }
    } else {
        config
    };

    let mut work_budget = MAX_KP_WORK_BUDGET;
    let mut out = Vec::new();
    let mut start = 0usize;
    for (idx, piece) in pieces.iter().enumerate() {
        if matches!(piece, Piece::Break) {
            let sub = pieces.get(start..idx).unwrap_or_default();
            let mut sub_lines = break_subparagraph(sub, config, &mut work_budget, ts);
            if sub_lines.is_empty() {
                sub_lines.push(Line::default());
            }
            if let Some(last) = sub_lines.last_mut() {
                last.hard_break_after = true;
            }
            out.extend(sub_lines);
            start = idx + 1;
        }
    }
    let tail = pieces.get(start..).unwrap_or_default();
    if !tail.is_empty() {
        out.extend(break_subparagraph(tail, config, &mut work_budget, ts));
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

    let Some(BuiltItems {
        items,
        anchors,
        has_rtl,
    }) = build_items(pieces, config, ts)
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
        &[
            (false, 1.0, 0.0),
            (true, 1.5, 0.0),
            (true, 2.5, 0.0),
            (true, 10.0, 3.0 * eff_config.base_size),
        ]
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
            allow_auto,
            max_r,
            emergency,
            work_budget,
        )
    });

    let Some(breaks) = breaks else {
        return wrap_with_soft_hyphens(pieces, config.width, allow_soft_hyphens, ts);
    };

    build_lines(&items, &prefix, &breaks, &anchors, eff_config, has_rtl, ts)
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
            Piece::Image(_) | Piece::Math(_) | Piece::Checkbox(..) => {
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

/// Output of [`build_items`]: the Knuth–Plass item stream, anchor attachment
/// points, and whether any box contains RTL text.
struct BuiltItems {
    items: Vec<KpItem>,
    anchors: Vec<(usize, String)>,
    has_rtl: bool,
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
        });
    }

    // Classic Knuth–Plass paragraph finishing glue (0 + inf - 0) and forced break.
    items.push(KpItem::Glue {
        width: 0.0,
        stretch: INF_STRETCH,
        shrink: 0.0,
        space_style: None,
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
    })
}

fn push_space_glue(items: &mut Vec<KpItem>, style: StyleId, ts: &mut Typeset) {
    let sw = ts.measure(" ", style);
    items.push(KpItem::Glue {
        width: sw,
        stretch: sw * 0.5,
        shrink: sw * (1.0 / 3.0),
        space_style: Some(style),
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
fn solve_dp(
    items: &[KpItem],
    prefix: &Prefix,
    config: BreakConfig,
    allow_auto: bool,
    max_r: f64,
    emergency_stretch: f64,
    work_budget: &mut usize,
) -> Option<Vec<usize>> {
    let first_start = prefix.next_box.first().copied().unwrap_or(items.len());
    if first_start >= items.len() {
        return None;
    }

    let mut nodes: Vec<Node> = Vec::with_capacity(items.len().min(512) + 8);
    nodes.push(Node {
        pos: 0,
        next_start: first_start,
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
        // Best candidate predecessor for each of the 4 fitness classes.
        let mut best: [Option<(usize, f64)>; 4] = [None; 4];
        next_active.clear();

        for &a_idx in &active {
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

            let actual_w = (prefix.w.get(b).copied().unwrap_or(0.0)
                - prefix.w.get(start).copied().unwrap_or(0.0))
                + pen_w;
            let y = prefix.y.get(b).copied().unwrap_or(0.0)
                - prefix.y.get(start).copied().unwrap_or(0.0);
            let z = prefix.z.get(b).copied().unwrap_or(0.0)
                - prefix.z.get(start).copied().unwrap_or(0.0);
            let exp_w = prefix.exp.get(b).copied().unwrap_or(0.0)
                - prefix.exp.get(start).copied().unwrap_or(0.0);
            let right_prot = line_right_protrusion(items, prefix, start, b, is_final, config);
            let target_w = config.width + a.next_left_prot + right_prot;

            let exp_budget = if config.expansion && config.align == Align::Justify {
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
                    let avail_stretch = y + exp_budget + emergency_stretch;
                    if avail_stretch > 1e-6 {
                        (target_w - actual_w) / avail_stretch
                    } else {
                        INF_RATIO
                    }
                } else if actual_w > target_w {
                    let avail_shrink = z + exp_budget;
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
                        (3.0 * config.base_size).max(config.width * 0.25) + emergency_stretch;
                    (target_w - actual_w) / ragged_slack
                }
            };

            // Keep active node alive unless it is irreversibly overfull (even
            // allowing for right-margin protrusion at a future break) or we
            // hit a forced break.
            let shrink_allowance = if config.align == Align::Justify {
                z + exp_budget
            } else {
                0.0
            };
            let overfull_beyond_slack = actual_w - shrink_allowance
                > config.width + a.next_left_prot + max_right_prot_slack + 0.01;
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
        let next_left_prot = line_left_protrusion(items, next_start, config);
        for (class, candidate) in best.into_iter().enumerate() {
            if let Some((prev_idx, total_demerits)) = candidate {
                let new_idx = nodes.len();
                let prev_line_no = nodes.get(prev_idx).map_or(0, |n| n.line_no);
                nodes.push(Node {
                    pos: b,
                    next_start,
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

        let left_prot = line_left_protrusion(items, start, config);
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
                        space_style: Some(style),
                        ..
                    } => {
                        line.push(Seg::text(" ".to_owned(), *style, ts));
                    }
                    KpItem::Glue {
                        space_style: None, ..
                    }
                    | KpItem::Penalty { .. } => {}
                }
            }
            if let Some(style) = insert_hyphen {
                line.push(Seg::discretionary_hyphen(style, ts));
            }
            // Re-measure merged text segments for exact width accounting.
            recompute_line_width(&mut line, ts);
            line.left_protrusion = left_prot;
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
                    space_style: Some(style),
                    ..
                } => {
                    let sw = ts.measure(" ", *style);
                    raw_segs.push((
                        Seg {
                            text: " ".to_owned(),
                            style: *style,
                            width: sw,
                            extra_advance: 0.0,
                            expandable: !ts.style(*style).mono,
                            boxed: None,
                            discretionary_hyphen: false,
                        },
                        true,
                    ));
                }
                KpItem::Glue {
                    space_style: None, ..
                }
                | KpItem::Penalty { .. } => {}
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
        let target_w = config.width + left_prot + right_prot;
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
        line.tz = tz;
        line.segs = segs.into_iter().map(|(seg, _, _)| seg).collect();
        lines.push(line);
    }

    lines
}

fn push_payload(line: &mut Line, payload: &BoxPayload, width: f64, ts: &mut Typeset) {
    match payload {
        BoxPayload::Text {
            text,
            style,
            expandable,
            ..
        } => {
            line.push(Seg {
                text: text.clone(),
                style: *style,
                width,
                extra_advance: 0.0,
                expandable: *expandable,
                boxed: None,
                discretionary_hyphen: false,
            });
        }
        BoxPayload::Image {
            index,
            height,
            alt,
            style,
        } => {
            line.push(Seg {
                text: String::new(),
                style: *style,
                width,
                extra_advance: 0.0,
                expandable: false,
                boxed: Some(SegBox::Image(SegImage {
                    index: *index,
                    height: *height,
                    alt: alt.clone(),
                })),
                discretionary_hyphen: false,
            });
        }
        BoxPayload::Math(math) => {
            line.push(Seg {
                text: String::new(),
                style: math.style,
                width,
                extra_advance: 0.0,
                expandable: false,
                boxed: Some(SegBox::Math(*math)),
                discretionary_hyphen: false,
            });
        }
        BoxPayload::Checkbox(kind, style) => {
            line.push(Seg::checkbox(*kind, *style, ts));
        }
    }
}

fn push_justified_payload(out: &mut Vec<(Seg, bool)>, payload: &BoxPayload, width: f64) {
    match payload {
        BoxPayload::Text {
            text,
            style,
            expandable,
            ..
        } => {
            if let Some((last, false)) = out.last_mut()
                && last.boxed.is_none()
                && !last.discretionary_hyphen
                && last.style == *style
                && last.expandable == *expandable
            {
                last.text.push_str(text);
                last.width += width;
                return;
            }
            out.push((
                Seg {
                    text: text.clone(),
                    style: *style,
                    width,
                    extra_advance: 0.0,
                    expandable: *expandable,
                    boxed: None,
                    discretionary_hyphen: false,
                },
                false,
            ));
        }
        BoxPayload::Image {
            index,
            height,
            alt,
            style,
        } => {
            out.push((
                Seg {
                    text: String::new(),
                    style: *style,
                    width,
                    extra_advance: 0.0,
                    expandable: false,
                    boxed: Some(SegBox::Image(SegImage {
                        index: *index,
                        height: *height,
                        alt: alt.clone(),
                    })),
                    discretionary_hyphen: false,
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
                    extra_advance: 0.0,
                    expandable: false,
                    boxed: Some(SegBox::Math(*math)),
                    discretionary_hyphen: false,
                },
                false,
            ));
        }
        BoxPayload::Checkbox(kind, style) => {
            out.push((Seg::checkbox_with_width(*kind, *style, width), false));
        }
    }
}

fn recompute_line_width(line: &mut Line, ts: &mut Typeset) {
    let mut total = 0.0;
    for seg in &mut line.segs {
        if seg.boxed.is_none() {
            seg.width = ts.measure(&seg.text, seg.style);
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
            size: 11.0,
            bold: false,
            italic: false,
            mono: false,
            caps: false,
            color: TEXT,
            underline: false,
            strike: false,
            bg: None,
            scale: 1.0,
            rise: 0.0,
            link: None,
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
        };
        let t0 = Instant::now();
        assert!(
            build_items(&huge_token, cfg, &mut ts).is_none(),
            "oversized token must abort incrementally during build_items"
        );
        let lines = break_paragraph(&huge_token, cfg, &mut ts);
        assert!(!lines.is_empty());
        assert!(
            t0.elapsed().as_secs_f64() < 2.0,
            "oversized token took too long: {:?}",
            t0.elapsed()
        );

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
        let solved = solve_dp(&items, &prefix, wide_cfg, false, 10.0, 0.0, &mut budget);
        assert!(
            solved.is_none() && budget == 0,
            "pathological active-node fan-out must exhaust work budget and return None"
        );
        let fallback_lines = break_paragraph(&dense_active, wide_cfg, &mut ts);
        assert!(!fallback_lines.is_empty());
        assert!(
            t1.elapsed().as_secs_f64() < 2.0,
            "pathological active-node paragraph took too long: {:?}",
            t1.elapsed()
        );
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
}
