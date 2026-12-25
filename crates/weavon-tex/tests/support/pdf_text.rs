//! Writes the display pages of a document in the form of the results in
//! `tests/pdf`, which `tools/pdf_text.py` records from the PDF file of `etex`.

use std::collections::HashMap;
use std::fmt::Write;

use weavon_tex::{
    Anchor, Area, Color, DisplayItem, DisplayPage, Document, Drawing, Fill, FillRule, Form,
    Graphic, Ink, Matrix, Paint, Place, Point, Scaled, Segment, Target, View,
};

type Map = [f64; 6];

fn after([a, b, c, d, e, f]: Map, inner: Map) -> Map {
    let turn = |x: f64, y: f64| (a * x + c * y, b * x + d * y);
    let ((a2, b2), (c2, d2)) = (turn(inner[0], inner[1]), turn(inner[2], inner[3]));
    let (e2, f2) = turn(inner[4], inner[5]);
    [a2, b2, c2, d2, e2 + e, f2 + f]
}

fn place([a, b, c, d, e, f]: Map, at: Point) -> [f64; 2] {
    let (x, y) = (f64::from(at.x.0), f64::from(at.y.0));
    [a * x + c * y + e, b * x + d * y + f]
}

fn rectangle(map: Map, at: Point, width: Scaled, height: Scaled) -> [f64; 4] {
    let corners = [
        (Scaled(0), Scaled(0)),
        (width, Scaled(0)),
        (Scaled(0), height),
        (width, height),
    ];
    let corners = corners.map(|(right, up)| {
        let corner = Point {
            x: at.x + right,
            y: at.y - up,
        };
        place(map, corner)
    });
    let least = |axis: usize| corners.iter().map(|at| at[axis]).fold(f64::MAX, f64::min);
    let most = |axis: usize| corners.iter().map(|at| at[axis]).fold(f64::MIN, f64::max);
    [least(0), least(1), most(0), most(1)]
}

