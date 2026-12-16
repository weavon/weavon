//! Mermaid state diagrams (`stateDiagram` / `stateDiagram-v2`): parser and SVG layout.
//!
//! Supports start/end pseudo-states (`[*]`), state labels (`state "Desc" as s1`),
//! multi-line state descriptions (`s1 : detail`), transitions with event labels
//! (`A --> B : event`), self-transitions, `direction TB|BT|LR|RL`, nested
//! composite states (`state Composite { ... }`), `<<choice>>`, `<<fork>>` and
//! `<<join>>` pseudo-states, notes beside a state, and concurrent regions (`--`).

use std::collections::HashMap;
use std::ops::Range;

use super::graph::{
    BoxLayout, Direction, EdgeLabel, Limits, MAX_GROUP_DEPTH, MAX_GROUPS, check_label,
    compute_layout, draw_edge_label, place_edge_labels, rect_boundary, self_loop_points,
};
use super::source::strip_comment;
use super::svg::{
    Anchor, FONT_SIZE, LINE_HEIGHT, Marker, Stroke, Svg, label_lines, label_size, text_width,
};
use super::theme::Theme;

const MAX_DESCS_PER_STATE: usize = 16;
const COMP_HEADER_H: f64 = 28.0;
const COMP_PAD: f64 = 18.0;
const DESC_FONT: f64 = 12.0;
const DESC_ROW_H: f64 = 18.0;
const START_R: f64 = 8.0;
const END_OUTER_R: f64 = 10.0;
const END_INNER_R: f64 = 6.0;
/// The space between two concurrent regions. The divider is in its middle.
const REGION_GAP: f64 = COMP_PAD * 2.0;

#[derive(Debug, Clone)]
enum NodeKind {
    Start,
    End,
    Simple {
        label: String,
        descriptions: Vec<String>,
    },
    Composite {
        label: String,
        scope: usize,
    },
    /// A `<<choice>>` pseudo-state: a diamond.
    Choice,
    /// A `<<fork>>` or `<<join>>` pseudo-state: a thick bar.
    Fork,
}

#[derive(Debug, Clone)]
struct StateEdge {
    from: usize,
    to: usize,
    label: Option<String>,
}

/// A note beside a state.
#[derive(Debug, Clone)]
struct StateNote {
    target: usize,
    side: NoteSide,
    text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NoteSide {
    Left,
    Right,
}

/// A note block that is open until its `end note` line.
enum NoteBlock {
    /// Each line joins the text of a note beside a state.
    Beside(usize, StateNote),
    /// A note with no place beside a state, such as `note over A`.
    Skipped,
}

#[derive(Debug, Clone)]
struct StateScope {
    direction: Direction,
    nodes: Vec<NodeKind>,
    ids: HashMap<String, usize>,
    edges: Vec<StateEdge>,
    start_node: Option<usize>,
    end_node: Option<usize>,
    /// Notes beside a state, in source order.
    notes: Vec<StateNote>,
    /// The first node of each concurrent region after the first region.
    dividers: Vec<usize>,
}

impl StateScope {
    fn new(direction: Direction) -> Self {
        Self {
            direction,
            nodes: Vec::new(),
            ids: HashMap::new(),
            edges: Vec::new(),
            start_node: None,
            end_node: None,
            notes: Vec::new(),
            dividers: Vec::new(),
        }
    }

    /// The node ranges of the concurrent regions that have nodes.
    fn regions(&self) -> Vec<Range<usize>> {
        let mut start = 0;
        let ends = self.dividers.iter().copied().chain([self.nodes.len()]);
        ends.filter_map(|end| {
            let region = start..end;
            start = end;
            (!region.is_empty()).then_some(region)
        })
        .collect()
    }
}

struct StateDiagram {
    title: Option<String>,
    scopes: Vec<StateScope>,
    total_nodes: usize,
    /// The transitions and the notes, which count against the edge limit.
    total_edges: usize,
    total_dividers: usize,
    limits: Limits,
}

impl StateDiagram {
    fn new(limits: Limits) -> Self {
        Self {
            title: None,
            scopes: vec![StateScope::new(Direction::TopBottom)],
            total_nodes: 0,
            total_edges: 0,
            total_dividers: 0,
            limits,
        }
    }

    fn alloc_node(&mut self, scope_idx: usize, kind: NodeKind) -> crate::StrResult<usize> {
        if self.total_nodes >= self.limits.max_nodes {
            return Err(format!(
                "the diagram has more than {} states (the node limit)",
                self.limits.max_nodes
            )
            .into());
        }
        self.total_nodes += 1;
        let Some(scope) = self.scopes.get_mut(scope_idx) else {
            return Ok(0);
        };
        let idx = scope.nodes.len();
        scope.nodes.push(kind);
        Ok(idx)
    }

