//! The pages in the form that a painter needs. A page has runs of glyphs with
//! their font, drawings, links and destinations.

use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;

use crate::budget::{Lease, MeteredVec};
use crate::drawing::{Graphic, Matrix};
use crate::engine::{Engine, Run};
use crate::fonts::FontInfo;
use crate::pdf::{Anchor, BIG_POINT, Image, PageMark};
use crate::primitives::PdfMode;
use crate::scaled::Scaled;
use crate::ship::{Item, Page, Point, rounded};
use crate::special::{Border, LinkForm, Mark, Paper, Target, read_mark};

/// A page with all data that a painter needs. It does not need the
/// [`Engine`] or a different page.
///
/// Each position is a [`Point`], and [`to_points`](DisplayPage::to_points)
/// gives the map to the paper. A [`Graphic::Transform`] changes the places of the
/// items after it. The links and the destinations already have this change.
#[derive(Debug)]
pub struct DisplayPage {
    /// The width of the box of the page.
    pub width: Scaled,
    /// The height and the depth of the box of the page together.
    pub height: Scaled,
    /// The size of the paper. In the DVI mode it comes from the last
    /// `papersize` special on this page or before it.
    pub paper: Option<Paper>,
    /// The value of `\mag`, which is 1000 for the natural size.
    pub magnification: i32,
    /// The values of `\count0` to `\count9`.
    pub counts: [i32; 10],
    /// The parts of the page, in painting order.
    pub items: Vec<DisplayItem>,
    /// The links, in the order of their ends.
    pub links: Vec<Link>,
    /// The destinations, in the order of the page.
    pub destinations: Vec<Destination>,
    /// The annotations of `\pdfannot`, in the order of the page.
    pub annotations: Vec<Annotation>,
    /// The entries of `\pdfpageattr` for the dictionary of the page.
    pub attributes: Rc<str>,
    /// The entries of `\pdfpageresources`. A [`DisplayItem::Literal`] can name
    /// them.
    pub resources: Rc<str>,
    _lease: Lease,
}

/// One part of a [`DisplayPage`].
#[derive(Debug, Clone, PartialEq)]
pub enum DisplayItem {
    /// Glyphs with one font on one baseline.
    Text(TextRun),
    /// A part that has no TeX font.
    Graphic(Graphic),
    /// A `\special` that the engine does not use.
    Special {
        /// The current point of TeX at the command.
        at: Point,
        /// The text.
        text: Rc<str>,
    },
    /// The operators of a `\pdfliteral` that the engine does not know, for
    /// example of a shading.
    Literal {
        /// The point (0, 0) of the operators.
        at: Point,
        /// The operators and their operands, in the language of PDF. The unit
        /// is 1/72 inch, and a larger `y` is further up.
        text: Rc<str>,
    },
    /// A picture from a file.
    Image {
        /// The file.
        image: Rc<Image>,
        /// The lower left corner.
        at: Point,
        /// The size to the right.
        width: Scaled,
        /// The size up.
        height: Scaled,
    },
    /// A part that a program can use more than one time.
    Form {
        /// The part. All uses of a form have the same [`Rc`].
        form: Rc<Form>,
        /// The place of the reference point of the form.
        at: Point,
    },
}

/// The contents of `\pdfxform`. The point (0, 0) of its items is the reference
/// point, and the coordinates have the directions of a page.
#[derive(Debug)]
pub struct Form {
    /// The width.
    pub width: Scaled,
    /// The size up from the reference point.
    pub height: Scaled,
    /// The size down from the reference point.
    pub depth: Scaled,
    /// The parts of the form, in painting order.
    pub items: Vec<DisplayItem>,
    /// The entries that the program adds to the dictionary of the form.
    pub attributes: Rc<str>,
    /// The entries of the resource dictionary, which a
    /// [`DisplayItem::Literal`] can name.
    pub resources: Rc<str>,
    _lease: Lease,
}

impl PartialEq for Form {
    fn eq(&self, other: &Self) -> bool {
        let sizes = |form: &Form| [form.width, form.height, form.depth];
        let texts = |form: &Form| [form.attributes.clone(), form.resources.clone()];
        sizes(self) == sizes(other) && texts(self) == texts(other) && self.items == other.items
    }
}

/// Glyphs with one font on one baseline, in the order of the program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextRun {
    /// The font.
    pub font: FontInfo,
    /// The `y` of the reference point of each glyph.
    pub baseline: Scaled,
    /// The glyphs. The list has one or more of them.
    pub glyphs: Vec<PlacedGlyph>,
}

