use super::*;

/// One glue slot attached to the trailing edge of a segment in [`build_lines_cjk`].
#[derive(Clone, Copy)]
pub(super) struct CjkLineGlue {
    pub(super) natural: f64,
    pub(super) stretch: f64,
    pub(super) shrink: f64,
    pub(super) kind: GlueKind,
}

/// Converts Knuth–Plass break indices of a CJK-bearing paragraph into [`Line`]s
/// with exact autospace, adjacent punctuation compression, line-edge trimming,
/// and CLReq §3.4.2 / JLReq §3.8.2–3.8.3 / KLReq §2.6 priority-tiered
/// justification.
pub(super) fn build_lines_cjk(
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

        let mut entries = collect_cjk_line_entries(line_items, insert_hyphen, ts);
        restore_edge_ruby_overhang(&mut entries);

        if !justify {
            push_ragged_cjk_line(&mut line, entries, left_prot, indent, ts);
            lines.push(line);
            continue;
        }

        justify_cjk_line(
            &mut line, entries, indent, left_prot, right_prot, config, ts,
        );
        lines.push(line);
    }

    lines
}

fn collect_cjk_line_entries(
    line_items: &mut [KpItem],
    insert_hyphen: Option<StyleId>,
    ts: &mut Typeset,
) -> Vec<(Seg, Option<CjkLineGlue>)> {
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
    entries
}

fn restore_edge_ruby_overhang(entries: &mut [(Seg, Option<CjkLineGlue>)]) {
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
}

fn push_ragged_cjk_line(
    line: &mut Line,
    entries: Vec<(Seg, Option<CjkLineGlue>)>,
    left_prot: f64,
    indent: f64,
    ts: &mut Typeset,
) {
    for (mut seg, glue) in entries {
        if let Some(g) = glue {
            seg.extra_advance += g.natural;
        }
        push_cjk_seg(line, seg, ts);
    }
    line.has_cjk_spacing = true;
    line.width = line.segs.iter().map(|s| s.width + s.extra_advance).sum();
    line.left_protrusion = left_prot;
    line.indent = indent;
    line.tz = 100.0;
    line.justified = false;
}

