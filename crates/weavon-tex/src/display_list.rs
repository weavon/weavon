//! The pages in the form that a painter needs: runs of glyphs with their font,
//! drawings, links and destinations.

use std::rc::Rc;

use crate::budget::Lease;
use crate::drawing::{Graphic, Matrix};
use crate::engine::{Engine, Run};
use crate::fonts::FontInfo;
use crate::scaled::Scaled;
use crate::ship::{Item, Page, Point, rounded};
use crate::special::{Border, LinkForm, Mark, Paper, Target, read_mark};

/// A page with all data that a painter needs. It does not need the
/// [`Engine`] or a different page.
///
/// The positions are the positions of [`Point`], and
/// [`to_points`](DisplayPage::to_points) gives the map to the paper.
#[derive(Debug)]
pub struct DisplayPage {
    /// The width of the box of the page.
    pub width: Scaled,
    /// The height and the depth of the box of the page together.
    pub height: Scaled,
    /// The paper of the last `papersize` special on this page or before it.
    pub paper: Option<Paper>,
    /// The value of `\mag`, which is 1000 for the natural size.
    pub magnification: i32,
    /// The values of `\count0` to `\count9`.
    pub counts: [i32; 10],
    /// The parts of the page, in the order in which a program has to paint
    /// them.
    pub items: Vec<DisplayItem>,
    /// The links, in the order of their ends.
    pub links: Vec<Link>,
    /// The destinations, in the order of the page.
    pub destinations: Vec<Destination>,
    _lease: Lease,
}

/// One part of a [`DisplayPage`].
#[derive(Debug, Clone, PartialEq)]
pub enum DisplayItem {
    /// Glyphs with one font on one baseline.
    Text(TextRun),
    /// A part that has no font of TeX.
    Graphic(Graphic),
    /// The text of a `\special` that the engine does not know.
    Special {
        /// The current point of TeX at the command.
        at: Point,
        /// The text.
        text: Rc<str>,
    },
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

/// A place on a page with a name that a [`Link`] can open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Destination {
    /// The name.
    pub name: Rc<str>,
    /// The upper left corner of the part of the page to show.
    pub at: Point,
}

impl DisplayPage {
    /// Returns the numbers `a` to `f` of the map from the point (x, y), in
    /// scaled points, to the point (a x + c y + e, b x + d y + f) of a PDF
    /// page with this height of the paper. The unit there is 1/72 inch, and
    /// the point (0, 0) is the lower left corner.
    pub fn to_points(&self, paper_height: Scaled) -> [f64; 6] {
        const INCH: f64 = 72.0;
        const SCALED_POINT: f64 = INCH / (72.27 * 65_536.0);
        let scale = SCALED_POINT * f64::from(self.magnification) / 1000.0;
        let top = f64::from(paper_height.0) * SCALED_POINT - INCH;
        [scale, 0.0, 0.0, -scale, INCH, top]
    }
}

impl Area {
    /// The smallest area that has both points.
    fn between(one: Point, two: Point) -> Area {
        let (left, bottom) = (one.x.min(two.x), one.y.max(two.y));
        let distance = |end: Scaled, start: Scaled| Scaled(end.0.saturating_sub(start.0));
        Area {
            at: Point { x: left, y: bottom },
            width: distance(one.x.max(two.x), left),
            height: distance(bottom, one.y.min(two.y)),
        }
    }

    fn upper_right(&self) -> Point {
        Point {
            x: self.at.x + self.width,
            y: self.at.y - self.height,
        }
    }

    /// The smallest area that has both areas.
    fn with(&self, other: &Area) -> Area {
        let (one, two) = (self.upper_right(), other.upper_right());
        let lower_left = Area::between(self.at, other.at);
        let upper_right = Area::between(one, two).upper_right();
        Area::between(lower_left.at, upper_right)
    }

    /// The smallest area that has the four corners on the page.
    fn mapped(&self, map: &Matrix) -> Area {
        let (start, end) = (self.at, self.upper_right());
        let at = |x, y| map.apply(Point { x, y });
        let one = Area::between(at(start.x, start.y), at(end.x, end.y));
        one.with(&Area::between(at(start.x, end.y), at(end.x, start.y)))
    }

    fn is_on_line_of(&self, other: &Area) -> bool {
        self.upper_right().y < other.at.y && other.upper_right().y < self.at.y
    }
}

/// The corners from `H.S` and `H.R`. As in PostScript, they keep their values
/// until the next special.
#[derive(Debug, Clone, Copy)]
struct Corners {
    start: Point,
    end: Point,
    destination: Point,
}

