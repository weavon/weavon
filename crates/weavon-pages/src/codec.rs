use std::error::Error;
use std::fmt;
use std::ops::Range;

use crate::boxes::PageBoxes;
use crate::geometry::{Point, Rect, Rotation, Transform2D};
use crate::page::{
    Annotation, AnnotationKind, Color, Fill, FillRule, Glyph, GlyphRun, MarkedContentSpan, Page,
    PageImage, PageItem, PageNumber, PathOp, Stroke, StructChild, StructNode, TextRenderMode,
    VectorPath, WritingDirection,
};
use crate::validate::ValidationError;

const MAGIC: [u8; 4] = *b"WVP3";
const VERSION: u16 = 1;
const PREALLOCATED_VALUES: usize = 1024;

/// The error of [`Page::decode`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodeError {
    offset: usize,
    reason: Reason,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Reason {
    Bytes(&'static str),
    Page(ValidationError),
}

impl DecodeError {
    /// The byte offset at which the input became invalid. For a page that
    /// breaks a rule of [`Page::validate`], it is the offset where the page
    /// starts.
    pub fn offset(&self) -> usize {
        self.offset
    }
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid page encoding at byte {}: ", self.offset)?;
        match &self.reason {
            Reason::Bytes(reason) => f.write_str(reason),
            Reason::Page(error) => error.fmt(f),
        }
    }
}

impl Error for DecodeError {}

/// The error of [`Page::encode`].
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EncodeError {
    /// The page breaks a rule of [`Page::validate`].
    Invalid(ValidationError),
    /// A list has more than `u32::MAX` values, or a text has more than
    /// `u32::MAX` bytes. `u32::MAX` is the largest count of the binary form.
    TooLong,
}

impl fmt::Display for EncodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(error) => write!(f, "cannot encode the page: {error}"),
            Self::TooLong => f.write_str("cannot encode the page: a list or a text is too long"),
        }
    }
}

impl Error for EncodeError {}

type Result<T> = std::result::Result<T, DecodeError>;

type Written = std::result::Result<(), EncodeError>;

impl Page {
    /// The binary form of the page. The bytes depend only on the field
    /// values and not on the capacity of a list. Each float keeps its bits.
    /// A page that breaks a rule of [`Page::validate`] gives an error, and
    /// so does a list of more than `u32::MAX` values or a text of more than
    /// `u32::MAX` bytes.
    pub fn encode(&self) -> std::result::Result<Vec<u8>, EncodeError> {
        self.validate().map_err(EncodeError::Invalid)?;
        let mut out = Vec::new();
        out.extend_from_slice(&MAGIC);
        VERSION.write(&mut out)?;
        self.write(&mut out)?;
        Ok(out)
    }

    /// The page of a binary form that [`Page::encode`] made. Each other
    /// input gives an error, and so does a page that breaks a rule of
    /// [`Page::validate`]. A damaged or cut input never causes a panic or a
    /// large allocation.
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let mut input = Input { bytes, offset: 0 };
        if input.take(MAGIC.len())? != MAGIC {
            return Err(input.fail_at(0, "no WVP3 magic bytes"));
        }
        if u16::read(&mut input)? != VERSION {
            return Err(input.fail_at(MAGIC.len(), "unknown version"));
        }
        let start = input.offset;
        let page = Self::read(&mut input)?;
        if input.offset != bytes.len() {
            return Err(input.fail("bytes after the page"));
        }
        page.validate().map_err(|error| DecodeError {
            offset: start,
            reason: Reason::Page(error),
        })?;
        Ok(page)
    }
}

struct Input<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl<'a> Input<'a> {
    fn fail(&self, reason: &'static str) -> DecodeError {
        self.fail_at(self.offset, reason)
    }

    fn fail_at(&self, offset: usize, reason: &'static str) -> DecodeError {
        DecodeError {
            offset,
            reason: Reason::Bytes(reason),
        }
    }

    fn remaining(&self) -> usize {
        self.bytes.len() - self.offset
    }

