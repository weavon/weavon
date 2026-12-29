//! Page background, page border and the page-margin boxes.

use super::super::display::{Artifact, Saved};
use super::*;
use crate::source::has_stories;

impl<'d> Layout<'d, '_> {
    /// Writes the page number, the header, the footer, and any CSS `@page`
    /// margin boxes (the six standard boxes, four corners and the left and
    /// right boxes) as PDF/UA pagination `/Artifact`s.
    pub(super) fn decorations(
        &mut self,
        index: usize,
        count: usize,
        counters: &PageCounter,
        family_faces: &[MarginFamily],
        blank: bool,
    ) -> DisplayList {
        let (canvas, geom) = self
            .s
            .margin_axes(self.canvas, self.page_geom_with_blank(index, blank));
        let mut out = DisplayList::new(canvas);
        let group = self.page_names.group_with_blank(index, blank);
        let page_rule = self.s.sheet.page.resolve(index, group);
        let default_size = (self.s.font_size * 0.8).max(6.0);
        let pages_str = (self.s.prepend_pages + count + self.s.append_pages).to_string();
        let counter_value = self.s.prepend_pages as u64 + counters.get(index);
        let named: &[(String, i64)] = counters.named.get(index).map_or(&[], Vec::as_slice);
        let page_text = PageText {
            index,
            count,
            counter_value,
            pages_str,
            default_size,
            family_faces,
            named,
        };

        let css_places_page_counter = page_rule.margin_boxes().any(|opt| {
            opt.as_ref().is_some_and(|rule| {
                rule.style.content.as_ref().is_some_and(|c| {
                    c.as_ref().is_some_and(|items| {
                        items
                            .iter()
                            .any(|item| matches!(item, ContentItem::CounterPage(_)))
                    })
                })
            })
        });

        let stories = has_stories(&page_rule.boxes);
        let default_page_num = (self.s.page_numbers && !css_places_page_counter && !stories)
            .then(|| page_text.format_page(CounterStyle::Decimal));
        let suppress_first_header = index == 0 && self.has_title_on_page_1;
        let fallbacks: [(MarginBoxPos, Align, Option<&String>); 6] = [
            (
                MarginBoxPos::TopLeft,
                Align::Left,
                (!suppress_first_header)
                    .then_some(self.s.header[0].as_ref())
                    .flatten(),
            ),
            (MarginBoxPos::TopCenter, Align::Center, None),
            (
                MarginBoxPos::TopRight,
                Align::Right,
                (!suppress_first_header)
                    .then_some(self.s.header[1].as_ref())
                    .flatten(),
            ),
            (
                MarginBoxPos::BottomLeft,
                Align::Left,
                self.s.footer[0].as_ref(),
            ),
            (
                MarginBoxPos::BottomCenter,
                Align::Center,
                default_page_num.as_ref(),
            ),
            (
                MarginBoxPos::BottomRight,
                Align::Right,
                self.s.footer[1].as_ref(),
            ),
        ];

        // Resolve the six standard boxes first: the width of each depends on
        // which of its row have content.
        let mut standard: [Option<ResolvedBox>; 6] = std::array::from_fn(|_| None);
        for (slot, (pos, slot_align, fallback)) in fallbacks.iter().enumerate() {
            standard[slot] = match &page_rule.boxes[pos.index()] {
                Some(mbox) if mbox.style.content.is_some() => {
                    self.margin_box_entry(mbox, *slot_align, &page_text)
                }
                _ => fallback_box_entry(*fallback, *slot_align, &page_text),
            };
        }
        let ml = geom.margin_left;
        let mr = geom.margin_right;
        let mt = geom.margin_top;
        let mb = geom.margin_bottom;
        let band_w = (geom.width - ml - mr).max(0.0);
        let top_band = Rect::new(ml, geom.height - mt, band_w, mt);
        let bottom_band = Rect::new(ml, 0.0, band_w, mb);
        let top_ranges = row_ranges(
            [
                standard[0].is_some(),
                standard[1].is_some(),
                standard[2].is_some(),
            ],
            top_band,
        );
        let bottom_ranges = row_ranges(
            [
                standard[3].is_some(),
                standard[4].is_some(),
                standard[5].is_some(),
            ],
            bottom_band,
        );
        for (slot, entry) in standard.into_iter().enumerate() {
            let Some(entry) = entry else {
                continue;
            };
            let (pos, range, kind) = match slot {
                0 => (MarginBoxPos::TopLeft, top_ranges[0], Artifact::Header),
                1 => (MarginBoxPos::TopCenter, top_ranges[1], Artifact::Header),
                2 => (MarginBoxPos::TopRight, top_ranges[2], Artifact::Header),
                3 => (MarginBoxPos::BottomLeft, bottom_ranges[0], Artifact::Footer),
                4 => (
                    MarginBoxPos::BottomCenter,
                    bottom_ranges[1],
                    Artifact::Footer,
                ),
                _ => (
                    MarginBoxPos::BottomRight,
                    bottom_ranges[2],
                    Artifact::Footer,
                ),
            };
            self.draw_margin_box(&mut out, kind, pos, range, entry);
        }
        for pos in MarginBoxPos::ALL {
            if matches!(
                pos,
                MarginBoxPos::TopLeft
                    | MarginBoxPos::TopCenter
                    | MarginBoxPos::TopRight
                    | MarginBoxPos::BottomLeft
                    | MarginBoxPos::BottomCenter
                    | MarginBoxPos::BottomRight
            ) {
                continue;
            }
            let Some(mbox) = page_rule.margin_box(pos) else {
                continue;
            };
            let Some((_, default_align, _)) = margin_box_defaults(pos) else {
                continue;
            };
            if !mbox.style.content.as_ref().is_some_and(Option::is_some) {
                continue;
            }
            let Some(entry) = self.margin_box_entry(mbox, default_align, &page_text) else {
                continue;
            };
            let region = margin_region(pos, geom);
            self.draw_margin_box(&mut out, margin_box_artifact(pos), pos, region, entry);
        }
        out
    }

    /// Draws the background, border and content of one page-margin box in
    /// the region `slot`.
    fn draw_margin_box(
        &mut self,
        out: &mut DisplayList,
        kind: Artifact,
        pos: MarginBoxPos,
        slot: Rect,
        entry: ResolvedBox,
    ) {
        let (_, _, default_valign) =
            margin_box_defaults(pos).unwrap_or((Align::Left, Align::Left, MarginVAlign::Middle));
        let text_align = entry.text_align;
        let valign = entry.vertical_align.unwrap_or(default_valign);
        let [mt, mr, mb, ml] = entry.margin;
        let avail = Rect::new(
            slot.x + ml,
            slot.y + mb,
            (slot.w - ml - mr).max(0.0),
            (slot.h - mt - mb).max(0.0),
        );
        let [bt, br, bb, bl] = entry.border_widths;
        let [pt, pr, pb, pl] = entry.pad;
        let hp = bl + br + pl + pr;
        let vp = bt + bb + pt + pb;
        let (outer_w, content_w) = match entry.width {
            Some(basis) => match basis.resolve(avail.w) {
                Some(width) => {
                    let width = width.max(0.0);
                    (width + hp, width)
                }
                None => (avail.w, (avail.w - hp).max(0.0)),
            },
            None => (avail.w, (avail.w - hp).max(0.0)),
        };
        let (outer_h, content_h) = match entry.height {
            Some(basis) => match basis.resolve(avail.h) {
                Some(height) => {
                    let height = height.max(0.0);
                    (height + vp, height)
                }
                None => (avail.h, (avail.h - vp).max(0.0)),
            },
            None => (avail.h, (avail.h - vp).max(0.0)),
        };
        let anchor_top = avail.y + avail.h - outer_h;
        let anchor_center = avail.y + (avail.h - outer_h) * 0.5;
        let top_side = matches!(
            pos,
            MarginBoxPos::TopLeft | MarginBoxPos::TopCenter | MarginBoxPos::TopRight
        );
        let (bx, by) = match pos {
            MarginBoxPos::TopLeft | MarginBoxPos::BottomLeft => {
                (avail.x, if top_side { anchor_top } else { avail.y })
            }
            MarginBoxPos::TopCenter | MarginBoxPos::BottomCenter => (
                avail.x + (avail.w - outer_w) * 0.5,
                if top_side { anchor_top } else { avail.y },
            ),
            MarginBoxPos::TopRight | MarginBoxPos::BottomRight => (
                avail.x + avail.w - outer_w,
                if top_side { anchor_top } else { avail.y },
            ),
            MarginBoxPos::TopLeftCorner => (avail.x, anchor_top),
            MarginBoxPos::TopRightCorner => (avail.x + avail.w - outer_w, anchor_top),
            MarginBoxPos::BottomLeftCorner => (avail.x, avail.y),
            MarginBoxPos::BottomRightCorner => (avail.x + avail.w - outer_w, avail.y),
            MarginBoxPos::LeftTop | MarginBoxPos::RightTop => (
                if matches!(pos, MarginBoxPos::LeftTop) {
                    avail.x
                } else {
                    avail.x + avail.w - outer_w
                },
                anchor_top,
            ),
            MarginBoxPos::LeftMiddle | MarginBoxPos::RightMiddle => (
                if matches!(pos, MarginBoxPos::LeftMiddle) {
                    avail.x
                } else {
                    avail.x + avail.w - outer_w
                },
                anchor_center,
            ),
            MarginBoxPos::LeftBottom | MarginBoxPos::RightBottom => (
                if matches!(pos, MarginBoxPos::LeftBottom) {
                    avail.x
                } else {
                    avail.x + avail.w - outer_w
                },
                avail.y,
            ),
        };
        let cx = bx + bl + pl;
        let cy = by + bb + pb;
        out.push(DrawOp::BeginArtifact(kind));
        if let Some(color) = entry.fill {
            fill(out, color, bx, by, outer_w, outer_h);
        }
        stroke_box_borders(out, &entry.borders, [bx, by, outer_w, outer_h]);
        if !entry.text.is_empty() {
            let box_dir = self
                .s
                .dir
                .unwrap_or_else(|| paragraph_direction(&entry.text));
            let text = if entry.text_overflow == TextOverflow::Ellipsis
                && entry.overflow != Overflow::Visible
            {
                let width = measure_text_with_checkboxes(
                    &mut self.ts.fonts,
                    &entry.text,
                    entry.font,
                    entry.size,
                );
                if width > content_w + 0.01 {
                    self.ellipsize_margin_text(&entry.text, entry.font, entry.size, content_w)
                } else {
                    entry.text.clone()
                }
            } else {
                entry.text.clone()
            };
            let width =
                measure_text_with_checkboxes(&mut self.ts.fonts, &text, entry.font, entry.size);
            let x = match text_align.resolve(box_dir) {
                Align::Left | Align::Start | Align::Justify => cx,
                Align::Center => cx + ((content_w - width) * 0.5).max(0.0),
                Align::Right | Align::End => (cx + content_w - width).max(cx),
            };
            let line_h = entry.line_height.unwrap_or(1.2).clamp(0.5, 4.0) * entry.size;
            let y = match valign {
                MarginVAlign::Top => cy + content_h - line_h * 0.5 - entry.size * 0.3,
                MarginVAlign::Middle => cy + content_h * 0.5 - entry.size * 0.3,
                MarginVAlign::Bottom => cy + line_h * 0.5 - entry.size * 0.3,
            };
            let clip = width > content_w + 0.01 || entry.overflow != Overflow::Visible;
            if clip {
                let area = if entry.overflow == Overflow::Visible {
                    [cx, y - entry.size * 0.5, content_w, entry.size * 2.0]
                } else {
                    [cx, cy, content_w, content_h]
                };
                if area[2] > 0.0 && area[3] > 0.0 {
                    out.push(DrawOp::Save(Saved::Clip(area.into())));
                }
            }
            draw_text_with_checkboxes(
                &mut self.ts.fonts,
                out,
                &text,
                entry.font,
                entry.size,
                entry.color,
                (x, y),
                true,
                box_dir,
            );
            if clip {
                out.push(DrawOp::Restore);
            }
        }
        out.push(DrawOp::End);
    }

    /// Shortens `text` to fit `max_w` and adds an ellipsis.
    fn ellipsize_margin_text(&mut self, text: &str, font: Font, size: f64, max_w: f64) -> String {
        let ellipsis = "\u{2026}";
        let ell_width = measure_text_with_checkboxes(&mut self.ts.fonts, ellipsis, font, size);
        if max_w < ell_width {
            return String::new();
        }
        let mut bounds: Vec<usize> = text.char_indices().map(|(at, _)| at).collect();
        bounds.push(text.len());
        let (mut lo, mut hi) = (0usize, bounds.len() - 1);
        while lo < hi {
            let mid = lo + (hi - lo).div_ceil(2);
            let prefix = str_to(text, bounds[mid]);
            let width = measure_text_with_checkboxes(&mut self.ts.fonts, prefix, font, size);
            if width + ell_width <= max_w {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        let mut out = String::from(str_to(text, bounds[lo]));
        out.push('\u{2026}');
        out
    }

    /// Draws the page background and border of one page as a background
    /// artifact.
    pub(super) fn page_box_layer(&self, rule: &PageRule, geom: PageGeom) -> DisplayList {
        let mut out = DisplayList::new(self.canvas);
        let fill_color = rule.fill.flatten();
        let borders = rule.resolved_borders([0.0, 0.0, 0.0]);
        if fill_color.is_none() && borders.iter().all(Option::is_none) {
            return out;
        }
        out.push(DrawOp::BeginArtifact(Artifact::Background));
        if let Some(color) = fill_color {
            fill(&mut out, color, 0.0, 0.0, geom.width, geom.height);
        }
        let x = geom.margin_left;
        let y = geom.margin_bottom;
        let w = (geom.width - geom.margin_left - geom.margin_right).max(0.0);
        let h = (geom.height - geom.margin_top - geom.margin_bottom).max(0.0);
        if w > 0.0 && h > 0.0 {
            fill_box_borders(&mut out, &borders, [x, y, w, h]);
        }
        out.push(DrawOp::End);
        out
    }

    fn margin_box_entry(
        &self,
        mbox: &MarginBoxRule,
        slot_align: Align,
        page: &PageText<'_>,
    ) -> Option<ResolvedBox> {
        let mbox = &mbox.style;
        let content = mbox.content.as_ref()?;
        let items = content.as_ref()?;
        let has_page_counter = items.iter().any(|item| {
            matches!(
                item,
                ContentItem::CounterPage(_)
                    | ContentItem::CounterPages(_)
                    | ContentItem::CounterGroupPages(_)
            )
        });
        let fill = mbox.fill.flatten();
        let borders = mbox.resolved_borders([0.0, 0.0, 0.0]);
        let has_border = borders.iter().any(Option::is_some);
        // Avoid colliding CSS page counters with Bates stamps on body pages.
        let text = if self.s.has_bates && has_page_counter {
            String::new()
        } else {
            let mut text = String::new();
            for item in items {
                if text.len() >= MAX_GENERATED_TEXT_BYTES {
                    break;
                }
                match item {
                    ContentItem::Text(s) => {
                        push_bounded(&mut text, s, MAX_GENERATED_TEXT_BYTES);
                    }
                    ContentItem::CounterPage(style) => {
                        let formatted = page.format_page(*style);
                        push_bounded(&mut text, &formatted, MAX_GENERATED_TEXT_BYTES);
                    }
                    ContentItem::CounterPages(style) => {
                        let count = self.s.prepend_pages + page.count + self.s.append_pages;
                        push_bounded(
                            &mut text,
                            &style.format(count as u64),
                            MAX_GENERATED_TEXT_BYTES,
                        );
                    }
                    ContentItem::CounterGroupPages(style) => {
                        let len = self
                            .page_names
                            .group_len(page.index, page.count)
                            .unwrap_or(page.count);
                        let s = style.format(len as u64);
                        push_bounded(&mut text, &s, MAX_GENERATED_TEXT_BYTES);
                    }
                    ContentItem::CounterNamed(name, style) => {
                        let value = page
                            .named
                            .binary_search_by(|(key, _)| key.as_str().cmp(name.as_str()))
                            .ok()
                            .map(|at| page.named[at].1)
                            .unwrap_or(0);
                        push_bounded(
                            &mut text,
                            &style.format_signed(value),
                            MAX_GENERATED_TEXT_BYTES,
                        );
                    }
                    ContentItem::StringRef(name, policy) => {
                        let resolved = self.resolve_string(name, *policy, page.index);
                        push_bounded(&mut text, &resolved, MAX_GENERATED_TEXT_BYTES);
                    }
                    ContentItem::Attr(_) => {}
                    ContentItem::TargetCounterPage(_) => {}
                    // A margin box has no line to fill between.
                    ContentItem::Leader(_) => {}
                }
            }
            let white_space = mbox.white_space.unwrap_or_default();
            if white_space.preserves_spaces() {
                text
            } else {
                text.split_whitespace().collect::<Vec<_>>().join(" ")
            }
        };
        if text.is_empty() && fill.is_none() && !has_border {
            return None;
        }
        let size = mbox
            .font_size
            .map_or(page.default_size, |sz| sz.resolve(self.s.font_size))
            .clamp(4.0, 48.0);
        let (css, mono) = mbox
            .family
            .as_ref()
            .and_then(|family| page.family_faces.iter().find(|(known, ..)| known == family))
            .map_or((None, false), |&(_, css, mono)| (css, mono));
        let font = Font::pick(
            mbox.bold.unwrap_or(false),
            mbox.italic.unwrap_or(false),
            mono,
        )
        .with_family(css);
        let color = mbox.color.unwrap_or(MUTED);
        let text_align = mbox.text_align.unwrap_or(slot_align);
        let border_widths =
            std::array::from_fn(|side| borders[side].map_or(0.0, |(_, width)| width));
        Some(ResolvedBox {
            text,
            font,
            size,
            color,
            text_align,
            vertical_align: mbox.vertical_align,
            line_height: mbox.line_height,
            overflow: mbox.overflow.unwrap_or_default(),
            text_overflow: mbox.text_overflow.unwrap_or_default(),
            fill,
            borders,
            border_widths,
            pad: [
                mbox.pad_top.unwrap_or(0.0),
                mbox.pad_right.unwrap_or(0.0),
                mbox.pad_bottom.unwrap_or(0.0),
                mbox.pad_left.unwrap_or(0.0),
            ],
            margin: [
                mbox.margin_top.unwrap_or(0.0),
                mbox.margin_right.unwrap_or(0.0),
                mbox.margin_bottom.unwrap_or(0.0),
                mbox.margin_left.unwrap_or(0.0),
            ],
            width: mbox.width,
            height: mbox.height,
        })
    }
}

/// A rectangle in PDF coordinates, with the origin at the bottom left.
#[derive(Clone, Copy, Debug, Default)]
struct Rect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

impl Rect {
    fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        Self { x, y, w, h }
    }
}

