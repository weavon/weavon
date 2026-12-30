//! From the parts of a deck to its scene.

use std::fmt;

use super::meter::{self, Meter};
use super::paint::{LineParts, Painter};
use super::text::{Writer, frame};
use super::{
    Background, Content, Drawing, Fill, Geometry, SceneTheme, ShapeFormat, SlideLayout,
    SlideMaster, SlideScene, SlideSection, table,
};
use crate::geometry::{Emu, GroupScale, Placement, Point, Rect, Size, Xfrm};
use crate::guide;
use crate::inherit::{Bases, Index, Lineage, default_box};
use crate::source::{
    self, BackgroundSource, Deck, Element, ElementKind, FillSource, Group, Layout, Master, Picture,
    RunSource, Shape, Slide, StyleRef,
};

/// The largest sizes that [`lower`] accepts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// The groups that can hold each other. A deeper group has no children,
    /// and the scene has the warning [`WarningKind::GroupDepth`].
    /// The maximum is [`Limits::MAX_GROUP_DEPTH`].
    pub max_group_depth: usize,
    /// The memory of the scene in bytes. A colour transform and a guide formula
    /// count a fixed allowance for the time that they take.
    pub max_bytes: u64,
    /// The most custom-geometry guide definitions allowed across the deck.
    pub max_guides: usize,
}

impl Limits {
    /// The maximum nesting depth for group transforms and scene serialization.
    pub const MAX_GROUP_DEPTH: usize = 64;
    /// Default cap on total custom-geometry guide definitions across a deck.
    pub const DEFAULT_MAX_GUIDES: usize = 65_536;
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_group_depth: 32,
            max_bytes: 1 << 30,
            max_guides: Self::DEFAULT_MAX_GUIDES,
        }
    }
}

/// A deck that [`lower`] refuses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LowerError {
    /// The scene needs more memory than [`Limits::max_bytes`].
    TooLarge {
        /// The part that exceeds the limit.
        part: Part,
    },
    /// The caller cancelled lowering before completion.
    Cancelled {
        /// The part active when lowering stopped.
        part: Part,
    },
}

impl fmt::Display for LowerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge { part } => write!(f, "{part}: the scene is above the memory limit"),
            Self::Cancelled { part } => write!(f, "{part}: slide lowering exceeded its time limit"),
        }
    }
}

impl std::error::Error for LowerError {}

/// The result of [`lower`].
#[derive(Debug, Clone, PartialEq)]
pub struct Lowered {
    /// The scene.
    pub scene: SlideScene,
    /// The facts of the source that have no exact form in the scene.
    pub warnings: Vec<Warning>,
}

/// A fact of the source that has no exact form in the scene.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Warning {
    /// The slide, the layout or the master, or `None` for the deck.
    pub part: Option<Part>,
    /// The kind of the fact.
    pub kind: WarningKind,
    /// The name of the shape, or the missing value.
    pub detail: String,
}

/// The deck or one of its parts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Part {
    /// The presentation and its themes.
    Deck,
    /// A master.
    Master(usize),
    /// A layout.
    Layout(usize),
    /// A slide.
    Slide(usize),
}

impl fmt::Display for Part {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Deck => f.write_str("deck"),
            Self::Master(index) => write!(f, "master {}", *index as u128 + 1),
            Self::Layout(index) => write!(f, "layout {}", *index as u128 + 1),
            Self::Slide(index) => write!(f, "slide {}", *index as u128 + 1),
        }
    }
}

/// The kind of a [`Warning`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WarningKind {
    /// The deck has no usable slide size. The slides are 10 in by 7.5 in.
    SlideSize,
    /// The deck does not have a layout, a master or a theme that a part names.
    MissingPart,
    /// No part gives a shape its place. A placeholder has the place of the
    /// default master, and another shape has no size.
    MissingTransform,
    /// A coordinate is outside the range of [`Emu`](crate::geometry::Emu), and it
    /// is at the limit.
    CoordinateRange,
    /// The groups are deeper than [`Limits::max_group_depth`].
    GroupDepth,
    /// The merged cells of a table do not fit its grid.
    TableMerge,
    /// A table uses a style with no definition.
    TableStyle,
    /// A custom shape has a formula or a coordinate with an unknown name,
    /// which is zero.
    CustomShape,
}

