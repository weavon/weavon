//! The parts of a deck, as an XML reader finds them.
//!
//! Each type holds the attributes of one element, before inheritance. `None`
//! is an attribute or an element that the file does not have. The caller
//! reads the XML and follows the relationships.

use crate::color::{ColorMap, ColorScheme, ColorSource};
use crate::geometry::{Rect, Size, Xfrm};

mod geometry;
mod paint;
mod pattern;
mod table;
mod text;

pub use geometry::{CustomGeometry, CustomPath, CustomStep, Geometry, Guide, PathFill, Preset};
pub use paint::{
    ArrowForm, ArrowSize, Cap, Dash, FillSource, GradientPath, GradientSource, Image, ImageFit,
    Join, LineEnd, LineSource, Place, RadialForm, Sides,
};
pub use pattern::Pattern;
pub use table::{Table, TableCell, TablePartStyle, TableParts, TableRow, TableStyle};
pub use text::{
    Align, Anchor, Autofit, Bullet, BulletPart, BulletSize, Caps, FieldKind, FrameSource, Link,
    ParaSource, Paragraph, Run, RunKind, RunSource, Spacing, Strike, Tab, TabAlign, TextBody,
    TextDirection, TextStyle, Underline,
};

/// A presentation (`ppt/presentation.xml` and its parts).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Deck {
    /// The slide size (`p:sldSz`).
    pub size: Option<Size>,
    /// The number of the first slide (`firstSlideNum`), or `None` for 1.
    pub first_slide_number: Option<u32>,
    /// The text style of the presentation (`p:defaultTextStyle`).
    pub default_text: TextStyle,
    /// The table styles (`ppt/tableStyles.xml`).
    pub table_styles: Vec<TableStyle>,
    /// The themes that the masters use.
    pub themes: Vec<Theme>,
    /// The slide masters.
    pub masters: Vec<Master>,
    /// The slide layouts.
    pub layouts: Vec<Layout>,
    /// The slides, in the order of `p:sldIdLst`.
    pub slides: Vec<Slide>,
}

/// A theme (`a:theme`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Theme {
    /// The name.
    pub name: String,
    /// The colours (`a:clrScheme`).
    pub colors: ColorScheme,
    /// The fonts of headings (`a:majorFont`).
    pub major: Fonts,
    /// The fonts of body text (`a:minorFont`).
    pub minor: Fonts,
    /// The fills of shapes (`a:fillStyleLst`).
    pub fills: Vec<FillSource>,
    /// The lines of shapes (`a:lnStyleLst`).
    pub lines: Vec<LineSource>,
    /// The fills of backgrounds (`a:bgFillStyleLst`).
    pub background_fills: Vec<FillSource>,
}

/// The font of each script class (`a:latin`, `a:ea` and `a:cs`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Fonts {
    /// The font of Latin text.
    pub latin: Option<String>,
    /// The font of East Asian text.
    pub east_asian: Option<String>,
    /// The font of complex script text.
    pub complex: Option<String>,
}

/// A slide master (`p:sldMaster`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Master {
    /// The name.
    pub name: String,
    /// The index in [`Deck::themes`].
    pub theme: Option<usize>,
    /// The colour map (`p:clrMap`).
    pub color_map: ColorMap,
    /// The background (`p:bg`).
    pub background: Option<BackgroundSource>,
    /// The shapes, from the bottom to the top (`p:spTree`).
    pub elements: Vec<Element>,
    /// The style of titles (`p:titleStyle`).
    pub title_style: TextStyle,
    /// The style of body text (`p:bodyStyle`).
    pub body_style: TextStyle,
    /// The style of other text (`p:otherStyle`).
    pub other_style: TextStyle,
}

/// A slide layout (`p:sldLayout`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Layout {
    /// The name.
    pub name: String,
    /// The index in [`Deck::masters`].
    pub master: usize,
    /// The colour map that replaces the map of the master
    /// (`a:overrideClrMapping`).
    pub color_map: Option<ColorMap>,
    /// The background (`p:bg`).
    pub background: Option<BackgroundSource>,
    /// The shapes, from the bottom to the top (`p:spTree`).
    pub elements: Vec<Element>,
    /// The layout does not show the shapes of its master
    /// (`showMasterSp="0"`).
    pub hide_master_shapes: bool,
}

/// A slide (`p:sld`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Slide {
    /// The index in [`Deck::layouts`].
    pub layout: Option<usize>,
    /// The colour map that replaces the map of the layout
    /// (`a:overrideClrMapping`).
    pub color_map: Option<ColorMap>,
    /// The background (`p:bg`).
    pub background: Option<BackgroundSource>,
    /// The shapes, from the bottom to the top (`p:spTree`).
    pub elements: Vec<Element>,
    /// The slide does not show the shapes of its layout and its master
    /// (`showMasterSp="0"`).
    pub hide_base_shapes: bool,
    /// The slide is hidden (`show="0"`).
    pub hidden: bool,
    /// The paragraphs of the body placeholder of the notes page.
    pub notes: Option<Vec<Paragraph>>,
    /// The list style of the speaker notes (`a:lstStyle`).
    pub notes_style: TextStyle,
}

/// The background of a slide, a layout or a master (`p:bg`).
#[derive(Debug, Clone, PartialEq)]
pub enum BackgroundSource {
    /// A fill (`p:bgPr`).
    Fill(FillSource),
    /// A style of the theme (`p:bgRef`). An index from 1001 is a background
    /// fill, and an index from 1 is a shape fill.
    Theme(StyleRef),
}