/// A glyph of a [`TextRun`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlacedGlyph {
    /// The code of the character in the font.
    pub code: u8,
    /// The `x` of the reference point.
    pub x: Scaled,
    /// The width in the metrics of the font, with no letter space.
    pub width: Scaled,
}

/// A part of the page that opens a [`Target`].
#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    /// The rectangles of the link. A link with more than one line has more
    /// than one.
    pub areas: Vec<Area>,
    /// The place that the link opens.
    pub target: Target,
    /// The line around each area.
    pub border: Option<Border>,
}

/// A rectangle with sides that are parallel to the sides of the paper.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Area {
    /// The lower left corner.
    pub at: Point,
    /// The size to the right.
    pub width: Scaled,
    /// The size up.
    pub height: Scaled,
}

/// A place on a page that a [`Link`] can open.
#[derive(Debug, Clone, PartialEq)]
pub struct Destination {
    /// The identifier.
    pub name: Anchor,
    /// The upper left corner of the part of the page to show.
    pub at: Point,
    /// The part of the page that a viewer shows.
    pub view: View,
}

/// The part of a page that a viewer shows after it opens a [`Destination`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum View {
    /// The place is at the upper left corner of the window.
    Place {
        /// The zoom, which is 1 for the natural size. `None` keeps the zoom.
        zoom: Option<f32>,
    },
    /// The complete page.
    Page,
    /// The full width of the page, with the place at the upper side.
    PageWidth,
    /// The full height of the page, with the place at the left side.
    PageHeight,
    /// The part of the page that has contents.
    Contents,
    /// The full width of the contents, with the place at the upper side.
    ContentsWidth,
    /// The full height of the contents, with the place at the left side.
    ContentsHeight,
    /// A rectangle.
    Rectangle(Area),
}

/// An annotation of `\pdfannot`.
#[derive(Debug, Clone, PartialEq)]
pub struct Annotation {
    /// The rectangle.
    pub area: Area,
    /// The entries of its dictionary, as the program wrote them.
    pub entries: Rc<str>,
}

impl DisplayPage {
    /// Returns the numbers `a` to `f` of the map to a PDF page with this height
    /// of the paper. The map moves the point (x, y), in scaled points, to the
    /// point (a x + c y + e, b x + d y + f). The unit on the PDF page is
    /// 1/72 inch, and the point (0, 0) is the lower left corner.
    pub fn to_points(&self, paper_height: Scaled) -> [f64; 6] {
        const INCH: f64 = 72.0;
        const SCALED_POINT: f64 = INCH / (72.27 * 65_536.0);
        let scale = SCALED_POINT * f64::from(self.magnification) / 1000.0;
        let top = f64::from(paper_height.0) * SCALED_POINT - INCH;
        [scale, 0.0, 0.0, -scale, INCH, top]
    }
}

impl Area {
    pub(crate) fn between(one: Point, two: Point) -> Area {
        let (left, bottom) = (one.x.min(two.x), one.y.max(two.y));
        let distance = |end: Scaled, start: Scaled| Scaled(end.0.saturating_sub(start.0));
        Area {
            at: Point { x: left, y: bottom },
            width: distance(one.x.max(two.x), left),
            height: distance(bottom, one.y.min(two.y)),
        }
    }

    /// The lower left and the upper right corner.
    pub(crate) fn corners(&self) -> [Point; 2] {
        [self.at, self.upper_right()]
    }

    fn upper_right(&self) -> Point {
        Point {
            x: self.at.x + self.width,
            y: self.at.y - self.height,
        }
    }

    fn with(&self, other: &Area) -> Area {
        let (one, two) = (self.upper_right(), other.upper_right());
        let lower_left = Area::between(self.at, other.at);
        let upper_right = Area::between(one, two).upper_right();
        Area::between(lower_left.at, upper_right)
    }

    pub(crate) fn mapped(&self, map: &Matrix) -> Area {
        let (start, end) = (self.at, self.upper_right());
        let at = |x, y| map.apply(Point { x, y });
        let one = Area::between(at(start.x, start.y), at(end.x, end.y));
        one.with(&Area::between(at(start.x, end.y), at(end.x, start.y)))
    }

    fn is_on_line_of(&self, other: &Area) -> bool {
        self.upper_right().y < other.at.y && other.upper_right().y < self.at.y
    }
}