impl WarningKind {
    /// The name, for example `pptx-scene-slide-size`.
    pub const fn name(self) -> &'static str {
        match self {
            Self::SlideSize => "pptx-scene-slide-size",
            Self::MissingPart => "pptx-scene-missing-part",
            Self::MissingTransform => "pptx-scene-missing-transform",
            Self::CoordinateRange => "pptx-scene-coordinate-range",
            Self::GroupDepth => "pptx-scene-group-depth",
            Self::TableMerge => "pptx-scene-table-merge",
            Self::TableStyle => "pptx-scene-table-style",
            Self::CustomShape => "pptx-scene-custom-shape",
        }
    }
}

/// Resolves each slide, layout and master of a deck.
pub fn lower(deck: &Deck, limits: &Limits) -> Result<Lowered, LowerError> {
    lower_checked(deck, limits, &mut || true)
}

/// Resolves each slide, layout and master of a deck, stopping with
/// [`LowerError::Cancelled`] when `keep_going` returns `false`.
pub fn lower_checked(
    deck: &Deck,
    limits: &Limits,
    keep_going: &mut dyn FnMut() -> bool,
) -> Result<Lowered, LowerError> {
    let usable = deck.size.filter(|size| size.has_area());
    let (index, meter) = (Index::new(deck), Meter::new(limits.max_bytes));
    let mut lowering = Lowering {
        deck,
        index: &index,
        meter: &meter,
        table_styles: table::styles(&deck.table_styles),
        max_group_depth: limits.max_group_depth.min(Limits::MAX_GROUP_DEPTH),
        max_guides: limits.max_guides,
        guides_used: 0,
        keep_going,
        slide: usable.unwrap_or(Size::STANDARD),
        warnings: Vec::new(),
    };
    meter.add(size_of::<SlideScene>());
    if usable.is_none() {
        lowering.warn(None, WarningKind::SlideSize, "p:sldSz");
    }
    for theme in &deck.themes {
        meter.add(size_of::<SceneTheme>() + theme.name.len());
        meter.add(meter::fonts(&theme.major));
        meter.add(meter::fonts(&theme.minor));
    }
    lowering.check(Part::Deck)?;
    let mut masters = Vec::with_capacity(deck.masters.len());
    for (at, master) in deck.masters.iter().enumerate() {
        let part = Part::Master(at);
        meter.add(size_of::<SlideMaster>() + master.name.len());
        lowering.check(part)?;
        if master.theme.is_some_and(|theme| theme >= deck.themes.len()) {
            lowering.warn(Some(part), WarningKind::MissingPart, "theme");
        }
        let view = lowering.view(index.of_master(at), part, None);
        let view = view.without_placeholders();
        let new = SlideMaster {
            name: master.name.clone(),
            theme: master.theme.filter(|theme| *theme < deck.themes.len()),
            background: view.background(master.background.as_ref()),
            shapes: lowering.elements(&view, &master.elements, None)?,
        };
        lowering.check(part)?;
        masters.push(new);
    }
    let mut layouts = Vec::with_capacity(deck.layouts.len());
    for (index, layout) in deck.layouts.iter().enumerate() {
        layouts.push(lowering.layout(index, layout)?);
    }
    let mut slides = Vec::with_capacity(deck.slides.len());
    for (index, slide) in deck.slides.iter().enumerate() {
        slides.push(lowering.slide(index, slide)?);
    }
    let mut themes = Vec::with_capacity(deck.themes.len());
    for theme in &deck.themes {
        themes.push(SceneTheme {
            name: theme.name.clone(),
            colors: theme.colors,
            major: theme.major.clone(),
            minor: theme.minor.clone(),
        });
    }
    Ok(Lowered {
        scene: SlideScene {
            size: lowering.slide,
            themes,
            masters,
            layouts,
            slides,
        },
        warnings: lowering.warnings,
    })
}

/// One slide, layout or master with the parts from which it inherits.
struct View<'a> {
    bases: Bases<'a>,
    writer: Writer<'a>,
    part: Part,
    /// A placeholder of a master or a layout has only a sample text.
    skips_placeholders: bool,
}

impl<'a> View<'a> {
    fn without_placeholders(self) -> Self {
        Self {
            skips_placeholders: true,
            ..self
        }
    }

    fn background(&self, source: Option<&BackgroundSource>) -> Background {
        let painter = &self.writer.painter;
        let (fill, theme_index) = match source {
            None => return Background::Inherit,
            Some(BackgroundSource::Fill(fill)) => (painter.fill(fill, None), None),
            Some(BackgroundSource::Theme(reference)) => {
                (painter.styled_fill(reference), Some(reference.index))
            }
        };
        fill.map_or(Background::None, |fill| Background::Fill {
            fill,
            theme_index,
        })
    }
}

/// The group that holds a drawing.
struct Holder<'a> {
    scale: GroupScale,
    placement: Placement,
    fill: Option<&'a Fill>,
    depth: usize,
}

