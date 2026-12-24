use super::*;
use weavon_ast::slicing::SliceExt as _;

/// Returns the left protrusion in points of the line beginning at `start`,
/// clamped to the available physical left margin.
pub(super) fn line_left_protrusion(items: &[KpItem], start: usize, config: BreakConfig) -> f64 {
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
pub(super) fn line_right_protrusion(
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
    if let Some(idx) = (prefix.at(b).box_end.checked_sub(1)).filter(|&idx| idx >= start)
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
pub(super) fn is_cjk_widow_last_line(
    items: &[KpItem],
    start: usize,
    end: usize,
    base_size: f64,
) -> bool {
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
            BoxPayload::Image(..) | BoxPayload::Math(_) | BoxPayload::Checkbox(..) => {
                return false;
            }
        }
    }
    content_chars == 1
}

/// Maps an adjustment ratio `r` to its Knuth–Plass fitness class (`0..=3`).
pub(super) fn fitness_class(r: f64) -> u8 {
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

#[derive(Default)]
pub(super) struct Solver {
    nodes: Vec<Node>,
    active: Vec<usize>,
    next_active: Vec<usize>,
}

impl Solver {
    /// Returns the ordered list of break indices in `items` (ending with the
    /// finishing forced break `items.len() - 1`), or `None` if no feasible break
    /// sequence exists under `(allow_auto, max_r, emergency_stretch)` or if
    /// `work_budget` is exhausted.
    #[expect(
        clippy::too_many_arguments,
        reason = "Knuth-Plass DP pass needs items, prefix sums, config, mode, tolerances, and work budget"
    )]
    pub(super) fn solve(
        &mut self,
        items: &[KpItem],
        prefix: &Prefix,
        config: BreakConfig,
        has_cjk_items: bool,
        allow_auto: bool,
        max_r: f64,
        emergency_stretch: f64,
        work_budget: &mut usize,
    ) -> Option<Vec<usize>> {
        let Self {
            nodes,
            active,
            next_active,
        } = self;
        nodes.clear();
        active.clear();
        let first_start = prefix.at(0).next_box;
        if first_start >= items.len() {
            return None;
        }
        nodes.push(Node {
            pos: 0,
            start: prefix.at(first_start),
            next_left_prot: line_left_protrusion(items, first_start, config),
            fitness: 1,
            flagged: false,
            demerits: 0.0,
            prev: None,
            line_no: 0,
        });
        active.push(0);
        let max_right_prot_slack = if config.protrusion {
            config.base_size.min(config.max_right_protrusion.max(0.0))
        } else {
            0.0
        };
        let expansion = if !has_cjk_items && config.expansion && config.align == Align::Justify {
            MAX_EXPANSION
        } else {
            0.0
        };
        let ragged_slack_body =
            (3.0 * config.base_size).max(config.width * 0.25) + emergency_stretch;

        for b in 0..items.len() {
            let Some((pen_w, penalty, flagged)) = legal_break(items, b, allow_auto) else {
                continue;
            };

            let is_final = penalty <= NEG_INF_PENALTY;
            let sums = prefix.at(b);
            let b_w = sums.w + pen_w;
            let right_prot = line_right_protrusion(items, prefix, first_start, b, is_final, config);
            let all_active_started = active
                .last()
                .and_then(|&idx| nodes.get(idx))
                .is_some_and(|n| n.start.next_box <= b && n.start.next_box < items.len());
            // Best candidate predecessor for each of the 4 fitness classes.
            let mut best: [Option<(usize, f64)>; 4] = [None; 4];
            next_active.clear();

            for (pos_in_active, &a_idx) in active.iter().enumerate() {
                if *work_budget == 0 {
                    return None;
                }
                *work_budget -= 1;

                let Some(a) = nodes.get(a_idx) else {
                    continue;
                };
                let start = a.start.next_box;
                if start >= items.len() || b < start {
                    continue;
                }

                let actual_w = b_w - a.start.w;
                let y = sums.y - a.start.y;
                let exp_budget = expansion * (sums.exp - a.start.exp);

                // Monotonicity early-break: `active` is ordered by ascending
                // `start`, so `actual_w`, `y`, and `exp_budget` are
                // monotonically non-increasing along `active`. Once a body line
                // (`line_no > 0`) cannot reach `config.width` even at `max_r`,
                // every later active node is also strictly too short and cannot
                // be feasible or overfull.
                if !is_final && a.line_no > 0 && all_active_started {
                    let max_stretch = if config.align == Align::Justify {
                        (y + exp_budget + emergency_stretch) * max_r
                    } else {
                        ragged_slack_body * max_r
                    };
                    if actual_w + max_stretch < config.width - 0.01 {
                        next_active.extend_from_slice(active.at(pos_in_active..));
                        break;
                    }
                }

                let z = sums.z - a.start.z;
                let line_w = if a.line_no == 0 && config.text_indent != 0.0 {
                    (config.width - config.text_indent).max(1.0)
                } else {
                    config.width
                };
                let left_prot = if a.line_no == 0 && config.text_indent > 0.0 {
                    0.0
                } else {
                    a.next_left_prot
                };
                let fit = LineFit {
                    actual_w,
                    target_w: line_w + left_prot + right_prot,
                    line_w,
                    y,
                    z,
                    exp_budget,
                };
                let r = adjustment_ratio(fit, is_final, config, emergency_stretch);

                // Keep active node alive unless it is irreversibly overfull (even
                // allowing for right-margin protrusion at a future break) or we
                // hit a forced break.
                let shrink_allowance = if config.align == Align::Justify {
                    z + exp_budget
                } else {
                    0.0
                };
                let overfull_beyond_slack =
                    actual_w - shrink_allowance > line_w + left_prot + max_right_prot_slack + 0.01;
                if !is_final && !overfull_beyond_slack {
                    next_active.push(a_idx);
                }

                if r >= -1.0 && r <= max_r {
                    let class = fitness_class(r);
                    let cjk_widow = has_cjk_items
                        && is_final
                        && a.line_no > 0
                        && is_cjk_widow_last_line(items, start, b, config.base_size);
                    let total =
                        a.demerits + line_demerits(r, class, penalty, flagged, a, cjk_widow);
                    let slot = &mut best[usize::from(class)];
                    if slot.is_none_or(|(_, prev_best)| total < prev_best) {
                        *slot = Some((a_idx, total));
                    }
                }
            }

            // Insert up to 4 best nodes (one per fitness class) at break `b`.
            push_best_nodes(nodes, next_active, best, b, flagged, || {
                let start = prefix.at(b + 1).next_box;
                let left_prot = line_left_protrusion(items, start, config);
                (prefix.at(start), left_prot)
            });

            std::mem::swap(active, next_active);
            if active.is_empty() {
                return None;
            }
        }

        best_path(nodes, active, items.len().saturating_sub(1))
    }
}

