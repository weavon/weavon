//! The parser of Graphviz DOT (`graph` and `digraph`).
//!
//! It reads graph attributes (`rankdir`), node and edge statements with
//! attribute lists, default attributes (`node [shape=box]`), edge chains
//! and subgraphs. A subgraph with a `label` or a name that starts with
//! `cluster` becomes a group.

use std::collections::HashMap;
use weavon_ast::slicing::SliceExt as _;

use super::budget::Budget;
use super::graph::{Direction, Edge, Endpoint, Graph, Limits, Shape};
use super::svg::{Marker, Stroke};
use super::warning::{Parsed, Warnings};

/// The largest nesting depth of subgraphs.
const MAX_DEPTH: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    /// An identifier, a number, a quoted string or an HTML string.
    Id(String),
    Punct(char),
    /// `->` or `--`.
    EdgeOp,
}

fn tokenize(source: &str) -> crate::StrResult<Vec<Token>> {
    let mut tokens = Vec::new();
    let chars: Vec<char> = source.chars().collect();
    let mut at = 0;
    let mut line_start = true;
    let mut join = false;
    while let Some(&c) = chars.get(at) {
        if c == '\n' {
            line_start = true;
            at += 1;
            continue;
        }
        if c.is_whitespace() {
            at += 1;
            continue;
        }
        // `#` at the start of a line is a preprocessor line.
        if c == '#' && line_start {
            while chars.get(at).is_some_and(|&ch| ch != '\n') {
                at += 1;
            }
            continue;
        }
        line_start = false;
        if c == '/' && chars.get(at + 1) == Some(&'/') {
            while chars.get(at).is_some_and(|&ch| ch != '\n') {
                at += 1;
            }
            continue;
        }
        if c == '/' && chars.get(at + 1) == Some(&'*') {
            at += 2;
            while chars
                .get(at)
                .is_some_and(|&ch| !(ch == '*' && chars.get(at + 1) == Some(&'/')))
            {
                at += 1;
            }
            at += 2;
            continue;
        }
        // `+` joins two strings only when the next token is a string.
        let joining = std::mem::take(&mut join);
        if c == '-' && matches!(chars.get(at + 1), Some('>' | '-')) {
            tokens.push(Token::EdgeOp);
            at += 2;
            continue;
        }
        if c == '"' {
            let mut text = String::new();
            at += 1;
            loop {
                match chars.get(at) {
                    None => return Err("a quoted string has no end".to_owned().into()),
                    Some('"') => {
                        at += 1;
                        break;
                    }
                    Some('\\') => {
                        match chars.get(at + 1) {
                            Some('"') => text.push('"'),
                            Some('n' | 'l' | 'r') => text.push('\n'),
                            Some('\\') => text.push('\\'),
                            Some('\n') => {}
                            Some(other) => {
                                text.push('\\');
                                text.push(*other);
                            }
                            None => {}
                        }
                        at += 2;
                    }
                    Some(other) => {
                        text.push(*other);
                        at += 1;
                    }
                }
            }
            // `"a" + "b"` joins strings.
            match tokens.last_mut() {
                Some(Token::Id(previous)) if joining => previous.push_str(&text),
                _ => tokens.push(Token::Id(text)),
            }
            continue;
        }
        if c == '<' {
            // An HTML string: keep its text without the tags.
            let mut depth = 0usize;
            let mut text = String::new();
            let mut in_tag = false;
            while let Some(&d) = chars.get(at) {
                at += 1;
                match d {
                    '<' => {
                        depth += 1;
                        if depth > 1 {
                            in_tag = true;
                            if is_line_break(chars.get(at..).unwrap_or_default()) {
                                text.push('\n');
                            }
                        }
                    }
                    '>' => {
                        depth = depth.saturating_sub(1);
                        in_tag = false;
                        if depth == 0 {
                            break;
                        }
                    }
                    _ if !in_tag => text.push(d),
                    _ => {}
                }
            }
            tokens.push(Token::Id(text.trim().to_owned()));
            continue;
        }
        if c.is_alphanumeric()
            || c == '_'
            || c == '.'
            || (c == '-'
                && chars
                    .get(at + 1)
                    .is_some_and(|n| n.is_ascii_digit() || *n == '.'))
            || !c.is_ascii()
        {
            let start = at;
            at += 1;
            while chars
                .get(at)
                .is_some_and(|&ch| ch.is_alphanumeric() || ch == '_' || ch == '.' || !ch.is_ascii())
            {
                at += 1;
            }
            tokens.push(Token::Id(
                chars.get(start..at).unwrap_or_default().iter().collect(),
            ));
            continue;
        }
        if "{}[];,=:+".contains(c) {
            if c == '+' {
                join = true;
                at += 1;
                continue;
            }
            tokens.push(Token::Punct(c));
            at += 1;
            continue;
        }
        return Err(say!("unexpected character '{}'", c).into());
    }
    Ok(tokens)
}