    fn ensure_state(
        &mut self,
        scope_idx: usize,
        id: &str,
        label: Option<&str>,
    ) -> crate::StrResult<usize> {
        let key = id.trim();
        if key.is_empty() {
            return Err("a state has no name".into());
        }
        if let Some(scope) = self.scopes.get_mut(scope_idx)
            && let Some(&idx) = scope.ids.get(key)
        {
            if let Some(lbl) = label {
                let clean = unquote(lbl);
                if !clean.is_empty()
                    && let Some(node) = scope.nodes.get_mut(idx)
                {
                    match node {
                        NodeKind::Simple { label: cur, .. }
                        | NodeKind::Composite { label: cur, .. } => *cur = clean,
                        NodeKind::Start | NodeKind::End | NodeKind::Choice | NodeKind::Fork => {}
                    }
                }
            }
            return Ok(idx);
        }
        let display = label
            .map(unquote)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| key.to_owned());
        let idx = self.alloc_node(
            scope_idx,
            NodeKind::Simple {
                label: display,
                descriptions: Vec::new(),
            },
        )?;
        if let Some(scope) = self.scopes.get_mut(scope_idx) {
            scope.ids.insert(key.to_owned(), idx);
        }
        Ok(idx)
    }

    /// Makes the node `id` of the pseudo-state kind, and returns its index.
    /// A composite state keeps its kind, so its child states stay drawn.
    fn ensure_pseudo(
        &mut self,
        scope_idx: usize,
        id: &str,
        kind: NodeKind,
    ) -> crate::StrResult<usize> {
        let key = id.trim();
        if key.is_empty() {
            return Err("a state has no name".into());
        }
        if let Some(scope) = self.scopes.get_mut(scope_idx)
            && let Some(&idx) = scope.ids.get(key)
        {
            if let Some(node) = scope.nodes.get_mut(idx)
                && !matches!(node, NodeKind::Composite { .. })
            {
                *node = kind;
            }
            return Ok(idx);
        }
        let idx = self.alloc_node(scope_idx, kind)?;
        if let Some(scope) = self.scopes.get_mut(scope_idx) {
            scope.ids.insert(key.to_owned(), idx);
        }
        Ok(idx)
    }

    fn ensure_start(&mut self, scope_idx: usize) -> crate::StrResult<usize> {
        if let Some(idx) = self.scopes.get(scope_idx).and_then(|s| s.start_node) {
            return Ok(idx);
        }
        let idx = self.alloc_node(scope_idx, NodeKind::Start)?;
        if let Some(scope) = self.scopes.get_mut(scope_idx) {
            scope.start_node = Some(idx);
        }
        Ok(idx)
    }

    fn ensure_end(&mut self, scope_idx: usize) -> crate::StrResult<usize> {
        if let Some(idx) = self.scopes.get(scope_idx).and_then(|s| s.end_node) {
            return Ok(idx);
        }
        let idx = self.alloc_node(scope_idx, NodeKind::End)?;
        if let Some(scope) = self.scopes.get_mut(scope_idx) {
            scope.end_node = Some(idx);
        }
        Ok(idx)
    }

