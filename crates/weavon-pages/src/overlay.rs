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
        id: page.number.get(),
    };
    let arrows = options.show_reading_order
        && boxes
            .iter()
            .filter(|overlay| overlay.reading_order.is_some())
            .take(2)
            .count()
            == 2;
    drawing.open(&mut svg, scale, arrows)?;
    if options.show_page_items {
        drawing.items(&mut svg)?;
    }
    drawing.boxes(&mut svg, boxes)?;
    if options.show_reading_order {
        let mut ordered: Vec<(u32, &OverlayBox)> = boxes
            .iter()
            .filter_map(|overlay| Some((overlay.reading_order?, overlay)))
            .collect();
        sort_by_keys(&mut ordered, &[&|&(order, _)| order]);
        drawing.reading_order(&mut svg, &ordered)?;
    }
    if options.show_labels {
        drawing.labels(&mut svg, boxes, options.show_reading_order)?;
    }
    svg.raw("</svg>\n")?;
    Ok(svg.finish())
}

struct Drawing<'a> {
    page: &'a Page,
    points_per_pixel: f64,
    id: u32,
}

type Drawn = Result<(), RenderError>;

impl Drawing<'_> {
    fn open(&self, svg: &mut Svg, scale: f64, arrows: bool) -> Drawn {
        let (width, height) = self.page.boxes.display_size();
        let (width, height) = (f64::from(width), f64::from(height));
        svg.raw("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 ")?;
        svg.num(width)?;
        svg.raw(" ")?;
        svg.num(height)?;
        svg.raw("\"")?;
        svg.attr_num("width", width * scale)?;
        svg.attr_num("height", height * scale)?;
        svg.attr_int("data-page", self.id)?;
        svg.raw(">\n<defs><clipPath")?;
        self.id_attr(svg, "clip")?;
        svg.raw("><rect")?;
        svg.attr_num("width", width)?;
        svg.attr_num("height", height)?;
        svg.raw("/></clipPath>")?;
        if arrows {
            svg.raw("<marker")?;
            self.id_attr(svg, "arrow")?;
            svg.raw(concat!(
                " viewBox=\"0 0 10 10\" refX=\"10\" refY=\"5\" markerWidth=\"6\"",
                " markerHeight=\"6\" orient=\"auto\"><path d=\"M0 0L10 5L0 10z\"",
                " fill=\"#444444\"/></marker>",
            ))?;
        }
        svg.raw("</defs>\n<rect")?;
        svg.attr_num("width", width)?;
        svg.attr_num("height", height)?;
        svg.raw(" fill=\"#ffffff\"/>\n")
    }

    fn id_attr(&self, svg: &mut Svg, name: &str) -> Drawn {
        svg.raw(" id=\"weavon-page-")?;
        svg.int(self.id)?;
        svg.raw("-")?;
        svg.raw(name)?;
        svg.raw("\"")
    }

    fn url(&self, svg: &mut Svg, attr: &str, name: &str) -> Drawn {
        svg.raw(" ")?;
        svg.raw(attr)?;
        svg.raw("=\"url(#weavon-page-")?;
        svg.int(self.id)?;
        svg.raw("-")?;
        svg.raw(name)?;
        svg.raw(")\"")
    }

    fn items(&self, svg: &mut Svg) -> Drawn {
        svg.raw("<g")?;
        self.url(svg, "clip-path", "clip")?;
        svg.raw(">\n")?;
        for item in &self.page.items {
            match item {
                PageItem::Path(path) => self.path(svg, path)?,
                PageItem::GlyphRun(run) => self.glyph_run(svg, run)?,
                PageItem::Image(image) => self.image(svg, image)?,
            }
            svg.raw("\n")?;
        }
        svg.raw("</g>\n")
    }

    fn path(&self, svg: &mut Svg, path: &VectorPath) -> Drawn {
        svg.raw("<path d=\"")?;
        for op in &path.ops {
            match *op {
                PathOp::MoveTo { to } => point(svg, "M", to)?,
                PathOp::LineTo { to } => point(svg, "L", to)?,
                PathOp::CubicTo { c1, c2, to } => {
                    point(svg, "C", c1)?;
                    point(svg, " ", c2)?;
                    point(svg, " ", to)?;
                }
                PathOp::Close => svg.raw("Z")?,
            }
        }
        svg.raw("\"")?;
        match path.fill {
            Some(fill) => {
                svg.paint("fill", fill.color, fill.opacity)?;
                if fill.rule == FillRule::EvenOdd {
                    svg.attr("fill-rule", "evenodd")?;
                }
            }
            None => svg.attr("fill", "none")?,
        }
        if let Some(stroke) = &path.stroke {
            svg.paint("stroke", stroke.color, stroke.opacity)?;
            let width = f64::from(stroke.width);
            svg.attr_num(
                "stroke-width",
                if width > 0.0 {
                    width
                } else {
                    self.points_per_pixel
                },
            )?;
            if !stroke.dash.is_empty() && stroke.dash.iter().all(|&length| length >= 0.0) {
                svg.raw(" stroke-dasharray=\"")?;
                for (index, length) in stroke.dash.iter().enumerate() {
                    if index > 0 {
                        svg.raw(" ")?;
                    }
                    svg.num(f64::from(*length))?;
                }
                svg.raw("\"")?;
                svg.attr_num("stroke-dashoffset", f64::from(stroke.dash_phase))?;
            }
        }
        svg.raw("/>")
    }

    fn glyph_run(&self, svg: &mut Svg, run: &GlyphRun) -> Drawn {
        let origin = run.glyphs.first().map_or_else(
            || (f64::from(run.bbox.x0()), f64::from(run.bbox.y1())),
            |glyph| (f64::from(glyph.origin.x()), f64::from(glyph.origin.y())),
        );
        svg.raw("<text")?;
        svg.attr_num("x", origin.0)?;
        svg.attr_num("y", origin.1)?;
        svg.attr_num("font-size", f64::from(run.font_size.abs()))?;
        svg.attr_text("font-family", &run.font)?;
        if run.is_invisible() {
            svg.attr("fill", "none")?;
        } else {
            svg.paint("fill", run.color, run.opacity)?;
        }
        let length: f64 = run
            .glyphs
            .iter()
            .map(|glyph| f64::from(glyph.advance))
            .sum();
        if length > 0.0 {
            svg.attr_num("textLength", length)?;
            svg.attr("lengthAdjust", "spacingAndGlyphs")?;
        }
        match run.direction {
            WritingDirection::VerticalRl => svg.attr("writing-mode", "vertical-rl")?,
            WritingDirection::VerticalLr => svg.attr("writing-mode", "vertical-lr")?,
            WritingDirection::HorizontalLtr | WritingDirection::HorizontalRtl => {}
        }
        let [a, b, ..] = run.transform.coefficients().map(f64::from);
        let length = (a * a + b * b).sqrt();
        if length > 0.0 && (b != 0.0 || a < 0.0) {
            let (cos, sin) = (a / length, b / length);
            let (x, y) = origin;
            svg.raw(" transform=\"matrix(")?;
            for (index, value) in [
                cos,
                sin,
                -sin,
                cos,
                x - cos * x + sin * y,
                y - sin * x - cos * y,
            ]
            .into_iter()
            .enumerate()
            {
                if index > 0 {
                    svg.raw(" ")?;
                }
                svg.num(value)?;
            }
            svg.raw(")\"")?;
        }
        svg.raw(">")?;
        svg.text(&run.text)?;
        svg.raw("</text>")
    }

    fn image(&self, svg: &mut Svg, image: &PageImage) -> Drawn {
        svg.raw("<rect")?;
        rect_attrs(svg, image.bbox)?;
        svg.raw(" fill=\"#000000\" fill-opacity=\"0.06\" stroke=\"#7f7f7f\"")?;
        svg.attr_num("stroke-width", self.points_per_pixel)?;
        svg.attr_text("data-image", &image.key)?;
        svg.attr_int("data-width", image.width)?;
        svg.attr_int("data-height", image.height)?;
        svg.raw("/>")
    }

    fn boxes(&self, svg: &mut Svg, boxes: &[OverlayBox]) -> Drawn {
        if boxes.is_empty() {
            return Ok(());
        }
        svg.raw("<g fill-opacity=\"0.08\"")?;
        svg.attr_num("stroke-width", 1.5 * self.points_per_pixel)?;
        svg.raw(">\n")?;
        for overlay in boxes {
            let (name, color, dash) = overlay.kind.style();
            svg.raw("<rect")?;
            svg.attr_text("data-locator", &overlay.locator)?;
            svg.attr("data-kind", name)?;
            if let Some(order) = overlay.reading_order {
                svg.attr_int("data-order", order)?;
            }
            rect_attrs(svg, overlay.bbox)?;
            svg.attr("fill", color)?;
            svg.attr("stroke", color)?;
            let pattern = match dash {
                Dash::Solid => None,
                Dash::Dashed => Some((6.0, 3.0)),
                Dash::Dotted => Some((1.5, 2.5)),
            };
            if let Some((on, off)) = pattern {
                svg.raw(" stroke-dasharray=\"")?;
                svg.num(on * self.points_per_pixel)?;
                svg.raw(" ")?;
                svg.num(off * self.points_per_pixel)?;
                svg.raw("\"")?;
            }
            svg.raw("/>\n")?;
        }
        svg.raw("</g>\n")
    }

    fn reading_order(&self, svg: &mut Svg, ordered: &[(u32, &OverlayBox)]) -> Drawn {
        if ordered.is_empty() {
            return Ok(());
        }
        if ordered.len() > 1 {
            svg.raw("<g fill=\"none\" stroke=\"#444444\" stroke-opacity=\"0.6\"")?;
            svg.attr_num("stroke-width", self.points_per_pixel)?;
            svg.raw(">\n")?;
            for pair in ordered.windows(2) {
                let (from, to) = (pair[0].1.bbox.center(), pair[1].1.bbox.center());
                svg.raw("<line")?;
                svg.attr_num("x1", f64::from(from.x()))?;
                svg.attr_num("y1", f64::from(from.y()))?;
                svg.attr_num("x2", f64::from(to.x()))?;
                svg.attr_num("y2", f64::from(to.y()))?;
                self.url(svg, "marker-end", "arrow")?;
                svg.raw("/>\n")?;
            }
            svg.raw("</g>\n")?;
        }
        let size = 9.0 * self.points_per_pixel;
        svg.raw("<g text-anchor=\"middle\" font-family=\"sans-serif\"")?;
        svg.attr_num("font-size", size)?;
        svg.raw(">\n")?;
        for &(order, overlay) in ordered {
            let (x, y) = (f64::from(overlay.bbox.x0()), f64::from(overlay.bbox.y0()));
            svg.raw("<circle")?;
            svg.attr_num("cx", x)?;
            svg.attr_num("cy", y)?;
            svg.attr_num("r", 7.0 * self.points_per_pixel)?;
            svg.attr("fill", overlay.kind.style().1)?;
            svg.raw("/><text")?;
            svg.attr_num("x", x)?;
            svg.attr_num("y", y + 0.35 * size)?;
            svg.raw(" fill=\"#ffffff\">")?;
            svg.int(order)?;
            svg.raw("</text>\n")?;
        }
        svg.raw("</g>\n")
    }

    fn labels(&self, svg: &mut Svg, boxes: &[OverlayBox], badges: bool) -> Drawn {
        if boxes.is_empty() {
            return Ok(());
        }
        let size = 11.0 * self.points_per_pixel;
        svg.raw(concat!(
            "<g font-family=\"sans-serif\" stroke=\"#ffffff\"",
            " stroke-linejoin=\"round\" paint-order=\"stroke\""
        ))?;
        svg.attr_num("font-size", size)?;
        svg.attr_num("stroke-width", 3.0 * self.points_per_pixel)?;
        svg.raw(">\n")?;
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
            svg.raw("<text")?;
            svg.attr_num(
                "x",
                f64::from(overlay.bbox.x0()) + indent * self.points_per_pixel,
            )?;
            svg.attr_num("y", y)?;
            svg.attr("fill", color)?;
            svg.raw(">")?;
            svg.text(overlay.label.as_deref().unwrap_or(name))?;
            svg.raw("</text>\n")?;
        }
        svg.raw("</g>\n")
    }
}

fn point(svg: &mut Svg, command: &str, point: Point) -> Drawn {
    svg.raw(command)?;
    svg.num(f64::from(point.x()))?;
    svg.raw(" ")?;
    svg.num(f64::from(point.y()))
}

fn rect_attrs(svg: &mut Svg, rect: Rect) -> Drawn {
    let [x0, y0, x1, y1] = rect.edges().map(f64::from);
    svg.attr_num("x", x0)?;
    svg.attr_num("y", y0)?;
    svg.attr_num("width", x1 - x0)?;
    svg.attr_num("height", y1 - y0)
}