fn justify_cjk_line(
    line: &mut Line,
    entries: Vec<(Seg, Option<CjkLineGlue>)>,
    indent: f64,
    left_prot: f64,
    right_prot: f64,
    config: BreakConfig,
    ts: &mut Typeset,
) {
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
    let has_elastic = (rem > 0.0 && total_stretch > 1e-6)
        || (rem < 0.0 && total_shrink > 1e-6)
        || rem.abs() <= 1e-6;
    let force_ragged = distribute_cjk_slack(
        &entries,
        &mut adjusts,
        &mut rem,
        total_stretch,
        total_shrink,
        config.base_size,
    );

    for ((mut seg, glue), adj) in entries.into_iter().zip(adjusts) {
        if let Some(g) = glue {
            seg.extra_advance += g.natural + adj;
        }
        push_cjk_seg(line, seg, ts);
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
}

fn distribute_cjk_slack(
    entries: &[(Seg, Option<CjkLineGlue>)],
    adjusts: &mut [f64],
    rem: &mut f64,
    total_stretch: f64,
    total_shrink: f64,
    base_size: f64,
) -> bool {
    let mut force_ragged = false;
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

    if *rem > 1e-6 && total_stretch > 1e-6 {
        if has_hangul {
            force_ragged =
                distribute_hangul_slack(entries, adjusts, rem, has_word_space, base_size);
        } else {
            // Match xeCJK: spread positive justification slack evenly across
            // all inter-character, autospace, word-space, and punctuation glues
            // proportionally so single commas and stops (`，`, `。`, `、`) do
            // not open wide holes while ideograph gaps stay unstretched.
            distribute_glue_tier(entries, adjusts, rem, true, |k| {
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
            if *rem > 1e-6 {
                let scale = *rem / total_stretch;
                for ((_, g), adj) in entries.iter().zip(adjusts.iter_mut()) {
                    if let Some(g) = g
                        && g.stretch > 0.0
                    {
                        *adj += g.stretch * scale;
                    }
                }
            }
        }
    } else if *rem < -1e-6 && total_shrink > 1e-6 {
        // Tier 1: outer and compressed fullwidth punctuation spaces shrink first (JLReq §3.8.2).
        distribute_glue_tier(entries, adjusts, rem, false, |k| {
            matches!(
                k,
                GlueKind::Cjk(CjkGlueKind::PunctOuter | CjkGlueKind::PunctCompressed)
            )
        });
        // Tier 2: word spaces and CJK–Latin autospace.
        distribute_glue_tier(entries, adjusts, rem, false, |k| {
            matches!(
                k,
                GlueKind::WordSpace(_) | GlueKind::Cjk(CjkGlueKind::Autospace)
            )
        });
        // Tier 3: inter-character CJK glue.
        distribute_glue_tier(entries, adjusts, rem, false, |k| {
            matches!(k, GlueKind::Cjk(CjkGlueKind::InterChar))
        });
        if *rem < -1e-6 {
            let scale = *rem / total_shrink;
            for ((_, g), adj) in entries.iter().zip(adjusts.iter_mut()) {
                if let Some(g) = g
                    && g.shrink > 0.0
                {
                    *adj += g.shrink * scale;
                }
            }
        }
    }
    force_ragged
}

fn distribute_hangul_slack(
    entries: &[(Seg, Option<CjkLineGlue>)],
    adjusts: &mut [f64],
    rem: &mut f64,
    has_word_space: bool,
    base_size: f64,
) -> bool {
    // KLReq §2.6 + verified xeCJK/Word behavior for Korean:
    // 1. Word spaces absorb justification slack first (up to 2x stretch).
    // 2. Hangul syllables accept at most 0.03 em extra spacing.
    // 3. Remaining slack goes to word spaces up to 4x stretch.
    // 4. If an abnormally short line still exceeds those limits,
    //    set that line flush-left rather than letter-spacing Hangul.
    let syl_cap = 0.03 * base_size;
    if has_word_space {
        distribute_scaled_tier(entries, adjusts, rem, 2.0, |k| {
            matches!(
                k,
                GlueKind::WordSpace(_)
                    | GlueKind::Cjk(CjkGlueKind::PunctOuter | CjkGlueKind::PunctCompressed)
            )
        });
    }
    if *rem > 1e-6 {
        distribute_capped_tier(entries, adjusts, rem, syl_cap, |k| {
            matches!(
                k,
                GlueKind::Cjk(CjkGlueKind::InterChar | CjkGlueKind::Autospace)
            )
        });
    }
    if *rem > 1e-6 && has_word_space {
        distribute_scaled_tier(entries, adjusts, rem, 2.0, |k| {
            matches!(k, GlueKind::WordSpace(_))
        });
    }
    if *rem > 0.5 {
        adjusts.fill(0.0);
        return true;
    }
    false
}

/// Pushes one segment onto a CJK line, merging it with the preceding segment
/// only when the seam pair `(last_char, first_char)` has zero pairwise kerning.
/// This prevents GPOS kana kerning in CFF fonts (such as Hiragino Mincho ProN)
/// from silently shrinking a merged run after Knuth-Plass computed line widths
/// and leaving a phantom gap before a following punctuation mark.
pub(super) fn push_cjk_seg(line: &mut Line, seg: Seg, ts: &mut Typeset) {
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
        let font = ts.style(seg.style).font();
        if ts
            .fonts_mut()
            .pair_has_zero_kern(a, b, font, seg.prefer_cjk_font)
        {
            line.push(seg);
            return;
        }
    }
    line.width += seg.width + seg.extra_advance;
    line.segs.push(seg);
}

pub(super) fn distribute_glue_tier(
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
pub(super) fn distribute_scaled_tier(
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
pub(super) fn distribute_capped_tier(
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