/// A resolved margin box ready to draw.
struct ResolvedBox {
    text: String,
    font: Font,
    size: f64,
    color: Rgb,
    text_align: Align,
    vertical_align: Option<MarginVAlign>,
    line_height: Option<f64>,
    overflow: Overflow,
    text_overflow: TextOverflow,
    fill: Option<Rgb>,
    borders: [Option<(Rgb, f64)>; 4],
    border_widths: [f64; 4],
    pad: [f64; 4],
    margin: [f64; 4],
    width: Option<FlexBasis>,
    height: Option<FlexBasis>,
}

/// A `font-family` list of a margin box, its interned list and its
/// monospaced spacing.
pub(super) type MarginFamily = (FontFamily, Option<FamilyId>, bool);

struct PageText<'a> {
    index: usize,
    count: usize,
    counter_value: u64,
    pages_str: String,
    default_size: f64,
    family_faces: &'a [MarginFamily],
    named: &'a [(String, i64)],
}

impl PageText<'_> {
    fn format_page(&self, style: CounterStyle) -> String {
        style.format(self.counter_value)
    }
}

/// The slot alignment, default text alignment and default vertical alignment
/// of a margin box.
fn margin_box_defaults(pos: MarginBoxPos) -> Option<(Align, Align, MarginVAlign)> {
    let (slot, v) = match pos {
        MarginBoxPos::TopLeft | MarginBoxPos::BottomLeft => (Align::Left, MarginVAlign::Middle),
        MarginBoxPos::TopCenter | MarginBoxPos::BottomCenter => {
            (Align::Center, MarginVAlign::Middle)
        }
        MarginBoxPos::TopRight | MarginBoxPos::BottomRight => (Align::Right, MarginVAlign::Middle),
        MarginBoxPos::TopLeftCorner | MarginBoxPos::BottomLeftCorner => {
            (Align::Right, MarginVAlign::Middle)
        }
        MarginBoxPos::TopRightCorner | MarginBoxPos::BottomRightCorner => {
            (Align::Left, MarginVAlign::Middle)
        }
        MarginBoxPos::LeftTop | MarginBoxPos::RightTop => (Align::Center, MarginVAlign::Top),
        MarginBoxPos::LeftMiddle | MarginBoxPos::RightMiddle => {
            (Align::Center, MarginVAlign::Middle)
        }
        MarginBoxPos::LeftBottom | MarginBoxPos::RightBottom => {
            (Align::Center, MarginVAlign::Bottom)
        }
    };
    Some((slot, slot, v))
}

