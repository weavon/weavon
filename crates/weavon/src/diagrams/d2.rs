//! The parser of a basic subset of D2.
//!
//! It reads `direction`, node labels (`a: Label`), shapes (`a.shape:
//! circle` and `shape: circle` in a block), connections with labels and
//! chains (`a -> b -> c: label`, `<-`, `<->`, `--`), containers (`c: Title
//! { ... }`) and dotted paths (`c.a -> c.b`). Style keys have no effect on
//! the layout, so the parser skips them.

use std::collections::HashMap;
use weavon_ast::SortCold as _;

use super::graph::{Direction, Edge, Graph, Limits, Shape};
use super::svg::{Marker, Stroke};

/// The largest nesting depth of blocks.
const MAX_DEPTH: usize = 32;

/// The connection operators, the longest first: text, head, tail.
const ARROWS: &[(&str, bool, bool)] = &[
    ("<->", true, true),
    ("->", true, false),
    ("<-", false, true),
    ("--", false, false),
];

/// One open block: its path and whether it is a container.
struct Block {
    path: String,
    /// `true` when the block is the property block of a connection.
    edge: bool,
}

struct Parser {
    graph: Graph,
    /// The groups by container path.
    groups: HashMap<String, usize>,
    /// Labels of containers that a statement set.
    labels: HashMap<String, String>,
    /// Shapes and labels of nodes that are not made yet: a block owner
    /// becomes a node only when it has no children.
    pending: Vec<(String, Option<String>, Option<Shape>)>,
}

pub(crate) fn parse_d2(source: &str, limits: Limits) -> crate::StrResult<Graph> {
    let mut parser = Parser {
        graph: Graph::new(limits),
        groups: HashMap::new(),
        labels: HashMap::new(),
        pending: Vec::new(),
    };
    let mut stack: Vec<Block> = Vec::new();
    // The owner paths of the blocks with children.
    let mut containers: Vec<String> = Vec::new();
    for (index, raw) in source.lines().enumerate() {
        let line_number = index + 1;
        let line = strip_comment(raw).trim();
        if line.is_empty() {
            continue;
        }
        let fail = |message: crate::StrErr| message.at_line(line_number);
        if line == "}" {
            let block = stack.pop().ok_or_else(|| fail("a '}' has no '{'".into()))?;
            if !block.edge && !containers.contains(&block.path) {
                parser.make_pending(&block.path)?;
            }
            continue;
        }
        if stack.last().is_some_and(|block| block.edge) {
            // The properties of a connection have no effect.
            if line.ends_with('{') {
                stack.push(Block {
                    path: String::new(),
                    edge: true,
                });
            }
            continue;
        }
        let prefix = stack
            .last()
            .map(|block| block.path.clone())
            .unwrap_or_default();
        let (statement, opens) = match line.strip_suffix('{') {
            Some(rest) => (rest.trim(), true),
            None => (line, false),
        };
        if opens && stack.len() >= MAX_DEPTH {
            return Err(fail("the blocks are nested too deeply".into()));
        }
        let (keys, value) = split_value(statement);
        if let Some(arrows) = find_arrows(keys) {
            parser
                .connection(&prefix, keys, &arrows, value)
                .map_err(fail)?;
            if !prefix.is_empty() && !containers.contains(&prefix) {
                containers.push(prefix.clone());
            }
            if opens {
                stack.push(Block {
                    path: String::new(),
                    edge: true,
                });
            }
            continue;
        }
        let key = unquote(keys.trim());
        if key == "direction" {
            let direction = match value.map(unquote).as_deref() {
                Some("right") => Direction::LeftRight,
                Some("left") => Direction::RightLeft,
                Some("up") => Direction::BottomTop,
                _ => Direction::TopBottom,
            };
            // D2 sets the direction of each container. The engine has one
            // direction for the whole drawing, so a direction inside a
            // container is read and dropped, and it never becomes a node.
            if prefix.is_empty() {
                parser.graph.direction = direction;
            }
            continue;
        }
        if key == "shape" && !prefix.is_empty() {
            parser.set_shape(&prefix, value.map(unquote).unwrap_or_default().as_str());
            continue;
        }
        if key == "label" && !prefix.is_empty() {
            parser.set_label(&prefix, value.map(unquote).unwrap_or_default());
            continue;
        }
        if is_property(&key) {
            if opens {
                stack.push(Block {
                    path: String::new(),
                    edge: true,
                });
            }
            continue;
        }
        if key.split('.').any(|segment| segment == "style") {
            if opens {
                stack.push(Block {
                    path: String::new(),
                    edge: true,
                });
            }
            continue;
        }
        let path = join(&prefix, &key);
        if let Some(last) = path.rsplit('.').next()
            && is_property(last)
            && let Some(owner) = path.rsplit_once('.').map(|(owner, _)| owner.to_owned())
        {
            match last {
                "shape" => {
                    parser.set_shape(&owner, value.map(unquote).unwrap_or_default().as_str())
                }
                "label" => parser.set_label(&owner, value.map(unquote).unwrap_or_default()),
                _ => {}
            }
            continue;
        }
        if !prefix.is_empty() && !containers.contains(&prefix) {
            containers.push(prefix.clone());
        }
        if let Some(label) = value.filter(|text| !text.is_empty()) {
            parser.set_label(&path, unquote(label));
        }
        if opens {
            stack.push(Block { path, edge: false });
        } else {
            parser.make_pending(&path)?;
        }
    }
    if !stack.is_empty() {
        return Err("a '{' has no closing '}'".into());
    }
    // Containers become groups; their members are the nodes under the path.
    // A dotted path (`cloud.a`) also names a container.
    containers.extend(parser.groups.keys().cloned());
    containers.sort_cold();
    containers.dedup();
    for path in &containers {
        parser.container(path)?;
    }
    let paths: Vec<String> = parser.groups.keys().cloned().collect();
    for path in paths {
        let title = parser
            .labels
            .get(&path)
            .cloned()
            .unwrap_or_else(|| last_segment(&path).to_owned());
        if let Some(&group) = parser.groups.get(&path)
            && let Some(group) = parser.graph.groups.get_mut(group)
        {
            group.title = title;
        }
    }
    Ok(parser.graph)
}

