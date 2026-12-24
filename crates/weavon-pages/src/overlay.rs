use std::error::Error;
use std::fmt;

use crate::geometry::{Point, Rect};
use crate::page::{
    FillRule, GlyphRun, Page, PageImage, PageItem, PathOp, VectorPath, WritingDirection,
};
use crate::sort::sort_by_keys;
use crate::svg::{Svg, xml_forbids};
use crate::validate::ValidationError;

/// The largest resolution, in dots per inch, that [`rect_to_pixels`]
/// accepts.
pub const MAX_DPI: f32 = 2400.0;

/// A rectangle of whole pixels in a raster of the shown page, from its top
/// left corner.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct PixelRect {
    /// The first column.
    pub x: u32,
    /// The first row.
    pub y: u32,
    /// The number of columns.
    pub width: u32,
    /// The number of rows.
    pub height: u32,
}

/// The pixels that a rectangle in display space covers in a raster of the
/// shown page at `dpi` dots per inch.
///
/// A point is 1/72 inch, so `v` points is the pixel coordinate
/// `v · dpi / 72`, computed in `f64`. The result starts at the pixel that
/// holds the smallest edge and ends with the pixel that holds the largest
/// edge, so it covers each pixel that the rectangle touches. The raster of
/// a page of `page_size` points has a width and a height that round up,
/// and the result is clipped to it. A rectangle outside the page gives a
/// result with no width or no height on the edge of the raster.
///
/// # Errors
///
/// [`RenderError::InvalidOptions`] when `dpi` is NaN, not more than 0 or
/// more than [`MAX_DPI`]. [`RenderError::InvalidPage`] when a side of
/// `page_size` is NaN, infinite or negative, or has more than `u32::MAX`
/// pixels.
pub fn rect_to_pixels(
    rect: Rect,
    page_size: (f32, f32),
    dpi: f32,
) -> Result<PixelRect, RenderError> {
    if !(dpi > 0.0 && dpi <= MAX_DPI) {
        return Err(RenderError::InvalidOptions);
    }
    let pixels = |points: f32| f64::from(points) * f64::from(dpi) / 72.0;
    let raster = |side: f32| {
        let size = pixels(side).ceil();
        (side >= 0.0 && size <= f64::from(u32::MAX)).then_some(size)
    };
    let (Some(columns), Some(rows)) = (raster(page_size.0), raster(page_size.1)) else {
        return Err(RenderError::InvalidPage { rule: None });
    };
    let span = |start: f32, end: f32, limit: f64| {
        let first = pixels(start).floor().clamp(0.0, limit);
        let last = pixels(end).ceil().clamp(0.0, limit);
        (first as u32, (last - first) as u32)
    };
    let (x, width) = span(rect.x0(), rect.x1(), columns);
    let (y, height) = span(rect.y0(), rect.y1(), rows);
    Ok(PixelRect {
        x,
        y,
        width,
        height,
    })
}

/// What an [`OverlayBox`] marks.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OverlayKind {
    /// A heading.
    Heading,
    /// A paragraph of body text.
    Paragraph,
    /// A table.
    Table,
    /// A cell of a table.
    TableCell,
    /// A formula.
    Formula,
    /// A figure.
    Figure,
    /// The caption of a figure or a table.
    Caption,
    /// A running header.
    Header,
    /// A running footer.
    Footer,
    /// A form field.
    FormField,
    /// A footnote.
    Footnote,
    /// An item of a list.
    ListItem,
    /// Source code.
    Code,
    /// Content that a check flags, for example hidden text.
    Suspicious,
}

#[derive(Clone, Copy)]
enum Dash {
    Solid,
    Dashed,
    Dotted,
}

mod okabe_ito {
    pub(super) const BLUE: &str = "#0072b2";
    pub(super) const GREEN: &str = "#009e73";
    pub(super) const VERMILION: &str = "#d55e00";
    pub(super) const ORANGE: &str = "#e69f00";
    pub(super) const PURPLE: &str = "#cc79a7";
    pub(super) const SKY: &str = "#56b4e9";
    pub(super) const BLACK: &str = "#000000";
}