    fn ensure_composite(
        &mut self,
        parent_scope: usize,
        id: &str,
        label: Option<&str>,
    ) -> crate::StrResult<usize> {
        if self.scopes.len() > MAX_GROUPS {
            return Err(format!(
                "the diagram has more than {MAX_GROUPS} composite states (the group limit)"
            )
            .into());
        }
        let key = id.trim();
        if key.is_empty() {
            return Err("a composite state has no name".into());
        }
        if let Some(&existing) = self.scopes.get(parent_scope).and_then(|s| s.ids.get(key)) {
            if let Some(NodeKind::Composite { scope, label: cur }) = self
                .scopes
                .get_mut(parent_scope)
                .and_then(|s| s.nodes.get_mut(existing))
            {
                if let Some(lbl) = label {
                    let clean = unquote(lbl);
                    if !clean.is_empty() {
                        *cur = clean;
                    }
                }
                return Ok(*scope);
            }
            // Upgrade an existing simple state to composite.
            let new_scope_idx = self.scopes.len();
            let dir = self
                .scopes
                .get(parent_scope)
                .map_or(Direction::default(), |s| s.direction);
            self.scopes.push(StateScope::new(dir));
            let prev_label = match self
                .scopes
                .get(parent_scope)
                .and_then(|s| s.nodes.get(existing))
            {
                Some(NodeKind::Simple { label: cur, .. }) => cur.clone(),
                _ => key.to_owned(),
            };
            let display = label
                .map(unquote)
                .filter(|s| !s.is_empty())
                .unwrap_or(prev_label);
            if let Some(slot) = self
                .scopes
                .get_mut(parent_scope)
                .and_then(|s| s.nodes.get_mut(existing))
            {
                *slot = NodeKind::Composite {
                    label: display,
                    scope: new_scope_idx,
                };
            }
            return Ok(new_scope_idx);
        }
        let new_scope_idx = self.scopes.len();
        let dir = self
            .scopes
            .get(parent_scope)
            .map_or(Direction::default(), |s| s.direction);
        self.scopes.push(StateScope::new(dir));
        let display = label
            .map(unquote)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| key.to_owned());
        let node_idx = self.alloc_node(
            parent_scope,
            NodeKind::Composite {
                label: display,
                scope: new_scope_idx,
            },
        )?;
        if let Some(scope) = self.scopes.get_mut(parent_scope) {
            scope.ids.insert(key.to_owned(), node_idx);
        }
        Ok(new_scope_idx)
    }

    fn count_edge(&mut self) -> crate::StrResult<()> {
        if self.total_edges >= self.limits.max_edges {
            return Err(format!(
                "the diagram has more than {} transitions and notes (the edge limit)",
                self.limits.max_edges
            )
            .into());
        }
        self.total_edges += 1;
        Ok(())
    }

    fn push_edge(&mut self, scope_idx: usize, edge: StateEdge) -> crate::StrResult<()> {
        self.count_edge()?;
        if let Some(scope) = self.scopes.get_mut(scope_idx) {
            scope.edges.push(edge);
        }
        Ok(())
    }

    fn push_note(&mut self, scope_idx: usize, note: StateNote) -> crate::StrResult<()> {
        check_label(&note.text)?;
        self.count_edge()?;
        if let Some(scope) = self.scopes.get_mut(scope_idx) {
            scope.notes.push(note);
        }
        Ok(())
    }

    /// Starts a new concurrent region at a `--` line. A region with no new
    /// state adds no divider.
    fn divide(&mut self, scope_idx: usize) -> crate::StrResult<()> {
        let Some(scope) = self.scopes.get_mut(scope_idx) else {
            return Ok(());
        };
        let at = scope.nodes.len();
        if at == scope.dividers.last().copied().unwrap_or(0) {
            return Ok(());
        }
        if self.total_dividers >= MAX_GROUPS {
            return Err(format!(
                "the diagram has more than {MAX_GROUPS} concurrent region dividers (the group limit)"
            )
            .into());
        }
        self.total_dividers += 1;
        scope.dividers.push(at);
        // Each region has its own `[*]` start and end states.
        scope.start_node = None;
        scope.end_node = None;
        Ok(())
    }
}

/// Parses a Mermaid `stateDiagram` / `stateDiagram-v2` and renders it to SVG.
pub(crate) fn render_state(
    body: &[(usize, &str)],
    limits: Limits,
    ids: &str,
    theme: &Theme,
) -> crate::StrResult<String> {
    let diagram = parse_state_body(body, limits)?;

    // Validate all labels against label limits.
    for scope in &diagram.scopes {
        for node in &scope.nodes {
            match node {
                NodeKind::Simple {
                    label,
                    descriptions,
                } => {
                    check_label(label)?;
                    for d in descriptions {
                        check_label(d)?;
                    }
                }
                NodeKind::Composite { label, .. } => check_label(label)?,
                NodeKind::Start | NodeKind::End | NodeKind::Choice | NodeKind::Fork => {}
            }
        }
        for edge in &scope.edges {
            if let Some(label) = &edge.label {
                check_label(label)?;
            }
        }
    }

    let mut scope_layouts: Vec<Option<ScopeLayout>> =
        (0..diagram.scopes.len()).map(|_| None).collect();
    // Compute bottom-up: higher scope indices are always children of lower indices.
    for scope_idx in (0..diagram.scopes.len()).rev() {
        let computed = compute_scope_layout(&diagram, scope_idx, &scope_layouts)?;
        if let Some(slot) = scope_layouts.get_mut(scope_idx) {
            *slot = Some(computed);
        }
    }

    let mut svg = Svg::new(ids, *theme);
    let mut edge_labels = Vec::new();
    let mut node_boxes = Vec::new();
    draw_scope(
        &diagram,
        0,
        &scope_layouts,
        (0.0, 0.0),
        &mut svg,
        &mut edge_labels,
        &mut node_boxes,
    );
    for ((x, y), label) in place_edge_labels(edge_labels, &node_boxes) {
        draw_edge_label(&mut svg, x, y, &label);
    }
    svg.finish_titled("State diagram", diagram.title.as_deref())
}