fn legal_break(items: &[KpItem], b: usize, allow_auto: bool) -> Option<(f64, i32, bool)> {
    // Determine whether item `b` is a legal break point.
    match items[b] {
        KpItem::Box { .. } => None,
        KpItem::Glue { .. } => {
            // Legal break at glue only if immediately preceded by a box.
            if b == 0 || !matches!(items[b - 1], KpItem::Box { .. }) {
                return None;
            }
            Some((0.0, 0, false))
        }
        KpItem::Penalty {
            width,
            penalty,
            flagged,
            auto_hyphen,
            ..
        } => {
            if penalty >= INF_PENALTY || (auto_hyphen && !allow_auto) {
                return None;
            }
            Some((width, penalty, flagged))
        }
    }
}

#[derive(Clone, Copy)]
struct LineFit {
    actual_w: f64,
    target_w: f64,
    line_w: f64,
    y: f64,
    z: f64,
    exp_budget: f64,
}

fn adjustment_ratio(
    fit: LineFit,
    is_final: bool,
    config: BreakConfig,
    emergency_stretch: f64,
) -> f64 {
    let LineFit {
        actual_w,
        target_w,
        line_w,
        y,
        z,
        exp_budget,
    } = fit;
    if is_final {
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
            let ragged_slack = (3.0 * config.base_size).max(line_w * 0.25) + emergency_stretch;
            (target_w - actual_w) / ragged_slack
        }
    }
}

fn line_demerits(r: f64, class: u8, penalty: i32, flagged: bool, a: &Node, cjk_widow: bool) -> f64 {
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
    if a.line_no > 0 && (i32::from(a.fitness) - i32::from(class)).abs() > 1 {
        demerits += FITNESS_DEMERITS;
    }
    if cjk_widow {
        // JLReq §3.9 / CLReq §3.4.3: strongly discourage leaving a
        // lone single CJK character (+ punctuation/note marker) on
        // the final line of a multi-line paragraph.
        demerits += 200_000.0;
    }
    demerits
}

fn push_best_nodes(
    nodes: &mut Vec<Node>,
    next_active: &mut Vec<usize>,
    best: [Option<(usize, f64)>; 4],
    b: usize,
    flagged: bool,
    line_start: impl FnOnce() -> (Sums, f64),
) {
    if best.iter().all(Option::is_none) {
        return;
    }
    let (start, next_left_prot) = line_start();
    for (fitness, candidate) in (0..).zip(best) {
        if let Some((prev, demerits)) = candidate {
            let line_no = nodes.get(prev).map_or(0, |n| n.line_no) + 1;
            next_active.push(nodes.len());
            nodes.push(Node {
                pos: b,
                start,
                next_left_prot,
                fitness,
                flagged,
                demerits,
                prev: Some(prev),
                line_no,
            });
        }
    }
}

fn best_path(nodes: &[Node], active: &[usize], final_pos: usize) -> Option<Vec<usize>> {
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