/// The corners that `H.S`, `H.R`, `H.L` and `H.A` set. As in PostScript, they
/// keep their values until a special changes them.
#[derive(Debug, Clone, Copy)]
struct Corners {
    start: Point,
    end: Point,
    destination: Point,
}

/// The part of a link of breakurl on one line. `BU.SS` starts it and `BU.SE`
/// ends it, and a second `BU.SS` at its end makes it longer.
#[derive(Debug)]
struct UrlPart {
    form: LinkForm,
    /// The lower left and the upper right corner.
    corners: Option<[Point; 2]>,
}

/// The iterator that [`Engine::display_pages`] returns.
pub struct DisplayPages<'e, 'h> {
    engine: &'e mut Engine<'h>,
    paper: Option<Paper>,
    corners: Option<Corners>,
    open: Option<LinkForm>,
    /// The open anchors of HyperTeX. The value tells if the anchor is a link.
    anchors: MeteredVec<bool>,
    url: UrlPart,
    /// The forms of the pages before, by number.
    forms: HashMap<i32, Rc<Form>>,
    ended: bool,
}

impl<'h> Engine<'h> {
    /// Runs the input and gives each page that the program ships, as
    /// [`next_page`](Engine::next_page) does, in the form that a painter needs.
    /// The iterator ends after the last page or after the first error.
    ///
    /// ```
    /// use weavon_core::PureHost;
    /// use weavon_tex::{Config, DisplayItem, Engine, Graphic, Target};
    ///
    /// let mut host = PureHost::default();
    /// let mut engine = Engine::new(&mut host, Config::default())?;
    /// engine.push_text(
    ///     "example",
    ///     r"\catcode`\{=1 \catcode`\}=2
    ///       \shipout\hbox{\special{pdf:ann width 9pt height 5pt
    ///         <</Subtype/Link/A<</S/URI/URI(https://example.org)>>>>}%
    ///       \vrule width 9pt height 5pt}\end",
    /// )?;
    /// for page in engine.display_pages() {
    ///     let page = page?;
    ///     assert!(matches!(page.items[..], [DisplayItem::Graphic(Graphic::Rule { .. })]));
    ///     assert_eq!(page.links[0].target, Target::Uri("https://example.org".into()));
    /// }
    /// # Ok::<(), weavon_tex::Halt>(())
    /// ```
    pub fn display_pages(&mut self) -> DisplayPages<'_, 'h> {
        let anchors = MeteredVec::new(&self.meter);
        DisplayPages {
            engine: self,
            paper: None,
            corners: None,
            open: None,
            anchors,
            url: UrlPart {
                form: LinkForm {
                    target: Target::Uri("".into()),
                    border: None,
                },
                corners: None,
            },
            forms: HashMap::new(),
            ended: false,
        }
    }
}

impl Iterator for DisplayPages<'_, '_> {
    type Item = Run<DisplayPage>;

    fn next(&mut self) -> Option<Run<DisplayPage>> {
        if self.ended {
            return None;
        }
        let page = self.engine.next_page().transpose();
        let page = page.map(|page| page.and_then(|page| self.display(page)));
        self.ended = !matches!(page, Some(Ok(_)));
        page
    }
}

#[derive(Debug)]
struct Builder {
    magnification: i32,
    /// Tells if a special can be a link or a destination.
    reads_marks: bool,
    items: Vec<DisplayItem>,
    links: Vec<Link>,
    destinations: Vec<Destination>,
    annotations: Vec<Annotation>,
    maps: Vec<Matrix>,
    /// The number of scopes that the package graphics did not end.
    open_scopes: usize,
    open: Option<Link>,
}

impl Builder {
    fn new(magnification: i32, reads_marks: bool) -> Self {
        Builder {
            magnification,
            reads_marks,
            items: Vec::new(),
            links: Vec::new(),
            destinations: Vec::new(),
            annotations: Vec::new(),
            maps: vec![Matrix::IDENTITY],
            open_scopes: 0,
            open: None,
        }
    }

    /// Adds the links, destinations and annotations of the PDF mode, which
    /// already have their places on the page.
    fn add_page_marks(&mut self, marks: &[PageMark]) {
        let mut places = HashMap::new();
        for mark in marks {
            match mark {
                PageMark::LinkArea(number, form, area) => {
                    let place = *places.entry(*number).or_insert_with(|| {
                        self.links.push(Link::new((**form).clone()));
                        self.links.len() - 1
                    });
                    self.links[place].areas.push(*area);
                }
                PageMark::Destination(destination) => self.destinations.push(destination.clone()),
                PageMark::Annotation(annotation) => self.annotations.push(annotation.clone()),
            }
        }
    }

