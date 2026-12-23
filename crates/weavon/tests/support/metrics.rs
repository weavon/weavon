//! Geometry metrics of one rendered diagram, read from its SVG.
//!
//! The metrics need no access to the layout internals. They count the
//! non-group node shapes, the edge polylines, the proper crossings between
//! two edges, the bends of one edge, the total edge length and the canvas.
//! Two boxes overlap when their intersection has a positive area.

/// The tolerance of a geometric comparison.
const EPSILON: f64 = 1e-6;

/// A box in SVG user units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    fn overlaps(self, other: Rect) -> bool {
        let overlap_x = (self.x + self.width).min(other.x + other.width) - self.x.max(other.x);
        let overlap_y = (self.y + self.height).min(other.y + other.height) - self.y.max(other.y);
        overlap_x > EPSILON && overlap_y > EPSILON
    }

    /// Whether `other` lies inside this box.
    fn contains(self, other: Rect) -> bool {
        self.x <= other.x + EPSILON
            && self.y <= other.y + EPSILON
            && self.x + self.width >= other.x + other.width - EPSILON
            && self.y + self.height >= other.y + other.height - EPSILON
    }

    /// Whether the boxes overlap without one containing the other. A nested
    /// state or an entity box around its rows is not a collision.
    fn collides(self, other: Rect) -> bool {
        self.overlaps(other) && !self.contains(other) && !other.contains(self)
    }
}

/// The metrics of one drawing.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Metrics {
    /// The node, participant and other non-group boxes.
    pub boxes: usize,
    /// The edge polylines.
    pub edges: usize,
    /// The pairs of boxes that overlap without one containing the other.
    pub box_overlaps: usize,
    /// The crossing segment pairs of two different edges.
    pub crossings: usize,
    /// The interior points where an edge changes direction.
    pub bends: usize,
    /// The sum of the segment lengths of all edges.
    pub edge_length: f64,
    /// The canvas width.
    pub width: f64,
    /// The canvas height.
    pub height: f64,
}

/// The geometry of one drawing, in SVG order.
#[derive(Debug, Clone, PartialEq)]
pub struct Geometry {
    pub width: f64,
    pub height: f64,
    pub boxes: Vec<Rect>,
    pub edges: Vec<Vec<(f64, f64)>>,
}

impl Geometry {
    /// The geometry as stable JSON with one decimal place.
    pub fn to_json(&self) -> String {
        let round = |value: f64| (value * 10.0).round() / 10.0;
        let boxes: Vec<[f64; 4]> = self
            .boxes
            .iter()
            .map(|b| [round(b.x), round(b.y), round(b.width), round(b.height)])
            .collect();
        let edges: Vec<Vec<[f64; 2]>> = self
            .edges
            .iter()
            .map(|edge| edge.iter().map(|&(x, y)| [round(x), round(y)]).collect())
            .collect();
        let value = serde_json::json!({
            "width": round(self.width),
            "height": round(self.height),
            "boxes": boxes,
            "edges": edges,
        });
        serde_json::to_string_pretty(&value).expect("geometry JSON")
    }
}

/// Reads the geometry of one SVG drawing.
pub fn geometry(svg: &str) -> Geometry {
    let svg = without_defs(svg);
    Geometry {
        width: number(root(&svg), "width"),
        height: number(root(&svg), "height"),
        boxes: boxes(&svg),
        edges: edges(&svg),
    }
}

/// Computes the metrics of one SVG drawing.
pub fn of(svg: &str) -> Metrics {
    let geometry = geometry(svg);
    let mut metrics = Metrics {
        boxes: geometry.boxes.len(),
        edges: geometry.edges.len(),
        width: geometry.width,
        height: geometry.height,
        ..Metrics::default()
    };
    for (index, first) in geometry.boxes.iter().enumerate() {
        for second in geometry.boxes.iter().skip(index + 1) {
            if first.collides(*second) {
                metrics.box_overlaps += 1;
            }
        }
    }
    for (index, first) in geometry.edges.iter().enumerate() {
        metrics.edge_length += length(first);
        metrics.bends += bends(first);
        for second in geometry.edges.iter().skip(index + 1) {
            metrics.crossings += crossings(first, second);
        }
    }
    metrics
}