struct Lowering<'a, 'c> {
    deck: &'a Deck,
    index: &'a Index<'a>,
    meter: &'a Meter,
    table_styles: table::Styles<'a>,
    max_group_depth: usize,
    max_guides: usize,
    guides_used: usize,
    keep_going: &'c mut dyn FnMut() -> bool,
    slide: Size,
    warnings: Vec<Warning>,
}

impl<'a> Lowering<'a, '_> {
    fn check(&mut self, part: Part) -> Result<(), LowerError> {
        if self.meter.is_over() {
            return Err(LowerError::TooLarge { part });
        }
        if !(self.keep_going)() {
            return Err(LowerError::Cancelled { part });
        }
        Ok(())
    }

    fn view(&self, bases: Bases<'a>, part: Part, slide_number: Option<u32>) -> View<'a> {
        let painter = Painter {
            palette: *bases.palette(),
            theme: bases.theme(),
            meter: self.meter,
        };
        View {
            bases,
            writer: Writer {
                painter,
                slide_number,
            },
            part,
            skips_placeholders: false,
        }
    }

    fn warn(&mut self, part: Option<Part>, kind: WarningKind, detail: &str) {
        self.meter.add(size_of::<Warning>() + detail.len());
        self.warnings.push(Warning {
            part,
            kind,
            detail: detail.to_owned(),
        });
    }

    #[inline(never)]
    fn layout(&mut self, index: usize, layout: &'a Layout) -> Result<SlideLayout, LowerError> {
        let part = Part::Layout(index);
        self.meter.add(size_of::<SlideLayout>() + layout.name.len());
        self.check(part)?;
        let master = self.deck.masters.get(layout.master);
        if master.is_none() {
            self.warn(Some(part), WarningKind::MissingPart, "slide master");
        }
        let view = self.view(self.index.of_layout(layout), part, None);
        let view = view.without_placeholders();
        let recolored = master.filter(|master| master.color_map != view.bases.palette().map);
        let mut shapes = Vec::new();
        if let Some(master) = recolored.filter(|_| !layout.hide_master_shapes) {
            shapes = self.elements(&view, &master.elements, None)?;
        }
        shapes.extend(self.elements(&view, &layout.elements, None)?);
        let inherited = recolored.and_then(|master| master.background.as_ref());
        let new = SlideLayout {
            name: layout.name.clone(),
            master: master.map(|_| layout.master),
            background: view.background(layout.background.as_ref().or(inherited)),
            shapes,
            hide_master_shapes: layout.hide_master_shapes || recolored.is_some(),
        };
        self.check(part).map(|()| new)
    }

    #[inline(never)]
    fn slide(&mut self, index: usize, slide: &'a Slide) -> Result<SlideSection, LowerError> {
        let part = Part::Slide(index);
        self.meter.add(size_of::<SlideSection>());
        self.check(part)?;
        let layout = slide
            .layout
            .and_then(|layout| self.deck.layouts.get(layout));
        if layout.is_none() {
            self.warn(Some(part), WarningKind::MissingPart, "slide layout");
        }
        let first = self.deck.first_slide_number.unwrap_or(1);
        let number = first.saturating_add(u32::try_from(index).unwrap_or(u32::MAX));
        let bases = self.index.of_slide(slide);
        let recolored = layout.filter(|layout| {
            let inherited = self.index.of_layout(layout);
            inherited.palette().map != bases.palette().map
        });
        let mut background = slide.background.as_ref();
        let mut shapes = Vec::new();
        if let Some(layout) = recolored {
            let master = self.deck.masters.get(layout.master);
            let of_master = |master: &'a Master| master.background.as_ref();
            background = background
                .or(layout.background.as_ref())
                .or(master.and_then(of_master));
            if !slide.hide_base_shapes {
                let view = self.view(bases, part, Some(number)).without_placeholders();
                if let Some(master) = master.filter(|_| !layout.hide_master_shapes) {
                    shapes = self.elements(&view, &master.elements, None)?;
                }
                shapes.extend(self.elements(&view, &layout.elements, None)?);
            }
        }
        let view = self.view(bases, part, Some(number));
        shapes.extend(self.elements(&view, &slide.elements, None)?);
        let notes = slide.notes.as_ref().map(|notes| {
            let cascade = view
                .bases
                .text_of_other(RunSource::default(), Some(&slide.notes_style));
            view.writer.paragraphs(notes, &cascade)
        });
        let new = SlideSection {
            number,
            layout: layout.and(slide.layout),
            background: view.background(background),
            shapes,
            hide_base_shapes: slide.hide_base_shapes || recolored.is_some(),
            notes,
            hidden: slide.hidden,
        };
        self.check(part).map(|()| new)
    }

    #[inline(never)]
    fn elements(
        &mut self,
        view: &View<'a>,
        elements: &'a [Element],
        holder: Option<&Holder<'_>>,
    ) -> Result<Vec<Drawing>, LowerError> {
        let mut out = Vec::new();
        for element in elements {
            if element.hidden || (view.skips_placeholders && element.placeholder.is_some()) {
                continue;
            }
            out.push(self.element(view, element, holder)?);
        }
        Ok(out)
    }

    #[inline(never)]
    fn element(
        &mut self,
        view: &View<'a>,
        element: &'a Element,
        holder: Option<&Holder<'_>>,
    ) -> Result<Drawing, LowerError> {
        let texts = element.name.len() + element.description.len();
        self.meter.add(size_of::<Drawing>() + texts);
        self.check(view.part)?;
        let lineage = view.bases.lineage(element);
        let fallback = lineage
            .placeholder_kind()
            .map_or_else(Xfrm::default, |kind| default_box(kind, self.slide));
        let source = lineage.transform_with_default(fallback).unwrap_or_else(|| {
            self.warn(
                Some(view.part),
                WarningKind::MissingTransform,
                &element.name,
            );
            fallback
        });
        let xfrm = holder.map_or(source, |holder| holder.scale.place(&source));
        if xfrm.is_at_limit() {
            self.warn(Some(view.part), WarningKind::CoordinateRange, &element.name);
        }
        let placement = holder.map_or_else(
            || Placement::on_slide(&xfrm),
            |holder| holder.placement.child(&xfrm),
        );
        let of_group = holder.and_then(|holder| holder.fill);
        let content = match &element.kind {
            ElementKind::Shape(shape) => {
                let source = lineage.nearest(|shape| shape.geometry.as_ref());
                let geometry = self.geometry(view, element, source, xfrm.rect.size)?;
                shape_content(view, &lineage, shape, of_group, geometry)
            }
            ElementKind::Picture(picture) => {
                self.meter.add(picture.image.src.len());
                self.check(view.part)?;
                let own = picture.geometry.as_ref();
                let source = own.or_else(|| lineage.nearest(|shape| shape.geometry.as_ref()));
                let geometry = self.geometry(view, element, source, xfrm.rect.size)?;
                picture_content(view, &lineage, picture, geometry)
            }
            ElementKind::Table(source) => {
                self.lower_table(view, element, source, xfrm.rect.size.width())?
            }
            ElementKind::Group(group) => {
                self.group(view, element, group, &xfrm, placement, holder)?
            }
        };
        Ok(Drawing {
            source: element.source,
            name: element.name.clone(),
            description: element.description.clone(),
            placeholder: element.placeholder,
            offset: xfrm.rect.origin,
            size: xfrm.rect.size,
            rotation: xfrm.rotation,
            flip: xfrm.flip,
            visible: placement
                .bounds()
                .clamp_to(Rect::new(Point::default(), self.slide)),
            content,
        })
    }

    #[inline(never)]
    fn lower_table(
        &mut self,
        view: &View<'_>,
        element: &Element,
        source: &source::Table,
        width: Emu,
    ) -> Result<Content, LowerError> {
        let (rows, columns) = (source.rows.len(), table::column_count(source));
        let slots = rows
            .checked_mul(columns)
            .filter(|n| *n <= isize::MAX as usize)
            .ok_or(LowerError::TooLarge { part: view.part })?;
        self.meter.add(slots);
        self.meter
            .add(rows.saturating_mul(size_of::<Option<usize>>() + size_of::<Emu>()));
        self.meter.add(columns.saturating_mul(size_of::<Emu>()));
        self.check(view.part)?;
        let (table, faults) =
            table::lower(source, width, &view.bases, &view.writer, self.table_styles);
        if faults.has_bad_merge {
            self.warn(Some(view.part), WarningKind::TableMerge, &element.name);
        }
        if let Some(style) = faults.unknown_style {
            self.warn(Some(view.part), WarningKind::TableStyle, &style);
        }
        Ok(Content::Table { table })
    }

    #[inline(never)]
    fn geometry(
        &mut self,
        view: &View<'_>,
        element: &Element,
        source: Option<&source::Geometry>,
        size: Size,
    ) -> Result<Geometry, LowerError> {
        self.meter.add(source.map_or(0, meter::geometry));
        self.check(view.part)?;
        Ok(match source {
            None => Geometry::default(),
            Some(source::Geometry::Preset(preset)) => Geometry::Preset(preset.clone()),
            Some(source::Geometry::Custom(custom)) => {
                self.guides_used = self.guides_used.saturating_add(custom.guides.len());
                if self.guides_used > self.max_guides {
                    return Err(LowerError::TooLarge { part: view.part });
                }
                let Some((geometry, is_complete)) = guide::outline(custom, size, self.keep_going)
                else {
                    return Err(LowerError::Cancelled { part: view.part });
                };
                if !is_complete {
                    self.warn(Some(view.part), WarningKind::CustomShape, &element.name);
                }
                geometry
            }
        })
    }

    #[inline(never)]
    fn group(
        &mut self,
        view: &View<'a>,
        element: &Element,
        group: &'a Group,
        xfrm: &Xfrm,
        placement: Placement,
        holder: Option<&Holder<'_>>,
    ) -> Result<Content, LowerError> {
        let depth = holder.map_or(0, |holder| holder.depth) + 1;
        if depth > self.max_group_depth {
            self.warn(Some(view.part), WarningKind::GroupDepth, &element.name);
            return Ok(Content::Group {
                child_origin: Point::default(),
                children: Vec::new(),
            });
        }
        let outer = holder.and_then(|holder| holder.fill);
        let fill = view
            .writer
            .painter
            .fill(group.fill.as_ref().unwrap_or(&FillSource::None), outer);
        let inner = Holder {
            scale: GroupScale::new(group.child_box, xfrm.rect.size),
            placement,
            fill: fill.as_ref(),
            depth,
        };
        let mut children = self.elements(view, &group.children, Some(&inner))?;
        let child_origin = children.iter().fold(Point::default(), |origin, child| {
            Point::new(origin.x.min(child.offset.x), origin.y.min(child.offset.y))
        });
        for child in &mut children {
            child.offset = Point::new(
                child.offset.x.saturating_sub(child_origin.x),
                child.offset.y.saturating_sub(child_origin.y),
            );
        }
        Ok(Content::Group {
            child_origin,
            children,
        })
    }
}

