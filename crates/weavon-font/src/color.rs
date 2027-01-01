use crate::error::FontError;
use crate::face::{Face, GlyphId, Rect, tag};
use crate::reader::{
    KEY, RANGE, f2dot14_at, find_record, i16_at, offset32_at, slice, tail, u8_at, u16_at, u24_at,
    u32_at,
};
use weavon_ast::SortColdFn as _;

const MAX_PAINT_STEPS: usize = 1 << 16;

const MAX_PAINT_DEPTH: usize = 64;

/// The palette entry that stands for the text color.
const FOREGROUND_ENTRY: u16 = 0xFFFF;

/// An sRGB color. The color values are not multiplied with the alpha value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color {
    /// The red value.
    pub red: u8,
    /// The green value.
    pub green: u8,
    /// The blue value.
    pub blue: u8,
    /// The opacity from 0.0 (transparent) to 1.0 (opaque).
    pub alpha: f32,
}

impl Color {
    /// Opaque black.
    pub const BLACK: Self = Self {
        red: 0,
        green: 0,
        blue: 0,
        alpha: 1.0,
    };

    /// Opaque white.
    pub const WHITE: Self = Self {
        red: 255,
        green: 255,
        blue: 255,
        alpha: 1.0,
    };

    fn with_alpha(self, alpha: f32) -> Self {
        Self {
            alpha: self.alpha * alpha.clamp(0.0, 1.0),
            ..self
        }
    }
}

/// The palettes of a font (`CPAL`). Each palette has the same number of
/// colors.
#[derive(Clone, Copy, Debug)]
pub struct ColorPalettes<'a> {
    table: &'a [u8],
    colors: &'a [[u8; 4]],
    palettes: u16,
    entries: u16,
}

impl ColorPalettes<'_> {
    /// Returns the number of palettes. Palette 0 is the default palette.
    pub fn palette_count(&self) -> u16 {
        self.palettes
    }

    /// Returns the number of colors in each palette.
    pub fn color_count(&self) -> u16 {
        self.entries
    }

    /// Returns the color at `entry` of `palette`.
    pub fn color(&self, palette: u16, entry: u16) -> Option<Color> {
        if palette >= self.palettes || entry >= self.entries {
            return None;
        }
        let first = u16_at(self.table, 12 + 2 * usize::from(palette))?;
        let &[blue, green, red, alpha] =
            self.colors.get(usize::from(first) + usize::from(entry))?;
        Some(Color {
            red,
            green,
            blue,
            alpha: f32::from(alpha) / 255.0,
        })
    }
}

/// An affine transformation. It moves the point (`x`, `y`) to
/// (`xx * x + xy * y + dx`, `yx * x + yy * y + dy`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine {
    /// The x value of the moved x axis.
    pub xx: f32,
    /// The y value of the moved x axis.
    pub yx: f32,
    /// The x value of the moved y axis.
    pub xy: f32,
    /// The y value of the moved y axis.
    pub yy: f32,
    /// The distance in the x direction.
    pub dx: f32,
    /// The distance in the y direction.
    pub dy: f32,
}

impl Affine {
    fn linear(xx: f32, yx: f32, xy: f32, yy: f32) -> Self {
        Self {
            xx,
            yx,
            xy,
            yy,
            dx: 0.0,
            dy: 0.0,
        }
    }

    fn around(self, center: Point) -> Self {
        Self {
            dx: center.x - self.xx * center.x - self.xy * center.y,
            dy: center.y - self.yx * center.x - self.yy * center.y,
            ..self
        }
    }
}

/// A position in font units.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    /// The x coordinate.
    pub x: f32,
    /// The y coordinate.
    pub y: f32,
}

/// A color at one position of a [`ColorLine`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorStop {
    /// The position. The gradient starts at 0.0 and ends at 1.0, and a stop
    /// can be outside that range.
    pub offset: f32,
    /// The color.
    pub color: Color,
}

/// How a gradient continues before its first stop and after its last stop.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Extend {
    /// The color of the nearest stop continues.
    Pad,
    /// The colors start again.
    Repeat,
    /// The colors start again in the opposite order each time.
    Reflect,
}

