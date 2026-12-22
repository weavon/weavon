use super::*;

/// One soft-hyphen-delimited chunk inside a greedy-wrapped word.
pub(super) struct GreedySyllable {
    pub(super) segs: Vec<Seg>,
    pub(super) width: f64,
    /// Style for the discretionary hyphen inserted when breaking immediately
    /// after this syllable, or `None` for the final syllable of the word.
    pub(super) soft_hyphen_style: Option<StyleId>,
}

impl GreedySyllable {
    pub(super) fn new() -> Self {
        Self {
            segs: Vec::new(),
            width: 0.0,
            soft_hyphen_style: None,
        }
    }

    pub(super) fn push(&mut self, seg: Seg) {
        self.width += seg.width;
        self.segs.push(seg);
    }
}

/// Wraps pieces greedily into lines of at most `width` points, honoring
/// explicit soft hyphens (`U+00AD`) as discretionary break opportunities.
pub(crate) fn wrap(pieces: &[Piece], width: f64, ts: &mut Typeset) -> Vec<Line> {
    wrap_with_soft_hyphens(pieces, width, true, ts)
}

/// Wraps pieces greedily into lines of at most `width` points. When
/// `allow_soft_hyphens` is `true`, explicit soft hyphens (`U+00AD`) act as
/// break opportunities (emitting a discretionary hyphen with `/ActualText`
/// `<FEFF00AD>` when broken) and unused soft hyphens are stripped.
pub(crate) fn wrap_with_soft_hyphens(
    pieces: &[Piece],
    width: f64,
    allow_soft_hyphens: bool,
    ts: &mut Typeset,
) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut line = Line::default();
    let mut word: Vec<GreedySyllable> = Vec::new();
    let mut space: Option<Seg> = None;

    let push_to_cur = |word: &mut Vec<GreedySyllable>, seg: Seg| {
        if word.is_empty() {
            word.push(GreedySyllable::new());
        }
        if let Some(last) = word.last_mut() {
            last.push(seg);
        }
    };

    for piece in pieces {
        match piece {
            Piece::Text(text, style) => {
                let starts_shy = allow_soft_hyphens && text.starts_with('\u{00AD}');
                let ends_shy = allow_soft_hyphens && text.ends_with('\u{00AD}');
                if starts_shy
                    && let Some(last) = word.last_mut()
                    && !last.segs.is_empty()
                    && last.soft_hyphen_style.is_none()
                {
                    last.soft_hyphen_style = Some(*style);
                    word.push(GreedySyllable::new());
                }
                let (clean, soft_offsets) = hyphen::strip_soft_hyphens(text);
                if !clean.is_empty() {
                    if !allow_soft_hyphens || soft_offsets.is_empty() {
                        push_to_cur(&mut word, Seg::text(clean, *style, ts));
                    } else {
                        let mut prev = 0usize;
                        for offset in soft_offsets {
                            if offset <= prev
                                || offset >= clean.len()
                                || !clean.is_char_boundary(offset)
                            {
                                continue;
                            }
                            push_to_cur(
                                &mut word,
                                Seg::text(str_range(&clean, prev, offset).to_owned(), *style, ts),
                            );
                            if let Some(last) = word.last_mut() {
                                last.soft_hyphen_style = Some(*style);
                            }
                            word.push(GreedySyllable::new());
                            prev = offset;
                        }
                        if prev < clean.len() {
                            push_to_cur(
                                &mut word,
                                Seg::text(str_from(&clean, prev).to_owned(), *style, ts),
                            );
                        }
                    }
                }
                if ends_shy
                    && let Some(last) = word.last_mut()
                    && !last.segs.is_empty()
                    && last.soft_hyphen_style.is_none()
                {
                    last.soft_hyphen_style = Some(*style);
                    word.push(GreedySyllable::new());
                }
            }
            Piece::Image(image) => {
                let (w, h) = fit((image.width, image.height), width, image.inline_cap());
                let baseline = image.baseline_at(h);
                push_to_cur(
                    &mut word,
                    Seg {
                        text: String::new(),
                        style: image.style,
                        width: w,
                        raw_width: w,
                        lead_shift: 0.0,
                        extra_advance: 0.0,
                        expandable: false,
                        boxed: Some(SegBox::Image(SegImage {
                            image: image.image,
                            height: h,
                            alt: image.alt.clone(),
                            align: image.align,
                            baseline,
                        })),
                        discretionary_hyphen: false,
                        prefer_cjk_font: false,
                    },
                );
            }
            Piece::Math(math) => push_to_cur(
                &mut word,
                Seg {
                    text: String::new(),
                    style: math.style,
                    width: math.width,
                    raw_width: math.width,
                    lead_shift: 0.0,
                    extra_advance: 0.0,
                    expandable: false,
                    boxed: Some(SegBox::Math(*math)),
                    discretionary_hyphen: false,
                    prefer_cjk_font: false,
                },
            ),
            Piece::Checkbox(kind, style) => {
                push_to_cur(&mut word, Seg::checkbox(*kind, *style, ts));
            }
            Piece::TocPage(text, style, _) => {
                push_to_cur(&mut word, Seg::text(text.clone(), *style, ts));
            }
            Piece::Ruby(ruby) => {
                push_to_cur(
                    &mut word,
                    Seg {
                        text: ruby.base.clone(),
                        style: ruby.style,
                        width: ruby.width,
                        raw_width: ruby.width,
                        lead_shift: 0.0,
                        extra_advance: 0.0,
                        expandable: false,
                        boxed: Some(SegBox::Ruby(ruby.clone())),
                        discretionary_hyphen: false,
                        prefer_cjk_font: false,
                    },
                );
            }
            Piece::Space(style) => {
                place_word(&mut word, &mut space, &mut line, &mut lines, width, ts);
                if !line.segs.is_empty() && space.is_none() {
                    space = Some(Seg::text(" ".to_owned(), *style, ts));
                }
            }
            Piece::Soft => place_word(&mut word, &mut space, &mut line, &mut lines, width, ts),
            Piece::Break => {
                place_word(&mut word, &mut space, &mut line, &mut lines, width, ts);
                line.hard_break_after = true;
                lines.push(std::mem::take(&mut line));
                space = None;
            }
            Piece::Anchor(id) => line.anchors.push(id.clone()),
        }
    }
    place_word(&mut word, &mut space, &mut line, &mut lines, width, ts);
    if !line.segs.is_empty() || !line.anchors.is_empty() {
        lines.push(line);
    }
    lines
}

