//! What a slide takes from its layout, its master and the presentation.
//!
//! A placeholder of a slide joins the placeholder of the layout with the same
//! index, and that one joins the placeholder of the master with the same role.
//! For each property, the nearest value counts.

use crate::color::Palette;
use crate::geometry::{Emu, GroupScale, Point, Rect, Size, Xfrm};
use crate::source::{
    Deck, Element, ElementKind, FontRef, Fonts, FrameSource, InheritedBounds, Layout, Master,
    ParaSource, Placeholder, PlaceholderKind, RunSource, Shape, Slide, TextStyle, Theme, ThemeFont,
};

/// What a placeholder is for. A master has at most one placeholder of each
/// role.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Role {
    Title,
    Body,
    Date,
    Footer,
    Header,
    SlideNumber,
}

impl Role {
    const fn of(kind: PlaceholderKind) -> Self {
        match kind {
            PlaceholderKind::Title | PlaceholderKind::CenteredTitle => Self::Title,
            PlaceholderKind::Date => Self::Date,
            PlaceholderKind::Footer => Self::Footer,
            PlaceholderKind::Header => Self::Header,
            PlaceholderKind::SlideNumber => Self::SlideNumber,
            PlaceholderKind::Object
            | PlaceholderKind::Subtitle
            | PlaceholderKind::Body
            | PlaceholderKind::Chart
            | PlaceholderKind::Table
            | PlaceholderKind::ClipArt
            | PlaceholderKind::Diagram
            | PlaceholderKind::Media
            | PlaceholderKind::Picture
            | PlaceholderKind::SlideImage => Self::Body,
        }
    }
}

/// The placeholders of a layout or a master. When two have the same key, the
/// first one counts.
#[derive(Debug, Default)]
struct Places<'a>(Vec<(Placeholder, Role, &'a Element)>);

impl<'a> Places<'a> {
    #[inline(never)]
    fn new(elements: &'a [Element]) -> Self {
        let mut places = Vec::new();
        for element in elements {
            if let Some(ph) = element.placeholder {
                places.push((ph, Role::of(ph.kind), element));
            }
        }
        Self(places)
    }

    /// The placeholder of a layout that a placeholder of a slide fills. One
    /// with no type (`p:ph/@type`) takes the type from the layout.
    #[inline(never)]
    fn filled_by(&self, own: Placeholder) -> Option<&'a Element> {
        let role = Role::of(own.kind);
        self.0
            .iter()
            .find(|(ph, r, _)| *r == role && ph.index == own.index)
            .or_else(|| {
                (own.kind == PlaceholderKind::Object)
                    .then(|| self.0.iter().find(|(ph, _, _)| ph.index == own.index))
                    .flatten()
            })
            .or_else(|| {
                if role == Role::Body {
                    self.0.iter().find(|(ph, _, _)| ph.kind == own.kind)
                } else {
                    self.0.iter().find(|(_, r, _)| *r == role)
                }
            })
            .map(|(_, _, element)| *element)
    }

    fn by_role(&self, role: Role) -> Option<&'a Element> {
        self.0
            .iter()
            .find(|(_, r, _)| *r == role)
            .map(|(_, _, element)| *element)
    }
}

/// A layout or a master with its placeholders.
#[derive(Debug)]
struct Base<'a, T> {
    part: &'a T,
    places: Places<'a>,
}

/// The layouts and the masters of a deck, with an index of their placeholders.
#[derive(Debug)]
pub struct Index<'a> {
    deck: &'a Deck,
    layouts: Vec<Base<'a, Layout>>,
    masters: Vec<Base<'a, Master>>,
}

impl<'a> Index<'a> {
    /// Finds the placeholders of each layout and each master.
    pub fn new(deck: &'a Deck) -> Self {
        let layouts = deck.layouts.iter().map(|part| Base {
            part,
            places: Places::new(&part.elements),
        });
        let masters = deck.masters.iter().map(|part| Base {
            part,
            places: Places::new(&part.elements),
        });
        Self {
            deck,
            layouts: layouts.collect(),
            masters: masters.collect(),
        }
    }

    /// The bases of the shapes of a master.
    pub fn of_master(&self, master: usize) -> Bases<'_> {
        self.bases(None, self.masters.get(master))
    }

    /// The bases of the shapes of a layout.
    pub fn of_layout(&self, layout: &Layout) -> Bases<'_> {
        let mut bases = self.bases(None, self.masters.get(layout.master));
        bases.palette.map = layout.color_map.unwrap_or(bases.palette.map);
        bases
    }

    /// The bases of the shapes of a slide.
    pub fn of_slide(&self, slide: &Slide) -> Bases<'_> {
        let layout = slide.layout.and_then(|layout| self.layouts.get(layout));
        let master = layout.and_then(|layout| self.masters.get(layout.part.master));
        let mut bases = self.bases(layout, master);
        let own = slide
            .color_map
            .or(layout.and_then(|layout| layout.part.color_map));
        bases.palette.map = own.unwrap_or(bases.palette.map);
        bases
    }

    fn bases<'b>(
        &'b self,
        layout: Option<&'b Base<'a, Layout>>,
        master: Option<&'b Base<'a, Master>>,
    ) -> Bases<'b> {
        let theme = master
            .and_then(|master| master.part.theme)
            .and_then(|theme| self.deck.themes.get(theme));
        Bases {
            default_text: &self.deck.default_text,
            layout: layout.map(|layout| &layout.places),
            master: master.map(|master| (master.part, &master.places)),
            theme,
            palette: Palette {
                scheme: theme.map(|theme| theme.colors).unwrap_or_default(),
                map: master
                    .map(|master| master.part.color_map)
                    .unwrap_or_default(),
            },
        }
    }
}

