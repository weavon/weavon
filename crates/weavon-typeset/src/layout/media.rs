use super::story::{Column, float_x};
use super::*;
use crate::display::Saved;
use crate::graphics::uncropped;
use crate::source::BodyPicture;
use weavon_font::{grapheme_clusters, is_cluster_visible};
use weavon_scene::{HPos, RelativeRect};

const MAX_ALT_CHARS: usize = 1000;
/// The largest number of invisible characters between two visible characters.
/// The longest emoji sequences need fewer.
const MAX_INVISIBLE: usize = 16;

pub(super) fn image_alt(attr: &Attr, alt: &[Inline], title: &str) -> String {
    let title = title.strip_prefix("fig:").unwrap_or(title);
    [&stringify(alt), attr.get("alt").unwrap_or_default(), title]
        .into_iter()
        .map(|text| text.split_whitespace().collect::<Vec<_>>().join(" "))
        .find(|text| has_visible_text(text))
        .unwrap_or_default()
}

fn has_visible_text(text: &str) -> bool {
    text.chars().any(is_visible)
}

/// Returns `false` for white space, for control characters, and for each
/// character that Unicode ignores by default or uses only as a format control.
fn is_visible(c: char) -> bool {
    is_cluster_visible(c)
        && !c.is_whitespace()
        && !c.is_control()
        && !matches!(
            u32::from(c),
            0x115F..=0x1160
                | 0x17B4..=0x17B5
                | 0x3164
                | 0xFFA0
                | 0xFFF0..=0xFFFB
                | 0x13430..=0x1343F
                | 0x1BCA0..=0x1BCA3
                | 0x1D173..=0x1D17A
        )
}

pub(super) fn source_alt(source: &str) -> String {
    let source = source.trim_matches(|c| !is_visible(c));
    let start: String = source.chars().take(MAX_ALT_CHARS).collect();
    start.trim_end_matches(|c| !is_visible(c)).to_owned()
}

#[derive(Default)]
struct TextStart {
    text: String,
    chars: usize,
    pending: String,
    is_full: bool,
}

impl TextStart {
    fn push_collapsed(&mut self, text: &str) {
        for c in text.chars() {
            if self.is_full {
                return;
            }
            if is_visible(c) {
                self.push_visible(c);
            } else if self.text.is_empty() {
                continue;
            } else if c.is_whitespace() {
                if !self.pending.contains(' ') {
                    self.pending.push(' ');
                }
            } else if self.pending.chars().count() < MAX_INVISIBLE {
                self.pending.push(c);
            }
        }
    }

    fn push_visible(&mut self, c: char) {
        let end = self.text.len();
        self.chars += 1 + usize::from(self.pending.contains(' '));
        self.is_full = self.chars > MAX_ALT_CHARS;
        self.text.push_str(&std::mem::take(&mut self.pending));
        self.text.push(c);
        if self.is_full {
            let last = grapheme_clusters(&self.text).pop();
            let start = last.map_or(0, |cluster| cluster.start);
            self.text.truncate(if start == 0 { end } else { start });
        }
    }

    fn finish(mut self) -> String {
        self.text.push_str(&self.pending);
        let clusters = grapheme_clusters(&self.text).into_iter().rev();
        let mut ends =
            clusters.map(|cluster| (has_visible_text(&self.text[cluster.clone()]), cluster.end));
        let end = ends.find_map(|(is_visible, end)| is_visible.then_some(end));
        self.text.truncate(end.unwrap_or(0));
        self.text.trim_end_matches('\u{200d}').to_owned()
    }

