//! Writes a page as SVG. `tools/draw.py` adds the outlines of the glyphs. A page
//! of a PDF file is a gray rectangle.

use std::fmt::{Result, Write};

use weavon_tex::{
    Color, DisplayItem, DisplayPage, Drawing, FillRule, Gradient, Graphic, ImageKind, Ink, LineCap,
    LineJoin, Matrix, Paint, Point, Scaled, Segment, Shading, TextRun, Tiles,
};

const POINT: f64 = 65_536.0;
const INCH: f64 = 72.27;

fn points(size: Scaled) -> f64 {
    f64::from(size.0) / POINT
}

fn product(outer: [f64; 6], inner: [f64; 6]) -> [f64; 6] {
    let [a, b, c, d, e, f] = outer;
    let column = |x: f64, y: f64| [a * x + c * y, b * x + d * y];
    let [[a2, b2], [c2, d2], [e2, f2]] = [
        column(inner[0], inner[1]),
        column(inner[2], inner[3]),
        column(inner[4], inner[5]),
    ];
    [a2, b2, c2, d2, e2 + e, f2 + f]
}

fn inverse([a, b, c, d, e, f]: [f64; 6]) -> [f64; 6] {
    let size = a * d - b * c;
    let turned = [d / size, -b / size, -c / size, a / size, 0.0, 0.0];
    let [.., e, f] = product(turned, [1.0, 0.0, 0.0, 1.0, -e, -f]);
    [turned[0], turned[1], turned[2], turned[3], e, f]
}

fn in_points(Matrix { values }: &Matrix) -> [f64; 6] {
    let [a, b, c, d, e, f] = *values;
    [a, b, c, d, e / POINT, f / POINT]
}

fn matrix(values: [f64; 6]) -> String {
    format!(
        "matrix({})",
        values.map(|value| value.to_string()).join(" ")
    )
}

fn color(color: Color) -> String {
    let [r, g, b] = match color {
        Color::Gray(gray) => [gray; 3],
        Color::Rgb(rgb) => rgb,
        Color::Cmyk([c, m, y, k]) => [c, m, y].map(|part| (1.0 - part) * (1.0 - k)),
    };
    let [r, g, b] = [r, g, b].map(|part| (part * 255.0).round());
    format!("rgb({r},{g},{b})")
}

fn inked(kind: &str, ink: Ink) -> String {
    let (color, opacity) = (color(ink.color), ink.opacity);
    format!("{kind}=\"{color}\" {kind}-opacity=\"{opacity}\"")
}

fn data(path: &[Segment]) -> String {
    let at = |Point { x, y }: Point| format!("{} {}", points(x), points(y));
    path.iter()
        .map(|segment| match *segment {
            Segment::Move(end) => format!("M{}", at(end)),
            Segment::Line(end) => format!("L{}", at(end)),
            Segment::Curve(one, two, end) => format!("C{} {} {}", at(one), at(two), at(end)),
            Segment::Close => "Z".to_owned(),
        })
        .collect()
}

fn rule_name(rule: FillRule) -> &'static str {
    match rule {
        FillRule::NonZero => "nonzero",
        FillRule::EvenOdd => "evenodd",
    }
}

#[derive(Clone, Copy)]
struct Scope {
    to_page: [f64; 6],
    open_elements: usize,
}

struct Svg {
    text: String,
    ink: Ink,
    ids: usize,
    scope: Scope,
    outer: Vec<Scope>,
}

impl Svg {
    fn new_id(&mut self) -> usize {
        self.ids += 1;
        self.ids
    }

    fn close(&mut self) {
        self.text
            .push_str(&"</g>\n".repeat(self.scope.open_elements));
    }

    fn items(&mut self, items: &[DisplayItem]) -> Result {
        items.iter().try_for_each(|item| self.item(item))
    }

    fn item(&mut self, item: &DisplayItem) -> Result {
        match item {
            DisplayItem::Text(run) => self.run(run),
            DisplayItem::Special { .. } | DisplayItem::Literal { .. } => Ok(()),
            DisplayItem::Graphic(graphic) => self.graphic(graphic),
            DisplayItem::Image {
                image,
                at,
                width,
                height,
            } => {
                if image.kind == ImageKind::Pdf {
                    return self.rectangle(*at, *width, *height, "fill=\"silver\"");
                }
                let [x, y, width, height] = [at.x, at.y - *height, *width, *height].map(points);
                writeln!(
                    self.text,
                    "<image href=\"{}\" x=\"{x}\" y=\"{y}\" width=\"{width}\" \
                     height=\"{height}\" preserveAspectRatio=\"none\"/>",
                    image.path
                )
            }
            DisplayItem::Form { form, at } => {
                let black = Ink {
                    color: Color::Gray(0.0),
                    opacity: 1.0,
                };
                let ink = std::mem::replace(&mut self.ink, black);
                let (x, y) = (points(at.x), points(at.y));
                writeln!(self.text, "<g transform=\"translate({x} {y})\">")?;
                self.items(&form.items)?;
                self.ink = ink;
                writeln!(self.text, "</g>")
            }
        }
    }