    fn take(&mut self, len: usize) -> Result<&'a [u8]> {
        let bytes = self
            .bytes
            .get(self.offset..)
            .and_then(|rest| rest.get(..len))
            .ok_or_else(|| self.fail("the input ends inside a value"))?;
        self.offset += len;
        Ok(bytes)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        let mut array = [0; N];
        array.copy_from_slice(self.take(N)?);
        Ok(array)
    }

    fn tag(&mut self) -> Result<u8> {
        Ok(self.array::<1>()?[0])
    }

    fn count(&mut self, len_floor: usize) -> Result<usize> {
        let start = self.offset;
        let count = usize::try_from(u32::read(self)?)
            .map_err(|_| self.fail_at(start, "count too large"))?;
        if count > self.remaining() / len_floor.max(1) {
            return Err(self.fail_at(start, "count larger than the remaining bytes allow"));
        }
        Ok(count)
    }

    fn bad_tag(&self) -> DecodeError {
        self.fail_at(self.offset - 1, "unknown tag")
    }
}

fn same_bits<const N: usize>(made: [f32; N], read: [f32; N]) -> bool {
    made.map(f32::to_bits) == read.map(f32::to_bits)
}

fn write_count(len: usize, out: &mut Vec<u8>) -> Written {
    u32::try_from(len)
        .map_err(|_| EncodeError::TooLong)?
        .write(out)
}

const fn min(a: usize, b: usize) -> usize {
    if a < b { a } else { b }
}

trait Codec: Sized {
    const LEN_FLOOR: usize;

    fn write(&self, out: &mut Vec<u8>) -> Written;

    fn read(input: &mut Input<'_>) -> Result<Self>;
}

macro_rules! number {
    ($($type:ty),*) => {$(
        impl Codec for $type {
            const LEN_FLOOR: usize = size_of::<$type>();

            fn write(&self, out: &mut Vec<u8>) -> Written {
                out.extend_from_slice(&self.to_le_bytes());
                Ok(())
            }

            fn read(input: &mut Input<'_>) -> Result<Self> {
                Ok(Self::from_le_bytes(input.array()?))
            }
        }
    )*};
}

number!(u16, u32, u64);

impl Codec for f32 {
    const LEN_FLOOR: usize = size_of::<f32>();

    fn write(&self, out: &mut Vec<u8>) -> Written {
        out.extend_from_slice(&self.to_le_bytes());
        Ok(())
    }

    fn read(input: &mut Input<'_>) -> Result<Self> {
        let start = input.offset;
        let value = Self::from_le_bytes(input.array()?);
        if !value.is_finite() {
            return Err(input.fail_at(start, "number is not finite"));
        }
        Ok(value)
    }
}

impl Codec for bool {
    const LEN_FLOOR: usize = 1;

    fn write(&self, out: &mut Vec<u8>) -> Written {
        out.push(u8::from(*self));
        Ok(())
    }

    fn read(input: &mut Input<'_>) -> Result<Self> {
        match input.tag()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(input.bad_tag()),
        }
    }
}

impl Codec for String {
    const LEN_FLOOR: usize = u32::LEN_FLOOR;

    fn write(&self, out: &mut Vec<u8>) -> Written {
        write_count(self.len(), out)?;
        out.extend_from_slice(self.as_bytes());
        Ok(())
    }

    fn read(input: &mut Input<'_>) -> Result<Self> {
        let len = input.count(1)?;
        let start = input.offset;
        let bytes = input.take(len)?;
        Self::from_utf8(bytes.to_vec()).map_err(|_| input.fail_at(start, "text is not UTF-8"))
    }
}

impl<T: Codec> Codec for Option<T> {
    const LEN_FLOOR: usize = 1;

    fn write(&self, out: &mut Vec<u8>) -> Written {
        match self {
            None => {
                out.push(0);
                Ok(())
            }
            Some(value) => {
                out.push(1);
                value.write(out)
            }
        }
    }

    fn read(input: &mut Input<'_>) -> Result<Self> {
        match input.tag()? {
            0 => Ok(None),
            1 => Ok(Some(T::read(input)?)),
            _ => Err(input.bad_tag()),
        }
    }
}

impl<T: Codec> Codec for Vec<T> {
    const LEN_FLOOR: usize = u32::LEN_FLOOR;