fn number(value: f64) -> String {
    let text = format!("{value:.3}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" { "0" } else { text }.to_owned()
}

fn color(color: Color) -> String {
    let parts = match &color {
        Color::Gray(gray) => std::slice::from_ref(gray),
        Color::Rgb(parts) => parts,
        Color::Cmyk(parts) => parts,
    };
    let parts: Vec<_> = parts.iter().map(|part| number((*part).into())).collect();
    parts.join(",")
}

fn ink(ink: Ink) -> String {
    match ink.opacity {
        1.0 => color(ink.color),
        opacity => format!("{}/{}", color(ink.color), number(opacity.into())),
    }
}

fn words(text: &str) -> String {
    text.split_ascii_whitespace().collect::<Vec<_>>().join(" ")
}

struct Writer {
    text: String,
    /// The page and the text of the view of each destination.
    places: HashMap<Anchor, String>,
}

impl Writer {
    fn line(&mut self, kind: &str, numbers: &[f64], details: &str) {
        self.text.push_str(kind);
        for value in numbers {
            let _ = write!(self.text, " {}", number(*value));
        }
        if !details.is_empty() {
            let _ = write!(self.text, " {details}");
        }
        self.text.push('\n');
    }

    fn items(&mut self, items: &[DisplayItem], start: Map) {
        let (mut map, mut outer) = (start, Vec::new());
        let mut current = "0".to_owned();
        for item in items {
            match item {
                DisplayItem::Text(run) => {
                    for glyph in &run.glyphs {
                        let at = Point {
                            x: glyph.x,
                            y: run.baseline,
                        };
                        self.line("glyph", &place(map, at), &current);
                    }
                }
                DisplayItem::Graphic(Graphic::Rule { at, width, height }) => {
                    self.line("rule", &rectangle(map, *at, *width, *height), &current);
                }
                DisplayItem::Graphic(Graphic::Ink(new)) => current = ink(*new),
                DisplayItem::Graphic(Graphic::Save) => outer.push(map),
                DisplayItem::Graphic(Graphic::Restore) => map = outer.pop().unwrap_or(map),
                DisplayItem::Graphic(Graphic::Transform(inner)) => {
                    let Matrix { values } = **inner;
                    map = after(map, values);
                }
                DisplayItem::Graphic(Graphic::Clip { path, rule }) => {
                    let name = match rule {
                        FillRule::NonZero => "W",
                        FillRule::EvenOdd => "W*",
                    };
                    self.path(map, path, name, "", None);
                }
                DisplayItem::Graphic(Graphic::Drawing(drawing)) => self.drawing(map, drawing),
                DisplayItem::Graphic(other) => self.line("graphic", &[], &format!("{other:?}")),
                // As in pdfTeX, a special that is not a literal has no effect.
                DisplayItem::Special { .. } => {}
                DisplayItem::Literal { at, text } => {
                    let is_operand =
                        |word: &str| word.starts_with('/') || word.parse::<f64>().is_ok();
                    let words: Vec<_> = text.split_ascii_whitespace().collect();
                    for operation in words.split_inclusive(|word| !is_operand(word)) {
                        self.line("literal", &place(map, *at), &operation.join(" "));
                    }
                }
                DisplayItem::Image {
                    at, width, height, ..
                } => self.line("image", &rectangle(map, *at, *width, *height), ""),
                DisplayItem::Form { form, at } => {
                    let shift = [1.0, 0.0, 0.0, 1.0, at.x.0.into(), at.y.0.into()];
                    let Form { items, .. } = &**form;
                    self.items(items, after(map, shift));
                }
            }
        }
    }

    fn path(&mut self, map: Map, path: &[Segment], name: &str, paint: &str, width: Option<Scaled>) {
        let (mut shape, mut numbers) = (String::new(), Vec::new());
        for segment in path {
            let (letter, points) = match *segment {
                Segment::Move(end) => ('m', vec![end]),
                Segment::Line(end) => ('l', vec![end]),
                Segment::Curve(one, two, end) => ('c', vec![one, two, end]),
                Segment::Close => ('h', vec![]),
            };
            shape.push(letter);
            numbers.extend(points.into_iter().flat_map(|at| place(map, at)));
        }
        let scale = (map[0] * map[3] - map[1] * map[2]).abs().sqrt();
        numbers.extend(width.map(|width| f64::from(width.0) * scale));
        self.line("path", &numbers, &format!("{shape} {name}{paint}"));
    }

    fn drawing(&mut self, map: Map, drawing: &Drawing) {
        if let Drawing {
            path,
            fill:
                Some(Fill {
                    paint: Paint::Ink(fill),
                    rule: FillRule::NonZero,
                }),
            stroke: None,
        } = drawing
            && let [
                Segment::Move(one),
                Segment::Line(_),
                Segment::Line(two),
                Segment::Line(_),
                Segment::Close,
            ] = path[..]
        {
            let [[left, lower], [right, upper]] = [place(map, one), place(map, two)];
            let area = [
                left.min(right),
                lower.min(upper),
                left.max(right),
                lower.max(upper),
            ];
            return self.line("rule", &area, &ink(*fill));
        }
        let mut paint = String::new();
        let mut name = String::new();
        if let Some(fill) = &drawing.fill {
            let fill_paint = match &fill.paint {
                Paint::Ink(fill) => ink(*fill),
                other => format!("{other:?}"),
            };
            let _ = write!(paint, " fill {fill_paint}");
            name = if drawing.stroke.is_some() { "B" } else { "f" }.to_owned();
            if fill.rule == FillRule::EvenOdd {
                name.push('*');
            }
        }
        if let Some(stroke) = &drawing.stroke {
            let _ = write!(paint, " stroke {}", ink(stroke.ink));
            if name.is_empty() {
                name.push('S');
            }
        }
        let width = drawing.stroke.as_ref().map(|stroke| stroke.width);
        self.path(map, &drawing.path, &name, &paint, width);
    }

    fn target(&self, target: &Target) -> String {
        match target {
            Target::Uri(address) => format!("uri {address}"),
            Target::Destination(place) => format!("to {}", self.place(place)),
            Target::File {
                path,
                place,
                new_window,
            } => {
                let place = place.as_ref().map(|place| self.place(place));
                let window = match new_window {
                    None => "",
                    Some(true) => " new",
                    Some(false) => " same",
                };
                format!("file {path} {}{window}", place.unwrap_or_default())
            }
            Target::Thread { .. } => format!("{target:?}"),
            Target::Action(text) => format!("action {}", words(text)),
        }
    }

    fn place(&self, place: &Place) -> String {
        match place {
            Place::Anchor(Anchor::Name(name)) => format!("name {name}"),
            Place::Anchor(anchor) => match self.places.get(anchor) {
                Some(place) => format!("page {place}"),
                None => "no place".to_owned(),
            },
            Place::Page { number, view } => {
                format!("page {number} {}", view.trim_start_matches('/'))
            }
        }
    }

    fn page(&mut self, page: &DisplayPage) {
        let (map, [width, height]) = page_map(page);
        self.line("page", &[width, height], "");
        if !page.attributes.is_empty() {
            self.line("entries", &[], &words(&page.attributes));
        }
        self.items(&page.items, map);
        for annotation in &page.annotations {
            let Area { at, width, height } = annotation.area;
            let area = rectangle(map, at, width, height);
            let kind = annotation.entries.split_ascii_whitespace().nth(1);
            self.line("annotation", &area, kind.unwrap_or_default());
        }
        let mut links = Vec::new();
        for link in &page.links {
            let mut details = self.target(&link.target);
            if let Some(border) = &link.border {
                let width = number(border.width.into());
                let _ = write!(details, " border {width} {}", color(border.color));
            }
            for &Area { at, width, height } in &link.areas {
                links.push((details.clone(), rectangle(map, at, width, height)));
            }
        }
        links.sort_by(|(one, first), (two, second)| {
            let key = |[left, lower, right, _]: &[f64; 4]| {
                [
                    -lower.round() as i64,
                    left.round() as i64,
                    right.round() as i64,
                ]
            };
            one.cmp(two).then(key(first).cmp(&key(second)))
        });
        for (details, area) in links {
            self.line("link", &area, &details);
        }
    }

    fn document(&mut self, document: &Document) {
        let named = self.places.iter().filter_map(|(name, place)| match name {
            Anchor::Name(name) => Some((name, place)),
            Anchor::Number(_) => None,
        });
        let mut named: Vec<_> = named.collect();
        named.sort();
        for (name, place) in named {
            let _ = writeln!(self.text, "destination {name} {place}");
        }
        for outline in &document.outlines {
            let state = if outline.is_open { "open" } else { "closed" };
            let target = self.target(&outline.target);
            let (level, title) = (outline.level, &outline.title);
            let _ = writeln!(self.text, "outline {level} {state} {title} {target}");
        }
        if let Some(target) = &document.open_action {
            let target = self.target(target);
            self.line("open", &[], &target);
        }
        for (kind, entries) in [("info", &document.info), ("catalog", &document.catalog)] {
            if !entries.is_empty() {
                self.line(kind, &[], &words(entries));
            }
        }
    }
}

/// The map to a page of a PDF file, and the size of the page.
fn page_map(page: &DisplayPage) -> (Map, [f64; 2]) {
    let height = page.paper.map_or(Scaled(0), |paper| paper.height);
    let width = page.paper.map_or(Scaled(0), |paper| paper.width);
    let point = 72.0 / (72.27 * 65_536.0);
    let size = [width, height].map(|size| f64::from(size.0) * point);
    (page.to_points(height), size)
}

fn view_text(map: Map, at: Point, view: View) -> String {
    let [x, y] = place(map, at).map(number);
    match view {
        View::Place { zoom } => {
            let zoom = zoom.map_or("null".to_owned(), |zoom| number(zoom.into()));
            format!("XYZ {x} {y} {zoom}")
        }
        View::Page => "Fit".to_owned(),
        View::PageWidth => format!("FitH {y}"),
        View::PageHeight => format!("FitV {x}"),
        View::Contents => "FitB".to_owned(),
        View::ContentsWidth => format!("FitBH {y}"),
        View::ContentsHeight => format!("FitBV {x}"),
        View::Rectangle(Area { at, width, height }) => {
            let sides = rectangle(map, at, width, height).map(number);
            format!("FitR {}", sides.join(" "))
        }
    }
}

pub(crate) fn pdf_text(pages: &[DisplayPage], document: &Document) -> String {
    let mut places = HashMap::new();
    for (index, page) in pages.iter().enumerate() {
        let (map, _) = page_map(page);
        for destination in &page.destinations {
            let view = view_text(map, destination.at, destination.view);
            places.insert(destination.name.clone(), format!("{} {view}", index + 1));
        }
    }
    let mut writer = Writer {
        text: String::new(),
        places,
    };
    for page in pages {
        writer.page(page);
    }
    writer.document(document);
    writer.text
}

/// Tells if the texts are equal, with a small difference between two numbers.
pub(crate) fn is_same(found: &str, expected: &str) -> bool {
    // A PDF file of pdfTeX has numbers with four decimal digits, and the
    // distances on a line add up.
    const TOLERANCE: f64 = 0.02;
    let (found, expected) = (found.split(' '), expected.split(' '));
    found.clone().count() == expected.clone().count()
        && found.zip(expected).all(|(one, two)| {
            one == two
                || matches!((one.parse::<f64>(), two.parse::<f64>()),
                    (Ok(one), Ok(two)) if (one - two).abs() <= TOLERANCE)
        })
}