    /// Returns a size that the magnification does not change.
    fn true_points(&self, size: f64) -> Scaled {
        rounded(size * 65_536.0 * 1000.0 / f64::from(self.magnification))
    }

    fn map(&self) -> Matrix {
        self.maps.last().copied().unwrap_or(Matrix::IDENTITY)
    }

    fn add_graphic(&mut self, graphic: &Graphic) {
        let map = self.map();
        match graphic {
            Graphic::Save => self.maps.push(map),
            Graphic::Restore => drop(self.maps.pop()),
            Graphic::Transform(inner) => {
                if let Some(current) = self.maps.last_mut() {
                    *current = map.after(inner);
                }
            }
            Graphic::Character { size, at, .. } => self.extend_open_link(Area {
                at: *at,
                width: *size,
                height: *size,
            }),
            Graphic::Rule { at, width, height } => self.extend_open_link(Area {
                at: *at,
                width: *width,
                height: *height,
            }),
            _ => {}
        }
        let item = DisplayItem::Graphic(graphic.clone());
        self.items.push(item);
    }

    fn extend_open_link(&mut self, area: Area) {
        let map = self.map();
        let Some(link) = &mut self.open else {
            return;
        };
        let area = area.mapped(&map);
        match link.areas.last_mut() {
            Some(last) if last.is_on_line_of(&area) => *last = last.with(&area),
            _ => link.areas.push(area),
        }
    }

    fn add_link(&mut self, form: LinkForm, area: Area) {
        self.links.push(Link {
            areas: vec![area.mapped(&self.map())],
            ..Link::new(form)
        });
    }

    fn add_destination(&mut self, name: Rc<str>, at: Point) {
        let at = self.map().apply(at);
        self.destinations.push(Destination {
            name: Anchor::Name(name),
            at,
            view: View::Place { zoom: None },
        });
    }

    /// Changes the directions of all later parts, or of the parts in a new scope.
    fn turn(&mut self, matrix: Matrix, starts_scope: bool) {
        if starts_scope {
            self.open_scopes += 1;
            self.add_graphic(&Graphic::Save);
        }
        self.add_graphic(&Graphic::Transform(matrix.into()));
    }

    fn end_scope(&mut self) -> bool {
        let Some(left) = self.open_scopes.checked_sub(1) else {
            return false;
        };
        self.open_scopes = left;
        self.add_graphic(&Graphic::Restore);
        true
    }

    fn close_link(&mut self) -> bool {
        let link = self.open.take();
        let was_open = link.is_some();
        let link = link.filter(|link| !link.areas.is_empty());
        self.links.extend(link);
        was_open
    }
}

impl Link {
    fn new(LinkForm { target, border }: LinkForm) -> Link {
        Link {
            areas: Vec::new(),
            target,
            border,
        }
    }
}

const MAX_BYTES_PER_ITEM: usize = 3 * size_of::<DisplayItem>()
    + size_of::<PlacedGlyph>()
    + 2 * size_of::<Matrix>()
    + size_of::<Link>()
    + size_of::<Area>()
    + size_of::<Destination>();

impl DisplayPages<'_, '_> {
    /// Pays for the time and the memory of the conversion of items.
    fn pay_for(&mut self, items: &[Item], marks: usize) -> Run<Lease> {
        let text = items.iter().map(|item| match item {
            Item::Special { text, .. } => text.len(),
            _ => 0,
        });
        let text: usize = text.sum();
        let count = items.len() + marks;
        self.engine.charge(count + text)?;
        let size = count.saturating_mul(MAX_BYTES_PER_ITEM) + text;
        self.engine.meter.lease(size)
    }

    fn display(&mut self, page: Page) -> Run<DisplayPage> {
        let lease = self.pay_for(page.items(), page.marks.len())?;
        self.prepare_forms(page.items())?;
        let mut builder = Builder::new(page.magnification, page.paper.is_none());
        builder.open = self.open.take().map(Link::new);
        builder.add_page_marks(&page.marks);
        self.add_items(&mut builder, page.items())?;
        while builder.end_scope() {}
        self.end_url_part(&mut builder);
        self.open = builder.open.as_ref().map(|link| LinkForm {
            target: link.target.clone(),
            border: link.border.clone(),
        });
        builder.close_link();
        Ok(DisplayPage {
            width: page.width,
            height: page.height,
            paper: page.paper.or(self.paper),
            magnification: page.magnification,
            counts: page.counts,
            items: builder.items,
            links: builder.links,
            destinations: builder.destinations,
            annotations: builder.annotations,
            attributes: page.attributes,
            resources: page.resources,
            _lease: lease,
        })
    }