/// The colors of a gradient. There is always one stop or more, and the stops
/// are in the order of their offsets.
///
/// `CPAL` colors are sRGB values. `COLR` interpolates between two stops with
/// linear light values that are multiplied with the alpha value.
#[derive(Clone, Debug, PartialEq)]
pub struct ColorLine {
    /// The colors and their positions.
    pub stops: Vec<ColorStop>,
    /// The colors outside the range of the stops.
    pub extend: Extend,
}

/// What [`PaintOp::Fill`] paints on the visible area.
#[derive(Clone, Debug, PartialEq)]
pub enum Fill {
    /// One color.
    Solid(Color),
    /// A gradient along the line from `start` to `end`.
    Linear {
        /// The position of offset 0.0.
        start: Point,
        /// The position of offset 1.0.
        end: Point,
        /// The colors.
        line: ColorLine,
    },
    /// A gradient between two circles.
    Radial {
        /// The center of the circle at offset 0.0.
        start: Point,
        /// The radius of the circle at offset 0.0.
        start_radius: f32,
        /// The center of the circle at offset 1.0.
        end: Point,
        /// The radius of the circle at offset 1.0.
        end_radius: f32,
        /// The colors.
        line: ColorLine,
    },
    /// A gradient around a center.
    Sweep {
        /// The center.
        center: Point,
        /// The angle of offset 0.0 in degrees, counterclockwise from the
        /// positive x axis.
        start_angle: f32,
        /// The angle of offset 1.0 in degrees.
        end_angle: f32,
        /// The colors.
        line: ColorLine,
    },
}

impl Fill {
    /// Returns false for a gradient that `COLR` tells a renderer not to
    /// paint: a gradient without stops, a repeated color line without a
    /// length, a line without a length, and two equal or empty circles.
    fn is_visible(&self) -> bool {
        let (line, has_extent) = match self {
            Self::Solid(_) => return true,
            Self::Linear { start, end, line } => (line, start != end),
            Self::Radial {
                start,
                start_radius,
                end,
                end_radius,
                line,
            } => (
                line,
                start_radius != end_radius || (start != end && *start_radius > 0.0),
            ),
            Self::Sweep { line, .. } => (line, true),
        };
        let (Some(first), Some(last)) = (line.stops.first(), line.stops.last()) else {
            return false;
        };
        has_extent && (line.extend == Extend::Pad || first.offset < last.offset)
    }
}

/// How a layer mixes with the layer below it. The modes are the modes of the
/// W3C standard Compositing and Blending Level 1.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
#[expect(missing_docs, reason = "the names are the names of the W3C standard")]
pub enum CompositeMode {
    Clear,
    Source,
    Destination,
    SourceOver,
    DestinationOver,
    SourceIn,
    DestinationIn,
    SourceOut,
    DestinationOut,
    SourceAtop,
    DestinationAtop,
    Xor,
    Plus,
    Screen,
    Overlay,
    Darken,
    Lighten,
    ColorDodge,
    ColorBurn,
    HardLight,
    SoftLight,
    Difference,
    Exclusion,
    Multiply,
    Hue,
    Saturation,
    Color,
    Luminosity,
}

impl CompositeMode {
    /// The modes in the order of their numbers in the font.
    const ALL: [Self; 28] = [
        Self::Clear,
        Self::Source,
        Self::Destination,
        Self::SourceOver,
        Self::DestinationOver,
        Self::SourceIn,
        Self::DestinationIn,
        Self::SourceOut,
        Self::DestinationOut,
        Self::SourceAtop,
        Self::DestinationAtop,
        Self::Xor,
        Self::Plus,
        Self::Screen,
        Self::Overlay,
        Self::Darken,
        Self::Lighten,
        Self::ColorDodge,
        Self::ColorBurn,
        Self::HardLight,
        Self::SoftLight,
        Self::Difference,
        Self::Exclusion,
        Self::Multiply,
        Self::Hue,
        Self::Saturation,
        Self::Color,
        Self::Luminosity,
    ];

    /// `COLR` sets [`CompositeMode::Clear`] for an unknown number.
    fn from_number(number: u8) -> Self {
        Self::ALL
            .get(usize::from(number))
            .copied()
            .unwrap_or(Self::Clear)
    }
}