fn parse_state_body(body: &[(usize, &str)], limits: Limits) -> crate::StrResult<StateDiagram> {
    let mut diagram = StateDiagram::new(limits);
    let mut stack: Vec<usize> = vec![0];
    let mut note_block: Option<NoteBlock> = None;

    for &(line_number, raw_line) in body {
        let line = strip_comment(raw_line).trim();
        if line.is_empty() {
            continue;
        }
        let fail = |msg: crate::StrErr| msg.at_line(line_number);

        if let Some(block) = note_block.as_mut() {
            if is_end_note(line) {
                if let Some(NoteBlock::Beside(scope_idx, note)) = note_block.take() {
                    diagram.push_note(scope_idx, note).map_err(fail)?;
                }
            } else if let NoteBlock::Beside(_, note) = block {
                if !note.text.is_empty() {
                    note.text.push(' ');
                }
                note.text.push_str(line);
            }
            continue;
        }

        if line == "}" {
            if stack.len() <= 1 {
                return Err(fail("unexpected '}'".into()));
            }
            stack.pop();
            continue;
        }
        let current_scope = *stack.last().unwrap_or(&0);
        if line == "--" {
            // Concurrent regions are a part of a composite state only.
            if stack.len() > 1 {
                diagram.divide(current_scope).map_err(fail)?;
            }
            continue;
        }
        let first_word = line.split_whitespace().next().unwrap_or_default();

        match first_word {
            "direction" => {
                let token = line
                    .split_whitespace()
                    .nth(1)
                    .ok_or_else(|| fail("missing direction after 'direction'".into()))?;
                let dir = Direction::parse(token)
                    .ok_or_else(|| fail(format!("unknown direction '{token}'").into()))?;
                if let Some(scope) = diagram.scopes.get_mut(current_scope) {
                    scope.direction = dir;
                }
                continue;
            }
            "title" => {
                let title = line.strip_prefix("title").unwrap_or("").trim();
                if !title.is_empty() {
                    check_label(title).map_err(fail)?;
                    diagram.title = Some(title.to_owned());
                }
                continue;
            }
            "accTitle" | "accDescr" | "classDef" | "class" | "style" => continue,
            word if word.eq_ignore_ascii_case("note") => {
                let rest = line.get(word.len()..).unwrap_or("").trim();
                let (place, text) = match rest.split_once(':') {
                    Some((place, text)) => (place.trim(), Some(text.trim())),
                    None => (rest, None),
                };
                let Some((side, name)) = parse_note_place(place) else {
                    if text.is_none() {
                        note_block = Some(NoteBlock::Skipped);
                    }
                    continue;
                };
                let target = diagram
                    .ensure_state(current_scope, name, None)
                    .map_err(fail)?;
                let note = StateNote {
                    target,
                    side,
                    text: text.unwrap_or("").to_owned(),
                };
                match text {
                    Some(_) => diagram.push_note(current_scope, note).map_err(fail)?,
                    None => note_block = Some(NoteBlock::Beside(current_scope, note)),
                }
                continue;
            }
            "state" => {
                let rest = line.strip_prefix("state").unwrap_or("").trim();
                if let Some(before_brace) = rest.strip_suffix('{') {
                    if stack.len() >= MAX_GROUP_DEPTH {
                        return Err(fail(format!(
                            "composite states are nested more than {MAX_GROUP_DEPTH} deep (the group limit)"
                        ).into()));
                    }
                    let (id, label) = parse_state_header(before_brace.trim());
                    let child_scope = diagram
                        .ensure_composite(current_scope, id, label)
                        .map_err(fail)?;
                    stack.push(child_scope);
                    continue;
                }
                // `state "Description" as s1` or `state s1 <<choice>>`
                let (head, stereotype) = match rest.split_once("<<") {
                    Some((head, tail)) => (
                        head.trim(),
                        tail.split_once(">>").map(|(name, _)| name.trim()),
                    ),
                    None => (rest.trim(), None),
                };
                let (id, label) = parse_state_header(head);
                match stereotype {
                    Some("choice") => {
                        diagram
                            .ensure_pseudo(current_scope, id, NodeKind::Choice)
                            .map_err(fail)?;
                    }
                    Some("fork" | "join") => {
                        diagram
                            .ensure_pseudo(current_scope, id, NodeKind::Fork)
                            .map_err(fail)?;
                    }
                    Some("end") => {
                        diagram
                            .ensure_pseudo(current_scope, id, NodeKind::End)
                            .map_err(fail)?;
                    }
                    _ => {
                        diagram
                            .ensure_state(current_scope, id, label)
                            .map_err(fail)?;
                    }
                }
                continue;
            }
            _ => {}
        }

        // Transition: `A --> B : label` or `A -> B`
        if let Some((from_raw, to_raw, label)) = split_transition(line) {
            let from = if from_raw == "[*]" {
                diagram.ensure_start(current_scope).map_err(fail)?
            } else {
                diagram
                    .ensure_state(current_scope, from_raw, None)
                    .map_err(fail)?
            };
            let to = if to_raw == "[*]" {
                diagram.ensure_end(current_scope).map_err(fail)?
            } else {
                diagram
                    .ensure_state(current_scope, to_raw, None)
                    .map_err(fail)?
            };
            diagram
                .push_edge(current_scope, StateEdge { from, to, label })
                .map_err(fail)?;
            continue;
        }

        // State description: `s1 : Some detail`
        if let Some((lhs, rhs)) = line.split_once(':') {
            let id = lhs.trim();
            let desc = rhs.trim();
            if !id.is_empty() && !id.contains(char::is_whitespace) {
                let idx = diagram
                    .ensure_state(current_scope, id, None)
                    .map_err(fail)?;
                if !desc.is_empty() {
                    match diagram
                        .scopes
                        .get_mut(current_scope)
                        .and_then(|s| s.nodes.get_mut(idx))
                    {
                        Some(NodeKind::Simple { descriptions, .. }) => {
                            if descriptions.len() >= MAX_DESCS_PER_STATE {
                                return Err(fail(
                                    format!(
                                        "state '{id}' has more than {MAX_DESCS_PER_STATE} descriptions"
                                    )
                                    .into(),
                                ));
                            }
                            descriptions.push(desc.to_owned());
                        }
                        // A composite has no description row, so its text
                        // joins the header label.
                        Some(NodeKind::Composite { label, .. }) => {
                            label.push_str(": ");
                            label.push_str(desc);
                        }
                        _ => {}
                    }
                }
                continue;
            }
        }

        // Bare state name.
        if !line.contains(char::is_whitespace) {
            diagram
                .ensure_state(current_scope, line, None)
                .map_err(fail)?;
            continue;
        }

        let shown: String = line.chars().take(28).collect();
        return Err(fail(
            format!("cannot read state statement '{shown}'").into(),
        ));
    }

    if note_block.is_some() {
        return Err("a note block has no closing 'end note'".into());
    }
    if stack.len() > 1 {
        return Err("a composite state has no closing '}'".into());
    }
    if diagram.total_nodes == 0 {
        return Err("the state diagram has no states".into());
    }
    Ok(diagram)
}