impl OverlayKind {
    /// The value of the `data-kind` attribute, for example `table-cell`.
    pub fn name(self) -> &'static str {
        self.style().0
    }

    fn style(self) -> (&'static str, &'static str, Dash) {
        use okabe_ito::{BLACK, BLUE, GREEN, ORANGE, PURPLE, SKY, VERMILION};
        match self {
            Self::Heading => ("heading", BLUE, Dash::Solid),
            Self::ListItem => ("list-item", BLUE, Dash::Dashed),
            Self::Paragraph => ("paragraph", GREEN, Dash::Solid),
            Self::Footnote => ("footnote", GREEN, Dash::Dashed),
            Self::Table => ("table", VERMILION, Dash::Solid),
            Self::TableCell => ("table-cell", VERMILION, Dash::Dashed),
            Self::Suspicious => ("suspicious", VERMILION, Dash::Dotted),
            Self::Figure => ("figure", ORANGE, Dash::Solid),
            Self::Caption => ("caption", ORANGE, Dash::Dashed),
            Self::Formula => ("formula", PURPLE, Dash::Solid),
            Self::Code => ("code", PURPLE, Dash::Dashed),
            Self::Header => ("header", SKY, Dash::Solid),
            Self::Footer => ("footer", SKY, Dash::Dashed),
            Self::FormField => ("form-field", BLACK, Dash::Dashed),
        }
    }
}

/// A region of a page that an extraction found.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct OverlayBox {
    /// The identity of the region. The SVG keeps it exactly in the
    /// `data-locator` attribute.
    pub locator: String,
    /// What the region is.
    pub kind: OverlayKind,
    /// The region, in display space.
    pub bbox: Rect,
    /// The place of the region in the reading order.
    pub reading_order: Option<u32>,
    /// The label. With no label, the label is [`OverlayKind::name`].
    pub label: Option<String>,
}

impl OverlayBox {
    /// A box with no reading order and no label.
    pub fn new(locator: impl Into<String>, kind: OverlayKind, bbox: Rect) -> Self {
        Self {
            locator: locator.into(),
            kind,
            bbox,
            reading_order: None,
            label: None,
        }
    }
}

/// The settings of [`render_overlay_svg`] and [`render_page_svg`].
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OverlayOptions {
    /// The SVG pixels for each point of the page, more than 0 and at most
    /// [`Self::MAX_SCALE`]. The scale `dpi / 72` gives the size of a raster
    /// at `dpi` dots per inch.
    pub scale: f32,
    /// Whether to draw the glyph runs, the paths and the frames of the
    /// images of the page.
    pub show_page_items: bool,
    /// Whether to write the label of each box.
    pub show_labels: bool,
    /// Whether to number each box that has a reading order, and to join the
    /// boxes in that order with arrows.
    pub show_reading_order: bool,
    /// The largest SVG in bytes. A render that needs more stops with
    /// [`RenderError::OutputLimit`] before its buffer grows past the limit.
    pub max_svg_bytes: usize,
}

impl OverlayOptions {
    /// The largest [`Self::scale`].
    pub const MAX_SCALE: f32 = 16.0;

    /// The default [`Self::max_svg_bytes`].
    pub const DEFAULT_MAX_SVG_BYTES: usize = 64 << 20;
}

impl Default for OverlayOptions {
    /// Scale 1, each layer shown, and [`Self::DEFAULT_MAX_SVG_BYTES`].
    fn default() -> Self {
        Self {
            scale: 1.0,
            show_page_items: true,
            show_labels: true,
            show_reading_order: true,
            max_svg_bytes: Self::DEFAULT_MAX_SVG_BYTES,
        }
    }
}

/// The error of a render.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenderError {
    /// The page breaks a rule of [`Page::validate`], or the page size of
    /// [`rect_to_pixels`] is not valid.
    InvalidPage {
        /// The rule that the page breaks. It is `None` for a page size.
        rule: Option<ValidationError>,
    },
    /// A locator has a character that XML 1.0 forbids, so the SVG cannot
    /// keep the locator exactly.
    InvalidBox {
        /// The index of the box.
        index: usize,
    },
    /// The scale or the resolution is out of range.
    InvalidOptions,
    /// The SVG needs more bytes than the limit.
    OutputLimit {
        /// The limit in bytes.
        limit: usize,
    },
}

impl fmt::Display for RenderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidPage { rule: Some(rule) } => write!(f, "cannot render the page: {rule}"),
            Self::InvalidPage { rule: None } => {
                f.write_str("the page size is NaN, infinite, negative or too large")
            }
            Self::InvalidBox { index } => write!(
                f,
                "the locator of box {index} has a character that XML 1.0 forbids"
            ),
            Self::InvalidOptions => f.write_str("the scale or the resolution is out of range"),
            Self::OutputLimit { limit } => {
                write!(f, "the SVG needs more than the limit of {limit} bytes")
            }
        }
    }
}

impl Error for RenderError {}