/// The artifact kind of a margin box.
fn margin_box_artifact(pos: MarginBoxPos) -> Artifact {
    match pos {
        MarginBoxPos::BottomLeft
        | MarginBoxPos::BottomCenter
        | MarginBoxPos::BottomRight
        | MarginBoxPos::BottomLeftCorner
        | MarginBoxPos::BottomRightCorner
        | MarginBoxPos::LeftBottom
        | MarginBoxPos::RightBottom => Artifact::Footer,
        _ => Artifact::Header,
    }
}

/// The region of a corner or left/right margin box.
fn margin_region(pos: MarginBoxPos, geom: PageGeom) -> Rect {
    let ml = geom.margin_left;
    let mr = geom.margin_right;
    let mt = geom.margin_top;
    let mb = geom.margin_bottom;
    let band_w = (geom.width - ml - mr).max(0.0);
    let band_h = (geom.height - mt - mb).max(0.0);
    let third_h = band_h / 3.0;
    match pos {
        MarginBoxPos::TopLeftCorner => Rect::new(0.0, geom.height - mt, ml, mt),
        MarginBoxPos::TopRightCorner => Rect::new(geom.width - mr, geom.height - mt, mr, mt),
        MarginBoxPos::BottomLeftCorner => Rect::new(0.0, 0.0, ml, mb),
        MarginBoxPos::BottomRightCorner => Rect::new(geom.width - mr, 0.0, mr, mb),
        MarginBoxPos::LeftTop => Rect::new(0.0, geom.height - mt - third_h, ml, third_h),
        MarginBoxPos::LeftMiddle => Rect::new(0.0, geom.height - mt - 2.0 * third_h, ml, third_h),
        MarginBoxPos::LeftBottom => Rect::new(0.0, mb, ml, third_h),
        MarginBoxPos::RightTop => {
            Rect::new(geom.width - mr, geom.height - mt - third_h, mr, third_h)
        }
        MarginBoxPos::RightMiddle => Rect::new(
            geom.width - mr,
            geom.height - mt - 2.0 * third_h,
            mr,
            third_h,
        ),
        MarginBoxPos::RightBottom => Rect::new(geom.width - mr, mb, mr, third_h),
        _ => Rect::new(ml, mb, band_w, band_h),
    }
}