    /// Converts the forms that the items use and the forms in these forms. A
    /// form can use only a form with a smaller number, so the order of the
    /// numbers is correct.
    fn prepare_forms(&mut self, items: &[Item]) -> Run<()> {
        let number_of = |item: &Item| match item {
            Item::Form { number, .. } => Some(*number),
            _ => None,
        };
        let mut waiting: Vec<i32> = items.iter().filter_map(number_of).collect();
        let mut missing = BTreeSet::new();
        while let Some(number) = waiting.pop() {
            if self.forms.contains_key(&number) || !missing.insert(number) {
                continue;
            }
            if let Some(form) = self.engine.pdf.form(number) {
                waiting.extend(form.items.iter().filter_map(number_of));
                let count = form.items.len();
                self.engine.charge(count)?;
            }
        }
        for number in missing {
            let Some(form) = self.engine.pdf.form(number).cloned() else {
                continue;
            };
            let lease = self.pay_for(&form.items, 0)?;
            let mut builder = Builder::new(1000, false);
            self.add_items(&mut builder, &form.items)?;
            let form = Form {
                width: form.size.width,
                height: form.size.height,
                depth: form.size.depth,
                items: builder.items,
                attributes: form.attributes.clone(),
                resources: form.resources.clone(),
                _lease: lease,
            };
            self.forms.insert(number, Rc::new(form));
        }
        Ok(())
    }

    fn add_items(&mut self, builder: &mut Builder, items: &[Item]) -> Run<()> {
        for chunk in items.chunk_by(Item::is_in_run_with) {
            let item = match &chunk[0] {
                Item::Glyph { font, at, .. } => {
                    self.add_run(builder, *font, at.y, chunk);
                    continue;
                }
                Item::Graphic(graphic) => {
                    builder.add_graphic(graphic);
                    continue;
                }
                Item::Special { at, text } => {
                    let mark = builder.reads_marks.then(|| read_mark(text)).flatten();
                    if let Some(mark) = mark
                        && self.add_mark(builder, *at, mark)?
                    {
                        continue;
                    }
                    let (at, text) = (*at, text.clone());
                    DisplayItem::Special { at, text }
                }
                Item::Literal { at, text } => DisplayItem::Literal {
                    at: *at,
                    text: text.clone(),
                },
                Item::Image {
                    image,
                    at,
                    width,
                    height,
                } => DisplayItem::Image {
                    image: image.clone(),
                    at: *at,
                    width: *width,
                    height: *height,
                },
                Item::Form { number, at } => match self.forms.get(number) {
                    Some(form) => DisplayItem::Form {
                        form: form.clone(),
                        at: *at,
                    },
                    None => continue,
                },
            };
            builder.items.push(item);
        }
        Ok(())
    }

    fn add_run(&self, builder: &mut Builder, number: u16, baseline: Scaled, items: &[Item]) {
        let font = self.engine.font(number);
        let glyphs = items.iter().filter_map(|item| match item {
            Item::Glyph { code, at, .. } => Some((*code, at.x, font.metrics.char(*code)?)),
            _ => None,
        });
        let mut run = Vec::with_capacity(items.len());
        for (code, x, info) in glyphs {
            let width = info.width - font.spacing;
            run.push(PlacedGlyph { code, x, width });
            builder.extend_open_link(Area {
                at: Point {
                    x,
                    y: baseline + info.depth,
                },
                width,
                height: info.height + info.depth,
            });
        }
        builder.items.push(DisplayItem::Text(TextRun {
            font: font.info(),
            baseline,
            glyphs: run,
        }));
    }

