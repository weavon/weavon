//! Slides, slide masters, slide layouts and themes.

use weavon_ast::slicing::SliceExt as _;

use weavon_ast::Text;

use crate::ids::{DrawingId, SlideLayoutId, SlideMasterId, StoryId, ThemeId};
use crate::page::PageSize;
use crate::para::FontSet;
use crate::shape::Fill;
use crate::units::{Color, ThemeColor};

/// The properties of a slide.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SlideSection {
    /// The slide size.
    pub size: Option<PageSize>,
    /// The layout or the master that the slide uses.
    pub base: SlideBase,
    /// The background.
    pub background: Background,
    /// The shapes, from the bottom to the top. Each one is a floating drawing
    /// of the body story, and no run holds it.
    /// [`crate::SceneBuilder::end_section`] sets its anchor to the slide and
    /// its paint order to its place in this list.
    pub shapes: Vec<DrawingId>,
    /// The slide does not show the shapes of its layout and its master
    /// (`showMasterSp="0"`).
    pub hide_base_shapes: bool,
    /// The speaker notes, from [`crate::SceneBuilder::slide_notes`].
    pub notes: Option<StoryId>,
    /// The slide is hidden (`show="0"`).
    pub hidden: bool,
}

/// What a slide takes its background and its fixed shapes from.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SlideBase {
    /// Nothing.
    #[default]
    None,
    /// A master, for a source format with no layouts.
    Master {
        /// The master.
        master: SlideMasterId,
    },
    /// A layout, and the master of the layout.
    Layout {
        /// The layout.
        layout: SlideLayoutId,
    },
}

/// The background of a slide, a layout or a master.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Background {
    /// The background of the layout or the master.
    #[default]
    Inherit,
    /// No background.
    None,
    /// A fill.
    Fill {
        /// The fill.
        fill: Fill,
    },
}

/// A slide master.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SlideMaster {
    /// The name.
    pub name: Text,
    /// The theme.
    pub theme: Option<ThemeId>,
    /// The background.
    pub background: Background,
    /// The shapes that each slide shows, from the bottom to the top. A
    /// placeholder is not one of them.
    pub shapes: Vec<DrawingId>,
}

/// A slide layout.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct SlideLayout {
    /// The name.
    pub name: Text,
    /// The master of the layout.
    pub master: SlideMasterId,
    /// The background.
    pub background: Background,
    /// The shapes that each slide of the layout shows, from the bottom to the
    /// top. A placeholder is not one of them.
    pub shapes: Vec<DrawingId>,
    /// The layout does not show the shapes of its master
    /// (`showMasterSp="0"`).
    pub hide_master_shapes: bool,
}

impl SlideLayout {
    /// A layout with no shapes of its own.
    pub fn new(master: SlideMasterId) -> Self {
        Self {
            name: Text::default(),
            master,
            background: Background::Inherit,
            shapes: Vec::new(),
            hide_master_shapes: false,
        }
    }
}

/// A theme (`a:theme`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Theme {
    /// The name.
    pub name: Text,
    /// The colours.
    pub colors: ThemeColors,
    /// The fonts of headings (`a:majorFont`).
    pub major: FontSet,
    /// The fonts of body text (`a:minorFont`).
    pub minor: FontSet,
}

impl Theme {
    /// A theme with the default fonts.
    pub fn new(name: Text, colors: ThemeColors) -> Self {
        Self {
            name,
            colors,
            major: FontSet::default(),
            minor: FontSet::default(),
        }
    }
}

/// The twelve colours of a theme (`a:clrScheme`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ThemeColors([Color; 12]);

impl ThemeColors {
    /// The colours in the order of [`ThemeColor`].
    pub fn new(colors: [Color; 12]) -> Self {
        Self(colors)
    }

    /// The value of a theme colour.
    pub fn get(&self, color: ThemeColor) -> Color {
        self.0.copy_at(color as usize)
    }
}

/// The placeholder of a drawing (`p:ph`). The reader resolves the position and
/// the formats that the drawing takes from it.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Placeholder {
    /// The kind.
    pub kind: PlaceholderKind,
    /// The index that joins the drawing to its layout.
    pub index: u32,
}

impl Placeholder {
    /// A placeholder.
    pub fn new(kind: PlaceholderKind, index: u32) -> Self {
        Self { kind, index }
    }
}

/// The kind of a placeholder (`ST_PlaceholderType`).
#[non_exhaustive]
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