    fn write(&self, out: &mut Vec<u8>) -> Written {
        write_count(self.len(), out)?;
        for value in self {
            value.write(out)?;
        }
        Ok(())
    }

    fn read(input: &mut Input<'_>) -> Result<Self> {
        let count = input.count(T::LEN_FLOOR)?;
        let mut values = Self::with_capacity(count.min(PREALLOCATED_VALUES));
        for _ in 0..count {
            let value = T::read(input)?;
            values
                .try_reserve(1)
                .map_err(|_| input.fail("list does not fit in memory"))?;
            values.push(value);
        }
        Ok(values)
    }
}

impl Codec for Range<u32> {
    const LEN_FLOOR: usize = 2 * u32::LEN_FLOOR;

    fn write(&self, out: &mut Vec<u8>) -> Written {
        self.start.write(out)?;
        self.end.write(out)
    }

    fn read(input: &mut Input<'_>) -> Result<Self> {
        let start = input.offset;
        let range = u32::read(input)?..u32::read(input)?;
        if range.start > range.end {
            return Err(input.fail_at(start, "range starts after its end"));
        }
        Ok(range)
    }
}

impl Codec for Point {
    const LEN_FLOOR: usize = 2 * f32::LEN_FLOOR;

    fn write(&self, out: &mut Vec<u8>) -> Written {
        self.x().write(out)?;
        self.y().write(out)
    }

    fn read(input: &mut Input<'_>) -> Result<Self> {
        let start = input.offset;
        let [x, y] = [f32::read(input)?, f32::read(input)?];
        Self::new(x, y)
            .filter(|point| same_bits([point.x(), point.y()], [x, y]))
            .ok_or_else(|| input.fail_at(start, "point is not finite and canonical"))
    }
}

impl Codec for Rect {
    const LEN_FLOOR: usize = 4 * f32::LEN_FLOOR;

    fn write(&self, out: &mut Vec<u8>) -> Written {
        for edge in self.edges() {
            edge.write(out)?;
        }
        Ok(())
    }

    fn read(input: &mut Input<'_>) -> Result<Self> {
        let start = input.offset;
        let edges = [
            f32::read(input)?,
            f32::read(input)?,
            f32::read(input)?,
            f32::read(input)?,
        ];
        let [x0, y0, x1, y1] = edges;
        Self::new(x0, y0, x1, y1)
            .filter(|rect| same_bits(rect.edges(), edges))
            .ok_or_else(|| input.fail_at(start, "rectangle is not finite, ordered and canonical"))
    }
}

impl Codec for Transform2D {
    const LEN_FLOOR: usize = 6 * f32::LEN_FLOOR;

    fn write(&self, out: &mut Vec<u8>) -> Written {
        for coefficient in self.coefficients() {
            coefficient.write(out)?;
        }
        Ok(())
    }

    fn read(input: &mut Input<'_>) -> Result<Self> {
        let start = input.offset;
        let mut coefficients = [0.0; 6];
        for coefficient in &mut coefficients {
            *coefficient = f32::read(input)?;
        }
        Self::new(coefficients).ok_or_else(|| input.fail_at(start, "transform is not finite"))
    }
}

impl Codec for PageNumber {
    const LEN_FLOOR: usize = u32::LEN_FLOOR;

    fn write(&self, out: &mut Vec<u8>) -> Written {
        self.get().write(out)
    }

    fn read(input: &mut Input<'_>) -> Result<Self> {
        let start = input.offset;
        Self::new(u32::read(input)?).ok_or_else(|| input.fail_at(start, "page number 0"))
    }
}

macro_rules! unit_enum {
    ($type:ty { $($variant:ident = $tag:literal),* $(,)? }) => {
        impl Codec for $type {
            const LEN_FLOOR: usize = 1;

            fn write(&self, out: &mut Vec<u8>) -> Written {
                out.push(match self {
                    $(Self::$variant => $tag,)*
                });
                Ok(())
            }

            fn read(input: &mut Input<'_>) -> Result<Self> {
                match input.tag()? {
                    $($tag => Ok(Self::$variant),)*
                    _ => Err(input.bad_tag()),
                }
            }
        }
    };
}