/// Returns `true` when `c` continues the preceding grapheme cluster and must
/// not be separated onto a new line during a forced break (combining marks,
/// Arabic harakat, Hebrew niqqud, Indic/Thai/Khmer/Myanmar/Tibetan marks,
/// Hangul Jamo, variation selectors, joiners, and emoji modifiers).
pub(super) fn continues_grapheme_cluster(prev: char, c: char) -> bool {
    let p = u32::from(prev);
    let u = u32::from(c);
    // ZWJ joins the following character into the cluster, and Indic virama /
    // Khmer coeng bind the following consonant into the conjunct.
    if matches!(
        p,
        0x200D
            | 0x094D
            | 0x09CD
            | 0x0A4D
            | 0x0ACD
            | 0x0B4D
            | 0x0BCD
            | 0x0C4D
            | 0x0CCD
            | 0x0D4D
            | 0x0DCA
            | 0x1039
            | 0x17D2
    ) {
        return true;
    }
    // Hangul conjoining Jamo sequences (L + V + T).
    let prev_l = matches!(p, 0x1100..=0x115F | 0xA960..=0xA97C);
    let prev_v = matches!(p, 0x1160..=0x11A7 | 0xD7B0..=0xD7C6);
    let prev_t = matches!(p, 0x11A8..=0x11FF | 0xD7CB..=0xD7FB);
    let prev_lv = (0xAC00..=0xD7A3).contains(&p) && (p - 0xAC00).is_multiple_of(28);
    let prev_lvt = (0xAC00..=0xD7A3).contains(&p) && !(p - 0xAC00).is_multiple_of(28);
    let cur_l = matches!(u, 0x1100..=0x115F | 0xA960..=0xA97C);
    let cur_v = matches!(u, 0x1160..=0x11A7 | 0xD7B0..=0xD7C6);
    let cur_t = matches!(u, 0x11A8..=0x11FF | 0xD7CB..=0xD7FB);
    let cur_s = (0xAC00..=0xD7A3).contains(&u);
    if (prev_l && (cur_l || cur_v || cur_s))
        || ((prev_v || prev_lv) && (cur_v || cur_t))
        || ((prev_t || prev_lvt) && cur_t)
    {
        return true;
    }
    matches!(
        u,
        // Join controls, variation selectors, keycap combining mark, skin tones.
        0x200C..=0x200D
            | 0x20E3
            | 0xFE00..=0xFE0F
            | 0x1F3FB..=0x1F3FF
            | 0xE0100..=0xE01EF
            // Combining Diacritical Marks (General, Extended, Supplement, Symbols, Half).
            | 0x0300..=0x036F
            | 0x1AB0..=0x1AFF
            | 0x1DC0..=0x1DFF
            | 0x20D0..=0x20FF
            | 0xFE20..=0xFE2F
            // Cyrillic combining marks.
            | 0x0483..=0x0489
            // Hebrew niqqud and cantillation.
            | 0x0591..=0x05BD
            | 0x05BF
            | 0x05C1..=0x05C2
            | 0x05C4..=0x05C5
            | 0x05C7
            // Arabic harakat and Quranic annotation marks.
            | 0x0610..=0x061A
            | 0x064B..=0x065F
            | 0x0670
            | 0x06D6..=0x06DC
            | 0x06DF..=0x06E4
            | 0x06E7..=0x06E8
            | 0x06EA..=0x06ED
            | 0x08D3..=0x08E1
            | 0x08E3..=0x08FF
            // Syriac, Thaana, N'Ko combining marks.
            | 0x0711
            | 0x0730..=0x074A
            | 0x07A6..=0x07B0
            | 0x07EB..=0x07F3
            // Devanagari and Indic vowel/diacritic/virama marks.
            | 0x0900..=0x0903
            | 0x093A..=0x094F
            | 0x0951..=0x0957
            | 0x0962..=0x0963
            | 0x0981..=0x0983
            | 0x09BC
            | 0x09BE..=0x09C4
            | 0x09C7..=0x09C8
            | 0x09CB..=0x09CD
            | 0x09D7
            | 0x09E2..=0x09E3
            | 0x0A01..=0x0A03
            | 0x0A3C
            | 0x0A3E..=0x0A4D
            | 0x0A51
            | 0x0A70..=0x0A71
            | 0x0A75
            | 0x0A81..=0x0A83
            | 0x0ABC
            | 0x0ABE..=0x0ACD
            | 0x0AE2..=0x0AE3
            | 0x0B01..=0x0B03
            | 0x0B3C
            | 0x0B3E..=0x0B4D
            | 0x0B55..=0x0B57
            | 0x0B62..=0x0B63
            | 0x0B82
            | 0x0BBE..=0x0BCD
            | 0x0BD7
            | 0x0C00..=0x0C04
            | 0x0C3C
            | 0x0C3E..=0x0C4D
            | 0x0C55..=0x0C56
            | 0x0C62..=0x0C63
            | 0x0C81..=0x0C83
            | 0x0CBC
            | 0x0CBE..=0x0CCD
            | 0x0CD5..=0x0CD6
            | 0x0CE2..=0x0CE3
            | 0x0D00..=0x0D03
            | 0x0D3B..=0x0D3C
            | 0x0D3E..=0x0D4D
            | 0x0D57
            | 0x0D62..=0x0D63
            | 0x0D81..=0x0D83
            | 0x0DCA
            | 0x0DCF..=0x0DDF
            | 0x0DF2..=0x0DF3
            // Thai and Lao combining vowel and tone marks.
            | 0x0E31
            | 0x0E33..=0x0E3A
            | 0x0E47..=0x0E4E
            | 0x0EB1
            | 0x0EB3..=0x0EBC
            | 0x0EC8..=0x0ECD
            // Tibetan marks.
            | 0x0F18..=0x0F19
            | 0x0F35
            | 0x0F37
            | 0x0F39
            | 0x0F3E..=0x0F3F
            | 0x0F71..=0x0F84
            | 0x0F86..=0x0F87
            | 0x0F8D..=0x0FBC
            // Myanmar marks.
            | 0x102B..=0x103E
            | 0x1056..=0x1059
            | 0x105E..=0x1060
            | 0x1062..=0x1064
            | 0x1067..=0x106D
            | 0x1071..=0x1074
            | 0x1082..=0x108D
            | 0x108F
            | 0x109A..=0x109D
            // Khmer marks.
            | 0x17B4..=0x17D3
            | 0x17DD
            // Kana voicing marks.
            | 0x3099..=0x309A
    )
}