impl Parser {
    fn set_label(&mut self, path: &str, label: String) {
        self.labels.insert(path.to_owned(), label.clone());
        match self.graph.find(path) {
            Some(node) => {
                if let Some(node) = self.graph.nodes.get_mut(node) {
                    node.label = label;
                }
            }
            None => {
                if let Some(entry) = self.pending.iter_mut().find(|(k, _, _)| k == path) {
                    entry.1 = Some(label);
                } else {
                    self.pending.push((path.to_owned(), Some(label), None));
                }
            }
        }
    }

    fn set_shape(&mut self, path: &str, name: &str) {
        let shape = shape(name);
        match self.graph.find(path) {
            Some(node) => {
                if let Some(node) = self.graph.nodes.get_mut(node) {
                    node.shape = shape;
                }
            }
            None => {
                if let Some(entry) = self.pending.iter_mut().find(|(k, _, _)| k == path) {
                    entry.2 = Some(shape);
                } else {
                    self.pending.push((path.to_owned(), None, Some(shape)));
                }
            }
        }
    }

    /// Makes the node for a path, with its pending label and shape.
    fn make_pending(&mut self, path: &str) -> crate::StrResult<usize> {
        let is_new = self.graph.find(path).is_none();
        let node = self.graph.node(path)?;
        if is_new {
            let (label, shape) = self
                .pending
                .iter()
                .position(|(k, _, _)| k == path)
                .map(|idx| {
                    let (_, l, s) = self.pending.swap_remove(idx);
                    (l, s)
                })
                .unwrap_or_default();
            if let Some(target) = self.graph.nodes.get_mut(node) {
                target.label = label
                    .or_else(|| self.labels.get(path).cloned())
                    .unwrap_or_else(|| last_segment(path).to_owned());
                if let Some(shape) = shape {
                    target.shape = shape;
                }
            }
        }
        Ok(node)
    }

    fn container(&mut self, path: &str) -> crate::StrResult<()> {
        let depth = path.matches('.').count();
        let group = match self.groups.get(path) {
            Some(&group) => group,
            None => {
                let group = self.graph.group(String::new(), depth)?;
                self.groups.insert(path.to_owned(), group);
                group
            }
        };
        let prefix = format!("{path}.");
        let members: Vec<usize> = (0..self.graph.nodes.len())
            .filter(|&node| {
                self.node_path(node)
                    .is_some_and(|node_path| node_path.starts_with(&prefix))
            })
            .collect();
        for node in members {
            self.graph.add_member(group, node);
        }
        Ok(())
    }

    fn node_path(&self, node: usize) -> Option<String> {
        self.graph.id_of(node).map(str::to_owned)
    }