unit_enum!(Rotation { Deg0 = 0, Deg90 = 1, Deg180 = 2, Deg270 = 3 });
unit_enum!(WritingDirection { HorizontalLtr = 0, HorizontalRtl = 1, VerticalRl = 2, VerticalLr = 3 });
unit_enum!(FillRule { NonZero = 0, EvenOdd = 1 });

impl Codec for TextRenderMode {
    const LEN_FLOOR: usize = 1;

    fn write(&self, out: &mut Vec<u8>) -> Written {
        out.push(self.to_pdf());
        Ok(())
    }

    fn read(input: &mut Input<'_>) -> Result<Self> {
        let tag = input.tag()?;
        Self::from_pdf(tag).ok_or_else(|| input.bad_tag())
    }
}

impl Codec for Color {
    const LEN_FLOOR: usize = 1;

    fn write(&self, out: &mut Vec<u8>) -> Written {
        match *self {
            Self::Transparent => out.push(0),
            Self::Gray { level } => out.extend_from_slice(&[1, level]),
            Self::Rgba { r, g, b, a } => out.extend_from_slice(&[2, r, g, b, a]),
            Self::Cmyk { c, m, y, k } => out.extend_from_slice(&[3, c, m, y, k]),
        }
        Ok(())
    }

    fn read(input: &mut Input<'_>) -> Result<Self> {
        Ok(match input.tag()? {
            0 => Self::Transparent,
            1 => Self::Gray {
                level: input.tag()?,
            },
            2 => {
                let [r, g, b, a] = input.array()?;
                Self::Rgba { r, g, b, a }
            }
            3 => {
                let [c, m, y, k] = input.array()?;
                Self::Cmyk { c, m, y, k }
            }
            _ => return Err(input.bad_tag()),
        })
    }
}

macro_rules! record {
    ($type:ident { $($field:ident: $field_type:ty),* $(,)? }) => {
        impl Codec for $type {
            const LEN_FLOOR: usize = 0 $(+ <$field_type>::LEN_FLOOR)*;

            fn write(&self, out: &mut Vec<u8>) -> Written {
                $(self.$field.write(out)?;)*
                Ok(())
            }

            fn read(input: &mut Input<'_>) -> Result<Self> {
                Ok(Self { $($field: <$field_type>::read(input)?),* })
            }
        }
    };
}

record!(Glyph { glyph_id: u32, text_range: Range<u32>, origin: Point, advance: f32, bbox: Rect });
record!(GlyphRun {
    font: String,
    font_size: f32,
    direction: WritingDirection,
    color: Color,
    opacity: f32,
    render_mode: TextRenderMode,
    text: String,
    glyphs: Vec<Glyph>,
    bbox: Rect,
    transform: Transform2D,
    mcid: Option<u32>,
    node_id: Option<u64>,
    clipped_out: bool,
});
record!(Fill {
    color: Color,
    opacity: f32,
    rule: FillRule
});
record!(Stroke { color: Color, opacity: f32, width: f32, dash: Vec<f32>, dash_phase: f32 });
record!(VectorPath {
    ops: Vec<PathOp>,
    fill: Option<Fill>,
    stroke: Option<Stroke>,
    bbox: Rect,
    mcid: Option<u32>,
    node_id: Option<u64>,
});
record!(PageImage {
    key: String,
    width: u32,
    height: u32,
    bbox: Rect,
    transform: Transform2D,
    mcid: Option<u32>,
    node_id: Option<u64>,
});
record!(Annotation {
    kind: AnnotationKind,
    bbox: Rect,
    contents: Option<String>,
    uri: Option<String>,
    dest_page: Option<PageNumber>,
    field_name: Option<String>,
    field_value: Option<String>,
    hidden: bool,
    printable: bool,
});
record!(MarkedContentSpan {
    tag: String,
    mcid: Option<u32>,
    actual_text: Option<String>,
    alt: Option<String>,
    lang: Option<String>,
    item_range: Range<u32>,
});
record!(StructNode {
    role: String,
    node_id: Option<u64>,
    alt: Option<String>,
    actual_text: Option<String>,
    lang: Option<String>,
    children: Vec<StructChild>,
});
record!(PageBoxes {
    media: Rect,
    crop: Option<Rect>,
    bleed: Option<Rect>,
    trim: Option<Rect>,
    art: Option<Rect>,
    rotation: Rotation,
});
record!(Page {
    number: PageNumber,
    boxes: PageBoxes,
    items: Vec<PageItem>,
    annotations: Vec<Annotation>,
    marked_content: Vec<MarkedContentSpan>,
    structure: Vec<StructNode>,
});