/// The parts from which a slide, a layout or a master inherits.
#[derive(Debug, Clone, Copy)]
pub struct Bases<'a> {
    default_text: &'a TextStyle,
    layout: Option<&'a Places<'a>>,
    master: Option<(&'a Master, &'a Places<'a>)>,
    theme: Option<&'a Theme>,
    palette: Palette,
}

impl<'a> Bases<'a> {
    /// The theme.
    pub const fn theme(&self) -> Option<&'a Theme> {
        self.theme
    }

    /// The colours of the theme and the colour map.
    pub const fn palette(&self) -> &Palette {
        &self.palette
    }

    /// The element and the placeholders from which it inherits.
    #[inline(never)]
    pub fn lineage(&self, element: &'a Element) -> Lineage<'a> {
        let place = element.placeholder;
        let layout = place.and_then(|place| self.layout?.filled_by(place));
        let near = layout.and_then(|element| element.placeholder).or(place);
        let master = near.and_then(|near| {
            let (_, places) = self.master?;
            places.by_role(Role::of(near.kind))
        });
        Lineage {
            own: element,
            layout,
            master,
        }
    }

    /// The text formats that a shape inherits.
    pub fn text_of_shape(&self, lineage: &Lineage<'a>) -> TextCascade<'a> {
        let role = lineage.placeholder_kind().map(Role::of);
        let of_master = self.master.map(|(master, _)| match role {
            Some(Role::Title) => &master.title_style,
            Some(Role::Body) => &master.body_style,
            _ => &master.other_style,
        });
        let list_style = |shape: &'a Shape| shape.text.as_ref().map(|text| &text.list_style);
        let font = lineage.nearest(|shape| shape.style.as_ref()?.font.as_ref());
        TextCascade {
            far: [Some(self.default_text), of_master],
            middle: font.map(run_of_font).unwrap_or_default(),
            near: lineage.shapes().map(|shape| shape.and_then(list_style)),
        }
    }

    /// The text formats that a table cell or the speaker notes inherit.
    /// `middle` is the text format of the table style.
    pub fn text_of_other(
        &self,
        middle: RunSource,
        list_style: Option<&'a TextStyle>,
    ) -> TextCascade<'a> {
        TextCascade {
            far: [
                Some(self.default_text),
                self.master.map(|(master, _)| &master.other_style),
            ],
            middle,
            near: [None, None, list_style],
        }
    }
}

/// An element of a slide with its placeholders of the layout and the master.
#[derive(Debug, Clone, Copy)]
pub struct Lineage<'a> {
    own: &'a Element,
    layout: Option<&'a Element>,
    master: Option<&'a Element>,
}

impl<'a> Lineage<'a> {
    pub(crate) fn placeholder_kind(&self) -> Option<PlaceholderKind> {
        let kind = self.own.placeholder?.kind;
        if kind == PlaceholderKind::Object {
            return self
                .layout
                .and_then(|place| place.placeholder)
                .map(|place| place.kind)
                .or(Some(kind));
        }
        Some(kind)
    }

    /// The nearest transform with inherited position and size.
    pub fn xfrm(&self) -> Option<Xfrm> {
        self.transform_with_default(Xfrm::default())
    }

    pub(crate) fn transform_with_default(&self, fallback: Xfrm) -> Option<Xfrm> {
        let mut result = None;
        for element in [self.master, self.layout, Some(self.own)]
            .into_iter()
            .flatten()
        {
            let Some(mut own) = element.xfrm else {
                continue;
            };
            let base = result.unwrap_or(fallback);
            match element.inherited_bounds {
                InheritedBounds::None => {}
                InheritedBounds::Position => own.rect.origin = base.rect.origin,
                InheritedBounds::Size => own.rect.size = base.rect.size,
                InheritedBounds::Both => own.rect = base.rect,
            }
            result = Some(own);
        }
        result
    }

    /// Whether the element is a placeholder.
    pub const fn is_placeholder(&self) -> bool {
        self.own.placeholder.is_some()
    }

    /// The shapes, from the master to the slide.
    pub fn shapes(&self) -> [Option<&'a Shape>; 3] {
        [self.master, self.layout, Some(self.own)].map(|element| match &element?.kind {
            ElementKind::Shape(shape) => Some(&**shape),
            _ => None,
        })
    }

