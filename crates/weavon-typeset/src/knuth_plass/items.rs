use super::super::layout::ImagePiece;
use super::*;

/// Scans forward from `start` through the current whitespace-delimited token
/// once (O(token length)), returning `Some((token_end, forbids_auto_hyphen))`,
/// or `None` if the token is already guaranteed to push `items` past
/// [`MAX_KP_ITEMS`].
pub(super) fn scan_token_forbids_auto_hyphen(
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
                let mut dot = false;
                for byte in text.bytes() {
                    forbids |= matches!(byte, b'@' | b'/' | b'\\' | b'_');
                    dot |= byte == b'.';
                }
                forbids |= dot && text.contains("www.");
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
pub(super) struct BuiltItems {
    pub(super) items: Vec<KpItem>,
    pub(super) anchors: Vec<(usize, String)>,
    pub(super) has_rtl: bool,
    pub(super) has_cjk_items: bool,
}

impl BuiltItems {
    /// Ends the paragraph with the finishing glue and the forced break of
    /// Knuth and Plass, after the last box. `None` when it has too many items.
    pub(super) fn finished(mut self) -> Option<Self> {
        let is_space = |item: &KpItem| matches!(item, KpItem::Glue { .. } | KpItem::Penalty { .. });
        while self.items.pop_if(|item| is_space(item)).is_some() {}
        if self.items.is_empty() {
            return Some(self);
        }
        self.items.push(KpItem::Glue {
            width: 0.0,
            stretch: INF_STRETCH,
            shrink: 0.0,
            kind: GlueKind::Finishing,
        });
        self.items.push(KpItem::Penalty {
            width: 0.0,
            penalty: NEG_INF_PENALTY,
            flagged: false,
            auto_hyphen: false,
            insert_hyphen: None,
            hyphen_right_prot: 0.0,
        });
        (self.items.len() <= MAX_KP_ITEMS).then_some(self)
    }
}

/// Converts a `Piece::Break`-free slice into a Knuth–Plass item stream plus
/// anchor attachment points and an RTL flag, returning `None` immediately when
/// the item stream exceeds [`MAX_KP_ITEMS`].
pub(super) fn build_items(
    pieces: &[Piece],
    config: BreakConfig,
    ts: &mut Typeset,
) -> Option<BuiltItems> {
    let cap = pieces
        .len()
        .saturating_mul(2)
        .saturating_add(2)
        .min(MAX_KP_ITEMS + 2);
    let mut items = std::mem::take(&mut ts.scratch.items);
    items.reserve(cap);
    let mut stream = ItemStream {
        config,
        ts,
        items,
        anchors: Vec::new(),
        has_rtl: false,
        has_box: false,
        pending_space: None,
        token_end: 0,
        token_forbids_auto: false,
        breaks: Vec::new(),
        hyphen: None,
    };

    for (piece_idx, piece) in pieces.iter().enumerate() {
        if stream.items.len() > MAX_KP_ITEMS {
            return None;
        }
        match piece {
            Piece::Anchor(id) => {
                stream.anchors.push((stream.items.len(), id.clone()));
            }
            Piece::Space(style) => {
                if stream.has_box && stream.pending_space.is_none() {
                    stream.pending_space = Some(*style);
                }
            }
            Piece::Soft => stream.soft(),
            Piece::Break => {}
            Piece::Text(raw_text, style_id) => {
                stream.text(pieces, piece_idx, raw_text, *style_id)?;
                continue;
            }
            Piece::Image(image) => stream.image(image),
            Piece::Math(math) => {
                stream.flush_space();
                stream.items.push(KpItem::Box {
                    width: math.width,
                    expandable_width: 0.0,
                    payload: BoxPayload::Math(*math),
                });
                stream.has_box = true;
            }
            Piece::Checkbox(kind, style_id) => {
                stream.flush_space();
                let size = stream.ts.style(*style_id).font_size();
                stream.items.push(KpItem::Box {
                    width: Checkbox::advance(size),
                    expandable_width: 0.0,
                    payload: BoxPayload::Checkbox(*kind, *style_id),
                });
                stream.has_box = true;
            }
            Piece::Ruby(ruby) => {
                stream.flush_space();
                stream.items.push(KpItem::Box {
                    width: ruby.width,
                    expandable_width: 0.0,
                    payload: BoxPayload::Ruby(ruby.clone()),
                });
                stream.has_box = true;
            }
            // A table of contents page number breaks like text. The leader that
            // fills the gap is sized after the lines are built.
            Piece::TocPage(text, style_id, _) => {
                stream.flush_space();
                let expandable = !stream.ts.style(*style_id).mono;
                push_text_box(&mut stream.items, text, *style_id, expandable, stream.ts);
                stream.has_box = true;
            }
        }
        if stream.items.len() > MAX_KP_ITEMS {
            return None;
        }
    }

    BuiltItems {
        items: stream.items,
        anchors: stream.anchors,
        has_rtl: stream.has_rtl,
        has_cjk_items: false,
    }
    .finished()
}

struct ItemStream<'t> {
    config: BreakConfig,
    ts: &'t mut Typeset,
    items: Vec<KpItem>,
    anchors: Vec<(usize, String)>,
    has_rtl: bool,
    has_box: bool,
    pending_space: Option<StyleId>,
    token_end: usize,
    token_forbids_auto: bool,
    breaks: Vec<usize>,
    hyphen: Option<(StyleId, f64)>,
}