/// The SVG of a page with no boxes, as [`render_overlay_svg`] writes it.
///
/// # Errors
///
/// The errors of [`render_overlay_svg`].
pub fn render_page_svg(page: &Page, options: &OverlayOptions) -> Result<String, RenderError> {
    render_overlay_svg(page, &[], options)
}

/// The SVG of a page with the boxes of an extraction above it.
///
/// The `viewBox` is display space, in points. The `width` and the `height`
/// are the display size times [`OverlayOptions::scale`]. Each box is a
/// `rect` element with the attributes `data-locator`, `data-kind` and, with
/// a reading order, `data-order`, and its `x`, `y`, `width` and `height`
/// are the box in display space. Each number has at most three decimals,
/// and the same arguments give the same bytes.
///
/// The SVG escapes each text. A character that XML 1.0 forbids becomes
/// U+FFFD in glyph text, a font name, an image key or a label. A locator
/// must stay exact, so a locator with such a character is an error.
///
/// # Errors
///
/// [`RenderError::InvalidPage`] for a page that breaks a rule of
/// [`Page::validate`], [`RenderError::InvalidOptions`] for a scale out of
/// range, [`RenderError::InvalidBox`] for the first box with a locator that
/// XML 1.0 cannot hold, and [`RenderError::OutputLimit`] when the SVG needs
/// more than [`OverlayOptions::max_svg_bytes`].
pub fn render_overlay_svg(
    page: &Page,
    boxes: &[OverlayBox],
    options: &OverlayOptions,
) -> Result<String, RenderError> {
    page.validate()
        .map_err(|rule| RenderError::InvalidPage { rule: Some(rule) })?;
    if !(options.scale > 0.0 && options.scale <= OverlayOptions::MAX_SCALE) {
        return Err(RenderError::InvalidOptions);
    }
    if let Some(index) = boxes
        .iter()
        .position(|overlay| overlay.locator.chars().any(xml_forbids))
    {
        return Err(RenderError::InvalidBox { index });
    }
    let mut svg = Svg::new(options.max_svg_bytes);
    let scale = f64::from(options.scale);
    let drawing = Drawing {
        page,
        points_per_pixel: 1.0 / scale,
        id: page.number.get().into(),
    };
    let arrows = options.show_reading_order
        && boxes
            .iter()
            .filter(|overlay| overlay.reading_order.is_some())
            .take(2)
            .count()
            == 2;
    drawing.open(&mut svg, scale, arrows);
    if options.show_page_items {
        drawing.items(&mut svg);
    }
    drawing.boxes(&mut svg, boxes);
    if options.show_reading_order {
        let mut ordered: Vec<(u32, &OverlayBox)> = boxes
            .iter()
            .filter_map(|overlay| Some((overlay.reading_order?, overlay)))
            .collect();
        sort_by_keys(&mut ordered, &[&|&(order, _)| order]);
        drawing.reading_order(&mut svg, &ordered);
    }
    if options.show_labels {
        drawing.labels(&mut svg, boxes, options.show_reading_order);
    }
    svg.raw("</svg>\n");
    svg.finish()
}

struct Drawing<'a> {
    page: &'a Page,
    points_per_pixel: f64,
    id: f64,
}