/// The attributes of each `<name ...>` element, without the name and `>`.
fn tags<'a>(svg: &'a str, name: &str) -> Vec<&'a str> {
    let open = format!("<{name} ");
    let mut out = Vec::new();
    let mut rest = svg;
    while let Some(index) = rest.find(&open) {
        let after = rest.get(index + open.len()..).unwrap_or_default();
        let Some(end) = after.find('>') else {
            break;
        };
        out.push(after.get(..end).unwrap_or_default());
        rest = after.get(end..).unwrap_or_default();
    }
    out
}

/// The value of one attribute, or `None`.
fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let mut from = 0;
    while let Some(index) = tag.get(from..)?.find(name) {
        let start = from + index;
        let before_ok = start == 0 || tag.as_bytes().get(start - 1) == Some(&b' ');
        let after = tag.get(start + name.len()..)?;
        if before_ok && let Some(rest) = after.strip_prefix("=\"") {
            let end = rest.find('"')?;
            return rest.get(..end);
        }
        from = start + name.len();
    }
    None
}

/// The value of one numeric attribute, or 0.
fn number(tag: &str, name: &str) -> f64 {
    attribute(tag, name)
        .and_then(|value| value.parse().ok())
        .unwrap_or(0.0)
}

/// The root `<svg>` attributes.
fn root(svg: &str) -> &str {
    tags(svg, "svg").into_iter().next().unwrap_or_default()
}

/// The SVG without its `<defs>` sections, so markers are not counted.
fn without_defs(svg: &str) -> String {
    let mut out = String::with_capacity(svg.len());
    let mut rest = svg;
    while let Some(start) = rest.find("<defs>") {
        out.push_str(rest.get(..start).unwrap_or_default());
        let after = rest.get(start..).unwrap_or_default();
        match after.find("</defs>") {
            Some(end) => rest = after.get(end + "</defs>".len()..).unwrap_or_default(),
            None => rest = "",
        }
    }
    out.push_str(rest);
    out
}

/// The non-group node shapes as boxes.
///
/// A rounded white box whose radius reaches half its height is an edge label
/// pill, not a node, so it is left out.
fn boxes(svg: &str) -> Vec<Rect> {
    let mut out = Vec::new();
    for tag in tags(svg, "rect") {
        let fill = attribute(tag, "fill").unwrap_or_default();
        if fill == "#f8f8f8" {
            continue;
        }
        let rect = Rect {
            x: number(tag, "x"),
            y: number(tag, "y"),
            width: number(tag, "width"),
            height: number(tag, "height"),
        };
        let pill = fill == "#ffffff" && number(tag, "rx") >= rect.height / 2.0 - EPSILON;
        if rect.width > 0.0 && rect.height > 0.0 && !pill {
            out.push(rect);
        }
    }
    for tag in tags(svg, "circle") {
        let radius = number(tag, "r");
        out.push(Rect {
            x: number(tag, "cx") - radius,
            y: number(tag, "cy") - radius,
            width: 2.0 * radius,
            height: 2.0 * radius,
        });
    }
    for tag in tags(svg, "ellipse") {
        let (rx, ry) = (number(tag, "rx"), number(tag, "ry"));
        out.push(Rect {
            x: number(tag, "cx") - rx,
            y: number(tag, "cy") - ry,
            width: 2.0 * rx,
            height: 2.0 * ry,
        });
    }
    for tag in tags(svg, "polygon") {
        let points = point_list(attribute(tag, "points").unwrap_or_default());
        if let Some(rect) = bounds(&points) {
            out.push(rect);
        }
    }
    out
}

/// The edge polylines as point lists.
fn edges(svg: &str) -> Vec<Vec<(f64, f64)>> {
    tags(svg, "path")
        .into_iter()
        .filter(|tag| {
            attribute(tag, "fill") == Some("none") && attribute(tag, "stroke-width").is_some()
        })
        .map(path_points)
        .filter(|points| points.len() >= 2)
        .collect()
}