struct ScopeLayout {
    sizes: Vec<(f64, f64)>,
    layout: BoxLayout,
    width: f64,
    height: f64,
    /// The position of each region divider across the flow: an x for a
    /// vertical flow and a y for a horizontal flow.
    dividers: Vec<f64>,
}

fn compute_scope_layout(
    diagram: &StateDiagram,
    scope_idx: usize,
    children: &[Option<ScopeLayout>],
) -> crate::StrResult<ScopeLayout> {
    let Some(scope) = diagram.scopes.get(scope_idx) else {
        return Err("missing state scope".into());
    };
    let sizes: Vec<(f64, f64)> = scope
        .nodes
        .iter()
        .map(|node| measure_node(node, children))
        .collect();
    let has_labels = scope.edges.iter().any(|e| e.label.is_some());
    let mut layout = BoxLayout {
        node_center: vec![(0.0, 0.0); sizes.len()],
        edge_middle: vec![Vec::new(); scope.edges.len()],
        group_boxes: Vec::new(),
        group_order: Vec::new(),
        bounds: (0.0, 0.0, 0.0, 0.0),
    };
    let mut placed: Option<Bounds> = None;
    let mut dividers = Vec::new();
    // Each region has a layout of its own. A transition between two regions
    // is a straight line.
    for region in scope.regions() {
        let (inside, pairs): (Vec<usize>, Vec<(usize, usize)>) = scope
            .edges
            .iter()
            .enumerate()
            .filter(|(_, e)| region.contains(&e.from) && region.contains(&e.to))
            .map(|(i, e)| (i, (e.from - region.start, e.to - region.start)))
            .unzip();
        let part = compute_layout(
            scope.direction,
            sizes.get(region.clone()).unwrap_or_default(),
            &pairs,
            &[],
            has_labels,
            diagram.limits,
        )?;
        let extent = part
            .edge_middle
            .iter()
            .flatten()
            .fold(part.bounds, |all, &(x, y)| union(all, (x, y, x, y)));
        let (dx, dy) = match placed {
            None => (0.0, 0.0),
            Some(placed) => {
                let (divider, shift) = next_region(scope.direction, placed, extent);
                dividers.push(divider);
                shift
            }
        };
        for (node, &(x, y)) in region.zip(&part.node_center) {
            if let Some(center) = layout.node_center.get_mut(node) {
                *center = (x + dx, y + dy);
            }
        }
        for (&edge, middle) in inside.iter().zip(part.edge_middle) {
            if let Some(slot) = layout.edge_middle.get_mut(edge) {
                *slot = middle.into_iter().map(|(x, y)| (x + dx, y + dy)).collect();
            }
        }
        let (x0, y0, x1, y1) = extent;
        let moved = (x0 + dx, y0 + dy, x1 + dx, y1 + dy);
        placed = Some(placed.map_or(moved, |all| union(all, moved)));
    }
    layout.bounds = placed.unwrap_or_default();
    let (min_x, min_y, max_x, max_y) = layout.bounds;
    let width = (max_x - min_x).max(0.0);
    let height = (max_y - min_y).max(0.0);
    Ok(ScopeLayout {
        sizes,
        layout,
        width,
        height,
        dividers,
    })
}

