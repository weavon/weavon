//! The formats of paragraphs and runs, as layers.
//!
//! Each property is an `Option`. `None` takes the value of the layer below: the
//! style, the style that it is based on, the document defaults, and then the
//! values that are built into Word.

use crate::units::{Color, EighthPoints, HalfPoints, HeadingLevel, SignedTwips, Twips};

/// A layer of properties: a style, the document defaults or a direct format.
///
/// The word before each type gives what `--like` does with a direct value.
/// `look` is appearance, which the reference document replaces. `content` says
/// something about the text, so it stays. `tabs` is appearance that Word adds
/// to the layer below.
macro_rules! layer {
    ($(#[$meta:meta])* $name:ident { $($(#[$doc:meta])* $field:ident: $class:ident $ty:ty,)+ }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Eq, Default)]
        pub struct $name {
            $($(#[$doc])* pub $field: Option<$ty>,)+
        }

        impl $name {
            /// Puts `top` over this layer. Each value that `top` has wins.
            pub fn over(&mut self, top: &Self) {
                $(layer!(@over $class self.$field, top.$field);)+
            }

            /// Whether the layer has no value.
            pub fn is_empty(&self) -> bool {
                $(self.$field.is_none())&&+
            }

            /// Only the values that say something about the text.
            pub fn content(&self) -> Self {
                Self { $($field: layer!(@content $class self.$field),)+ }
            }

            /// Only the values that are appearance, without tab stops.
            pub(crate) fn look(&self) -> Self {
                Self { $($field: layer!(@look $class self.$field),)+ }
            }

            /// The layer that gives the look of `self` when it is over `base`.
            ///
            /// A value that `base` has and `self` does not have becomes the value
            /// that is built into Word, when there is one.
            pub(crate) fn difference(&self, base: &Self, built_in: &Self) -> Self {
                Self { $($field: layer!(@difference $class self.$field, base.$field, built_in.$field),)+ }
            }

            /// Each value that more than half of the weight states.
            pub(crate) fn majority(votes: &[(Self, u64)]) -> Self {
                Self { $($field: layer!(@majority $class votes, $field),)+ }
            }
        }
    };
    (@over tabs $below:expr, $top:expr) => {
        if let Some(top) = &$top {
            $below = Some(TabStop::merge($below.as_deref().unwrap_or_default(), top));
        }
    };
    (@over $class:ident $below:expr, $top:expr) => {
        if $top.is_some() {
            $below.clone_from(&$top);
        }
    };
    (@content content $value:expr) => { $value.clone() };
    (@content $class:ident $value:expr) => { None };
    (@look look $value:expr) => { $value.clone() };
    (@look $class:ident $value:expr) => { None };
    (@difference tabs $value:expr, $base:expr, $built_in:expr) => {
        if $value == $base { None } else { $value.clone() }
    };
    (@difference $class:ident $value:expr, $base:expr, $built_in:expr) => {
        match (&$value, &$base) {
            (Some(value), Some(base)) if value == base => None,
            (Some(value), None) if Some(value) == $built_in.as_ref() => None,
            (Some(value), _) => Some(value.clone()),
            (None, Some(base)) if Some(base) == $built_in.as_ref() => None,
            (None, Some(_)) => $built_in.clone(),
            (None, None) => None,
        }
    };
    (@majority tabs $votes:expr, $field:ident) => { None };
    (@majority $class:ident $votes:expr, $field:ident) => {
        majority($votes.iter().map(|(layer, weight)| (layer.$field.as_ref(), *weight)))
    };
}

/// The value with more than half of the weight.
pub(crate) fn majority<'a, T: Clone + PartialEq + 'a>(
    votes: impl Iterator<Item = (Option<&'a T>, u64)> + Clone,
) -> Option<T> {
    let mut leader: Option<&T> = None;
    let mut lead = 0_u64;
    for (value, weight) in votes.clone() {
        if value == leader {
            lead = lead.saturating_add(weight);
        } else if weight > lead {
            leader = value;
            lead = weight - lead;
        } else {
            lead -= weight;
        }
    }
    let leader = leader?;
    let (mut own, mut all) = (0_u64, 0_u64);
    for (value, weight) in votes {
        all = all.saturating_add(weight);
        if value == Some(leader) {
            own = own.saturating_add(weight);
        }
    }
    (own > all / 2).then(|| leader.clone())
}

layer! {
    /// The format of a paragraph (`w:pPr`).
    ParaProps {
        /// Keep the paragraph on the page of the next one (`w:keepNext`).
        keep_next: look bool,
        /// Keep all lines on one page (`w:keepLines`).
        keep_lines: look bool,
        /// Start on a new page (`w:pageBreakBefore`).
        page_break_before: content bool,
        /// Prevent one line alone on a page (`w:widowControl`).
        widow_control: look bool,
        /// The borders (`w:pBdr`).
        borders: look ParaBorders,
        /// The background (`w:shd`).
        shading: look Color,
        /// The tab stops (`w:tabs`). Word adds them to the stops of the style.
        tabs: tabs Vec<TabStop>,
        /// The text direction is right to left (`w:bidi`).
        right_to_left: content bool,
        /// The space before the paragraph.
        space_before: look Space,
        /// The space after the paragraph.
        space_after: look Space,
        /// The height of the lines.
        line: look LineSpacing,
        /// No space between paragraphs of one style (`w:contextualSpacing`).
        contextual_spacing: look bool,
        /// The indent at the start of each line.
        indent_start: look SignedTwips,
        /// The indent at the end of each line.
        indent_end: look SignedTwips,
        /// The added indent of the first line. A hanging indent is negative.
        indent_first: look SignedTwips,
        /// The alignment (`w:jc`).
        align: look Align,
        /// The level in the outline of the document (`w:outlineLvl`).
        outline: content Outline,
    }
}

impl ParaProps {
    /// The values that are built into Word (ECMA-376 part 1, 17.3.1).
    pub fn built_in() -> Self {
        Self {
            keep_next: Some(false),
            keep_lines: Some(false),
            page_break_before: Some(false),
            widow_control: Some(true),
            borders: Some(ParaBorders::default()),
            shading: Some(Color::Auto),
            tabs: None,
            right_to_left: Some(false),
            space_before: Some(Space::Twips(Twips::MIN)),
            space_after: Some(Space::Twips(Twips::MIN)),
            line: Some(LineSpacing::SINGLE),
            contextual_spacing: Some(false),
            indent_start: Some(SignedTwips::new(0)),
            indent_end: Some(SignedTwips::new(0)),
            indent_first: Some(SignedTwips::new(0)),
            align: Some(Align::Start),
            outline: Some(Outline::BodyText),
        }
    }
}

layer! {
    /// The format of a run (`w:rPr`).
    RunProps {
        /// The font of ASCII text.
        font: look String,
        /// The font of the other Latin, Greek and Cyrillic text (`w:hAnsi`).
        font_high_ansi: look String,
        /// The font of East Asian text.
        font_east_asia: look String,
        /// The font of complex scripts, for example Arabic.
        font_complex: look String,
        /// Bold.
        bold: content bool,
        /// Italic.
        italic: content bool,
        /// All capitals.
        caps: content bool,
        /// Small capitals.
        small_caps: content bool,
        /// A line through the text.
        strike: content Strike,
        /// Hidden text (`w:vanish`).
        hidden: content bool,
        /// The text colour.
        color: look Color,
        /// The added space between characters.
        letter_spacing: look SignedTwips,
        /// The smallest font size that gets kerning.
        kerning: look HalfPoints,
        /// The font size.
        size: look HalfPoints,
        /// The font size of complex scripts.
        size_complex: look HalfPoints,
        /// The highlight colour.
        highlight: content Highlight,
        /// The line under the text.
        underline: content Underline,
        /// The background (`w:shd`).
        shading: look Color,
        /// Superscript or subscript.
        baseline: content Baseline,
        /// The text is right to left (`w:rtl`).
        right_to_left: content bool,
        /// The language of Latin text, for example `en-US`.
        language: content String,
        /// The language of East Asian text.
        language_east_asia: content String,
        /// The language of complex scripts.
        language_complex: content String,
    }
}

impl RunProps {
    /// The values that are built into Word (ECMA-376 part 1, 17.3.2). A
    /// language and an East Asian or complex font have none.
    pub fn built_in() -> Self {
        Self {
            font: Some("Times New Roman".to_owned()),
            font_high_ansi: Some("Times New Roman".to_owned()),
            bold: Some(false),
            italic: Some(false),
            caps: Some(false),
            small_caps: Some(false),
            strike: Some(Strike::None),
            hidden: Some(false),
            color: Some(Color::Auto),
            letter_spacing: Some(SignedTwips::new(0)),
            size: Some(HalfPoints::new(20)),
            size_complex: Some(HalfPoints::new(20)),
            highlight: Some(Highlight::None),
            underline: Some(Underline::NONE),
            shading: Some(Color::Auto),
            baseline: Some(Baseline::Normal),
            right_to_left: Some(false),
            ..Self::default()
        }
    }

    /// Sets the font of each script.
    #[must_use]
    pub fn with_font(mut self, name: &str) -> Self {
        self.font = Some(name.to_owned());
        self.font_high_ansi = Some(name.to_owned());
        self.font_east_asia = Some(name.to_owned());
        self.font_complex = Some(name.to_owned());
        self
    }

    /// Sets the font size of each script.
    #[must_use]
    pub fn with_size(mut self, size: HalfPoints) -> Self {
        self.size = Some(size);
        self.size_complex = Some(size);
        self
    }

    pub(crate) fn fonts_mut(&mut self) -> [&mut Option<String>; 4] {
        [
            &mut self.font,
            &mut self.font_high_ansi,
            &mut self.font_east_asia,
            &mut self.font_complex,
        ]
    }

    /// The fonts in the order of [`RunProps::fonts_mut`].
    pub(crate) const fn each_font(&self) -> [&Option<String>; 4] {
        [
            &self.font,
            &self.font_high_ansi,
            &self.font_east_asia,
            &self.font_complex,
        ]
    }

    pub(crate) fn fonts(&self) -> impl Iterator<Item = &str> {
        self.each_font().into_iter().flatten().map(String::as_str)
    }
}

/// The space before or after a paragraph.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Space {
    /// A length.
    Twips(Twips),
    /// Hundredths of a line (`w:beforeLines`).
    Lines(Twips),
    /// The space that HTML gives a paragraph (`w:beforeAutospacing`).
    Auto,
}

/// The height of the lines of a paragraph (`w:line` and `w:lineRule`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LineSpacing {
    /// A multiple of the font height, in 240ths.
    Multiple(Twips),
    /// At least a length.
    AtLeast(Twips),
    /// Exactly a length.
    Exact(Twips),
}

impl LineSpacing {
    /// Single line spacing.
    pub const SINGLE: Self = Self::Multiple(Twips::new(240));
}

/// The alignment of a paragraph (`w:jc`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Align {
    /// At the start of the line.
    #[default]
    Start,
    /// In the centre.
    Center,
    /// At the end of the line.
    End,
    /// Justified.
    Justify,
    /// Justified, with added space between characters too.
    Distribute,
}

/// The place of a paragraph in the outline of the document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Outline {
    /// A heading of a level.
    Heading(HeadingLevel),
    /// Body text, which the outline does not show.
    BodyText,
}