#[inline(never)]
fn shape_content(
    view: &View<'_>,
    lineage: &Lineage<'_>,
    own: &Shape,
    of_group: Option<&Fill>,
    geometry: Geometry,
) -> Content {
    let shape = shape_format(view, lineage, of_group, geometry);
    let Some(text) = &own.text else {
        return Content::Shape { shape };
    };
    let has_runs = text.paragraphs.iter().any(|para| !para.runs.is_empty());
    if !has_runs && !lineage.is_placeholder() {
        return Content::Shape { shape };
    }
    let cascade = view.bases.text_of_shape(lineage);
    Content::TextBox {
        shape,
        frame: frame(&lineage.frame()),
        paragraphs: view.writer.paragraphs(&text.paragraphs, &cascade),
    }
}

#[inline(never)]
fn picture_content(
    view: &View<'_>,
    lineage: &Lineage<'_>,
    picture: &Picture,
    geometry: Geometry,
) -> Content {
    let mut line = inherited_line(&view.writer.painter, lineage);
    if let Some(own) = &picture.line {
        line.apply(&view.writer.painter, own);
    }
    Content::ImageRef {
        image: picture.image.clone(),
        geometry,
        line: line.finish(),
    }
}

#[inline(never)]
fn shape_format(
    view: &View<'_>,
    lineage: &Lineage<'_>,
    of_group: Option<&Fill>,
    geometry: Geometry,
) -> ShapeFormat {
    enum Choice<'a> {
        Own(&'a FillSource),
        Style(&'a StyleRef),
    }
    let painter = &view.writer.painter;
    let choice = lineage.nearest(|shape| {
        let own = shape.fill.as_ref().map(Choice::Own);
        own.or_else(|| shape.style.as_ref()?.fill.as_ref().map(Choice::Style))
    });
    ShapeFormat {
        geometry,
        fill: choice.and_then(|choice| match choice {
            Choice::Own(fill) => painter.fill(fill, of_group),
            Choice::Style(reference) => painter.styled_fill(reference),
        }),
        line: inherited_line(painter, lineage).finish(),
    }
}

#[inline(never)]
fn inherited_line(painter: &Painter<'_>, lineage: &Lineage<'_>) -> LineParts {
    let mut line = LineParts::default();
    for shape in lineage.shapes().into_iter().flatten() {
        if let Some(reference) = shape.style.as_ref().and_then(|style| style.line.as_ref()) {
            line = painter.styled_line(reference);
        }
        if let Some(own) = &shape.line {
            line.apply(painter, own);
        }
    }
    line
}