impl std::fmt::Debug for CompositeMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        const NAMES: weavon_ast::keyword::Column = weavon_ast::word_column!([
            "Clear",
            "Source",
            "Destination",
            "SourceOver",
            "DestinationOver",
            "SourceIn",
            "DestinationIn",
            "SourceOut",
            "DestinationOut",
            "SourceAtop",
            "DestinationAtop",
            "Xor",
            "Plus",
            "Screen",
            "Overlay",
            "Darken",
            "Lighten",
            "ColorDodge",
            "ColorBurn",
            "HardLight",
            "SoftLight",
            "Difference",
            "Exclusion",
            "Multiply",
            "Hue",
            "Saturation",
            "Color",
            "Luminosity",
        ]);
        f.write_str(NAMES.get(*self as usize))
    }
}

impl CompositeMode {
    fn is_bounded(self, source_is_bounded: bool, backdrop_is_bounded: bool) -> bool {
        match self {
            Self::Clear => true,
            Self::Source | Self::SourceOut => source_is_bounded,
            Self::Destination | Self::DestinationOut => backdrop_is_bounded,
            Self::SourceIn | Self::DestinationIn => source_is_bounded || backdrop_is_bounded,
            _ => source_is_bounded && backdrop_is_bounded,
        }
    }
}

/// One step to draw a [`ColorGlyph`]. Each `Push` step has a `Pop` step of
/// the same kind, and the pairs are nested correctly.
#[derive(Clone, Debug, PartialEq)]
pub enum PaintOp {
    /// Transforms all steps until [`PaintOp::PopTransform`].
    PushTransform(Affine),
    /// Ends a transformation.
    PopTransform,
    /// Limits the visible area to the outline of a glyph. The outline comes
    /// from [`Face::outline`].
    PushClipGlyph(GlyphId),
    /// Limits the visible area to a rectangle.
    PushClipBox(Rect),
    /// Ends the last limit of the visible area.
    PopClip,
    /// Paints the visible area.
    Fill(Fill),
    /// Starts an empty layer. The mode tells how the layer mixes with the
    /// content below it.
    PushLayer(CompositeMode),
    /// Ends a layer and mixes it with the content below it.
    PopLayer,
}

/// The steps that draw one color glyph, in font units.
#[derive(Clone, Debug, PartialEq)]
pub struct ColorGlyph {
    /// The steps.
    pub ops: Vec<PaintOp>,
    /// False when the steps leave out a part, because the font has a damaged
    /// part or a part of an unknown kind, or the glyph has too many parts.
    pub complete: bool,
}

fn bad(tag: [u8; 4], reason: &'static str) -> FontError {
    FontError::BadTable { tag, reason }
}

impl<'a> Face<'a> {
    /// Returns the color palettes, or `None` when the font has none.
    ///
    /// # Errors
    ///
    /// Returns an error when the `CPAL` table is truncated.
    pub fn color_palettes(&self) -> Result<Option<ColorPalettes<'a>>, FontError> {
        let Some(table) = self.find_table(tag::CPAL) else {
            return Ok(None);
        };
        let read = || {
            let palettes = u16_at(table, 4)?;
            let count = usize::from(u16_at(table, 6)?);
            let colors = slice(table, offset32_at(table, 8)?, 4 * count)?;
            slice(table, 12, 2 * usize::from(palettes))?;
            Some(ColorPalettes {
                table,
                colors: colors.as_chunks().0,
                palettes,
                entries: u16_at(table, 2)?,
            })
        };
        read().map(Some).ok_or(FontError::Truncated(tag::CPAL))
    }

    /// Returns the steps that draw `glyph` in color, or `None` when `COLR`
    /// has no layers for the glyph. The values of a variable font are the
    /// values of its default style.
    ///
    /// `foreground` is the text color. When the font does not have
    /// `palette`, palette 0 applies.
    ///
    /// # Errors
    ///
    /// Returns an error when `COLR` or `CPAL` is truncated, when no part of
    /// the glyph can be read, or when the glyph paints an area without an
    /// outer limit.
    pub fn color_glyph(
        &self,
        glyph: GlyphId,
        palette: u16,
        foreground: Color,
    ) -> Result<Option<ColorGlyph>, FontError> {
        let Some(colr) = self.find_table(tag::COLR) else {
            return Ok(None);
        };
        let colr = ColrTable::parse(colr).ok_or(FontError::Truncated(tag::COLR))?;
        let (root, records) = (colr.paint_of(glyph), colr.layer_records(glyph));
        if root.is_none() && records.is_none() {
            return Ok(None);
        }
        let palettes = self.color_palettes()?;
        let mut painter = Painter {
            palette: match palettes {
                Some(p) if palette < p.palettes => palette,
                _ => 0,
            },
            palettes,
            foreground,
            colr,
            num_glyphs: self.num_glyphs(),
            ops: Vec::new(),
            steps_left: MAX_PAINT_STEPS,
            open_paints: Vec::new(),
            complete: true,
        };
        if let Some(root) = root {
            if !painter.base_glyph(glyph, root) {
                return Err(bad(tag::COLR, cold!("a color glyph has no outer limit")));
            }
        } else if let Some(records) = records {
            painter.layer_records(records);
        }
        let Painter { ops, complete, .. } = painter;
        if !complete && !ops.iter().any(|op| matches!(op, PaintOp::Fill(_))) {
            return Err(bad(
                tag::COLR,
                cold!("no part of a color glyph can be read"),
            ));
        }
        Ok(Some(ColorGlyph { ops, complete }))
    }
}