type Bounds = (f64, f64, f64, f64);

fn union(a: Bounds, b: Bounds) -> Bounds {
    (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3))
}

/// Places the next concurrent region after the placed regions, across the
/// flow, with its first rank in line with theirs. Returns the position of the
/// divider across the flow and the shift of the region.
fn next_region(direction: Direction, placed: Bounds, region: Bounds) -> (f64, (f64, f64)) {
    let (px0, py0, px1, py1) = placed;
    let (x0, y0, x1, y1) = region;
    let after_x = px1 + REGION_GAP - x0;
    let after_y = py1 + REGION_GAP - y0;
    match direction {
        Direction::TopBottom => (px1 + REGION_GAP / 2.0, (after_x, py0 - y0)),
        Direction::BottomTop => (px1 + REGION_GAP / 2.0, (after_x, py1 - y1)),
        Direction::LeftRight => (py1 + REGION_GAP / 2.0, (px0 - x0, after_y)),
        Direction::RightLeft => (py1 + REGION_GAP / 2.0, (px1 - x1, after_y)),
    }
}

fn measure_node(node: &NodeKind, children: &[Option<ScopeLayout>]) -> (f64, f64) {
    match node {
        NodeKind::Start => (START_R * 2.0 + 4.0, START_R * 2.0 + 4.0),
        NodeKind::End => (END_OUTER_R * 2.0 + 4.0, END_OUTER_R * 2.0 + 4.0),
        NodeKind::Choice => (44.0, 44.0),
        NodeKind::Fork => (64.0, 12.0),
        NodeKind::Simple {
            label,
            descriptions,
        } => {
            let desc_scale = DESC_FONT / FONT_SIZE;
            let mut w = text_width(label) + 28.0;
            for d in descriptions {
                w = w.max(text_width(d) * desc_scale + 24.0);
            }
            let width = w.max(84.0);
            let height = if descriptions.is_empty() {
                LINE_HEIGHT + 18.0
            } else {
                LINE_HEIGHT + 14.0 + descriptions.len() as f64 * DESC_ROW_H + 8.0
            };
            (width, height)
        }
        NodeKind::Composite { label, scope } => {
            let title_w = text_width(label) + 32.0;
            if let Some(child) = children.get(*scope).and_then(Option::as_ref)
                && child.width > 0.0
            {
                let width = (child.width + COMP_PAD * 2.0).max(title_w).max(140.0);
                let height = COMP_HEADER_H + child.height + COMP_PAD * 2.0;
                (width, height)
            } else {
                (title_w.max(120.0), COMP_HEADER_H + 40.0)
            }
        }
    }
}

