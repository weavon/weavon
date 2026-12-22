use super::*;

/// Converts the chosen Knuth–Plass break indices into rendered [`Line`]s with
/// exact interword justification, optical margin alignment, and bounded `Tz`.
pub(super) fn build_lines(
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
            push_ragged_line(&mut line, line_items, insert_hyphen, left_prot, indent, ts);
            lines.push(line);
            continue;
        }

        let segs = collect_justified_segs(line_items, insert_hyphen, has_rtl, ts);
        justify_line(&mut line, segs, indent, left_prot, right_prot, config);
        lines.push(line);
    }

    lines
}

fn push_ragged_line(
    line: &mut Line,
    line_items: &[KpItem],
    insert_hyphen: Option<StyleId>,
    left_prot: f64,
    indent: f64,
    ts: &mut Typeset,
) {
    // Non-justified line (or flush-left final line): merge consecutive
    // same-style text runs cleanly via `Line::push`.
    for item in line_items {
        match item {
            KpItem::Box { payload, width, .. } => {
                push_payload(line, payload, *width, ts);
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
    recompute_line_width(line, ts);
    line.left_protrusion = left_prot;
    line.indent = indent;
    line.tz = 100.0;
    line.justified = false;
}

fn collect_justified_segs(
    line_items: &[KpItem],
    insert_hyphen: Option<StyleId>,
    has_rtl: bool,
    ts: &mut Typeset,
) -> Vec<(Seg, bool, f64)> {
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
    segs
}

fn justify_line(
    line: &mut Line,
    mut segs: Vec<(Seg, bool, f64)>,
    indent: f64,
    left_prot: f64,
    right_prot: f64,
    config: BreakConfig,
) {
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
}

pub(super) fn payload_to_seg_take(payload: &mut BoxPayload, width: f64, ts: &Typeset) -> Seg {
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

pub(super) fn payload_to_seg(payload: &BoxPayload, width: f64, ts: &Typeset) -> Seg {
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

pub(super) fn push_payload(line: &mut Line, payload: &BoxPayload, width: f64, ts: &mut Typeset) {
    line.push(payload_to_seg(payload, width, ts));
}

pub(super) fn push_justified_payload(out: &mut Vec<(Seg, bool)>, payload: &BoxPayload, width: f64) {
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