    fn run(&mut self, run: &TextRun) -> Result {
        let (y, size) = (points(run.baseline), points(run.font.size) / 1000.0);
        let (name, ink) = (&run.font.name, inked("fill", self.ink));
        run.glyphs.iter().try_for_each(|glyph| {
            let place = matrix([size, 0.0, 0.0, -size, points(glyph.x), y]);
            let code = glyph.code;
            writeln!(
                self.text,
                "<use href=\"#{name}-{code}\" {ink} transform=\"{place}\"/>"
            )
        })
    }

    fn graphic(&mut self, graphic: &Graphic) -> Result {
        match graphic {
            Graphic::Character {
                character,
                size,
                at,
            } => {
                let (x, y, size) = (points(at.x), points(at.y), points(*size));
                let ink = inked("fill", self.ink);
                let code = u32::from(*character);
                writeln!(
                    self.text,
                    "<text x=\"{x}\" y=\"{y}\" font-size=\"{size}\" {ink}>&#{code};</text>"
                )
            }
            Graphic::Rule { at, width, height } => {
                let ink = inked("fill", self.ink);
                self.rectangle(*at, *width, *height, &ink)
            }
            Graphic::Ink(ink) => {
                self.ink = *ink;
                Ok(())
            }
            Graphic::Save => {
                self.outer.push(self.scope);
                self.scope.open_elements = 0;
                Ok(())
            }
            Graphic::Restore => {
                self.close();
                self.scope = self.outer.pop().unwrap_or(self.scope);
                Ok(())
            }
            Graphic::Transform(map) => {
                let map = in_points(map);
                self.scope.to_page = product(self.scope.to_page, map);
                self.scope.open_elements += 1;
                writeln!(self.text, "<g transform=\"{}\">", matrix(map))
            }
            Graphic::Clip { path, rule } => {
                let (id, path, rule) = (self.new_id(), data(path), rule_name(*rule));
                self.scope.open_elements += 1;
                writeln!(
                    self.text,
                    "<clipPath id=\"i{id}\"><path d=\"{path}\" clip-rule=\"{rule}\"/></clipPath>\
                     <g clip-path=\"url(#i{id})\">"
                )
            }
            Graphic::Drawing(drawing) => self.drawing(drawing),
            Graphic::Shading(shading) => self.shading(shading),
        }
    }

    fn rectangle(&mut self, at: Point, width: Scaled, height: Scaled, style: &str) -> Result {
        let [x, y, width, height] = [at.x, at.y, width, height].map(points);
        let y = y - height;
        writeln!(
            self.text,
            "<rect x=\"{x}\" y=\"{y}\" width=\"{width}\" height=\"{height}\" {style}/>"
        )
    }

    fn drawing(&mut self, drawing: &Drawing) -> Result {
        let fill = match &drawing.fill {
            None => "fill=\"none\"".to_owned(),
            Some(fill) => {
                let paint = match &fill.paint {
                    Paint::Ink(ink) => inked("fill", *ink),
                    Paint::Resource(_) => "fill=\"silver\"".to_owned(),
                    Paint::Tiles { tiles, opacity } => {
                        let id = self.tiles(tiles)?;
                        format!("fill=\"url(#i{id})\" fill-opacity=\"{opacity}\"")
                    }
                };
                format!("{paint} fill-rule=\"{}\"", rule_name(fill.rule))
            }
        };
        write!(self.text, "<path d=\"{}\" {fill}", data(&drawing.path))?;
        if let Some(stroke) = &drawing.stroke {
            let cap = match stroke.cap {
                LineCap::Butt => "butt",
                LineCap::Round => "round",
                LineCap::Square => "square",
            };
            let join = match stroke.join {
                LineJoin::Miter => "miter",
                LineJoin::Round => "round",
                LineJoin::Bevel => "bevel",
            };
            let lengths = stroke.dash.lengths.iter();
            let dash: Vec<_> = lengths.map(|size| points(*size).to_string()).collect();
            write!(
                self.text,
                " {} stroke-width=\"{}\" stroke-linecap=\"{cap}\" stroke-linejoin=\"{join}\" \
                 stroke-miterlimit=\"{}\" stroke-dasharray=\"{}\" stroke-dashoffset=\"{}\"",
                inked("stroke", stroke.ink),
                points(stroke.width),
                stroke.miter_limit,
                if dash.is_empty() {
                    "none".to_owned()
                } else {
                    dash.join(" ")
                },
                points(stroke.dash.phase),
            )?;
        }
        writeln!(self.text, "/>")
    }

