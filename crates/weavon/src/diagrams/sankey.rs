//! Mermaid `sankey` diagrams.

use std::collections::HashMap;

use weavon_ast::SortCold as _;

use super::chart::{Chart, NO_BORDER, number, series_color, text_size, value_text, wrap};
use super::graph::check_label;
use super::svg::{Anchor, Paint, TextPaint, push_command};

const NODE_WIDTH: f64 = 14.0;
const COLUMN_GAP: f64 = 170.0;
const NODE_GAP: f64 = 10.0;
const LABEL_WIDTH: f64 = COLUMN_GAP - 24.0;
const HEIGHT: f64 = 380.0;
const FONT: f64 = 12.0;
/// The number of times that the nodes move toward their neighbours.
const PASSES: usize = 24;

struct Node<'a> {
    name: std::borrow::Cow<'a, str>,
    incoming: Vec<usize>,
    outgoing: Vec<usize>,
    /// The larger of the sums of the two sides.
    value: f64,
    column: usize,
    top: f64,
    /// The name and the value.
    label: Vec<String>,
}

impl Node<'_> {
    /// The height of the node in the drawing.
    fn size(&self, scale: f64) -> f64 {
        (self.value * scale).max(1.0)
    }

    /// How far the label goes beyond the top and the bottom of the node.
    fn beyond(&self, scale: f64) -> f64 {
        ((text_size(&self.label, FONT).1 - self.size(scale)) / 2.0).max(0.0)
    }
}

struct Link {
    from: usize,
    to: usize,
    value: f64,
}

pub(super) fn render_sankey(chart: &Chart<'_>) -> crate::StrResult<String> {
    let (mut nodes, links) = parse(chart)?;
    if links.is_empty() {
        return Err(cold!("the sankey diagram has no flow").into());
    }
    let columns = set_columns(chart, &mut nodes, &links)?;
    let scale = place(chart, &mut nodes, &links, &columns)?;
    draw(chart, &nodes, &links, scale)
}

/// Reads the lines `source,target,value`.
fn parse<'a>(chart: &Chart<'a>) -> crate::StrResult<(Vec<Node<'a>>, Vec<Link>)> {
    let mut nodes: Vec<Node<'a>> = Vec::new();
    let mut ids: HashMap<String, usize> = HashMap::new();
    let mut links: Vec<Link> = Vec::new();
    for &(line, text) in &chart.statements()?.lines {
        chart.budget.step()?;
        let fail = |message: &'static str| crate::StrErr::from(message).at_line(line);
        let fields = super::chart::split_list(text, ',');
        let &[from, to, value] = fields.as_slice() else {
            return Err(fail(cold!("a flow needs a source, a target and a value")));
        };
        let value = number(value)
            .filter(|value| *value >= 0.0)
            .ok_or_else(|| fail(cold!("the value of a flow is not a positive number")))?;
        let mut ends = [0; 2];
        for (end, name) in ends.iter_mut().zip([from, to]) {
            let name = field(name);
            check_label(&name).map_err(|error| error.at_line(line))?;
            *end = match ids.get(name.as_ref()) {
                Some(&index) => index,
                None if nodes.len() >= chart.limits.max_nodes => {
                    return Err(fail(cold!(
                        "the diagram has too many nodes (the node limit)"
                    )));
                }
                None => {
                    ids.insert(name.clone().into_owned(), nodes.len());
                    nodes.push(Node {
                        name,
                        incoming: Vec::new(),
                        outgoing: Vec::new(),
                        value: 0.0,
                        column: 0,
                        top: 0.0,
                        label: Vec::new(),
                    });
                    nodes.len() - 1
                }
            };
        }
        let [from, to] = ends;
        if links.len() >= chart.limits.max_edges {
            return Err(fail(cold!(
                "the diagram has too many flows (the edge limit)"
            )));
        }
        if value > 0.0 {
            nodes[from].outgoing.push(links.len());
            nodes[to].incoming.push(links.len());
            links.push(Link { from, to, value });
        }
    }
    for node in &mut nodes {
        let sum = |list: &[usize]| list.iter().map(|&link| links[link].value).sum::<f64>();
        node.value = sum(&node.incoming).max(sum(&node.outgoing));
        node.label = label(chart, node);
    }
    Ok((nodes, links))
}