/// Splits `text` into grapheme-safe slices so forced line breaks never detach
/// combining marks or joiners from their base character.
pub(crate) fn grapheme_clusters(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut chars = text.char_indices();
    let Some((mut start, mut prev)) = chars.next() else {
        return out;
    };
    for (idx, c) in chars {
        if !continues_grapheme_cluster(prev, c) {
            if let Some(slice) = text.get(start..idx) {
                out.push(slice);
            }
            start = idx;
        }
        prev = c;
    }
    if let Some(tail) = text.get(start..) {
        out.push(tail);
    }
    out
}

pub(super) fn is_numeric_token(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 32 {
        return false;
    }
    let mut has_digit = false;
    for c in trimmed.chars() {
        if c.is_ascii_digit() {
            has_digit = true;
        } else if !matches!(
            c,
            '+' | '-' | '−' | '±' | '.' | ',' | '%' | '‰' | '$' | '€' | '£' | '¥' | '₩' | '°'
        ) {
            return false;
        }
    }
    has_digit
}

pub(super) fn push_char_broken_segs(
    segs: Vec<Seg>,
    line: &mut Line,
    lines: &mut Vec<Line>,
    width: f64,
    ts: &mut Typeset,
) {
    for mut seg in segs {
        if seg.boxed.is_some() {
            seg.width = seg.width.min(width.max(0.01));
            if !line.segs.is_empty() && line.width + seg.width > width + 0.01 {
                line.join_without_space = true;
                lines.push(std::mem::take(line));
            }
            line.push(seg);
            continue;
        }
        // Never break inside a numeric value (e.g. `0.871`, `+0.055`, `12,320`).
        if is_numeric_token(&seg.text) {
            if !line.segs.is_empty() && line.width + seg.width > width + 0.01 {
                line.join_without_space = true;
                lines.push(std::mem::take(line));
            }
            line.push(seg);
            continue;
        }
        let mut chunk = String::new();
        let mut chunk_width = 0.0f64;
        let mut chunk_clusters = 0usize;
        for cluster in grapheme_clusters(&seg.text) {
            let cluster_width = if cluster.len() <= 64 {
                ts.measure(cluster, seg.style)
            } else {
                ts.measure_uncached(cluster, seg.style)
            };
            if (!line.segs.is_empty() || !chunk.is_empty())
                && line.width + chunk_width + cluster_width > width + 0.01
            {
                if !chunk.is_empty() {
                    let exact_width = if chunk_clusters > 1 {
                        ts.measure_uncached(&chunk, seg.style)
                    } else {
                        chunk_width
                    };
                    line.push(Seg {
                        text: std::mem::take(&mut chunk),
                        style: seg.style,
                        width: exact_width,
                        raw_width: exact_width,
                        lead_shift: 0.0,
                        extra_advance: 0.0,
                        expandable: seg.expandable,
                        boxed: None,
                        discretionary_hyphen: false,
                        prefer_cjk_font: seg.prefer_cjk_font,
                    });
                }
                line.join_without_space = true;
                lines.push(std::mem::take(line));
                chunk.push_str(cluster);
                chunk_width = cluster_width;
                chunk_clusters = 1;
            } else {
                chunk.push_str(cluster);
                chunk_width += cluster_width;
                chunk_clusters += 1;
            }
        }
        if !chunk.is_empty() {
            let exact_width = if chunk_clusters > 1 {
                ts.measure_uncached(&chunk, seg.style)
            } else {
                chunk_width
            };
            line.push(Seg {
                text: chunk,
                style: seg.style,
                width: exact_width,
                raw_width: exact_width,
                lead_shift: 0.0,
                extra_advance: 0.0,
                expandable: seg.expandable,
                boxed: None,
                discretionary_hyphen: false,
                prefer_cjk_font: seg.prefer_cjk_font,
            });
        }
    }
}