struct Parser<'a> {
    budget: &'a Budget,
    tokens: Vec<Token>,
    at: usize,
    directed: bool,
    strict_edges: Option<HashMap<(usize, usize), usize>>,
    graph: Graph,
    /// The name after `graph` or `digraph`, for the `\G` escape.
    name: Option<String>,
    /// The names of cluster subgraphs by group, for the `\G` escape.
    group_names: HashMap<usize, String>,
    /// The unknown shapes, styles and directions in source order.
    warnings: Warnings,
}

/// The default attributes in a scope.
#[derive(Clone, Default)]
struct Defaults {
    shape: Option<Shape>,
    edge_style: Option<Stroke>,
}

pub(crate) fn parse_dot(source: &str, limits: Limits, budget: &Budget) -> crate::StrResult<Parsed> {
    let tokens = tokenize(source)?;
    let mut parser = Parser {
        budget,
        tokens,
        at: 0,
        directed: false,
        strict_edges: None,
        graph: Graph::new(limits),
        name: None,
        group_names: HashMap::new(),
        warnings: Warnings::default(),
    };
    parser.graph.default_shape = Shape::Ellipse;
    if parser.peek_word("strict") {
        parser.strict_edges = Some(HashMap::new());
        parser.at += 1;
    }
    if parser.peek_word("digraph") {
        parser.directed = true;
    } else if !parser.peek_word("graph") {
        return Err(cold!("a DOT graph starts with 'graph' or 'digraph'")
            .to_owned()
            .into());
    }
    parser.at += 1;
    if matches!(parser.peek(), Some(Token::Id(_))) {
        parser.name = Some(parser.id()?);
    }
    parser.expect('{')?;
    let mut defaults = Defaults::default();
    parser.statements(&mut defaults, &[], 0)?;
    Ok(Parsed {
        graph: parser.graph,
        warnings: parser.warnings.into_vec(),
    })
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn peek_word(&self, word: &str) -> bool {
        matches!(self.peek(), Some(Token::Id(id)) if id.eq_ignore_ascii_case(word))
    }

    fn expect(&mut self, c: char) -> crate::StrResult<()> {
        if self.peek() == Some(&Token::Punct(c)) {
            self.at += 1;
            Ok(())
        } else {
            Err(weavon_ast::join_text!("expected '", c, "'").into())
        }
    }

    fn eat(&mut self, c: char) -> bool {
        if self.peek() == Some(&Token::Punct(c)) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    fn id(&mut self) -> crate::StrResult<String> {
        match self.tokens.get(self.at) {
            Some(Token::Id(id)) => {
                let id = id.clone();
                self.at += 1;
                Ok(id)
            }
            _ => Err("expected a name".to_owned().into()),
        }
    }

    /// Reads statements up to the closing `}`.
    fn statements(
        &mut self,
        defaults: &mut Defaults,
        groups: &[usize],
        depth: usize,
    ) -> crate::StrResult<()> {
        loop {
            self.budget.step()?;
            match self.peek() {
                None => return Err("a '{' has no closing '}'".to_owned().into()),
                Some(Token::Punct('}')) => {
                    self.at += 1;
                    return Ok(());
                }
                Some(Token::Punct(';' | ',')) => self.at += 1,
                _ => self.statement(defaults, groups, depth)?,
            }
        }
    }

    fn attributes(&mut self) -> crate::StrResult<Vec<(String, String)>> {
        let mut list = Vec::new();
        while self.eat('[') {
            loop {
                self.budget.step()?;
                if self.eat(']') {
                    break;
                }
                if self.eat(',') || self.eat(';') {
                    continue;
                }
                let key = self.id()?;
                let value = if self.eat('=') {
                    self.id()?
                } else {
                    "true".to_owned()
                };
                list.push((key, value));
            }
        }
        Ok(list)
    }

    fn statement(
        &mut self,
        defaults: &mut Defaults,
        groups: &[usize],
        depth: usize,
    ) -> crate::StrResult<()> {
        if self.peek_word("graph") || self.peek_word("node") || self.peek_word("edge") {
            let kind = self.id()?.to_ascii_lowercase();
            if self.peek() == Some(&Token::Punct('[')) {
                let attributes = self.attributes()?;
                for (key, value) in attributes {
                    match (kind.as_str(), key.as_str()) {
                        ("graph", "rankdir") => self.set_rankdir(&value),
                        ("graph", "label") => self.set_label(groups, value),
                        ("node", "shape") => {
                            defaults.shape = Some(shape(&value, &mut self.warnings));
                        }
                        ("edge", "style") => {
                            defaults.edge_style = Some(edge_style(&value, &mut self.warnings));
                        }
                        _ => {}
                    }
                }
                return Ok(());
            }
            self.at -= 1;
        }
        // `key = value` at the graph level.
        if let (Some(Token::Id(key)), Some(Token::Punct('='))) =
            (self.tokens.get(self.at), self.tokens.get(self.at + 1))
        {
            let key = key.clone();
            self.at += 2;
            let value = self.id()?;
            if key == "rankdir" {
                self.set_rankdir(&value);
            } else if key == "label" {
                self.set_label(groups, value);
            }
            return Ok(());
        }
        let first = self.operand(defaults, groups, depth)?;
        if self.peek() != Some(&Token::EdgeOp) {
            // A node statement: apply its attributes.
            let attributes = self.attributes()?;
            if let Operand::Node(node) = first {
                self.apply_node(node, &attributes);
            }
            return Ok(());
        }
        let mut operands = vec![first];
        while self.peek() == Some(&Token::EdgeOp) {
            self.budget.step()?;
            self.at += 1;
            operands.push(self.operand(defaults, groups, depth)?);
        }
        let attributes = self.attributes()?;
        let stroke = defaults.edge_style.unwrap_or_default();
        let head = self.directed.then_some(Marker::Arrow);
        for pair in operands.windows(2) {
            for &from in pair[0].nodes() {
                for &to in pair[1].nodes() {
                    self.budget.step()?;
                    let escapes = self.edge_escapes(from, to);
                    if let Some(strict_edges) = &mut self.strict_edges {
                        let key = if self.directed || from <= to {
                            (from, to)
                        } else {
                            (to, from)
                        };
                        if let Some(&first) = strict_edges.get(&key) {
                            if let Some(edge) = self.graph.edges.get_mut(first) {
                                apply_edge(
                                    edge,
                                    &attributes,
                                    self.budget,
                                    &escapes,
                                    &mut self.warnings,
                                )?;
                            }
                            continue;
                        }
                        strict_edges.insert(key, self.graph.edges.len());
                    }
                    let mut edge = Edge {
                        from: Endpoint::Node(from),
                        to: Endpoint::Node(to),
                        label: None,
                        stroke,
                        head,
                        tail: None,
                    };
                    apply_edge(
                        &mut edge,
                        &attributes,
                        self.budget,
                        &escapes,
                        &mut self.warnings,
                    )?;
                    self.graph.edge(edge)?;
                }
            }
        }
        Ok(())
    }

    /// Returns the escapes of an edge label between two nodes.
    fn edge_escapes(&self, from: usize, to: usize) -> Escapes {
        let tail = self.graph.id_of(from).map(str::to_owned);
        let head = self.graph.id_of(to).map(str::to_owned);
        let edge = match (&tail, &head) {
            (Some(tail), Some(head)) if self.directed => {
                Some(weavon_ast::join_text!(tail, "->", head))
            }
            (Some(tail), Some(head)) => Some(weavon_ast::join_text!(tail, "--", head)),
            _ => None,
        };
        Escapes {
            edge,
            tail,
            head,
            ..Escapes::new(self.name.as_deref())
        }
    }

    fn set_label(&mut self, groups: &[usize], value: String) {
        match groups.last() {
            Some(&group) => {
                let name = self.group_names.get(&group).map(String::as_str);
                let title = unescape(&value, &Escapes::new(name));
                if let Some(group) = self.graph.groups.get_mut(group) {
                    group.title = title;
                }
            }
            None => {
                let escapes = Escapes::new(self.name.as_deref());
                self.graph.accessible_name = Some(unescape(&value, &escapes));
            }
        }
    }

    fn set_rankdir(&mut self, value: &str) {
        if let Some(direction) = Direction::parse(value) {
            self.graph.direction = direction;
        } else {
            self.warnings.unknown("rankdir", value, "top-down");
        }
    }

    fn apply_node(&mut self, node: usize, attributes: &[(String, String)]) {
        let name = self.graph.id_of(node).map(str::to_owned);
        for (key, value) in attributes {
            match key.as_str() {
                "label" => {
                    let escapes = Escapes {
                        node: name.clone(),
                        ..Escapes::new(self.name.as_deref())
                    };
                    if let Some(target) = self.graph.nodes.get_mut(node) {
                        target.label = unescape(value, &escapes);
                    }
                }
                "shape" => {
                    let shape = shape(value, &mut self.warnings);
                    if let Some(target) = self.graph.nodes.get_mut(node) {
                        target.shape = shape;
                    }
                }
                _ => {}
            }
        }
    }

    /// Reads a node or a subgraph.
    fn operand(
        &mut self,
        defaults: &Defaults,
        groups: &[usize],
        depth: usize,
    ) -> crate::StrResult<Operand> {
        let subgraph = self.peek_word("subgraph");
        if subgraph || self.peek() == Some(&Token::Punct('{')) {
            if depth >= MAX_DEPTH {
                return Err(cold!("the subgraphs are nested too deeply")
                    .to_owned()
                    .into());
            }
            let mut name = None;
            if subgraph {
                self.at += 1;
                if let Some(Token::Id(id)) = self.peek() {
                    name = Some(id.clone());
                    self.at += 1;
                }
            }
            self.expect('{')?;
            let before = self.graph.nodes.len();
            let mut inner_groups = groups.to_vec();
            // Graphviz draws a box only for a cluster.
            let named_group = name
                .as_deref()
                .filter(|name| name.starts_with("cluster"))
                .map(|_| self.graph.group(None, String::new(), groups.len()))
                .transpose()?;
            if let Some(group) = named_group {
                if let Some(name) = &name {
                    self.group_names.insert(group, name.clone());
                }
                inner_groups.push(group);
            }
            let mut inner = defaults.clone();
            let start_edges = self.graph.edges.len();
            self.statements(&mut inner, &inner_groups, depth + 1)?;
            // The nodes of the subgraph: new nodes and the ends of its edges.
            let mut nodes: Vec<usize> = (before..self.graph.nodes.len()).collect();
            for edge in self.graph.edges.at(start_edges..) {
                for end in [edge.from, edge.to].into_iter().filter_map(Endpoint::node) {
                    if !nodes.contains(&end) {
                        nodes.push(end);
                    }
                }
            }
            return Ok(Operand::Group(nodes));
        }
        let id = self.id()?;
        // A port (`a:n`) does not change the layout.
        if self.eat(':') {
            self.id()?;
            if self.eat(':') {
                self.id()?;
            }
        }
        let is_new = self.graph.find(&id).is_none();
        let node = self.graph.node(&id)?;
        if is_new
            && let Some(shape) = defaults.shape
            && let Some(target) = self.graph.nodes.get_mut(node)
        {
            target.shape = shape;
        }
        self.graph.place_in_groups(groups, node);
        Ok(Operand::Node(node))
    }
}

enum Operand {
    Node(usize),
    Group(Vec<usize>),
}

impl Operand {
    fn nodes(&self) -> &[usize] {
        match self {
            Operand::Node(node) => std::slice::from_ref(node),
            Operand::Group(nodes) => nodes,
        }
    }
}

/// Returns the outline of a DOT shape name, falls back to an ellipse and
/// records a warning when the name is not one of the supported shapes.
fn shape(name: &str, warnings: &mut Warnings) -> Shape {
    let supported = weavon_ast::match_name! { name.to_ascii_lowercase().as_str(),
        "box" | "rect" | "rectangle" | "square" | "record" | "component" | "note" | "tab"
        | "folder" => Some(Shape::Box),
        "mrecord" => Some(Shape::Rounded),
        "circle" | "doublecircle" | "point" => Some(Shape::Circle),
        "diamond" | "mdiamond" => Some(Shape::Diamond),
        "cylinder" => Some(Shape::Database),
        "plaintext" | "plain" | "none" | "underline" => Some(Shape::Plain),
        _ => None,
    };
    supported.unwrap_or_else(|| {
        warnings.unknown("shape", name, "as an ellipse");
        Shape::Ellipse
    })
}

fn apply_edge(
    edge: &mut Edge,
    attributes: &[(String, String)],
    budget: &Budget,
    escapes: &Escapes,
    warnings: &mut Warnings,
) -> crate::StrResult<()> {
    for (key, value) in attributes {
        budget.step()?;
        weavon_ast::match_name! { key.as_str(),
            "label" | "xlabel" => {
                edge.label = Some(unescape(value, escapes)).filter(|text| !text.is_empty());
            },
            "style" => edge.stroke = edge_style(value, warnings),
            "dir" => {
                (edge.head, edge.tail) = weavon_ast::match_name! { value.as_str(),
                    "back" => (None, Some(Marker::Arrow)),
                    "both" => (Some(Marker::Arrow), Some(Marker::Arrow)),
                    "none" => (None, None),
                    "forward" => (Some(Marker::Arrow), None),
                    _ => {
                        warnings.unknown("edge dir", value, "as forward");
                        (Some(Marker::Arrow), None)
                    }
                }
            },
            _ => {}
        }
    }
    Ok(())
}

/// The names that replace the Graphviz escapes of one label.
#[derive(Default)]
struct Escapes {
    /// The graph name, the cluster name or the empty string.
    graph: String,
    node: Option<String>,
    edge: Option<String>,
    tail: Option<String>,
    head: Option<String>,
}

impl Escapes {
    /// Returns the escapes of a graph or cluster label. An unnamed graph
    /// has an empty name.
    fn new(graph: Option<&str>) -> Escapes {
        Escapes {
            graph: graph.unwrap_or("").to_owned(),
            ..Escapes::default()
        }
    }
}

/// Replaces `\N` (node name), `\G` (graph name), `\E` (edge name), `\H`
/// (head node name) and `\T` (tail node name) with the names of the label
/// context. An escape that has no value in the context stays as written.
fn unescape(text: &str, escapes: &Escapes) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        let Some(code) = chars.next() else {
            out.push('\\');
            break;
        };
        let name = match code {
            'N' => escapes.node.as_deref(),
            'G' => Some(escapes.graph.as_str()),
            'E' => escapes.edge.as_deref(),
            'T' => escapes.tail.as_deref(),
            'H' => escapes.head.as_deref(),
            _ => None,
        };
        match name {
            Some(name) => out.push_str(name),
            None => {
                out.push('\\');
                out.push(code);
            }
        }
    }
    out
}

fn is_line_break(tag: &[char]) -> bool {
    let name = tag.strip_prefix(&['/']).unwrap_or(tag);
    match name {
        [b, r, rest @ ..] if b.eq_ignore_ascii_case(&'b') && r.eq_ignore_ascii_case(&'r') => rest
            .first()
            .is_none_or(|&c| c == '>' || c == '/' || c.is_ascii_whitespace()),
        _ => false,
    }
}

/// Returns the stroke of a DOT edge style, falls back to a solid line and
/// records a warning when the value is not one of the supported styles.
fn edge_style(value: &str, warnings: &mut Warnings) -> Stroke {
    let supported = weavon_ast::match_name! { value,
        "solid" => Some(Stroke::Solid),
        "dashed" | "dotted" => Some(Stroke::Dashed),
        "bold" => Some(Stroke::Thick),
        _ => None,
    };
    supported.unwrap_or_else(|| {
        warnings.unknown("edge style", value, "as solid");
        Stroke::Solid
    })
}