    /// Writes a pattern and returns its number. A tile can be larger than the
    /// step, so the pattern has the parts of the tiles around it.
    fn tiles(&mut self, tiles: &Tiles) -> std::result::Result<usize, std::fmt::Error> {
        let id = self.new_id();
        let [first, last] = tiles.corners.map(|at| [at.x, at.y].map(points));
        let step = [tiles.step.x, tiles.step.y].map(points);
        // The pattern starts at its own point (0, 0), which is the corner of
        // the tile.
        let corner = [1.0, 0.0, 0.0, 1.0, first[0], first[1]];
        let map = product(in_points(&tiles.matrix), corner);
        writeln!(
            self.text,
            "<pattern id=\"i{id}\" patternUnits=\"userSpaceOnUse\" width=\"{}\" height=\"{}\" \
             patternTransform=\"{}\">",
            step[0],
            step[1],
            matrix(product(inverse(self.scope.to_page), map)),
        )?;
        let count = |index: usize| ((last[index] - first[index]) / step[index]).ceil() as i32;
        for (row, column) in
            (1 - count(1)..=0).flat_map(|row| (1 - count(0)..=0).map(move |column| (row, column)))
        {
            let x = f64::from(column) * step[0] - first[0];
            let y = f64::from(row) * step[1] - first[1];
            let outer = std::mem::replace(
                &mut self.scope,
                Scope {
                    to_page: [1.0, 0.0, 0.0, 1.0, x, y],
                    open_elements: 1,
                },
            );
            let ink = self.ink;
            writeln!(self.text, "<g transform=\"translate({x} {y})\">")?;
            tiles
                .items
                .iter()
                .try_for_each(|graphic| self.graphic(graphic))?;
            self.close();
            (self.scope, self.ink) = (outer, ink);
        }
        writeln!(self.text, "</pattern>")?;
        Ok(id)
    }

    fn shading(&mut self, shading: &Shading) -> Result {
        let id = self.new_id();
        let at = |point: Point| (points(point.x), points(point.y));
        let (kind, place) = match shading.gradient {
            Gradient::Linear(start, end) => {
                let ((x1, y1), (x2, y2)) = (at(start), at(end));
                (
                    "linear",
                    format!("x1=\"{x1}\" y1=\"{y1}\" x2=\"{x2}\" y2=\"{y2}\""),
                )
            }
            Gradient::Radial {
                focus,
                center,
                radius,
            } => {
                let ((fx, fy), (x, y), r) = (at(focus), at(center), points(radius));
                (
                    "radial",
                    format!("fx=\"{fx}\" fy=\"{fy}\" cx=\"{x}\" cy=\"{y}\" r=\"{r}\""),
                )
            }
        };
        let units = "gradientUnits=\"userSpaceOnUse\"";
        write!(self.text, "<{kind}Gradient id=\"i{id}\" {units} {place}>")?;
        for (place, stop) in &shading.stops {
            write!(
                self.text,
                "<stop offset=\"{place}\" stop-color=\"{}\"/>",
                color(*stop)
            )?;
        }
        writeln!(self.text, "</{kind}Gradient>")?;
        let style = format!("fill=\"url(#i{id})\" fill-opacity=\"{}\"", shading.opacity);
        self.rectangle(shading.at, shading.width, shading.height, &style)
    }
}

/// Writes a page. A page with no paper has the size `width` and `height`.
pub(crate) fn page_svg(page: &DisplayPage, width: f64, height: f64) -> String {
    let (width, height) = match page.paper {
        Some(paper) => (points(paper.width), points(paper.height)),
        None => (width, height),
    };
    let black = Ink {
        color: Color::Gray(0.0),
        opacity: 1.0,
    };
    let mut svg = Svg {
        text: String::new(),
        ink: black,
        ids: 0,
        scope: Scope {
            to_page: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            open_elements: 0,
        },
        outer: Vec::new(),
    };
    if svg.items(&page.items).is_ok() {
        svg.close();
    }
    let [print_width, print_height] = [width, height].map(|size| size * 72.0 / INCH);
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{print_width}pt\" \
         height=\"{print_height}pt\" viewBox=\"-{INCH} -{INCH} {width} {height}\">\n{}</svg>\n",
        svg.text
    )
}