/// The `M` and `L` points of a path.
fn path_points(tag: &str) -> Vec<(f64, f64)> {
    let data = attribute(tag, "d").unwrap_or_default();
    let mut spaced = String::with_capacity(data.len() + 8);
    for c in data.chars() {
        if c.is_ascii_alphabetic() {
            spaced.push(' ');
            spaced.push(c);
            spaced.push(' ');
        } else {
            spaced.push(c);
        }
    }
    let mut points = Vec::new();
    let mut tokens = spaced.split_whitespace();
    while let Some(command) = tokens.next() {
        if command == "M" || command == "L" {
            let x = tokens.next().and_then(|value| value.parse().ok());
            let y = tokens.next().and_then(|value| value.parse().ok());
            if let (Some(x), Some(y)) = (x, y) {
                points.push((x, y));
            }
        } else if command == "Q" {
            // A rounded corner: skip the control point and keep the end.
            let control_x = tokens.next();
            let control_y = tokens.next();
            let x = tokens.next().and_then(|value| value.parse().ok());
            let y = tokens.next().and_then(|value| value.parse().ok());
            if control_x.is_some()
                && control_y.is_some()
                && let (Some(x), Some(y)) = (x, y)
            {
                points.push((x, y));
            }
        }
    }
    points
}

/// The points of a `x,y x,y` list.
fn point_list(data: &str) -> Vec<(f64, f64)> {
    data.split_whitespace()
        .filter_map(|pair| {
            let (x, y) = pair.split_once(',')?;
            Some((x.parse().ok()?, y.parse().ok()?))
        })
        .collect()
}

/// The bounding box of a point list.
fn bounds(points: &[(f64, f64)]) -> Option<Rect> {
    let first = *points.first()?;
    let mut min = first;
    let mut max = first;
    for &(x, y) in points {
        min = (min.0.min(x), min.1.min(y));
        max = (max.0.max(x), max.1.max(y));
    }
    Some(Rect {
        x: min.0,
        y: min.1,
        width: max.0 - min.0,
        height: max.1 - min.1,
    })
}

/// The total length of a polyline.
fn length(points: &[(f64, f64)]) -> f64 {
    points
        .windows(2)
        .map(|pair| {
            let (a, b) = (pair[0], pair[1]);
            ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt()
        })
        .sum()
}

/// The number of interior points where the direction changes.
fn bends(points: &[(f64, f64)]) -> usize {
    points
        .windows(3)
        .filter(|window| {
            let (a, b, c) = (window[0], window[1], window[2]);
            ((b.0 - a.0) * (c.1 - b.1) - (b.1 - a.1) * (c.0 - b.0)).abs() > EPSILON
        })
        .count()
}

/// The number of properly crossing segment pairs of two polylines.
fn crossings(first: &[(f64, f64)], second: &[(f64, f64)]) -> usize {
    let mut count = 0;
    for a in first.windows(2) {
        for b in second.windows(2) {
            if segments_cross(a[0], a[1], b[0], b[1]) {
                count += 1;
            }
        }
    }
    count
}

/// Whether two segments cross at an interior point of both.
fn segments_cross(a: (f64, f64), b: (f64, f64), c: (f64, f64), d: (f64, f64)) -> bool {
    if same(a, c) || same(a, d) || same(b, c) || same(b, d) {
        return false;
    }
    let o1 = orientation(a, b, c);
    let o2 = orientation(a, b, d);
    let o3 = orientation(c, d, a);
    let o4 = orientation(c, d, b);
    ((o1 > EPSILON && o2 < -EPSILON) || (o1 < -EPSILON && o2 > EPSILON))
        && ((o3 > EPSILON && o4 < -EPSILON) || (o3 < -EPSILON && o4 > EPSILON))
}

/// The cross product of `ab` and `ac`.
fn orientation(a: (f64, f64), b: (f64, f64), c: (f64, f64)) -> f64 {
    (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)
}

/// Whether two points are the same within the tolerance.
fn same(a: (f64, f64), b: (f64, f64)) -> bool {
    (a.0 - b.0).abs() < EPSILON && (a.1 - b.1).abs() < EPSILON
}