impl Drawing<'_> {
    fn open(&self, svg: &mut Svg, scale: f64, arrows: bool) {
        let (width, height) = self.page.boxes.display_size();
        let (width, height) = (f64::from(width), f64::from(height));
        svg.fill(
            concat!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 ~ ~\"",
                " width=\"~\" height=\"~\" data-page=\"~\">\n",
                "<defs><clipPath id=\"weavon-page-~-clip\">",
                "<rect width=\"~\" height=\"~\"/></clipPath>",
            ),
            &[
                width,
                height,
                width * scale,
                height * scale,
                self.id,
                self.id,
                width,
                height,
            ],
        );
        if arrows {
            svg.fill(
                concat!(
                    "<marker id=\"weavon-page-~-arrow\"",
                    " viewBox=\"0 0 10 10\" refX=\"10\" refY=\"5\" markerWidth=\"6\"",
                    " markerHeight=\"6\" orient=\"auto\"><path d=\"M0 0L10 5L0 10z\"",
                    " fill=\"#444444\"/></marker>",
                ),
                &[self.id],
            );
        }
        svg.fill(
            "</defs>\n<rect width=\"~\" height=\"~\" fill=\"#ffffff\"/>\n",
            &[width, height],
        );
    }

    fn items(&self, svg: &mut Svg) {
        svg.fill("<g clip-path=\"url(#weavon-page-~-clip)\">\n", &[self.id]);
        for item in &self.page.items {
            match item {
                PageItem::Path(path) => self.path(svg, path),
                PageItem::GlyphRun(run) => glyph_run(svg, run),
                PageItem::Image(image) => self.image(svg, image),
            }
            svg.raw("\n");
        }
        svg.raw("</g>\n");
    }

    fn path(&self, svg: &mut Svg, path: &VectorPath) {
        svg.raw("<path d=\"");
        for op in &path.ops {
            match *op {
                PathOp::MoveTo { to } => points(svg, "M~ ~", &[to]),
                PathOp::LineTo { to } => points(svg, "L~ ~", &[to]),
                PathOp::CubicTo { c1, c2, to } => points(svg, "C~ ~ ~ ~ ~ ~", &[c1, c2, to]),
                PathOp::Close => svg.raw("Z"),
            }
        }
        svg.raw("\"");
        match path.fill {
            Some(fill) => {
                svg.paint("fill", fill.color, fill.opacity);
                if fill.rule == FillRule::EvenOdd {
                    svg.raw(" fill-rule=\"evenodd\"");
                }
            }
            None => svg.raw(" fill=\"none\""),
        }
        if let Some(stroke) = &path.stroke {
            svg.paint("stroke", stroke.color, stroke.opacity);
            let width = if stroke.width > 0.0 {
                stroke.width.into()
            } else {
                self.points_per_pixel
            };
            svg.fill(" stroke-width=\"~\"", &[width]);
            if !stroke.dash.is_empty() && stroke.dash.iter().all(|&length| length >= 0.0) {
                let mut before = " stroke-dasharray=\"";
                for &length in &stroke.dash {
                    svg.raw(before);
                    svg.num(length.into());
                    before = " ";
                }
                svg.fill("\" stroke-dashoffset=\"~\"", &[stroke.dash_phase.into()]);
            }
        }
        svg.raw("/>");
    }

    fn image(&self, svg: &mut Svg, image: &PageImage) {
        svg.raw("<rect");
        rect_attrs(svg, image.bbox);
        svg.fill(
            " fill=\"#000000\" fill-opacity=\"0.06\" stroke=\"#7f7f7f\" stroke-width=\"~\"",
            &[self.points_per_pixel],
        );
        svg.attr("data-image", &image.key);
        svg.fill(
            " data-width=\"~\" data-height=\"~\"/>",
            &[image.width.into(), image.height.into()],
        );
    }

    fn boxes(&self, svg: &mut Svg, boxes: &[OverlayBox]) {
        if boxes.is_empty() {
            return;
        }
        svg.fill(
            "<g fill-opacity=\"0.08\" stroke-width=\"~\">\n",
            &[1.5 * self.points_per_pixel],
        );
        for overlay in boxes {
            let (name, color, dash) = overlay.kind.style();
            svg.raw("<rect");
            svg.attr("data-locator", &overlay.locator);
            svg.attr("data-kind", name);
            if let Some(order) = overlay.reading_order {
                svg.fill(" data-order=\"~\"", &[order.into()]);
            }
            rect_attrs(svg, overlay.bbox);
            svg.attr("fill", color);
            svg.attr("stroke", color);
            let pattern = match dash {
                Dash::Solid => None,
                Dash::Dashed => Some((6.0, 3.0)),
                Dash::Dotted => Some((1.5, 2.5)),
            };
            if let Some((on, off)) = pattern {
                let pixel = self.points_per_pixel;
                svg.fill(" stroke-dasharray=\"~ ~\"", &[on * pixel, off * pixel]);
            }
            svg.raw("/>\n");
        }
        svg.raw("</g>\n");
    }

    fn reading_order(&self, svg: &mut Svg, ordered: &[(u32, &OverlayBox)]) {
        if ordered.is_empty() {
            return;
        }
        if ordered.len() > 1 {
            svg.fill(
                "<g fill=\"none\" stroke=\"#444444\" stroke-opacity=\"0.6\" stroke-width=\"~\">\n",
                &[self.points_per_pixel],
            );
            for pair in ordered.windows(2) {
                let (from, to) = (pair[0].1.bbox.center(), pair[1].1.bbox.center());
                points(
                    svg,
                    "<line x1=\"~\" y1=\"~\" x2=\"~\" y2=\"~\"",
                    &[from, to],
                );
                svg.fill(" marker-end=\"url(#weavon-page-~-arrow)\"/>\n", &[self.id]);
            }
            svg.raw("</g>\n");
        }
        let size = 9.0 * self.points_per_pixel;
        svg.fill(
            "<g text-anchor=\"middle\" font-family=\"sans-serif\" font-size=\"~\">\n",
            &[size],
        );
        for &(order, overlay) in ordered {
            let (x, y) = (f64::from(overlay.bbox.x0()), f64::from(overlay.bbox.y0()));
            svg.fill(
                "<circle cx=\"~\" cy=\"~\" r=\"~\"",
                &[x, y, 7.0 * self.points_per_pixel],
            );
            svg.attr("fill", overlay.kind.style().1);
            svg.fill(
                "/><text x=\"~\" y=\"~\" fill=\"#ffffff\">~</text>\n",
                &[x, y + 0.35 * size, order.into()],
            );
        }
        svg.raw("</g>\n");
    }

    fn labels(&self, svg: &mut Svg, boxes: &[OverlayBox], badges: bool) {
        if boxes.is_empty() {
            return;
        }
        let size = 11.0 * self.points_per_pixel;
        svg.fill(
            concat!(
                "<g font-family=\"sans-serif\" stroke=\"#ffffff\"",
                " stroke-linejoin=\"round\" paint-order=\"stroke\"",
                " font-size=\"~\" stroke-width=\"~\">\n",
            ),
            &[size, 3.0 * self.points_per_pixel],
        );
        for overlay in boxes {
            let (name, color, _) = overlay.kind.style();
            let indent = if badges && overlay.reading_order.is_some() {
                9.0
            } else {
                0.0
            };
            let above = f64::from(overlay.bbox.y0()) - 2.0 * self.points_per_pixel;
            let y = if above >= size {
                above
            } else {
                above + size + 4.0 * self.points_per_pixel
            };
            let x = f64::from(overlay.bbox.x0()) + indent * self.points_per_pixel;
            svg.fill("<text x=\"~\" y=\"~\"", &[x, y]);
            svg.attr("fill", color);
            svg.raw(">");
            svg.text(overlay.label.as_deref().unwrap_or(name));
            svg.raw("</text>\n");
        }
        svg.raw("</g>\n");
    }
}