    fn connection(
        &mut self,
        prefix: &str,
        keys: &str,
        arrows: &[(usize, usize, bool, bool)],
        value: Option<&str>,
    ) -> crate::StrResult<()> {
        let mut ends = Vec::new();
        let mut start = 0;
        for &(at, len, _, _) in arrows {
            ends.push(keys.get(start..at).unwrap_or(""));
            start = at + len;
        }
        ends.push(keys.get(start..).unwrap_or(""));
        let mut nodes = Vec::with_capacity(ends.len());
        for end in ends {
            let key = unquote(end.trim());
            if key.is_empty() {
                return Err("a connection has an empty end".into());
            }
            let path = join(prefix, &key);
            let node = self.make_pending(&path)?;
            nodes.push(node);
            // A dotted path names a node inside containers.
            let mut parent = path.as_str();
            while let Some((owner, _)) = parent.rsplit_once('.') {
                if !owner.is_empty() && !self.groups.contains_key(owner) {
                    let depth = owner.matches('.').count();
                    let group = self.graph.group(String::new(), depth)?;
                    self.groups.insert(owner.to_owned(), group);
                }
                parent = owner;
            }
        }
        let label = value.map(unquote).filter(|text| !text.is_empty());
        for (pair, &(_, _, head, tail)) in nodes.windows(2).zip(arrows) {
            let &[from, to] = pair else { continue };
            self.graph.edge(Edge {
                from,
                to,
                label: label.clone(),
                stroke: Stroke::Solid,
                head: head.then_some(Marker::Arrow),
                tail: tail.then_some(Marker::Arrow),
            })?;
        }
        Ok(())
    }
}

/// Returns the positions of the connection operators outside quotes:
/// (byte index, length, head, tail).
fn find_arrows(keys: &str) -> Option<Vec<(usize, usize, bool, bool)>> {
    let mut found = Vec::new();
    let mut quoted = false;
    let mut at = 0;
    while let Some(rest) = keys.get(at..)
        && let Some(c) = rest.chars().next()
    {
        if c == '"' {
            quoted = !quoted;
        } else if !quoted
            && let Some(&(text, head, tail)) =
                ARROWS.iter().find(|(text, _, _)| rest.starts_with(text))
        {
            found.push((at, text.len(), head, tail));
            at += text.len();
            continue;
        }
        // A step of one character keeps `at` on a character boundary.
        at += c.len_utf8();
    }
    (!found.is_empty()).then_some(found)
}

/// Splits `keys: value` at the first `:` outside quotes.
fn split_value(statement: &str) -> (&str, Option<&str>) {
    let mut quoted = false;
    for (index, c) in statement.char_indices() {
        match c {
            '"' => quoted = !quoted,
            ':' if !quoted => {
                return (
                    statement.get(..index).unwrap_or(""),
                    Some(statement.get(index + 1..).unwrap_or("").trim()),
                );
            }
            _ => {}
        }
    }
    (statement, None)
}

fn strip_comment(line: &str) -> &str {
    let mut quoted = false;
    for (index, c) in line.char_indices() {
        match c {
            '"' => quoted = !quoted,
            '#' if !quoted => return line.get(..index).unwrap_or(""),
            _ => {}
        }
    }
    line
}

fn unquote(text: &str) -> String {
    let text = text.trim();
    text.strip_prefix('"')
        .and_then(|inner| inner.strip_suffix('"'))
        .or_else(|| {
            text.strip_prefix('\'')
                .and_then(|inner| inner.strip_suffix('\''))
        })
        .unwrap_or(text)
        .to_owned()
}

fn join(prefix: &str, key: &str) -> String {
    if prefix.is_empty() {
        key.to_owned()
    } else {
        format!("{prefix}.{key}")
    }
}

fn last_segment(path: &str) -> &str {
    path.rsplit('.').next().unwrap_or(path)
}

/// Keys that set properties, not children.
fn is_property(key: &str) -> bool {
    matches!(
        key,
        "shape"
            | "label"
            | "style"
            | "near"
            | "icon"
            | "tooltip"
            | "link"
            | "width"
            | "height"
            | "class"
            | "classes"
            | "vars"
            | "constraint"
            | "source-arrowhead"
            | "target-arrowhead"
    ) || key.starts_with("style.")
}

fn shape(name: &str) -> Shape {
    match name {
        "circle" => Shape::Circle,
        "oval" => Shape::Ellipse,
        "diamond" => Shape::Diamond,
        "cylinder" | "stored_data" => Shape::Database,
        "text" => Shape::Plain,
        _ => Shape::Box,
    }
}