    /// Uses a mark, and returns false when it has no meaning in this place.
    fn add_mark(&mut self, builder: &mut Builder, at: Point, mark: Mark) -> Run<bool> {
        let points = |size: f64| builder.true_points(size);
        // hyperref makes the area larger by this size on each side.
        let margin = points(1.0);
        match (mark, &mut self.corners) {
            (Mark::Paper(paper), _) => self.paper = Some(paper),
            (Mark::Start, corners) => {
                let start = Point {
                    x: at.x - margin,
                    y: at.y + margin,
                };
                *corners = Some(Corners {
                    start,
                    end: start,
                    destination: at,
                });
            }
            (Mark::End, Some(corners)) => {
                corners.end = Point {
                    x: at.x + margin,
                    y: at.y - margin,
                };
                corners.destination.y = at.y;
            }
            (
                Mark::EndAbove {
                    height,
                    moves_destination,
                },
                Some(corners),
            ) => {
                corners.end = Point {
                    x: at.x,
                    y: at.y - points(height),
                };
                if moves_destination {
                    corners.destination.y = corners.end.y;
                }
            }
            (Mark::Link(form), Some(corners)) => {
                builder.add_link(form, Area::between(corners.start, corners.end));
            }
            (Mark::Destination(name), Some(corners)) => {
                builder.add_destination(name, corners.destination);
            }
            (Mark::DestinationHere(name), _) => builder.add_destination(name, at),
            (
                Mark::LinkBox {
                    form,
                    width,
                    height,
                    depth,
                },
                _,
            ) => {
                let area = Area {
                    at: Point {
                        x: at.x,
                        y: at.y + depth,
                    },
                    width,
                    height: height + depth,
                };
                builder.add_link(form, area);
            }
            (Mark::OpenLink(form), _) => {
                builder.close_link();
                builder.open = Some(Link::new(form));
            }
            (Mark::CloseLink, _) => return Ok(builder.close_link()),
            (Mark::OpenTarget(target), _) => {
                let form = LinkForm {
                    target,
                    border: None,
                };
                builder.close_link();
                builder.open = Some(Link::new(form));
                self.anchors.push(true)?;
            }
            (Mark::OpenName(name), _) => {
                builder.add_destination(name, at);
                self.anchors.push(false)?;
            }
            (Mark::CloseAnchor, _) => match self.anchors.pop() {
                Some(true) => drop(builder.close_link()),
                Some(false) => {}
                None => return Ok(false),
            },
            (Mark::UrlAddress(address), _) => self.url.form.target = Target::Uri(address),
            (Mark::UrlBorder(border), _) => self.url.form.border = border,
            (Mark::UrlStart, _) => {
                if self.url.corners.is_some_and(|[_, end]| end.x != at.x) {
                    self.end_url_part(builder);
                }
                let [start, _] = self.url.corners.get_or_insert([at, at]);
                start.y = start.y.max(at.y);
            }
            (Mark::UrlEnd, _) => {
                let Some([_, end]) = &mut self.url.corners else {
                    return Ok(false);
                };
                *end = Point {
                    x: at.x,
                    y: end.y.min(at.y),
                };
            }
            (Mark::UrlClose, _) => self.end_url_part(builder),
            (
                Mark::Outline {
                    title,
                    target,
                    count,
                },
                _,
            ) => self.engine.push_outline(title, target, count, "".into())?,
            (Mark::Information(entries), _) => {
                self.engine.add_document_text(PdfMode::Info, entries)?;
            }
            (Mark::Catalog(entries), _) => {
                self.engine.add_document_text(PdfMode::Catalog, entries)?;
            }
            (Mark::FirstView { mode, place }, _) => {
                if let Some(mode) = mode {
                    let entries = format!("/PageMode /{mode}").into();
                    self.engine.add_document_text(PdfMode::Catalog, entries)?;
                }
                let target = place.map(Target::Destination);
                self.engine.pdf.document.open_action = target;
            }
            (
                Mark::Directions {
                    directions: [a, b, c, d],
                    starts_scope,
                },
                _,
            ) => match Matrix::upward([a, b, c, d, 0.0, 0.0], at) {
                Some(matrix) => builder.turn(matrix, starts_scope),
                None => return Ok(false),
            },
            (Mark::EndScope, _) => return Ok(builder.end_scope()),
            (Mark::Picture(picture), _) => {
                let Some(image) = self.engine.read_picture(&picture)? else {
                    return Ok(false);
                };
                let [width, height] = picture.size.map(|size| rounded(size * BIG_POINT));
                builder.items.push(DisplayItem::Image {
                    image: Rc::new(image),
                    at,
                    width,
                    height,
                });
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn end_url_part(&mut self, builder: &mut Builder) {
        if let Some([start, end]) = self.url.corners.take() {
            let margin = builder.true_points(1.0);
            let start = Point {
                x: start.x - margin,
                y: start.y + margin,
            };
            let end = Point {
                x: end.x + margin,
                y: end.y - margin,
            };
            builder.add_link(self.url.form.clone(), Area::between(start, end));
        }
    }
}
