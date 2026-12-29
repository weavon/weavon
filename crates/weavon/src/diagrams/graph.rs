//! The graph model and the layered layout that Mermaid flowcharts,
//! Graphviz DOT and D2 share.
//!
//! The layout has six steps:
//!
//! 1. A depth-first search in node order marks the back edges, so a cycle
//!    cannot cause an endless loop. The ranking reverses each back edge.
//! 2. Each node gets the length of the longest path to it as its rank.
//! 3. An edge that spans more than one rank gets one virtual point on each
//!    rank between its ends.
//! 4. Sweeps down and up order each rank by the places of the neighbours,
//!    and swaps of two neighbours remove more crossings. Members of one
//!    group stay together.
//! 5. The ranks become rows (`TB`, `BT`) or columns (`LR`, `RL`). Each item
//!    goes as near to its neighbours as the order and the group boxes
//!    permit, so a long edge becomes straight.
//! 6. Mermaid edges turn in channels between ranks. DOT and D2 edges
//!    bend at their virtual points.

mod edge;
mod geometry;
mod layout;
use super::metrics::Metrics;
pub(crate) use edge::{EdgeLabel, End, draw_edge_labels, label_room, node_boxes, route};
pub(crate) use layout::{BoxLayout, Layout, compute_layout};

use std::collections::HashMap;
use weavon_ast::SortCold as _;

use super::budget::Budget;
use super::style::{Property, Style, StyleMap};
use super::svg::{Anchor, Marker, Paint, Stroke, Svg, TextPaint, bold_text_width, label_lines};
use super::theme::Theme;
use layout::{GROUP_TITLE_PAD, node_size};

/// The direction of the ranks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Direction {
    /// Top to bottom.
    #[default]
    TopBottom,
    /// Bottom to top.
    BottomTop,
    /// Left to right.
    LeftRight,
    /// Right to left.
    RightLeft,
}

impl Direction {
    /// Reads `TD`, `TB`, `BT`, `LR` or `RL` (any case).
    pub(crate) fn parse(text: &str) -> Option<Direction> {
        Some(
            weavon_ast::match_name! { text.to_ascii_uppercase().as_str(),
                "TD" | "TB" => Direction::TopBottom,
                "BT" => Direction::BottomTop,
                "LR" => Direction::LeftRight,
                "RL" => Direction::RightLeft,
                _ => return None,
            },
        )
    }

    pub(crate) fn horizontal(self) -> bool {
        matches!(self, Direction::LeftRight | Direction::RightLeft)
    }
}

/// The outline of a node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Shape {
    #[default]
    Box,
    Rounded,
    Stadium,
    Diamond,
    Circle,
    Ellipse,
    Database,
    /// A hexagon.
    Hexagon,
    /// A parallelogram.
    Parallelogram,
    /// A box with two inner vertical lines.
    Subroutine,
    /// A flag with a point on its leading side.
    Asymmetric,
    /// Text with no outline.
    Plain,
}