impl Codec for PathOp {
    const LEN_FLOOR: usize = 1;

    fn write(&self, out: &mut Vec<u8>) -> Written {
        match self {
            Self::MoveTo { to } => {
                out.push(0);
                to.write(out)
            }
            Self::LineTo { to } => {
                out.push(1);
                to.write(out)
            }
            Self::CubicTo { c1, c2, to } => {
                out.push(2);
                for point in [c1, c2, to] {
                    point.write(out)?;
                }
                Ok(())
            }
            Self::Close => {
                out.push(3);
                Ok(())
            }
        }
    }

    fn read(input: &mut Input<'_>) -> Result<Self> {
        Ok(match input.tag()? {
            0 => Self::MoveTo {
                to: Point::read(input)?,
            },
            1 => Self::LineTo {
                to: Point::read(input)?,
            },
            2 => Self::CubicTo {
                c1: Point::read(input)?,
                c2: Point::read(input)?,
                to: Point::read(input)?,
            },
            3 => Self::Close,
            _ => return Err(input.bad_tag()),
        })
    }
}

impl Codec for PageItem {
    const LEN_FLOOR: usize = 1 + min(
        GlyphRun::LEN_FLOOR,
        min(VectorPath::LEN_FLOOR, PageImage::LEN_FLOOR),
    );

    fn write(&self, out: &mut Vec<u8>) -> Written {
        match self {
            Self::GlyphRun(run) => {
                out.push(0);
                run.write(out)
            }
            Self::Path(path) => {
                out.push(1);
                path.write(out)
            }
            Self::Image(image) => {
                out.push(2);
                image.write(out)
            }
        }
    }

    fn read(input: &mut Input<'_>) -> Result<Self> {
        Ok(match input.tag()? {
            0 => Self::GlyphRun(GlyphRun::read(input)?),
            1 => Self::Path(VectorPath::read(input)?),
            2 => Self::Image(PageImage::read(input)?),
            _ => return Err(input.bad_tag()),
        })
    }
}

impl Codec for AnnotationKind {
    const LEN_FLOOR: usize = 1;

    fn write(&self, out: &mut Vec<u8>) -> Written {
        match self {
            Self::Link => out.push(0),
            Self::Widget => out.push(1),
            Self::TextNote => out.push(2),
            Self::Highlight => out.push(3),
            Self::Redaction => out.push(4),
            Self::Other { subtype } => {
                out.push(5);
                subtype.write(out)?;
            }
        }
        Ok(())
    }

    fn read(input: &mut Input<'_>) -> Result<Self> {
        Ok(match input.tag()? {
            0 => Self::Link,
            1 => Self::Widget,
            2 => Self::TextNote,
            3 => Self::Highlight,
            4 => Self::Redaction,
            5 => Self::Other {
                subtype: String::read(input)?,
            },
            _ => return Err(input.bad_tag()),
        })
    }
}

impl Codec for StructChild {
    const LEN_FLOOR: usize = 1 + min(u32::LEN_FLOOR, PageNumber::LEN_FLOOR + u32::LEN_FLOOR);

    fn write(&self, out: &mut Vec<u8>) -> Written {
        match self {
            Self::Node(index) => {
                out.push(0);
                index.write(out)
            }
            Self::Content { page, mcid } => {
                out.push(1);
                page.write(out)?;
                mcid.write(out)
            }
        }
    }

    fn read(input: &mut Input<'_>) -> Result<Self> {
        Ok(match input.tag()? {
            0 => Self::Node(u32::read(input)?),
            1 => Self::Content {
                page: PageNumber::read(input)?,
                mcid: u32::read(input)?,
            },
            _ => return Err(input.bad_tag()),
        })
    }
}