/// A tab stop, measured from the text margin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TabStop {
    /// The position.
    pub position: SignedTwips,
    /// How the text is at the stop.
    pub kind: TabKind,
    /// The characters that fill the space before the stop.
    pub leader: TabLeader,
}

impl TabStop {
    /// The stops of a style with the stops of the layer over it.
    fn merge(below: &[Self], top: &[Self]) -> Vec<Self> {
        let mut stops = Vec::with_capacity(below.len() + top.len());
        for &stop in top {
            let pos = stops.partition_point(|other: &Self| other.position <= stop.position);
            stops.insert(pos, stop);
        }
        for &stop in below {
            if !top.iter().any(|other| other.position == stop.position) {
                let pos = stops.partition_point(|other| other.position <= stop.position);
                stops.insert(pos, stop);
            }
        }
        stops
    }
}

/// How the text is at a tab stop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TabKind {
    /// The text starts at the stop.
    #[default]
    Start,
    /// The stop is in the centre of the text.
    Center,
    /// The text ends at the stop.
    End,
    /// The decimal point is at the stop.
    Decimal,
    /// A vertical bar.
    Bar,
    /// Removes a stop of the style.
    Clear,
}

/// The characters that fill the space before a tab stop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TabLeader {
    /// No characters.
    #[default]
    None,
    /// Dots.
    Dot,
    /// Hyphens.
    Hyphen,
    /// A line.
    Underscore,
    /// Dots at half height.
    MiddleDot,
}