impl ItemStream<'_> {
    fn flush_space(&mut self) {
        if let Some(space_style) = self.pending_space.take() {
            push_space_glue(&mut self.items, space_style, self.ts);
        }
    }

    fn soft(&mut self) {
        if self.has_box && self.pending_space.is_none() {
            let after_non_hyphen_penalty = matches!(
                self.items.last(),
                Some(KpItem::Penalty {
                    insert_hyphen: None,
                    ..
                })
            );
            if !after_non_hyphen_penalty {
                let after_hyphen = matches!(
                    self.items.last(),
                    Some(KpItem::Box {
                        payload: BoxPayload::Text { text, .. },
                        ..
                    }) if text.ends_with(['-', '\u{2010}'])
                );
                self.items.push(KpItem::Penalty {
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

    fn text(
        &mut self,
        pieces: &[Piece],
        piece_idx: usize,
        raw_text: &str,
        style_id: StyleId,
    ) -> Option<()> {
        let config = self.config;
        if config.hyphens == Hyphens::Auto && piece_idx >= self.token_end {
            let (end, forbids) =
                scan_token_forbids_auto_hyphen(pieces, piece_idx, self.items.len())?;
            self.token_end = end;
            self.token_forbids_auto = forbids;
        }
        self.flush_space();
        let (clean, soft_offsets) = hyphen::strip_soft_hyphens(raw_text);
        if clean.is_empty() {
            return Some(());
        }
        self.has_rtl |= has_rtl(&clean);
        let style = self.ts.style(style_id);
        let expandable = !style.mono;
        let allow_auto = config.hyphens == Hyphens::Auto
            && !style.mono
            && !style.caps
            && style.scale >= 0.85
            && soft_offsets.is_empty()
            && !self.token_forbids_auto;

        let mut breaks = std::mem::take(&mut self.breaks);
        breaks.clear();
        if config.hyphens != Hyphens::None {
            breaks.extend(soft_offsets);
        }
        if allow_auto && let Some(lang) = config.lang {
            self.ts.word_breaks(&clean, lang, &mut breaks);
        }

        let hyphen_w = match self.hyphen {
            _ if breaks.is_empty() => 0.0,
            Some((style, width)) if style == style_id => width,
            _ => {
                let width = self.ts.measure("-", style_id);
                self.hyphen = Some((style_id, width));
                width
            }
        };
        let hyphen_rp = hyphen_w * right_protrusion_factor('-');

        let mut prev = 0usize;
        for &offset in &breaks {
            if offset <= prev || offset >= clean.len() || !clean.is_char_boundary(offset) {
                continue;
            }
            push_text_box(
                &mut self.items,
                clean.get(prev..offset).unwrap_or(""),
                style_id,
                expandable,
                self.ts,
            );
            self.items.push(KpItem::Penalty {
                width: hyphen_w,
                penalty: HYPHEN_PENALTY,
                flagged: true,
                auto_hyphen: allow_auto,
                insert_hyphen: Some(style_id),
                hyphen_right_prot: hyphen_rp,
            });
            if self.items.len() > MAX_KP_ITEMS {
                return None;
            }
            prev = offset;
        }
        push_text_box(
            &mut self.items,
            clean.get(prev..).unwrap_or(""),
            style_id,
            expandable,
            self.ts,
        );
        self.has_box = true;
        self.breaks = breaks;
        (self.items.len() <= MAX_KP_ITEMS).then_some(())
    }

    fn image(&mut self, image: &ImagePiece) {
        self.flush_space();
        let (w, h) = fit(
            (image.width, image.height),
            self.config.width,
            image.inline_cap(),
        );
        self.items.push(KpItem::Box {
            width: w,
            expandable_width: 0.0,
            payload: BoxPayload::Image(Box::new(image.at_height(h)), image.style),
        });
        self.has_box = true;
    }
}

/// Returns the first visible character of the next text piece at or after
/// `start`, stopping at spaces, breaks, or non-text boxes (including adjacent
/// ruby annotations) so ruby overhang never crosses a box boundary.
pub(super) fn peek_next_piece_char(pieces: &[Piece], start: usize) -> Option<char> {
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

pub(super) fn push_space_glue(items: &mut Vec<KpItem>, style: StyleId, ts: &mut Typeset) {
    let sw = ts.space_width(style);
    items.push(KpItem::Glue {
        width: sw,
        stretch: sw * 0.5,
        shrink: sw * (1.0 / 3.0),
        kind: GlueKind::WordSpace(style),
    });
}

pub(super) fn push_text_box(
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
            text: slice.into(),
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