fn draw_scope(
    diagram: &StateDiagram,
    scope_idx: usize,
    layouts: &[Option<ScopeLayout>],
    offset: (f64, f64),
    svg: &mut Svg,
    edge_labels: &mut Vec<EdgeLabel>,
    node_boxes: &mut Vec<(f64, f64, f64, f64)>,
) {
    let theme = svg.theme();
    let (Some(sl), Some(scope)) = (
        layouts.get(scope_idx).and_then(Option::as_ref),
        diagram.scopes.get(scope_idx),
    ) else {
        return;
    };
    let shift = |(x, y): (f64, f64)| (x + offset.0, y + offset.1);

    // Draw nodes (composite boxes drawn first, then their children inside).
    for ((node, &center), &(w, h)) in scope
        .nodes
        .iter()
        .zip(&sl.layout.node_center)
        .zip(&sl.sizes)
    {
        let (cx, cy) = shift(center);
        let left = cx - w / 2.0;
        let top = cy - h / 2.0;
        // A composite is a container, so only its children are obstacles.
        if !matches!(node, NodeKind::Composite { .. }) {
            node_boxes.push((left, top, left + w, top + h));
        }
        match node {
            NodeKind::Start => {
                svg.circle(cx, cy, START_R, theme.ink, theme.ink);
            }
            NodeKind::End => {
                svg.circle(cx, cy, END_OUTER_R, theme.background, theme.ink);
                svg.circle(cx, cy, END_INNER_R, theme.ink, theme.ink);
            }
            NodeKind::Choice => {
                svg.polygon(
                    &[(cx, top), (left + w, cy), (cx, top + h), (left, cy)],
                    theme.node_fill,
                );
            }
            NodeKind::Fork => {
                svg.rect(left, cy - 4.0, w, 8.0, 2.0, theme.ink, false);
            }
            NodeKind::Simple {
                label,
                descriptions,
            } => {
                svg.rect(left, top, w, h, 10.0, theme.node_fill, false);
                if descriptions.is_empty() {
                    svg.text(cx, cy, std::slice::from_ref(label), Anchor::Middle, true);
                } else {
                    let header_h = LINE_HEIGHT + 12.0;
                    svg.text(
                        cx,
                        top + header_h / 2.0,
                        std::slice::from_ref(label),
                        Anchor::Middle,
                        true,
                    );
                    svg.line((left, top + header_h), (left + w, top + header_h), false);
                    for (i, desc) in descriptions.iter().enumerate() {
                        let y = top + header_h + 4.0 + (i as f64 + 0.5) * DESC_ROW_H;
                        svg.text_styled(
                            left + 12.0,
                            y,
                            desc,
                            Anchor::Start,
                            DESC_FONT,
                            theme.ink,
                            false,
                            false,
                        );
                    }
                }
            }
            NodeKind::Composite {
                label,
                scope: child,
            } => {
                svg.rect(left, top, w, h, 10.0, theme.surface_alt, false);
                svg.rect(left, top, w, COMP_HEADER_H, 10.0, theme.node_fill, false);
                svg.line(
                    (left, top + COMP_HEADER_H),
                    (left + w, top + COMP_HEADER_H),
                    false,
                );
                svg.text(
                    cx,
                    top + COMP_HEADER_H / 2.0,
                    std::slice::from_ref(label),
                    Anchor::Middle,
                    true,
                );
                if let (Some(child_sl), Some(child_scope)) = (
                    layouts.get(*child).and_then(Option::as_ref),
                    diagram.scopes.get(*child),
                ) {
                    let (cmin_x, cmin_y, _, _) = child_sl.layout.bounds;
                    let inner_x = left + (w - child_sl.width) / 2.0 - cmin_x;
                    let inner_y = top + COMP_HEADER_H + COMP_PAD - cmin_y;
                    // Each divider goes from border to border of the box.
                    for &at in &child_sl.dividers {
                        let (from, to) = if child_scope.direction.horizontal() {
                            ((left, at + inner_y), (left + w, at + inner_y))
                        } else {
                            ((at + inner_x, top + COMP_HEADER_H), (at + inner_x, top + h))
                        };
                        svg.line_styled(from, to, theme.grid_axis, true);
                    }
                    draw_scope(
                        diagram,
                        *child,
                        layouts,
                        (inner_x, inner_y),
                        svg,
                        edge_labels,
                        node_boxes,
                    );
                }
            }
        }
    }

    // Draw transitions in this scope.
    for (edge, edge_mid) in scope.edges.iter().zip(&sl.layout.edge_middle) {
        let (Some(&fc), Some(&tc), Some(&fs), Some(&ts), Some(fn_node), Some(tn_node)) = (
            sl.layout.node_center.get(edge.from),
            sl.layout.node_center.get(edge.to),
            sl.sizes.get(edge.from),
            sl.sizes.get(edge.to),
            scope.nodes.get(edge.from),
            scope.nodes.get(edge.to),
        ) else {
            continue;
        };
        let from_center = shift(fc);
        let to_center = shift(tc);
        let mut points = if edge.from == edge.to {
            self_loop_points(from_center, fs)
        } else {
            let middle: Vec<(f64, f64)> = edge_mid.iter().map(|&p| shift(p)).collect();
            let first_toward = middle.first().copied().unwrap_or(to_center);
            let last_from = middle.last().copied().unwrap_or(from_center);
            let start = state_boundary(fn_node, fs, from_center, first_toward);
            let end = state_boundary(tn_node, ts, to_center, last_from);
            let mut pts = vec![start];
            pts.extend(middle);
            pts.push(end);
            pts
        };
        points.dedup_by(|a, b| (a.0 - b.0).abs() < 0.05 && (a.1 - b.1).abs() < 0.05);
        svg.polyline(&points, Stroke::Solid, None, Some(Marker::Arrow));
        if let Some(label) = &edge.label {
            edge_labels.push((points, label.clone()));
        }
    }

    // Notes beside their state, drawn last so they stay legible.
    for note in &scope.notes {
        let (Some(&center), Some(&(w, _))) = (
            sl.layout.node_center.get(note.target),
            sl.sizes.get(note.target),
        ) else {
            continue;
        };
        let (cx, cy) = shift(center);
        let lines = label_lines(&note.text);
        let (text_w, text_h) = label_size(&lines);
        let note_w = text_w + 20.0;
        let note_h = text_h + 10.0;
        let left = match note.side {
            NoteSide::Right => cx + w / 2.0 + 12.0,
            NoteSide::Left => cx - w / 2.0 - 12.0 - note_w,
        };
        let top = cy - note_h / 2.0;
        svg.rect_styled(
            left,
            top,
            note_w,
            note_h,
            2.0,
            theme.note_fill,
            theme.note_stroke,
            false,
        );
        for (i, line) in lines.iter().enumerate() {
            svg.text_styled(
                left + 10.0,
                top + 5.0 + (i as f64 + 0.5) * LINE_HEIGHT,
                line,
                Anchor::Start,
                FONT_SIZE,
                theme.ink,
                false,
                false,
            );
        }
    }
}