/// The pages of a run as [`DisplayPage`]s. [`Engine::display_pages`] makes it.
pub struct DisplayPages<'e, 'h> {
    engine: &'e mut Engine<'h>,
    paper: Option<Paper>,
    corners: Option<Corners>,
    /// The form of a link that has no end. It continues on the next page.
    open: Option<LinkForm>,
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
        DisplayPages {
            engine: self,
            paper: None,
            corners: None,
            open: None,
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

/// A page that is not complete.
#[derive(Debug)]
struct Builder {
    page: DisplayPage,
    /// The last map applies to the next item. Each open scope has one more.
    maps: Vec<Matrix>,
    /// A link that has no end yet.
    open: Option<Link>,
}

impl Builder {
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
            Graphic::Character { size, at, .. } => self.cover(Area {
                at: *at,
                width: *size,
                height: *size,
            }),
            Graphic::Rule { at, width, height } => self.cover(Area {
                at: *at,
                width: *width,
                height: *height,
            }),
            _ => {}
        }
        let item = DisplayItem::Graphic(graphic.clone());
        self.page.items.push(item);
    }

    /// Adds the area of an item to the link that is open.
    fn cover(&mut self, area: Area) {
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
        self.page.links.push(Link {
            areas: vec![area.mapped(&self.map())],
            ..Link::new(form)
        });
    }

    fn add_destination(&mut self, name: Rc<str>, at: Point) {
        let at = self.map().apply(at);
        self.page.destinations.push(Destination { name, at });
    }

    fn close_link(&mut self) -> bool {
        let link = self.open.take();
        let was_open = link.is_some();
        let link = link.filter(|link| !link.areas.is_empty());
        self.page.links.extend(link);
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

impl DisplayPages<'_, '_> {
    fn display(&mut self, page: Page) -> Run<DisplayPage> {
        // An item gives at most one value of each of these types.
        const BYTES_PER_ITEM: usize = size_of::<DisplayItem>()
            + size_of::<PlacedGlyph>()
            + size_of::<Matrix>()
            + size_of::<Link>()
            + size_of::<Area>()
            + size_of::<Destination>();
        let items = page.items();
        let text = items.iter().map(|item| match item {
            Item::Special { text, .. } => text.len(),
            _ => 0,
        });
        let text: usize = text.sum();
        self.engine.charge(items.len() + text)?;
        let size = items.len().saturating_mul(BYTES_PER_ITEM) + text;
        let mut builder = Builder {
            page: DisplayPage {
                width: page.width,
                height: page.height,
                paper: None,
                magnification: page.magnification,
                counts: page.counts,
                items: Vec::new(),
                links: Vec::new(),
                destinations: Vec::new(),
                _lease: self.engine.meter.lease(size)?,
            },
            maps: vec![Matrix::IDENTITY],
            open: self.open.take().map(Link::new),
        };
        for chunk in items.chunk_by(Item::is_in_run_with) {
            match &chunk[0] {
                Item::Glyph { font, at, .. } => self.add_run(&mut builder, *font, at.y, chunk),
                Item::Graphic(graphic) => builder.add_graphic(graphic),
                Item::Special { at, text } => {
                    let mark = read_mark(text);
                    let is_known = mark.is_some_and(|mark| self.add_mark(&mut builder, *at, mark));
                    if !is_known {
                        let (at, text) = (*at, text.clone());
                        builder.page.items.push(DisplayItem::Special { at, text });
                    }
                }
            }
        }
        self.open = builder.open.as_ref().map(|link| LinkForm {
            target: link.target.clone(),
            border: link.border,
        });
        builder.close_link();
        builder.page.paper = self.paper;
        Ok(builder.page)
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
            builder.cover(Area {
                at: Point {
                    x,
                    y: baseline + info.depth,
                },
                width,
                height: info.height + info.depth,
            });
        }
        builder.page.items.push(DisplayItem::Text(TextRun {
            font: font.info(),
            baseline,
            glyphs: run,
        }));
    }

    /// Returns `false` for the end of a link that has no start.
    fn add_mark(&mut self, builder: &mut Builder, at: Point, mark: Mark) -> bool {
        let magnification = f64::from(builder.page.magnification);
        let points = |size: f64| rounded(size * 65_536.0 * 1000.0 / magnification);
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
            (Mark::CloseLink, _) => return builder.close_link(),
            _ => return false,
        }
        true
    }
}