fn fixed_at(data: &[u8], at: usize) -> Option<f32> {
    u32_at(data, at).map(|v| (f64::from(v.cast_signed()) / 65536.0) as f32)
}

fn point_at(data: &[u8], at: usize) -> Option<Point> {
    Some(Point {
        x: f32::from(i16_at(data, at)?),
        y: f32::from(i16_at(data, at + 2)?),
    })
}

#[derive(Clone, Copy)]
struct ColrTable<'a> {
    data: &'a [u8],
    base_records: &'a [u8],
    layer_records: &'a [u8],
    base_glyph_list: Option<usize>,
    layer_list: Option<usize>,
    clips: &'a [u8],
}

impl<'a> ColrTable<'a> {
    fn parse(data: &'a [u8]) -> Option<Self> {
        let records = |count: usize, offset: usize, size: usize| {
            slice(
                data,
                offset32_at(data, offset)?,
                size * usize::from(u16_at(data, count)?),
            )
        };
        let version_1 = u16_at(data, 0)? >= 1;
        let part = |at: usize| {
            if version_1 {
                offset32_at(data, at).map(|offset| (offset > 0).then_some(offset))
            } else {
                Some(None)
            }
        };
        Some(Self {
            data,
            base_records: records(2, 4, 6)?,
            layer_records: records(12, 8, 4)?,
            base_glyph_list: part(14)?,
            layer_list: part(18)?,
            clips: match part(22)? {
                Some(offset) => tail(data, offset)?,
                None => &[],
            },
        })
    }

    fn paint_of(&self, glyph: GlyphId) -> Option<usize> {
        let start = self.base_glyph_list?;
        let list = tail(self.data, start)?;
        let record = find_record(list, 4, offset32_at(list, 0)?, 6, KEY, glyph.0)?;
        start.checked_add(offset32_at(list, record + 2)?)
    }

    fn layer_paint(&self, index: usize) -> Option<usize> {
        let start = self.layer_list?;
        let list = tail(self.data, start)?;
        if index >= offset32_at(list, 0)? {
            return None;
        }
        let at = index.checked_mul(4)?.checked_add(4)?;
        start.checked_add(offset32_at(list, at)?)
    }

    fn layer_records(&self, glyph: GlyphId) -> Option<std::ops::Range<usize>> {
        let count = self.base_records.len() / 6;
        let record = find_record(self.base_records, 0, count, 6, KEY, glyph.0)?;
        let first = usize::from(u16_at(self.base_records, record + 2)?);
        let count = usize::from(u16_at(self.base_records, record + 4)?);
        Some(first..first + count)
    }

    fn clip_box(&self, glyph: GlyphId) -> Option<Rect> {
        let record = find_record(
            self.clips,
            5,
            offset32_at(self.clips, 1)?,
            7,
            RANGE,
            glyph.0,
        )?;
        let clip = tail(self.clips, u24_at(self.clips, record + 4)?)?;
        if !matches!(u8_at(clip, 0)?, 1 | 2) {
            return None;
        }
        Some(Rect {
            x_min: i16_at(clip, 1)?,
            y_min: i16_at(clip, 3)?,
            x_max: i16_at(clip, 5)?,
            y_max: i16_at(clip, 7)?,
        })
    }
}