pub(super) fn place_word(
    word: &mut Vec<GreedySyllable>,
    space: &mut Option<Seg>,
    line: &mut Line,
    lines: &mut Vec<Line>,
    width: f64,
    ts: &mut Typeset,
) {
    while word.last().is_some_and(|s| s.segs.is_empty()) {
        word.pop();
    }
    if let Some(last) = word.last_mut() {
        last.soft_hyphen_style = None;
    }
    if word.is_empty() {
        return;
    }
    let word_width: f64 = word.iter().map(|s| s.width).sum();
    let space_width = if line.segs.is_empty() {
        0.0
    } else {
        space.as_ref().map_or(0.0, |seg| seg.width)
    };
    if word.len() == 1 || line.width + space_width + word_width <= width + 0.01 {
        if !line.segs.is_empty() && line.width + space_width + word_width > width + 0.01 {
            line.join_without_space = space.is_none();
            lines.push(std::mem::take(line));
            *space = None;
        }
        if let Some(seg) = space.take()
            && !line.segs.is_empty()
        {
            line.push(seg);
        }
        if line.segs.is_empty() && word_width > width + 0.01 {
            for syl in word.drain(..) {
                push_char_broken_segs(syl.segs, line, lines, width, ts);
            }
            return;
        }
        for syl in word.drain(..) {
            for seg in syl.segs {
                line.push(seg);
            }
        }
        return;
    }

    // Multi-syllable word (with explicit soft hyphens) that does not fit whole
    // on the current line: greedily pack syllables + discretionary hyphen.
    let mut pending = std::mem::take(word);
    let mut suffix_w = vec![0.0f64; pending.len() + 1];
    let mut acc_suffix = 0.0f64;
    for (syl, slot) in pending.iter().zip(&mut suffix_w).rev() {
        acc_suffix += syl.width;
        *slot = acc_suffix;
    }
    let mut idx = 0usize;
    while idx < pending.len() {
        let lead_space_w = if line.segs.is_empty() {
            0.0
        } else {
            space.as_ref().map_or(0.0, |seg| seg.width)
        };
        let rem_w = suffix_w.get(idx).copied().unwrap_or(0.0);
        if line.width + lead_space_w + rem_w <= width + 0.01 {
            if let Some(seg) = space.take()
                && !line.segs.is_empty()
            {
                line.push(seg);
            }
            for syl in pending.drain(idx..) {
                for seg in syl.segs {
                    line.push(seg);
                }
            }
            return;
        }

        let mut best_k: Option<(usize, StyleId)> = None;
        let mut acc_w = line.width + lead_space_w;
        for (k, syl) in pending.iter().enumerate().skip(idx) {
            if k + 1 >= pending.len() {
                break;
            }
            acc_w += syl.width;
            if let Some(hyph_style) = syl.soft_hyphen_style {
                let hyph_w = ts.measure("-", hyph_style);
                if acc_w + hyph_w <= width + 0.01 {
                    best_k = Some((k, hyph_style));
                } else {
                    break;
                }
            }
        }

        if let Some((k, hyph_style)) = best_k {
            if let Some(seg) = space.take()
                && !line.segs.is_empty()
            {
                line.push(seg);
            }
            if let Some(slice) = pending.get_mut(idx..=k) {
                for syl in slice {
                    for seg in syl.segs.drain(..) {
                        line.push(seg);
                    }
                }
            }
            line.push(Seg::discretionary_hyphen(hyph_style, ts));
            line.join_without_space = true;
            lines.push(std::mem::take(line));
            *space = None;
            idx = k + 1;
            continue;
        }

        if !line.segs.is_empty() {
            line.join_without_space = space.is_none();
            lines.push(std::mem::take(line));
            *space = None;
            continue;
        }

        // Single syllable (plus any hyphen) exceeds `width` on an empty line.
        let Some(cur_syl) = pending.get_mut(idx) else {
            break;
        };
        let hyph_style = cur_syl.soft_hyphen_style;
        let segs = std::mem::take(&mut cur_syl.segs);
        push_char_broken_segs(segs, line, lines, width, ts);
        idx += 1;
        if let Some(next_syl) = pending.get(idx)
            && let Some(hs) = hyph_style
        {
            let next_rem_w = suffix_w.get(idx).copied().unwrap_or(0.0);
            let next_fits = line.width + next_rem_w <= width + 0.01
                || next_syl.soft_hyphen_style.is_some_and(|nhs| {
                    line.width + next_syl.width + ts.measure("-", nhs) <= width + 0.01
                });
            if !next_fits {
                let hyph_w = ts.measure("-", hs);
                if line.width + hyph_w <= width + 0.01 {
                    line.push(Seg::discretionary_hyphen(hs, ts));
                }
                lines.push(std::mem::take(line));
            }
        }
    }
}

pub(crate) fn widest_word(pieces: &[Piece], ts: &mut Typeset) -> f64 {
    let mut widest = 0.0f64;
    let mut current = 0.0;
    for piece in pieces {
        match piece {
            Piece::Text(text, style) => current += ts.measure(text, *style),
            Piece::Image(image) => {
                let scale = (image.inline_cap() / image.height.max(0.01)).min(1.0);
                current += image.width * scale;
            }
            Piece::Math(math) => current += math.width,
            Piece::Checkbox(_, style) => {
                current += Checkbox::advance(ts.style(*style).font_size());
            }
            Piece::Ruby(ruby) => current += ruby.width,
            Piece::TocPage(text, style, _) => current += ts.measure(text, *style),
            Piece::Space(_) | Piece::Break | Piece::Soft => {
                widest = widest.max(current);
                current = 0.0;
            }
            Piece::Anchor(_) => {}
        }
    }
    widest.max(current)
}