/// The name of a node and its value, on one line when there is room.
fn label(chart: &Chart<'_>, node: &Node<'_>) -> Vec<String> {
    let mut lines = wrap(&node.name, LABEL_WIDTH, FONT);
    if chart.source.config.boolean("sankey.showValues") == Some(false) {
        return lines;
    }
    let value = value_text(node.value);
    if let Some(line) = lines.last_mut() {
        let both = weavon_ast::join_text!(&*line, "  ", &value);
        if text_size(std::slice::from_ref(&both), FONT).0 <= LABEL_WIDTH {
            *line = both;
            return lines;
        }
    }
    lines.push(value);
    lines
}

/// A field of a comma-separated line. Two double quotes in a quoted field
/// are one quote.
fn field(text: &str) -> std::borrow::Cow<'_, str> {
    match text.strip_prefix('"').and_then(|t| t.strip_suffix('"')) {
        Some(inner) if inner.contains("\"\"") => inner.replace("\"\"", "\"").into(),
        Some(inner) => inner.into(),
        None => text.into(),
    }
}

/// Puts each node after all its sources, and a node without a target into
/// the last column. Returns the nodes of each column.
fn set_columns(
    chart: &Chart<'_>,
    nodes: &mut [Node<'_>],
    links: &[Link],
) -> crate::StrResult<Vec<Vec<usize>>> {
    let mut waiting: Vec<usize> = nodes.iter().map(|node| node.incoming.len()).collect();
    let mut ready: Vec<usize> = (0..nodes.len()).filter(|&n| waiting[n] == 0).collect();
    let mut done = 0;
    while let Some(&node) = ready.get(done) {
        chart.budget.step()?;
        done += 1;
        for slot in 0..nodes[node].outgoing.len() {
            let to = links[nodes[node].outgoing[slot]].to;
            nodes[to].column = nodes[to].column.max(nodes[node].column + 1);
            waiting[to] -= 1;
            if waiting[to] == 0 {
                ready.push(to);
            }
        }
    }
    if done < nodes.len() {
        return Err(cold!("the flows of the sankey diagram go in a circle").into());
    }
    let last = nodes.iter().map(|node| node.column).max().unwrap_or(0);
    let align = chart.source.config.text("sankey.nodeAlignment");
    let mut columns = vec![Vec::new(); last + 1];
    for (index, node) in nodes.iter_mut().enumerate() {
        if node.outgoing.is_empty() && align != Some("left") {
            node.column = last;
        }
        if node.value > 0.0 {
            columns[node.column].push(index);
        }
    }
    Ok(columns)
}

/// Sets the top of each node. Returns the pixels for one unit of a value.
fn place(
    chart: &Chart<'_>,
    nodes: &mut [Node<'_>],
    links: &[Link],
    columns: &[Vec<usize>],
) -> crate::StrResult<f64> {
    let scale = columns
        .iter()
        .map(|column| {
            let sum: f64 = column.iter().map(|&node| nodes[node].value).sum();
            let gaps = (column.len().max(1) - 1) as f64 * NODE_GAP;
            (HEIGHT - gaps).max(HEIGHT / 2.0) / sum.max(f64::MIN_POSITIVE)
        })
        .fold(f64::INFINITY, f64::min);
    // Many small nodes need more height, because their labels do not shrink.
    let height = columns
        .iter()
        .map(|column| column_height(nodes, column, scale))
        .fold(HEIGHT, f64::max);
    for column in columns {
        let mut top = (height - column_height(nodes, column, scale)) / 2.0;
        for &node in column {
            let node = &mut nodes[node];
            let beyond = node.beyond(scale);
            node.top = top + beyond;
            top = node.top + node.size(scale) + beyond + NODE_GAP;
        }
    }
    for pass in 0..PASSES {
        let forward = pass % 2 == 0;
        let strength = 0.98f64.powi(pass as i32);
        let order: Vec<usize> = if forward {
            (0..columns.len()).collect()
        } else {
            (0..columns.len()).rev().collect()
        };
        for column in order {
            let mut column = columns[column].clone();
            for &index in &column {
                chart.budget.step()?;
                let node = &nodes[index];
                let list = if forward {
                    &node.incoming
                } else {
                    &node.outgoing
                };
                let (mut sum, mut weight) = (0.0, 0.0);
                for &link in list {
                    let link = &links[link];
                    let other = &nodes[if forward { link.from } else { link.to }];
                    sum += (other.top + other.value * scale / 2.0) * link.value;
                    weight += link.value;
                }
                if weight > 0.0 {
                    let wish = sum / weight - node.value * scale / 2.0;
                    nodes[index].top += (wish - nodes[index].top) * strength;
                }
            }
            let middle = |index: usize| nodes[index].top + nodes[index].value * scale / 2.0;
            column.sort_cold_by(|&a, &b| middle(a).total_cmp(&middle(b)).then(a.cmp(&b)));
            settle(nodes, &column, scale, height);
        }
    }
    Ok(scale)
}

/// The height that the nodes of a column and their labels need.
fn column_height(nodes: &[Node<'_>], column: &[usize], scale: f64) -> f64 {
    let sum: f64 = column
        .iter()
        .map(|&node| nodes[node].size(scale) + 2.0 * nodes[node].beyond(scale))
        .sum();
    sum + (column.len().max(1) - 1) as f64 * NODE_GAP
}

/// Moves the nodes of a sorted column apart and into the drawing.
fn settle(nodes: &mut [Node<'_>], column: &[usize], scale: f64, height: f64) {
    let mut free = 0.0;
    for &node in column {
        let node = &mut nodes[node];
        let beyond = node.beyond(scale);
        node.top = node.top.max(free + beyond);
        free = node.top + node.size(scale) + beyond + NODE_GAP;
    }
    let mut limit = height;
    for &node in column.iter().rev() {
        let node = &mut nodes[node];
        let beyond = node.beyond(scale);
        node.top = node.top.min(limit - beyond - node.size(scale));
        limit = node.top - beyond - NODE_GAP;
    }
}

fn draw(
    chart: &Chart<'_>,
    nodes: &[Node<'_>],
    links: &[Link],
    scale: f64,
) -> crate::StrResult<String> {
    let theme = &chart.theme;
    let mut svg = chart.svg();
    let left = |node: &Node<'_>| node.column as f64 * (NODE_WIDTH + COLUMN_GAP);
    // The links of a node leave and arrive in the order of their other ends.
    let mut starts = vec![0.0; links.len()];
    let mut ends = vec![0.0; links.len()];
    for node in nodes {
        chart.budget.step()?;
        for (list, places, out) in [
            (&node.outgoing, &mut starts, true),
            (&node.incoming, &mut ends, false),
        ] {
            let mut list = list.clone();
            let other = |link: usize| {
                let link = &links[link];
                nodes[if out { link.to } else { link.from }].top
            };
            list.sort_cold_by(|&a, &b| other(a).total_cmp(&other(b)).then(a.cmp(&b)));
            let mut top = node.top;
            for link in list {
                places[link] = top;
                top += links[link].value * scale;
            }
        }
    }
    let ribbon = Paint {
        opacity: Some("0.4"),
        ..NO_BORDER
    };
    for (index, link) in links.iter().enumerate() {
        chart.budget.step()?;
        let (x0, x1) = (left(&nodes[link.from]) + NODE_WIDTH, left(&nodes[link.to]));
        let (y0, y1) = (starts[index], ends[index]);
        let size = (link.value * scale).max(0.5);
        let middle = f64::midpoint(x0, x1);
        let mut data = String::new();
        push_command(&mut data, 'M', &[(x0, y0)]);
        push_command(&mut data, 'C', &[(middle, y0), (middle, y1), (x1, y1)]);
        push_command(&mut data, 'L', &[(x1, y1 + size)]);
        let back = [(middle, y1 + size), (middle, y0 + size), (x0, y0 + size)];
        push_command(&mut data, 'C', &back);
        data.push_str(" Z");
        let top = y0.min(y1);
        let bounds = (x0, top, x1 - x0, y0.max(y1) + size - top);
        svg.raw_path(&data, series_color(theme, link.from), ribbon, bounds);
    }
    for (index, node) in nodes.iter().enumerate() {
        chart.budget.step()?;
        if node.value <= 0.0 {
            continue;
        }
        let (x, size) = (left(node), node.size(scale));
        let fill = series_color(theme, index);
        svg.rect_painted(x, node.top, NODE_WIDTH, size, 0.0, fill, NO_BORDER, false);
        let x = x + NODE_WIDTH + 6.0;
        let paint = TextPaint {
            font_size: Some(FONT),
            ..TextPaint::default()
        };
        svg.text_painted(x, node.top + size / 2.0, &node.label, Anchor::Start, paint);
    }
    svg.finish("Sankey diagram")
}