/// A border line, or no line where the style has one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Border {
    /// No line.
    None,
    /// A line.
    Line {
        /// The line style.
        style: LineStyle,
        /// The width.
        width: EighthPoints,
        /// The space to the text, in points. Word reads 0 to 31.
        space: u8,
        /// The colour.
        color: Color,
    },
}

impl Border {
    /// A single line with no space to the text.
    pub const fn single(width: EighthPoints, color: Color) -> Self {
        Self::Line {
            style: LineStyle::Single,
            width,
            space: 0,
            color,
        }
    }
}

/// The style of a border line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum LineStyle {
    /// One line.
    #[default]
    Single,
    /// One heavy line.
    Thick,
    /// Two lines.
    Double,
    /// Three lines.
    Triple,
    /// Dots.
    Dotted,
    /// Dashes.
    Dashed,
    /// Dots and dashes.
    DotDash,
    /// Two dots and a dash.
    DotDotDash,
    /// A wave.
    Wave,
    /// Inset.
    Inset,
    /// Outset.
    Outset,
}

/// The borders of a paragraph.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct ParaBorders {
    /// Above.
    pub top: Option<Border>,
    /// At the left side.
    pub left: Option<Border>,
    /// Below.
    pub bottom: Option<Border>,
    /// At the right side.
    pub right: Option<Border>,
    /// Between two paragraphs with equal borders.
    pub between: Option<Border>,
}