#[derive(Debug, Clone)]
pub(crate) struct Node {
    pub(crate) label: String,
    pub(crate) shape: Shape,
    /// The size along x in pixels, when the source sets it.
    pub(crate) width: Option<f64>,
    /// The size along y in pixels, when the source sets it.
    pub(crate) height: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Endpoint {
    Node(usize),
    Group(usize),
}

impl Endpoint {
    pub(crate) fn node(self) -> Option<usize> {
        match self {
            Endpoint::Node(index) => Some(index),
            Endpoint::Group(_) => None,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Edge {
    pub(crate) from: Endpoint,
    pub(crate) to: Endpoint,
    pub(crate) label: Option<String>,
    pub(crate) stroke: Stroke,
    /// A marker at the target.
    pub(crate) head: Option<Marker>,
    /// A marker at the source.
    pub(crate) tail: Option<Marker>,
}

#[derive(Debug, Clone)]
pub(crate) struct Group {
    pub(crate) title: String,
    pub(crate) members: Vec<usize>,
    /// The nesting depth: 0 for a group at the top level.
    pub(crate) depth: usize,
}

/// The largest number of groups (or sequence frames) of one diagram.
pub(crate) const MAX_GROUPS: usize = 64;
/// The largest nesting depth of groups (or sequence frames).
pub(crate) const MAX_GROUP_DEPTH: usize = 16;
/// The largest number of characters of one label.
const MAX_LABEL_CHARS: usize = 512;
/// The largest number of lines of one label.
const MAX_LABEL_LINES: usize = 16;
/// The largest number of virtual points for each permitted edge.
const VIRTUAL_POINTS_PER_EDGE: usize = 16;

/// The size limits of one diagram.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Limits {
    /// The largest number of nodes (or participants).
    pub(crate) max_nodes: usize,
    /// The largest number of edges (or sequence events).
    pub(crate) max_edges: usize,
}

impl Limits {
    pub(crate) fn new(max_nodes: usize, max_edges: usize) -> Limits {
        Limits {
            max_nodes,
            max_edges,
        }
    }
}

/// Returns an error for a label with more than 512 characters or more
/// than 16 lines.
pub(crate) fn check_label(label: &str) -> crate::StrResult<()> {
    if label.chars().count() > MAX_LABEL_CHARS {
        return Err(weavon_ast::join_text!(
            "a label has more than ",
            MAX_LABEL_CHARS,
            " characters (the label limit)"
        )
        .into());
    }
    if label_lines(label).len() > MAX_LABEL_LINES {
        return Err(weavon_ast::join_text!(
            "a label has more than ",
            MAX_LABEL_LINES,
            " lines (the label limit)"
        )
        .into());
    }
    Ok(())
}

/// Returns a group or frame title on one line: each run of white space,
/// also a new line, becomes one space.
pub(crate) fn one_line(title: &str) -> String {
    title.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A graph with limits on its size.
#[derive(Debug, Clone)]
pub(crate) struct Graph {
    pub(crate) direction: Direction,
    pub(crate) nodes: Vec<Node>,
    ids: HashMap<String, usize>,
    group_ids: HashMap<String, usize>,
    pub(crate) edges: Vec<Edge>,
    pub(crate) groups: Vec<Group>,
    limits: Limits,
    /// The default shape of a new node.
    pub(crate) default_shape: Shape,
    pub(crate) accessible_name: Option<String>,
    pub(crate) styles: StyleMap,
}

impl Graph {
    pub(crate) fn new(limits: Limits) -> Graph {
        Graph {
            direction: Direction::default(),
            nodes: Vec::new(),
            ids: HashMap::new(),
            group_ids: HashMap::new(),
            edges: Vec::new(),
            groups: Vec::new(),
            limits,
            default_shape: Shape::Box,
            accessible_name: None,
            styles: StyleMap::default(),
        }
    }

    /// Returns the node with the identifier, and makes it when it is new.
    /// A new node gets the identifier as its label.
    pub(crate) fn node(&mut self, id: &str) -> crate::StrResult<usize> {
        if let Some(&index) = self.ids.get(id) {
            return Ok(index);
        }
        if self.nodes.len() >= self.limits.max_nodes {
            return Err(weavon_ast::join_text!(
                "the diagram has more than ",
                self.limits.max_nodes,
                " nodes (the node limit)"
            )
            .into());
        }
        let index = self.nodes.len();
        self.nodes.push(Node {
            label: id.to_owned(),
            shape: self.default_shape,
            width: None,
            height: None,
        });
        self.ids.insert(id.to_owned(), index);
        Ok(index)
    }

    /// Returns the identifier of a node.
    pub(crate) fn id_of(&self, node: usize) -> Option<&str> {
        self.ids
            .iter()
            .find(|(_, index)| **index == node)
            .map(|(id, _)| id.as_str())
    }

    /// Returns the node with the identifier, if it exists.
    pub(crate) fn find(&self, id: &str) -> Option<usize> {
        self.ids.get(id).copied()
    }

    /// Adds an edge.
    pub(crate) fn edge(&mut self, edge: Edge) -> crate::StrResult<()> {
        if self.edges.len() >= self.limits.max_edges {
            return Err(weavon_ast::join_text!(
                "the diagram has more than ",
                self.limits.max_edges,
                " edges (the edge limit)"
            )
            .into());
        }
        self.edges.push(edge);
        Ok(())
    }

    /// Adds a group and returns its index. A diagram has at most 64
    /// groups, nested at most 16 deep.
    pub(crate) fn group(
        &mut self,
        id: Option<&str>,
        title: String,
        depth: usize,
    ) -> crate::StrResult<usize> {
        if self.groups.len() >= MAX_GROUPS {
            return Err(weavon_ast::join_text!(
                "the diagram has more than ",
                MAX_GROUPS,
                " groups (the group limit)"
            )
            .into());
        }
        if depth >= MAX_GROUP_DEPTH {
            return Err(weavon_ast::join_text!(
                "the groups are nested more than ",
                MAX_GROUP_DEPTH,
                " deep (the group limit)"
            )
            .into());
        }
        self.groups.push(Group {
            title,
            members: Vec::new(),
            depth,
        });
        let index = self.groups.len() - 1;
        if let Some(id) = id {
            self.group_ids.insert(id.to_owned(), index);
        }
        Ok(index)
    }

    pub(crate) fn group_named(&self, id: &str) -> Option<usize> {
        self.group_ids.get(id).copied()
    }

    /// Adds a node to each open group. When a group that is not open already
    /// holds the node, the node joins no new group, so the groups of a node
    /// nest.
    pub(crate) fn place_in_groups(&mut self, groups: &[usize], node: usize) {
        if self
            .groups
            .iter()
            .enumerate()
            .any(|(index, group)| group.members.contains(&node) && !groups.contains(&index))
        {
            return;
        }
        for &group in groups {
            self.add_member(group, node);
        }
    }

    /// Adds a node to a group, once.
    pub(crate) fn add_member(&mut self, group: usize, node: usize) {
        if let Some(group) = self.groups.get_mut(group)
            && !group.members.contains(&node)
        {
            group.members.push(node);
        }
    }
}

/// Lays out the graph and returns the SVG text. `ids` starts the marker
/// identifiers.
pub(crate) fn render(
    graph: &Graph,
    title: &str,
    ids: &str,
    theme: &Theme,
    metrics: &Metrics,
    budget: &Budget,
) -> crate::StrResult<String> {
    let sizes: Vec<(f64, f64)> = graph
        .nodes
        .iter()
        .map(|node| node_size(node, metrics))
        .collect();
    let styles = graph.styles.resolve(&graph.ids, graph.nodes.len());
    let svg = render_with(
        graph,
        &sizes,
        (ids, theme),
        metrics,
        budget,
        &mut |svg, node| {
            draw_node(svg, &graph.nodes[node.index], &styles[node.index], node);
        },
    )?;
    match &graph.accessible_name {
        Some(name) => svg.finish(&one_line(name)),
        None => svg.finish(title),
    }
}

#[derive(Clone, Copy)]
pub(crate) struct NodeBox {
    pub(crate) index: usize,
    pub(crate) center: (f64, f64),
    pub(crate) size: (f64, f64),
}

pub(super) struct Drawing {
    pub(super) layout: BoxLayout,
    pub(super) boxes: Vec<layout::Rect>,
    pub(super) routes: Vec<Vec<(f64, f64)>>,
}

pub(super) struct Connections<'a> {
    pub(super) pairs: Vec<(Endpoint, Endpoint)>,
    pub(super) labels: Vec<Option<&'a str>>,
    pub(super) end_room: f64,
}

impl<'a> Connections<'a> {
    pub(super) fn new(count: usize) -> Self {
        Self {
            pairs: Vec::with_capacity(count),
            labels: Vec::with_capacity(count),
            end_room: 0.0,
        }
    }

    pub(super) fn push(&mut self, from: Endpoint, to: Endpoint, label: Option<&'a str>) {
        self.pairs.push((from, to));
        self.labels.push(label);
    }
}

impl Layout<'_> {
    pub(super) fn connect(
        self,
        sizes: &[(f64, f64)],
        edges: Connections<'_>,
        groups: &[Group],
        nodes: Option<&[Node]>,
        limits: Limits,
        budget: &Budget,
    ) -> crate::StrResult<Drawing> {
        let room =
            label_room(&edges.labels, self.metrics.drawing.orthogonal_edges).max(edges.end_room);
        let layout = compute_layout(self, sizes, &edges.pairs, groups, room, limits, budget)?;
        let boxes = node_boxes(&layout.node_center, sizes);
        let end = |endpoint| match endpoint {
            Endpoint::Node(i) => {
                let shape = match nodes {
                    Some(nodes) => nodes.get(i)?.shape,
                    None => Shape::Box,
                };
                layout.node_end(i, sizes, shape)
            }
            Endpoint::Group(i) => layout.group_end(i),
        };
        let routes = route(
            self,
            &edges.pairs,
            &layout.edge_middle,
            &end,
            &edges.labels,
            &boxes,
            budget,
        )?;
        Ok(Drawing {
            layout,
            boxes,
            routes,
        })
    }
}

/// Lays out the graph with nodes of `sizes` and draws it. `draw` draws one
/// node.
///
/// A label over the label limit, more than 16 virtual points for each
/// permitted edge and a drawing over the size limit of [`Svg::finish`]
/// give an error.
pub(crate) fn render_with(
    graph: &Graph,
    sizes: &[(f64, f64)],
    (ids, theme): (&str, &Theme),
    metrics: &Metrics,
    budget: &Budget,
    draw: &mut dyn FnMut(&mut Svg, NodeBox),
) -> crate::StrResult<Svg> {
    let validate = |label: &str| {
        budget.step()?;
        check_label(label)
    };
    for node in &graph.nodes {
        validate(&node.label)?;
    }
    let mut edges = Connections::new(graph.edges.len());
    for edge in &graph.edges {
        if let Some(label) = &edge.label {
            validate(label)?;
        }
        edges.push(edge.from, edge.to, edge.label.as_deref());
    }
    for group in &graph.groups {
        validate(&group.title)?;
    }
    if let Some(name) = &graph.accessible_name {
        validate(name)?;
    }
    let options = Layout {
        direction: graph.direction,
        metrics,
    };
    let Drawing {
        layout,
        boxes,
        routes,
    } = options.connect(
        sizes,
        edges,
        &graph.groups,
        Some(&graph.nodes),
        graph.limits,
        budget,
    )?;
    let mut svg = Svg::with_metrics(ids, *theme, metrics);
    let mut titles = Vec::new();
    for &index in &layout.group_order {
        if let Some((x0, y0, x1, y1)) = layout.group_boxes.get(index).copied().flatten() {
            let (group_fill, group_stroke) = match theme.neo_color(index) {
                Some((fill, stroke)) => (fill, stroke),
                None => (theme.group_fill, theme.group_stroke),
            };
            svg.rect_styled(
                x0,
                y0,
                x1 - x0,
                y1 - y0,
                6.0,
                group_fill,
                group_stroke,
                true,
            );
            let text = one_line(&graph.groups[index].title);
            if !text.is_empty() {
                let (x, y) = (x0 + GROUP_TITLE_PAD, y0 + 4.0);
                titles.push(GroupTitle {
                    area: (
                        x,
                        y,
                        x + bold_text_width(&text),
                        y + metrics.drawing.line_height,
                    ),
                    text,
                    fill: group_fill,
                    crossed: false,
                });
            }
        }
    }
    let bridges = if metrics.drawing.orthogonal_edges {
        let mut bridges = geometry::analyze(&routes, false, budget)?.bridges;
        for crossings in &mut bridges {
            crossings.sort_cold_by(|a, b| a.0.total_cmp(&b.0));
        }
        bridges
    } else {
        Vec::new()
    };
    let mut labels = Vec::new();
    for (index, (edge, points)) in graph.edges.iter().zip(&routes).enumerate() {
        budget.step()?;
        if points.is_empty() {
            continue;
        }
        let style = graph.styles.edge(index);
        let paint = Paint {
            stroke: style.get(Property::Stroke),
            stroke_width: style.get(Property::StrokeWidth),
            dasharray: style.get(Property::Dasharray),
            opacity: style.get(Property::Opacity),
        };
        for pair in points.windows(2) {
            for title in &mut titles {
                title.crossed |= edge::enters(pair[0], pair[1], &title.area);
            }
        }
        svg.graph_edge(
            points,
            bridges.get(index).map_or(&[], Vec::as_slice),
            paint,
            edge.stroke,
            (edge.tail, edge.head),
        );
        if let Some(label) = &edge.label {
            labels.push(EdgeLabel {
                route: index,
                label: label.as_str(),
            });
        }
    }
    let mut obstacles = boxes;
    for title in titles {
        obstacles.push(title.area);
        let (x, y, right, bottom) = title.area;
        if title.crossed {
            let (width, height) = (right - x, bottom - y);
            svg.rect_painted(
                x,
                y,
                width,
                height,
                0.0,
                title.fill,
                Paint {
                    stroke: Some("none"),
                    ..Paint::default()
                },
                false,
            );
        }
        svg.text(x, (y + bottom) / 2.0, &[title.text], Anchor::Start, true);
    }
    for (index, (&center, &size)) in layout.node_center.iter().zip(sizes).enumerate() {
        budget.step()?;
        draw(
            &mut svg,
            NodeBox {
                index,
                center,
                size,
            },
        );
    }
    draw_edge_labels(
        &mut svg,
        labels,
        &obstacles,
        &layout.group_boxes,
        &routes,
        graph.direction,
        budget,
    )?;
    Ok(svg)
}

struct GroupTitle {
    text: String,
    area: layout::Rect,
    fill: &'static str,
    /// Whether an edge goes through the title.
    crossed: bool,
}

fn draw_node(svg: &mut Svg, node: &Node, style: &Style, place: NodeBox) {
    let (x, y) = place.center;
    let (width, height) = place.size;
    let theme = svg.theme();
    let fill = style.get(Property::Fill).unwrap_or(theme.node_fill);
    let paint = Paint {
        stroke: style.get(Property::Stroke),
        stroke_width: style.get(Property::StrokeWidth),
        dasharray: style.get(Property::Dasharray),
        opacity: style.get(Property::Opacity),
    };
    let (left, top) = (x - width / 2.0, y - height / 2.0);
    match node.shape {
        Shape::Box => svg.rect_painted(left, top, width, height, 0.0, fill, paint, false),
        Shape::Rounded => svg.rect_painted(left, top, width, height, 8.0, fill, paint, false),
        Shape::Stadium => {
            svg.rect_painted(left, top, width, height, height / 2.0, fill, paint, false);
        }
        Shape::Plain => {}
        Shape::Diamond => svg.polygon_painted(
            &[(x, top), (left + width, y), (x, top + height), (left, y)],
            fill,
            paint,
        ),
        Shape::Circle | Shape::Ellipse => {
            svg.ellipse_painted(x, y, width / 2.0, height / 2.0, fill, paint);
        }
        Shape::Hexagon => {
            let slant = 12.0;
            svg.polygon_painted(
                &[
                    (left + slant, top),
                    (left + width - slant, top),
                    (left + width, y),
                    (left + width - slant, top + height),
                    (left + slant, top + height),
                    (left, y),
                ],
                fill,
                paint,
            );
        }
        Shape::Parallelogram => {
            let slant = 12.0;
            svg.polygon_painted(
                &[
                    (left + slant, top),
                    (left + width, top),
                    (left + width - slant, top + height),
                    (left, top + height),
                ],
                fill,
                paint,
            );
        }
        Shape::Subroutine => {
            svg.rect_painted(left, top, width, height, 0.0, fill, paint, false);
            svg.line((left + 6.0, top), (left + 6.0, top + height), false);
            svg.line(
                (left + width - 6.0, top),
                (left + width - 6.0, top + height),
                false,
            );
        }
        Shape::Asymmetric => {
            let notch = 10.0;
            svg.polygon_painted(
                &[
                    (left + notch, top),
                    (left + width, top),
                    (left + width, top + height),
                    (left + notch, top + height),
                    (left, y),
                ],
                fill,
                paint,
            );
        }
        Shape::Database => {
            draw_cylinder(svg, (left, top, width, height), 6.0, fill, paint);
        }
    }
    let lines = label_lines(&node.label);
    let offset = if node.shape == Shape::Database {
        4.0
    } else {
        0.0
    };
    let bold = match style.get(Property::FontWeight) {
        Some("bold") => true,
        Some(weight) => weight.parse::<u32>().is_ok_and(|weight| weight >= 600),
        None => false,
    };
    let text = TextPaint {
        fill: style.get(Property::Color),
        font_size: style
            .get(Property::FontSize)
            .and_then(|size| size.parse().ok()),
        bold,
        italic: style.get(Property::FontStyle) == Some("italic"),
        opacity: style.get(Property::Opacity),
        ..TextPaint::default()
    };
    svg.text_painted(x, y + offset, &lines, Anchor::Middle, text);
}

/// Draws an upright cylinder. `rim` is the half height of its end ellipses.
pub(super) fn draw_cylinder(
    svg: &mut Svg,
    (left, top, width, height): (f64, f64, f64, f64),
    rim: f64,
    fill: &str,
    paint: Paint<'_>,
) {
    let mut data = String::with_capacity(96);
    let mut push_pt = |cmd: &str, px: f64, py: f64| {
        data.push_str(cmd);
        super::svg::push_num(&mut data, px);
        data.push(' ');
        super::svg::push_num(&mut data, py);
    };
    let (right, middle) = (left + width, width / 2.0);
    let (upper, lower) = (top + rim, top + height - rim);
    push_pt("M", left, upper);
    push_pt(" A", middle, rim);
    push_pt(" 0 0 1 ", right, upper);
    push_pt(" L", right, lower);
    push_pt(" A", middle, rim);
    push_pt(" 0 0 1 ", left, lower);
    push_pt(" Z M", left, upper);
    push_pt(" A", middle, rim);
    push_pt(" 0 0 0 ", right, upper);
    svg.raw_path(&data, fill, paint, (left, top, width, height));
}