    /// The value of the nearest shape that has one.
    pub fn nearest<T>(&self, value: impl Fn(&'a Shape) -> Option<T>) -> Option<T> {
        self.shapes().into_iter().rev().flatten().find_map(value)
    }

    /// The format of the text frame.
    pub fn frame(&self) -> FrameSource {
        let mut frame = FrameSource::default();
        for shape in self.shapes().into_iter().rev().flatten() {
            if let Some(text) = &shape.text {
                frame.inherit(&text.frame);
            }
        }
        frame
    }
}

/// The box of a placeholder for which no part has a transform: its box in the
/// default master of PowerPoint, at the scale of the slide.
#[inline(never)]
pub fn default_box(kind: PlaceholderKind, slide: Size) -> Xfrm {
    let [x, y, width, height] = match kind {
        PlaceholderKind::Title => [457_200, 274_638, 8_229_600, 1_143_000],
        PlaceholderKind::CenteredTitle => [685_800, 2_130_425, 7_772_400, 1_470_025],
        PlaceholderKind::Subtitle => [1_371_600, 3_886_200, 6_400_800, 1_752_600],
        PlaceholderKind::Date => [457_200, 6_356_350, 2_133_600, 365_125],
        PlaceholderKind::Footer => [3_124_200, 6_356_350, 2_895_600, 365_125],
        PlaceholderKind::SlideNumber => [6_553_200, 6_356_350, 2_133_600, 365_125],
        _ => [457_200, 1_600_200, 8_229_600, 4_525_963],
    }
    .map(Emu::saturating);
    let standard = Rect::new(Point::default(), Size::STANDARD);
    GroupScale::new(standard, slide).place(&Xfrm::at(Point::new(x, y), Size::new(width, height)))
}

fn run_of_font(reference: &FontRef) -> RunSource {
    let names = reference.font.map(|font| match font {
        ThemeFont::Major => ["+mj-lt", "+mj-ea", "+mj-cs"],
        ThemeFont::Minor => ["+mn-lt", "+mn-ea", "+mn-cs"],
    });
    let fonts = names.map(|names| {
        let [latin, east_asian, complex] = names.map(|name| Some(name.to_owned()));
        Fonts {
            latin,
            east_asian,
            complex,
        }
    });
    RunSource {
        color: reference.color.clone(),
        fonts: fonts.unwrap_or_default(),
        ..RunSource::default()
    }
}

/// The text styles that apply to a text, from the farthest to the nearest.
#[derive(Debug, Clone)]
pub struct TextCascade<'a> {
    /// The styles of the presentation and of the master.
    far: [Option<&'a TextStyle>; 2],
    /// The run format of the shape style or the table style.
    middle: RunSource,
    /// The list styles of the placeholders and of the shape.
    near: [Option<&'a TextStyle>; 3],
}

impl TextCascade<'_> {
    /// The format of the table style or of the font reference.
    pub(crate) const fn middle(&self) -> &RunSource {
        &self.middle
    }

    /// Adds the values that a paragraph inherits. `level` is 0 to 8.
    #[inline(never)]
    pub fn complete(&self, own: &ParaSource, level: u8) -> ParaSource {
        let mut format = own.clone();
        let inherit = |format: &mut ParaSource, styles: &[Option<&TextStyle>]| {
            for style in styles.iter().rev().flatten() {
                if let Some(of_level) = style.level(level) {
                    format.inherit(of_level);
                }
                format.inherit(&style.all);
            }
        };
        inherit(&mut format, &self.near);
        format.run.inherit(&self.middle);
        inherit(&mut format, &self.far);
        format
    }
}

macro_rules! inherit {
    ($own:expr, $base:expr, $($($field:ident).+),+ $(,)?) => {
        $(if $own.$($field).+.is_none() {
            $own.$($field).+.clone_from(&$base.$($field).+);
        })+
    };
}

impl ParaSource {
    /// Takes each value that `self` does not have.
    #[inline(never)]
    pub fn inherit(&mut self, base: &Self) {
        inherit!(
            self,
            base,
            margin_left,
            margin_right,
            indent,
            align,
            rtl,
            line,
            before,
            after,
            bullet,
            bullet_color,
            bullet_size,
            bullet_font,
            tabs,
        );
        self.run.inherit(&base.run);
    }
}

impl RunSource {
    /// Takes each value that `self` does not have.
    #[inline(never)]
    pub fn inherit(&mut self, base: &Self) {
        inherit!(
            self,
            base,
            size,
            bold,
            italic,
            underline,
            strike,
            caps,
            baseline,
            spacing,
            color,
            highlight,
            fonts.latin,
            fonts.east_asian,
            fonts.complex,
            link,
            language,
        );
    }
}

impl FrameSource {
    /// Takes each value that `self` does not have.
    #[inline(never)]
    pub fn inherit(&mut self, base: &Self) {
        inherit!(
            self,
            base,
            insets.left,
            insets.top,
            insets.right,
            insets.bottom,
            anchor,
            centered,
            wrap,
            direction,
            columns,
            column_gap,
            autofit,
        );
    }
}