/// The three slots of a row of top or bottom margin boxes, from which boxes
/// are present.
fn row_ranges(present: [bool; 3], band: Rect) -> [Rect; 3] {
    let empty = Rect::new(band.x, band.y, 0.0, band.h);
    let count = present.iter().filter(|p| **p).count();
    if count == 0 {
        return [empty; 3];
    }
    if count == 1 {
        return std::array::from_fn(|i| if present[i] { band } else { empty });
    }
    if !present[1] {
        let half = band.w * 0.5;
        return [
            Rect::new(band.x, band.y, half, band.h),
            empty,
            Rect::new(band.x + half, band.y, half, band.h),
        ];
    }
    let third = band.w / 3.0;
    [
        Rect::new(band.x, band.y, third, band.h),
        Rect::new(band.x + third, band.y, third, band.h),
        Rect::new(band.x + 2.0 * third, band.y, third, band.h),
    ]
}

/// Fills the four sides of a border box `[x, y, w, h]` as rectangles, with
/// the top, right, bottom and left widths and colors.
fn fill_box_borders(
    out: &mut DisplayList,
    borders: &[Option<(Rgb, f64)>; 4],
    [x, y, w, h]: [f64; 4],
) {
    if let Some((color, width)) = borders[0] {
        let width = width.clamp(0.0, h);
        if width > 0.0 {
            fill(out, color, x, y + h - width, w, width);
        }
    }
    if let Some((color, width)) = borders[2] {
        let width = width.clamp(0.0, h);
        if width > 0.0 {
            fill(out, color, x, y, w, width);
        }
    }
    if let Some((color, width)) = borders[3] {
        let width = width.clamp(0.0, w);
        if width > 0.0 {
            fill(out, color, x, y, width, h);
        }
    }
    if let Some((color, width)) = borders[1] {
        let width = width.clamp(0.0, w);
        if width > 0.0 {
            fill(out, color, x + w - width, y, width, h);
        }
    }
}

fn fallback_box_entry(
    raw: Option<&String>,
    slot_align: Align,
    page: &PageText<'_>,
) -> Option<ResolvedBox> {
    let raw = raw?;
    let text = raw
        .replace("{page}", &page.format_page(CounterStyle::Decimal))
        .replace("{pages}", &page.pages_str);
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        return None;
    }
    Some(ResolvedBox {
        text,
        font: Font::REGULAR,
        size: page.default_size,
        color: MUTED,
        text_align: slot_align,
        vertical_align: None,
        line_height: None,
        overflow: Overflow::Visible,
        text_overflow: TextOverflow::Clip,
        fill: None,
        borders: [None; 4],
        border_widths: [0.0; 4],
        pad: [0.0; 4],
        margin: [0.0; 4],
        width: None,
        height: None,
    })
}