/// A line through the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Strike {
    /// No line.
    #[default]
    None,
    /// One line.
    Single,
    /// Two lines.
    Double,
}

/// Superscript or subscript.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Baseline {
    /// On the line.
    #[default]
    Normal,
    /// Superscript.
    Superscript,
    /// Subscript.
    Subscript,
}

/// The line under a text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Underline {
    /// The kind of line.
    pub kind: UnderlineKind,
    /// The colour.
    pub color: Color,
}

impl Underline {
    /// No line.
    pub const NONE: Self = Self::of(UnderlineKind::None);
    /// One line in the colour of the text.
    pub const SINGLE: Self = Self::of(UnderlineKind::Single);

    const fn of(kind: UnderlineKind) -> Self {
        Self {
            kind,
            color: Color::Auto,
        }
    }
}

/// Gives an enum the names that Word uses for its values.
macro_rules! names {
    ($(#[$meta:meta])* $name:ident { $($(#[$doc:meta])* $variant:ident = $word:literal,)+ }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum $name {
            $($(#[$doc])* $variant,)+
        }

        impl $name {
            /// The name in the file.
            pub const fn name(self) -> &'static str {
                match self {
                    $(Self::$variant => $word,)+
                }
            }

            /// The value of a name.
            pub fn from_name(name: &str) -> Option<Self> {
                match name {
                    $($word => Some(Self::$variant),)+
                    _ => None,
                }
            }
        }
    };
}
pub(crate) use names;

names! {
    /// The kind of a line under a text (`ST_Underline`).
    UnderlineKind {
        /// No line.
        None = "none",
        /// One line.
        Single = "single",
        /// A line under words, not under spaces.
        Words = "words",
        /// Two lines.
        Double = "double",
        /// A heavy line.
        Thick = "thick",
        /// Dots.
        Dotted = "dotted",
        /// Dashes.
        Dash = "dash",
        /// Long dashes.
        DashLong = "dashLong",
        /// Dots and dashes.
        DotDash = "dotDash",
        /// Two dots and a dash.
        DotDotDash = "dotDotDash",
        /// A wave.
        Wave = "wave",
    }
}

names! {
    /// A highlight colour (`ST_HighlightColor`). Word has no others. Use
    /// [`RunProps::shading`] for a different colour.
    Highlight {
        /// No highlight.
        None = "none",
        /// Black.
        Black = "black",
        /// Blue.
        Blue = "blue",
        /// Cyan.
        Cyan = "cyan",
        /// Dark blue.
        DarkBlue = "darkBlue",
        /// Dark cyan.
        DarkCyan = "darkCyan",
        /// Dark grey.
        DarkGray = "darkGray",
        /// Dark green.
        DarkGreen = "darkGreen",
        /// Dark magenta.
        DarkMagenta = "darkMagenta",
        /// Dark red.
        DarkRed = "darkRed",
        /// Dark yellow.
        DarkYellow = "darkYellow",
        /// Green.
        Green = "green",
        /// Light grey.
        LightGray = "lightGray",
        /// Magenta.
        Magenta = "magenta",
        /// Red.
        Red = "red",
        /// White.
        White = "white",
        /// Yellow.
        Yellow = "yellow",
    }
}