struct Painter<'a> {
    colr: ColrTable<'a>,
    palettes: Option<ColorPalettes<'a>>,
    palette: u16,
    foreground: Color,
    num_glyphs: u16,
    ops: Vec<PaintOp>,
    steps_left: usize,
    open_paints: Vec<usize>,
    complete: bool,
}

impl Painter<'_> {
    fn color(&self, entry: u16) -> Option<Color> {
        if entry == FOREGROUND_ENTRY {
            Some(self.foreground)
        } else {
            self.palettes?.color(self.palette, entry)
        }
    }

    fn layer_records(&mut self, records: std::ops::Range<usize>) {
        for index in records {
            let layer = || {
                let record = slice(self.colr.layer_records, 4 * index, 4)?;
                let glyph = u16_at(record, 0).filter(|&g| g < self.num_glyphs)?;
                Some((GlyphId(glyph), self.color(u16_at(record, 2)?)?))
            };
            let Some((glyph, color)) = layer() else {
                self.complete = false;
                continue;
            };
            if self.steps_left == 0 {
                self.complete = false;
                break;
            }
            self.steps_left -= 1;
            self.ops.extend([
                PaintOp::PushClipGlyph(glyph),
                PaintOp::Fill(Fill::Solid(color)),
                PaintOp::PopClip,
            ]);
        }
    }

    fn base_glyph(&mut self, glyph: GlyphId, root: usize) -> bool {
        let Some(clip) = self.colr.clip_box(glyph) else {
            return self.paint(root);
        };
        self.ops.push(PaintOp::PushClipBox(clip));
        self.paint(root);
        self.ops.push(PaintOp::PopClip);
        true
    }

    fn paint(&mut self, at: usize) -> bool {
        let allowed = self.steps_left > 0
            && self.open_paints.len() < MAX_PAINT_DEPTH
            && !self.open_paints.contains(&at);
        if !allowed {
            self.complete = false;
            return true;
        }
        self.steps_left -= 1;
        self.open_paints.push(at);
        let bounded = self.paint_table(at);
        self.open_paints.pop();
        bounded.unwrap_or_else(|| {
            self.complete = false;
            true
        })
    }

    fn paint_table(&mut self, at: usize) -> Option<bool> {
        let table = tail(self.colr.data, at)?;
        let format = u8_at(table, 0)?;
        let child = |field: usize| at.checked_add(u24_at(table, field)?);
        match format {
            1 => {
                let count = usize::from(u8_at(table, 1)?);
                let first = offset32_at(table, 2)?;
                let mut bounded = true;
                for index in 0..count {
                    let paint = self.colr.layer_paint(first.checked_add(index)?)?;
                    bounded &= self.paint(paint);
                }
                Some(bounded)
            }
            2 | 3 => {
                let color = self.color(u16_at(table, 1)?)?;
                let color = color.with_alpha(f2dot14_at(table, 3)?);
                self.ops.push(PaintOp::Fill(Fill::Solid(color)));
                Some(false)
            }
            4..=9 => {
                let line = self.color_line(table, format % 2 == 1)?;
                let fill = gradient(table, format, line)?;
                if fill.is_visible() {
                    self.ops.push(PaintOp::Fill(fill));
                }
                Some(false)
            }
            10 => {
                let paint = child(1)?;
                let glyph = u16_at(table, 4).filter(|&g| g < self.num_glyphs)?;
                self.ops.push(PaintOp::PushClipGlyph(GlyphId(glyph)));
                self.paint(paint);
                self.ops.push(PaintOp::PopClip);
                Some(true)
            }
            11 => {
                let glyph = GlyphId(u16_at(table, 1)?);
                let root = self.colr.paint_of(glyph)?;
                Some(self.base_glyph(glyph, root))
            }
            12..=31 => {
                let paint = child(1)?;
                let transform = transform(table, format)?;
                self.ops.push(PaintOp::PushTransform(transform));
                let bounded = self.paint(paint);
                self.ops.push(PaintOp::PopTransform);
                Some(bounded)
            }
            32 => {
                let (source, backdrop) = (child(1)?, child(5)?);
                let mode = CompositeMode::from_number(u8_at(table, 4)?);
                self.ops.push(PaintOp::PushLayer(CompositeMode::SourceOver));
                let backdrop = self.paint(backdrop);
                self.ops.push(PaintOp::PushLayer(mode));
                let source = self.paint(source);
                self.ops.extend([PaintOp::PopLayer, PaintOp::PopLayer]);
                Some(mode.is_bounded(source, backdrop))
            }
            _ => None,
        }
    }

    fn color_line(&mut self, table: &[u8], variable: bool) -> Option<ColorLine> {
        let line = tail(table, u24_at(table, 1)?)?;
        let extend = match u8_at(line, 0)? {
            1 => Extend::Repeat,
            2 => Extend::Reflect,
            _ => Extend::Pad,
        };
        let count = usize::from(u16_at(line, 1)?);
        self.steps_left = self.steps_left.checked_sub(count)?;
        let size = if variable { 10 } else { 6 };
        let mut stops = slice(line, 3, size * count)?
            .chunks_exact(size)
            .map(|stop| {
                Some(ColorStop {
                    offset: f2dot14_at(stop, 0)?,
                    color: self
                        .color(u16_at(stop, 2)?)?
                        .with_alpha(f2dot14_at(stop, 4)?),
                })
            })
            .collect::<Option<Vec<_>>>()?;
        stops.sort_cold_fn(|a, b| a.offset.total_cmp(&b.offset));
        Some(ColorLine { stops, extend })
    }
}