    fn push_inlines(&mut self, inlines: &[Inline]) {
        let mut open = vec![(inlines.iter(), "")];
        while !self.is_full
            && let Some((rest, end)) = open.last_mut()
        {
            let Some(inline) = rest.next() else {
                self.push_collapsed(end);
                open.pop();
                continue;
            };
            let (start, content, end) = match inline {
                Inline::Emph(v)
                | Inline::Underline(v)
                | Inline::Strong(v)
                | Inline::Strikeout(v)
                | Inline::Superscript(v)
                | Inline::Subscript(v)
                | Inline::SmallCaps(v) => ("", v, ""),
                Inline::Quoted(QuoteType::SingleQuote, v) => ("\u{2018}", v, "\u{2019}"),
                Inline::Quoted(QuoteType::DoubleQuote, v) => ("\u{201c}", v, "\u{201d}"),
                Inline::Span(b) => ("", &b.1, ""),
                Inline::Cite(b) => ("", &b.1, ""),
                Inline::Link(b) | Inline::Image(b) => ("", &b.1, ""),
                Inline::Str(text) => {
                    self.push_collapsed(text);
                    continue;
                }
                leaf => {
                    self.push_collapsed(&stringify(slice::from_ref(leaf)));
                    continue;
                }
            };
            self.push_collapsed(start);
            open.push((content.iter(), end));
        }
    }
}

pub(super) fn caption_alt(caption: &[Block]) -> String {
    let mut start = TextStart::default();
    for block in caption {
        if start.is_full {
            break;
        }
        match block {
            Block::Plain(inlines) | Block::Para(inlines) => start.push_inlines(inlines),
            other => start.push_collapsed(&stringify_blocks(slice::from_ref(other))),
        }
        start.push_collapsed(" ");
    }
    start.finish()
}

/// Returns the image of a paragraph that holds one image and nothing else
/// but spaces.
pub(super) fn single_image(inlines: &[Inline]) -> Option<(&Attr, &[Inline], &Target)> {
    let mut found = None;
    for inline in inlines {
        match inline {
            Inline::Space | Inline::SoftBreak => {}
            Inline::Image(b) if found.is_none() => {
                let (attr, alt, target) = &**b;
                found = Some((attr, alt.as_slice(), target));
            }
            _ => return None,
        }
    }
    found
}