fn state_boundary(
    node: &NodeKind,
    size: (f64, f64),
    center: (f64, f64),
    toward: (f64, f64),
) -> (f64, f64) {
    let radius = match node {
        NodeKind::Start => Some(START_R),
        NodeKind::End => Some(END_OUTER_R),
        _ => None,
    };
    if let Some(r) = radius {
        let dx = toward.0 - center.0;
        let dy = toward.1 - center.1;
        let dist = (dx * dx + dy * dy).sqrt();
        if dist < 1e-9 {
            return center;
        }
        return (center.0 + dx * r / dist, center.1 + dy * r / dist);
    }
    rect_boundary(size, center, toward)
}

/// Reads `right of X` or `left of X`.
fn parse_note_place(place: &str) -> Option<(NoteSide, &str)> {
    let lower = place.to_ascii_lowercase();
    if lower.starts_with("right of ") {
        Some((NoteSide::Right, place.get(9..)?.trim()))
    } else if lower.starts_with("left of ") {
        Some((NoteSide::Left, place.get(8..)?.trim()))
    } else {
        None
    }
}

fn is_end_note(line: &str) -> bool {
    let mut words = line.split_whitespace();
    words.next().is_some_and(|w| w.eq_ignore_ascii_case("end"))
        && words.next().is_some_and(|w| w.eq_ignore_ascii_case("note"))
        && words.next().is_none()
}

fn unquote(text: &str) -> String {
    let trimmed = text.trim();
    trimmed
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .or_else(|| {
            trimmed
                .strip_prefix('\'')
                .and_then(|s| s.strip_suffix('\''))
        })
        .unwrap_or(trimmed)
        .to_owned()
}

/// Parses `"Long label" as s1` or `s1`.
fn parse_state_header(head: &str) -> (&str, Option<&str>) {
    if let Some((desc, id)) = head.rsplit_once(" as ") {
        return (id.trim(), Some(desc.trim()));
    }
    (head.trim(), None)
}

fn split_transition(line: &str) -> Option<(&str, &str, Option<String>)> {
    let (expr, label) = match line.split_once(':') {
        Some((e, l)) => (
            e.trim(),
            Some(l.trim().to_owned()).filter(|s| !s.is_empty()),
        ),
        None => (line.trim(), None),
    };
    let (from, to) = expr.split_once("-->").or_else(|| expr.split_once("->"))?;
    let from = from.trim();
    let to = to.trim();
    if from.is_empty() || to.is_empty() {
        return None;
    }
    Some((from, to, label))
}