fn gradient(table: &[u8], format: u8, line: ColorLine) -> Option<Fill> {
    let start = point_at(table, 4)?;
    Some(match format {
        4 | 5 => Fill::Linear {
            start,
            end: gradient_end(start, point_at(table, 8)?, point_at(table, 12)?),
            line,
        },
        6 | 7 => Fill::Radial {
            start,
            start_radius: f32::from(u16_at(table, 8)?),
            end: point_at(table, 10)?,
            end_radius: f32::from(u16_at(table, 14)?),
            line,
        },
        _ => Fill::Sweep {
            center: start,
            start_angle: (f2dot14_at(table, 8)? + 1.0) * 180.0,
            end_angle: (f2dot14_at(table, 10)? + 1.0) * 180.0,
            line,
        },
    })
}

/// `COLR` gives the end `p1` and the direction from `p0` to `p2` of the lines
/// with one color. The result is the point on the normal of these lines with
/// the color of `p1`. For three points on one line the result is `p0`.
fn gradient_end(p0: Point, p1: Point, p2: Point) -> Point {
    let normal = Point {
        x: p0.y - p2.y,
        y: p2.x - p0.x,
    };
    let along = (p1.x - p0.x) * normal.x + (p1.y - p0.y) * normal.y;
    if along == 0.0 {
        return p0;
    }
    let share = along / (normal.x * normal.x + normal.y * normal.y);
    Point {
        x: p0.x + share * normal.x,
        y: p0.y + share * normal.y,
    }
}

#[inline(never)]
fn transform(table: &[u8], format: u8) -> Option<Affine> {
    let number = |at: usize| f2dot14_at(table, at);
    let angle = |at: usize| number(at).map(|v| v * std::f32::consts::PI);
    let base = match format {
        12 | 13 => {
            let matrix = tail(table, u24_at(table, 4)?)?;
            return Some(Affine {
                xx: fixed_at(matrix, 0)?,
                yx: fixed_at(matrix, 4)?,
                xy: fixed_at(matrix, 8)?,
                yy: fixed_at(matrix, 12)?,
                dx: fixed_at(matrix, 16)?,
                dy: fixed_at(matrix, 20)?,
            });
        }
        14 | 15 => {
            let d = point_at(table, 4)?;
            return Some(Affine {
                dx: d.x,
                dy: d.y,
                ..Affine::linear(1.0, 0.0, 0.0, 1.0)
            });
        }
        16..=19 => Affine::linear(number(4)?, 0.0, 0.0, number(6)?),
        20..=23 => {
            let s = number(4)?;
            Affine::linear(s, 0.0, 0.0, s)
        }
        24..=27 => {
            let (sin, cos) = angle(4)?.sin_cos();
            Affine::linear(cos, sin, -sin, cos)
        }
        28..=31 => Affine::linear(1.0, angle(6)?.tan(), -angle(4)?.tan(), 1.0),
        _ => return None,
    };
    let center_at = match format {
        18 | 19 | 30 | 31 => Some(8),
        22 | 23 | 26 | 27 => Some(6),
        _ => None,
    };
    Some(match center_at {
        Some(at) => base.around(point_at(table, at)?),
        None => base,
    })
}
