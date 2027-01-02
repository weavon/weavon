use super::*;

/// The place of one line in the items of its paragraph.
pub(super) struct LineFrame {
    pub(super) insert_hyphen: Option<StyleId>,
    pub(super) is_justified: bool,
    /// The width of the text, with its protrusion into both margins.
    pub(super) width: f64,
}

/// Finds the items, the indent and the protrusion of each line between the
/// chosen Knuth–Plass breaks. `fill` sets the segments of a line that has items.
pub(super) fn place_lines(
    items: &mut [KpItem],
    prefix: &Prefix,
    breaks: &[usize],
    anchors: &[(usize, String)],
    config: BreakConfig,
    fill: &mut dyn FnMut(&mut Line, &mut [KpItem], &LineFrame),
) -> Vec<Line> {
    let mut lines = Vec::with_capacity(breaks.len());
    let mut line_start_search = 0usize;
    let mut anchor_cursor = 0usize;

    for (line_idx, &brk) in breaks.iter().enumerate() {
        let is_final = line_idx + 1 == breaks.len();
        let start = prefix.at(line_start_search).next_box;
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

        if line_idx == 0 {
            line.indent = config.text_indent;
        }
        if line.indent <= 0.0 {
            line.left_protrusion = line_left_protrusion(items, start, config);
        }
        let right_prot = line_right_protrusion(items, prefix, start, brk, is_final, config);
        let frame = LineFrame {
            insert_hyphen,
            is_justified: config.align == Align::Justify && !is_final,
            width: (config.width - line.indent).max(1.0) + line.left_protrusion + right_prot,
        };
        fill(
            &mut line,
            items.get_mut(start..end).unwrap_or_default(),
            &frame,
        );
        lines.push(line);
    }

    lines
}

/// Converts the chosen Knuth–Plass break indices into rendered [`Line`]s with
/// exact interword justification, optical margin alignment, and bounded `Tz`.
pub(super) fn build_lines(
    items: &mut [KpItem],
    prefix: &Prefix,
    breaks: &[usize],
    anchors: &[(usize, String)],
    config: BreakConfig,
    has_rtl: bool,
    ts: &mut Typeset,
) -> Vec<Line> {
    let mut fill = |line: &mut Line, items: &mut [KpItem], frame: &LineFrame| {
        if frame.is_justified {
            let (segs, spaces) = collect_justified_segs(items, frame.insert_hyphen, has_rtl, ts);
            justify_line(line, segs, &spaces, frame.width, config.expansion);
        } else {
            push_ragged_line(line, items, frame.insert_hyphen, ts);
        }
    };
    place_lines(items, prefix, breaks, anchors, config, &mut fill)
}

fn push_ragged_line(
    line: &mut Line,
    line_items: &[KpItem],
    insert_hyphen: Option<StyleId>,
    ts: &mut Typeset,
) {
    // Non-justified line (or flush-left final line): merge consecutive
    // same-style text runs cleanly via `Line::push`.
    for item in line_items {
        match item {
            KpItem::Box { payload, width, .. } => {
                line.push(payload_to_seg(payload, *width));
            }
            KpItem::Glue {
                kind: GlueKind::WordSpace(style),
                ..
            } => {
                line.push(Seg::text(" ".into(), *style, ts));
            }
            KpItem::Glue { .. } | KpItem::Penalty { .. } => {}
        }
    }
    if let Some(style) = insert_hyphen {
        line.push(Seg::discretionary_hyphen(style, ts));
    }
    // Re-measure merged text segments for exact width accounting.
    recompute_line_width(line, ts);
    line.tz = 100.0;
    line.justified = false;
}