fn glyph_run(svg: &mut Svg, run: &GlyphRun) {
    let (x, y) = run.glyphs.first().map_or_else(
        || (run.bbox.x0(), run.bbox.y1()),
        |glyph| (glyph.origin.x(), glyph.origin.y()),
    );
    let (x, y) = (f64::from(x), f64::from(y));
    svg.fill(
        "<text x=\"~\" y=\"~\" font-size=\"~\"",
        &[x, y, run.font_size.abs().into()],
    );
    svg.attr("font-family", &run.font);
    if run.is_invisible() {
        svg.raw(" fill=\"none\"");
    } else {
        svg.paint("fill", run.color, run.opacity);
    }
    let length: f64 = run
        .glyphs
        .iter()
        .map(|glyph| f64::from(glyph.advance))
        .sum();
    if length > 0.0 {
        svg.fill(
            " textLength=\"~\" lengthAdjust=\"spacingAndGlyphs\"",
            &[length],
        );
    }
    svg.raw(match run.direction {
        WritingDirection::VerticalRl => " writing-mode=\"vertical-rl\"",
        WritingDirection::VerticalLr => " writing-mode=\"vertical-lr\"",
        WritingDirection::HorizontalLtr | WritingDirection::HorizontalRtl => "",
    });
    let [a, b, ..] = run.transform.coefficients().map(f64::from);
    let length = (a * a + b * b).sqrt();
    if length > 0.0 && (b != 0.0 || a < 0.0) {
        let (cos, sin) = (a / length, b / length);
        svg.fill(
            " transform=\"matrix(~ ~ ~ ~ ~ ~)\"",
            &[
                cos,
                sin,
                -sin,
                cos,
                x - cos * x + sin * y,
                y - sin * x - cos * y,
            ],
        );
    }
    svg.raw(">");
    svg.text(&run.text);
    svg.raw("</text>");
}

fn points(svg: &mut Svg, template: &str, points: &[Point]) {
    let mut values = [0.0; 6];
    for (pair, point) in values.chunks_mut(2).zip(points) {
        pair.copy_from_slice(&[point.x().into(), point.y().into()]);
    }
    svg.fill(template, &values);
}

fn rect_attrs(svg: &mut Svg, rect: Rect) {
    let [x0, y0, x1, y1] = rect.edges().map(f64::from);
    svg.fill(
        " x=\"~\" y=\"~\" width=\"~\" height=\"~\"",
        &[x0, y0, x1 - x0, y1 - y0],
    );
}