/// A shape of a slide, a layout or a master.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Element {
    /// A value that the caller chooses. The drawing of the scene has the same
    /// value, so the caller can find the XML element of a drawing.
    pub source: u32,
    /// The name (`p:cNvPr/@name`).
    pub name: String,
    /// The alternative text (`p:cNvPr/@descr`).
    pub description: String,
    /// The shape is hidden (`p:cNvPr/@hidden`).
    pub hidden: bool,
    /// The placeholder (`p:ph`).
    pub placeholder: Option<Placeholder>,
    /// The transform (`a:xfrm`).
    pub xfrm: Option<Xfrm>,
    /// The parts of a present transform that the placeholder inherits.
    pub inherited_bounds: InheritedBounds,
    /// The content.
    pub kind: ElementKind,
}

/// The omitted children of a DrawingML transform.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InheritedBounds {
    /// The transform specifies both position and size.
    #[default]
    None,
    /// The transform omits `a:off`.
    Position,
    /// The transform omits `a:ext`.
    Size,
    /// The transform omits both `a:off` and `a:ext`.
    Both,
}

/// The content of an [`Element`].
#[derive(Debug, Clone, PartialEq)]
pub enum ElementKind {
    /// A shape, a text box or a connector (`p:sp` and `p:cxnSp`).
    Shape(Box<Shape>),
    /// A picture (`p:pic`).
    Picture(Box<Picture>),
    /// A table (`a:tbl` in a `p:graphicFrame`).
    Table(Table),
    /// A group (`p:grpSp`).
    Group(Group),
}

impl Default for ElementKind {
    fn default() -> Self {
        Self::Shape(Box::default())
    }
}

/// The placeholder of a shape (`p:ph`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Placeholder {
    /// The kind (`type`).
    pub kind: PlaceholderKind,
    /// The index that joins the shape to its layout (`idx`).
    pub index: u32,
}

/// The kind of a placeholder (`ST_PlaceholderType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PlaceholderKind {
    /// Any content (`obj`).
    #[default]
    Object,
    /// The title.
    Title,
    /// The title of a title slide (`ctrTitle`).
    CenteredTitle,
    /// The subtitle.
    Subtitle,
    /// Body text.
    Body,
    /// A chart.
    Chart,
    /// A table.
    Table,
    /// Clip art.
    ClipArt,
    /// A diagram.
    Diagram,
    /// A sound or a video.
    Media,
    /// A picture.
    Picture,
    /// The date.
    Date,
    /// The footer.
    Footer,
    /// The header.
    Header,
    /// The slide number.
    SlideNumber,
    /// The image of the slide on a notes page (`sldImg`).
    SlideImage,
}

impl PlaceholderKind {
    const NAMES: [(&'static str, Self); 16] = [
        ("obj", Self::Object),
        ("title", Self::Title),
        ("ctrTitle", Self::CenteredTitle),
        ("subTitle", Self::Subtitle),
        ("body", Self::Body),
        ("chart", Self::Chart),
        ("tbl", Self::Table),
        ("clipArt", Self::ClipArt),
        ("dgm", Self::Diagram),
        ("media", Self::Media),
        ("pic", Self::Picture),
        ("dt", Self::Date),
        ("ftr", Self::Footer),
        ("hdr", Self::Header),
        ("sldNum", Self::SlideNumber),
        ("sldImg", Self::SlideImage),
    ];

    /// The kind with an `ST_PlaceholderType` name.
    pub fn from_name(name: &str) -> Option<Self> {
        let found = Self::NAMES.into_iter().find(|(known, _)| *known == name);
        found.map(|(_, kind)| kind)
    }

    /// The `ST_PlaceholderType` name.
    pub fn name(self) -> &'static str {
        let found = Self::NAMES.into_iter().find(|(_, kind)| *kind == self);
        found.map_or("obj", |(name, _)| name)
    }
}

/// The content of a shape (`p:sp`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Shape {
    /// The preset geometry (`a:prstGeom`).
    pub geometry: Option<Geometry>,
    /// The fill of the shape properties (`p:spPr`).
    pub fill: Option<FillSource>,
    /// The outline (`a:ln`).
    pub line: Option<LineSource>,
    /// The references to the styles of the theme (`p:style`).
    pub style: Option<ShapeStyle>,
    /// The text (`p:txBody`).
    pub text: Option<TextBody>,
}

/// The references of a shape to the styles of the theme (`p:style`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ShapeStyle {
    /// The fill (`a:fillRef`).
    pub fill: Option<StyleRef>,
    /// The outline (`a:lnRef`).
    pub line: Option<StyleRef>,
    /// The font and the colour of the text (`a:fontRef`).
    pub font: Option<FontRef>,
}

/// A reference to a style of the theme.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct StyleRef {
    /// The index in the list of the theme, from 1. Zero is no style.
    pub index: u32,
    /// The colour that replaces `phClr` in the style.
    pub color: Option<ColorSource>,
}

/// A reference to a font of the theme (`a:fontRef`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FontRef {
    /// The font (`idx`), or `None` for the value `none`.
    pub font: Option<ThemeFont>,
    /// The colour of the text.
    pub color: Option<ColorSource>,
}

/// The two font sets of a theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ThemeFont {
    /// The fonts of headings.
    Major,
    /// The fonts of body text.
    Minor,
}

/// The content of a picture (`p:pic`).
#[derive(Debug, Clone, PartialEq)]
pub struct Picture {
    /// The image.
    pub image: Image,
    /// The preset geometry that cuts the image.
    pub geometry: Option<Geometry>,
    /// The outline (`a:ln`).
    pub line: Option<LineSource>,
}

/// The content of a group (`p:grpSp`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Group {
    /// The box of the group in the coordinates of its children (`a:chOff` and
    /// `a:chExt`).
    pub child_box: Rect,
    /// The fill that a child takes with [`FillSource::Group`].
    pub fill: Option<FillSource>,
    /// The children, from the bottom to the top.
    pub children: Vec<Element>,
}