fn collect_justified_segs(
    line_items: &[KpItem],
    insert_hyphen: Option<StyleId>,
    has_rtl: bool,
    ts: &mut Typeset,
) -> (Vec<Seg>, Vec<Option<f64>>) {
    let mut segs: Vec<Seg> = Vec::with_capacity(line_items.len() / 2 + 2);
    let mut spaces: Vec<Option<f64>> = Vec::with_capacity(segs.capacity());
    for item in line_items {
        match item {
            KpItem::Box { payload, width, .. } => {
                if let (Some(word), Some(None)) = (segs.last_mut(), spaces.last())
                    && extend_word(word, payload, *width)
                {
                    continue;
                }
                segs.push(payload_to_seg(payload, *width));
                spaces.push(None);
            }
            KpItem::Glue {
                kind: GlueKind::WordSpace(style),
                width,
                ..
            } => {
                if !has_rtl
                    && let (Some(word), Some(slot @ None)) = (segs.last_mut(), spaces.last_mut())
                    && word.boxed.is_none()
                    && word.style == *style
                    && word.expandable != ts.style(*style).mono
                {
                    word.text.push(' ');
                    *slot = Some(*width);
                    continue;
                }
                spaces.push(Some(*width));
                segs.push(Seg::text(" ".into(), *style, ts));
            }
            KpItem::Glue { .. } | KpItem::Penalty { .. } => {}
        }
    }
    if let Some(style) = insert_hyphen {
        segs.push(Seg::discretionary_hyphen(style, ts));
        spaces.push(None);
    }
    for seg in &mut segs {
        if seg.boxed.is_none() {
            seg.width = ts.measure(&seg.text, seg.style);
            seg.raw_width = seg.width;
        }
    }
    (segs, spaces)
}

/// Adds a fragment of the same word, for example the next syllable, to `word`.
/// Returns `false` when the fragment needs its own segment.
fn extend_word(word: &mut Seg, payload: &BoxPayload, width: f64) -> bool {
    let BoxPayload::Text {
        text,
        style,
        expandable,
        raw_width,
        lead_shift,
        prefer_cjk_font,
        ..
    } = payload
    else {
        return false;
    };
    let same = *lead_shift == 0.0
        && (*raw_width - width).abs() < 1e-6
        && word.boxed.is_none()
        && !word.discretionary_hyphen
        && word.lead_shift == 0.0
        && (word.raw_width - word.width).abs() < 1e-6
        && word.style == *style
        && word.expandable == *expandable
        && word.prefer_cjk_font == *prefer_cjk_font;
    if same {
        word.text.push_str(text);
        word.width += width;
        word.raw_width += *raw_width;
    }
    same
}

fn justify_line(
    line: &mut Line,
    mut segs: Vec<Seg>,
    spaces: &[Option<f64>],
    target_w: f64,
    can_expand: bool,
) {
    let space_weight_total: f64 = spaces.iter().flatten().sum();
    let (mut w_exp, mut w_fixed) = (0.0, 0.0);
    for seg in &segs {
        if seg.boxed.is_none() && seg.expandable {
            w_exp += seg.width;
        } else {
            w_fixed += seg.width;
        }
    }
    let natural_w = w_exp + w_fixed;
    let delta = target_w - natural_w;

    // Compute bounded horizontal glyph expansion `Tz` (strictly 98.0..=102.0).
    let tz = if can_expand && w_exp > 1.0 && delta.abs() > 0.25 {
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
        for (seg, space) in segs.iter_mut().zip(spaces) {
            if let Some(space) = space {
                seg.extra_advance = rem_delta * (space / space_weight_total);
            }
        }
        line.justified = true;
        line.width = target_w;
    } else {
        // No interword space on this line: render flush-left (with bounded Tz if shrunk).
        line.justified = false;
        line.width = scaled_natural_w;
    }

    line.tz = tz;
    line.segs = segs;
}

pub(super) fn payload_to_seg_take(payload: &mut BoxPayload, width: f64) -> Seg {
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
        other => payload_to_seg(other, width),
    }
}

pub(super) fn payload_to_seg(payload: &BoxPayload, width: f64) -> Seg {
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
        BoxPayload::Image(image, style) => Seg::boxed(SegBox::Image(image.clone()), *style, width),
        BoxPayload::Math(math) => Seg::boxed(SegBox::Math(*math), math.style, width),
        BoxPayload::Checkbox(kind, style) => Seg::boxed(SegBox::Checkbox(*kind), *style, width),
        BoxPayload::Ruby(ruby) => Seg::ruby(ruby, width),
    }
}

pub(super) fn recompute_line_width(line: &mut Line, ts: &mut Typeset) {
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