impl<'d> Layout<'d, '_> {
    /// Draws formula `piece` with its origin at `(x, baseline)` as a
    /// `/Formula` element with the TeX source as alt text, as a child of
    /// `parent`. Inside artifact content, the formula makes no element.
    pub(super) fn draw_formula(
        &mut self,
        piece: &MathPiece,
        (x, baseline): (f64, f64),
        color: Rgb,
        parent: usize,
    ) {
        let Some(formula) = self.formulas.get(piece.index) else {
            return;
        };
        let size = if formula.list.width > 0.0 {
            piece.width / formula.list.width
        } else {
            0.0
        };
        let mark = if self.tags.is_artifact() {
            Mark::Artifact
        } else {
            let elem = self.tags.create("Formula", parent);
            self.tags.set_alt(elem, &formula.tex);
            let dx = self.col_dx;
            self.tags.set_attributes(
                elem,
                Attributes::Placement {
                    block: formula.display,
                    bbox: [
                        x + dx,
                        baseline - piece.descent,
                        x + dx + piece.width,
                        baseline + piece.ascent,
                    ],
                },
            );
            Mark::Elem(elem)
        };
        let artifact = self.tags.is_artifact();
        let index = self.page;
        let Some(page) = self.pages.get_mut(index) else {
            return;
        };
        self.tags.mark(&mut page.fg, index, mark);
        let fallback = math::draw(
            &formula.list,
            &mut self.ts.fonts,
            &mut page.fg,
            (x, baseline),
            size,
            color,
            artifact,
        );
        self.math_alphabet_fallback = self.math_alphabet_fallback.or(fallback);
    }

    /// Draws `image` in the rectangle `[x1, y1, x2, y2]` as a
    /// `/Figure` element with alt text, as a child of `parent`. A
    /// decorative image, or an image inside artifact content such as a
    /// repeated table header, is artifact content and makes no element.
    pub(super) fn draw_image(
        &mut self,
        image: ImageView,
        rect: [f64; 4],
        alt: &ImageAlt,
        parent: usize,
    ) {
        let [x1, y1, x2, y2] = rect;
        let mark = if let (false, ImageAlt::Text(alt)) = (self.tags.is_artifact(), alt) {
            let figure = self.tags.create("Figure", parent);
            if has_visible_text(alt) {
                self.tags.set_alt(figure, alt);
            }
            let dx = self.col_dx;
            self.tags.set_attributes(
                figure,
                Attributes::Placement {
                    block: true,
                    bbox: [x1 + dx, y1, x2 + dx, y2],
                },
            );
            Mark::Elem(figure)
        } else {
            Mark::Artifact
        };
        let ImageView { index, crop, .. } = image;
        let (w, h) = (x2 - x1, y2 - y1);
        let out = self.fg(mark);
        if crop == RelativeRect::default() {
            let rect = [x1, y1, w, h].into();
            out.push(DrawOp::Image { index, rect });
            return;
        }
        let (dx, dy, full_w, full_h) = uncropped(&crop, w, h);
        let rect = [x1 + dx, y2 - dy - full_h, full_w, full_h].into();
        out.push(DrawOp::Save(Saved::Clip([x1, y1, w, h].into())));
        out.push(DrawOp::Image { index, rect });
        out.push(DrawOp::Restore);
    }

    /// Places an image on its own line, centered, at most `w` wide. The
    /// image goes to a new page when it does not fit on the current page.
    /// An image taller than an empty page scales down to fit.
    pub(super) fn block_image(&mut self, piece: &ImagePiece, x: f64, w: f64) -> Result<()> {
        self.block_image_with_anchor(piece, x, w, &[])
    }

    pub(super) fn block_image_with_anchor(
        &mut self,
        piece: &ImagePiece,
        x: f64,
        w: f64,
        anchors: &[&str],
    ) -> Result<()> {
        self.flush_gap();
        if self.marker.is_some() {
            self.place_marker()?;
        }
        let frame_pad = self.reserved_bottom_pad();
        let limit = self.foot.floats.image_room.unwrap_or(f64::INFINITY);
        let page_room = (self.top() - self.bottom() - 2.0 * frame_pad).clamp(1.0, limit);
        let cur_w = self.effective_width(x, w);
        let (mut iw, mut ih) = fit((piece.width, piece.height), cur_w, page_room);
        self.ensure(ih)?;
        let ew = self.effective_width(x, w);
        let new_page_room =
            (self.top() - self.bottom() - 2.0 * self.reserved_bottom_pad()).clamp(1.0, limit);
        if (ew - cur_w).abs() >= 0.5 || (new_page_room - page_room).abs() >= 0.5 {
            (iw, ih) = fit((piece.width, piece.height), ew, new_page_room);
        }
        let sx = self.shift_x(x);
        for id in anchors {
            self.anchor_at(id, sx, self.y);
        }
        let room = self.y - self.content_bottom();
        if ih > room {
            (iw, ih) = fit((iw, ih), ew, room.max(1.0));
        }
        let left = self.image_left(piece.image.place, iw, sx, ew);
        let bottom = self.y - ih;
        let link = piece.style.link();
        let link_elem = link.and_then(|link| self.link_elem(link));
        let parent = link_elem.unwrap_or_else(|| self.tags.top());
        self.draw_image(
            piece.image,
            [left, bottom, left + iw, self.y],
            &piece.alt,
            parent,
        );
        if let (Some(link), Some(elem)) = (link, link_elem) {
            let page = self.page_index();
            let dx = self.col_dx;
            self.link_areas.push((
                page,
                [left + dx, bottom, left + iw + dx, self.y],
                link,
                Some(elem),
            ));
        }
        self.y = bottom;
        self.gap(self.s.font_size * 0.3);
        self.check_size()
    }

    fn image_left(&self, place: Option<HPos>, width: f64, x: f64, w: f64) -> f64 {
        if let Some(place) = place {
            let geom = self.page_geom(self.page);
            let column = Column {
                x: x + self.col_dx,
                w,
            };
            let left = float_x(place, width, column, &geom);
            return left.clamp(0.0, (geom.width - width).max(0.0)) - self.col_dx;
        }
        let share = match self.drawn_para_format.map(|format| format.align) {
            None | Some(Align::Center) => 0.5,
            Some(Align::Right | Align::End) => 1.0,
            Some(Align::Left | Align::Start | Align::Justify) => 0.0,
        };
        x + (w - width).max(0.0) * share
    }

    /// Draws caption blocks as a `/Caption` element.
    pub(super) fn caption(
        &mut self,
        blocks: &'d [Block],
        x: f64,
        w: f64,
        depth: usize,
    ) -> Result<()> {
        self.mods.push(Mod::Caption);
        let result = self.tagged("Caption", |layout| layout.blocks(blocks, x, w, depth + 1));
        self.mods.pop();
        result
    }

    /// Draws a paragraph that holds only an image as a figure. A title that
    /// starts with `fig:` makes the alt text a caption. Returns `false` when
    /// the image does not load, so the paragraph shows the alt text.
    pub(super) fn figure_image(
        &mut self,
        attr: &Attr,
        alt: &'d [Inline],
        target: &Target,
        outer_id: &str,
        (x, w): (f64, f64),
        depth: usize,
    ) -> Result<bool> {
        if self.is_hidden_attr("img", attr) {
            return Ok(false);
        }
        let is_fig = target.title.starts_with("fig:");
        let fig_idx = if is_fig {
            let idx = self.figure_counter;
            self.figure_counter += 1;
            Some(idx)
        } else {
            None
        };
        let alt_text = image_alt(attr, alt, &target.title);
        let style = self.style(self.s.font_size);
        let Some(piece) = self.image_piece(attr, &alt_text, &target.url, &style)? else {
            return Ok(false);
        };
        self.flush_gap();
        if let Some(idx) = fig_idx
            && attr.id.is_empty()
        {
            let sx = self.shift_x(x);
            self.anchor_here(&cat_u("__weavon_lof_", idx as u64, ""), sx);
        }
        let caption_above = self.s.figure_caption_position == CaptionPosition::CaptionAbove;
        let emit_caption = |layout: &mut Self| -> Result<()> {
            layout.flush_gap();
            layout.mods.push(Mod::Caption);
            let result = layout.tagged("Caption", |layout| {
                let style = layout.style(layout.s.font_size);
                let mut pieces = Vec::new();
                layout.inlines(alt, &style, depth + 1, &mut pieces)?;
                let (size, lh) = (layout.s.font_size, layout.body_lh());
                let gap = layout.para_gap();
                layout.paragraph(&pieces, x, w, size, lh, Align::Center, gap)
            });
            layout.mods.pop();
            result
        };
        if caption_above && is_fig && !alt.is_empty() {
            emit_caption(self)?;
        }
        self.block_image_with_anchor(&piece, x, w, &[outer_id, &attr.id])?;
        if !caption_above && is_fig && !alt.is_empty() {
            emit_caption(self)?;
        }
        Ok(true)
    }

    /// Returns the sides that an image asks for. Its attributes give the sides
    /// on the paper.
    pub(super) fn image_size(&self, attr: &Attr, natural: (f64, f64)) -> (f64, f64) {
        let (_, content_w) = self.content_box();
        let content = (content_w, self.top() - self.bottom());
        if !self.s.vertical {
            return requested_size(attr, natural, content);
        }
        let swap = |(inline, block)| (block, inline);
        swap(requested_size(attr, swap(natural), swap(content)))
    }

    pub(super) fn image_view(&self, index: usize, attr: &Attr) -> ImageView {
        let BodyPicture { crop, place } = self.s.source.picture(attr);
        if !self.s.vertical {
            return ImageView { index, crop, place };
        }
        let turned = RelativeRect::new(crop.top(), crop.right(), crop.bottom(), crop.left());
        ImageView {
            crop: turned.unwrap_or_default(),
            ..ImageView::full(index)
        }
    }

    pub(super) fn image_align(&self, attr: &Attr) -> Option<VerticalAlign> {
        let mut align = None;
        for (key, value) in &attr.attributes {
            if key.eq_ignore_ascii_case("style") {
                align = BoxRule::of_style(value).vertical_align.or(align);
            }
        }
        align.or_else(|| self.resolve_element_box_rule("img", attr).vertical_align)
    }
}
