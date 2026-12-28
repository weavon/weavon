//! Mermaid C4 diagrams: `C4Context`, `C4Container`, `C4Component`,
//! `C4Dynamic` and `C4Deployment`.

use super::chart::{Chart, plain_text, split_list, text_size, wrap};
use super::graph::{Direction, Edge, Endpoint, Graph, NodeBox, render_with};
use super::style::{Property, Style};
use super::svg::{Anchor, BOLD_WIDTH_SCALE, Marker, Paint, Stroke, Svg, TextPaint, push_command};

const TEXT_WIDTH: f64 = 190.0;
const PAD: f64 = 16.0;
const NAME_FONT: f64 = 15.0;
const SMALL_FONT: f64 = 11.0;
const TEXT_FONT: f64 = 12.0;
/// The height of the figure above the text of a person.
const FIGURE: f64 = 34.0;
/// The space for the curved top of a database and the ends of a queue.
const CURVE: f64 = 12.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Form {
    Person,
    Box,
    Database,
    Queue,
}

/// A person, a system, a container or a component.
struct Element {
    form: Form,
    kind: &'static str,
    /// The fill, the border and the text color.
    colors: [&'static str; 3],
    name: Vec<String>,
    /// The kind and the technology in square brackets.
    role: Vec<String>,
    description: Vec<String>,
    style: Style,
}

/// The arguments of a C4 statement, such as `Person(a, "Name", $tags="x")`.
struct Arguments<'a> {
    line: usize,
    plain: Vec<&'a str>,
    named: Vec<(&'a str, &'a str)>,
}

impl Arguments<'_> {
    /// The argument with a name, or the one at `index`.
    fn text(&self, name: &str, index: usize) -> crate::StrResult<String> {
        let text = self
            .named
            .iter()
            .find(|(other, _)| *other == name)
            .map(|(_, value)| *value)
            .or_else(|| self.plain.get(index).copied());
        plain_text(text.unwrap_or_default(), self.line)
    }
}

pub(super) fn render_c4(chart: &Chart<'_>) -> crate::StrResult<String> {
    let statements = chart.statements()?;
    let mut graph = Graph::new(chart.limits);
    graph.direction = Direction::TopBottom;
    let mut elements: Vec<Element> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    let mut last_group = None;
    let mut lines = statements.lines.iter().peekable();
    while let Some(&(line, text)) = lines.next() {
        chart.budget.step()?;
        let fail = |error: crate::StrErr| error.at_line(line);
        if text == "}" {
            if open.pop().is_none() {
                return Err(fail("'}' without '{'".into()));
            }
            continue;
        }
        if text == "{" {
            open.push(
                last_group
                    .take()
                    .ok_or_else(|| fail("'{' without a boundary".into()))?,
            );
            continue;
        }
        let (name, arguments, block) = call(line, text).map_err(fail)?;
        let block = block || lines.peek().is_some_and(|(_, next)| *next == "{");
        if let Some(relation) = relation(name) {
            relate(&mut graph, relation, &arguments).map_err(fail)?;
        } else if let Some(kind) = boundary(name).filter(|(_, leaf)| block || !leaf) {
            let title = arguments.text("label", 1)?;
            let role = match arguments.text("type", 2)? {
                role if role.is_empty() => kind.0.to_owned(),
                role => role,
            };
            let title = if role.is_empty() {
                title
            } else {
                weavon_ast::join_text!(title, " [", role, "]")
            };
            let id = arguments.text("alias", 0)?;
            let group = graph.group(Some(&id), title, open.len()).map_err(fail)?;
            if text.ends_with('{') {
                open.push(group);
            } else {
                last_group = Some(group);
            }
        } else if let Some(element) = element(name, &arguments)? {
            let id = arguments.text("alias", 0)?;
            let index = graph.node(&id).map_err(fail)?;
            if index < elements.len() {
                return Err(fail(
                    weavon_ast::join_text!("the name '", id, "' is used twice").into(),
                ));
            }
            elements.push(element);
            graph.place_in_groups(&open, index);
        } else if name == "UpdateElementStyle" {
            let index = arguments.plain.first().and_then(|id| graph.find(id));
            if let Some(element) = index.and_then(|index| elements.get_mut(index)) {
                element.style = element_style(&arguments);
            }
        } else if !name.starts_with("Update") {
            return Err(fail(
                weavon_ast::join_text!("the C4 statement '", name, "' is not supported").into(),
            ));
        }
    }
    if !open.is_empty() {
        return Err("a boundary has no closing '}'".into());
    }
    if elements.is_empty() {
        return Err("the C4 diagram has no element".into());
    }
    let sizes: Vec<(f64, f64)> = elements.iter().map(measure).collect();
    let svg = render_with(
        &graph,
        &sizes,
        (chart.ids, &chart.theme),
        &super::metrics::Metrics::weavon(),
        chart.budget,
        &mut |svg, node| {
            if let Some(element) = elements.get(node.index) {
                draw_element(svg, element, node);
            }
        },
    )?;
    statements.finish(svg, "C4 diagram")
}

/// Splits `Name(arguments) {`.
fn call(line: usize, text: &str) -> crate::StrResult<(&str, Arguments<'_>, bool)> {
    let block = text.ends_with('{');
    let text = text.trim_end_matches('{').trim_end();
    let (name, rest) = text
        .split_once('(')
        .ok_or("a C4 statement needs a name and arguments in '(' and ')'")?;
    let list = rest
        .strip_suffix(')')
        .ok_or("the arguments of a C4 statement have no closing ')'")?;
    let mut arguments = Arguments {
        line,
        plain: Vec::new(),
        named: Vec::new(),
    };
    for part in split_list(list, ',') {
        match part.strip_prefix('$').and_then(|part| part.split_once('=')) {
            Some((name, value)) => arguments.named.push((name.trim(), value.trim())),
            None => arguments.plain.push(part),
        }
    }
    Ok((name.trim(), arguments, block))
}

/// The role of a boundary, and whether it is an element when it has no
/// block.
fn boundary(name: &str) -> Option<(&'static str, bool)> {
    Some(weavon_ast::match_name! { name,
        "Enterprise_Boundary" => ("Enterprise", false),
        "System_Boundary" => ("System", false),
        "Container_Boundary" => ("Container", false),
        "Boundary" => ("", false),
        "Deployment_Node" | "Node" | "Node_L" | "Node_R" => ("", true),
        _ => return None,
    })
}

struct Relation {
    /// The number of arguments before the two ends.
    skip: usize,
    /// The target is above the source.
    up: bool,
    head: bool,
    tail: bool,
}

fn relation(name: &str) -> Option<Relation> {
    let relation = |skip, up, head, tail| Relation {
        skip,
        up,
        head,
        tail,
    };
    Some(weavon_ast::match_name! { name,
        "Rel" | "Rel_D" | "Rel_Down" | "Rel_L" | "Rel_Left" | "Rel_R" | "Rel_Right" | "Rel_Neighbor" =>
            relation(0, false, true, false),
        "Rel_U" | "Rel_Up" => relation(0, true, true, false),
        "Rel_Back" | "Rel_Back_Neighbor" => relation(0, false, false, true),
        "BiRel" | "BiRel_D" | "BiRel_Down" | "BiRel_L" | "BiRel_Left" | "BiRel_R" | "BiRel_Right" | "BiRel_Neighbor" =>
            relation(0, false, true, true),
        "BiRel_U" | "BiRel_Up" => relation(0, true, true, true),
        "RelIndex" => relation(1, false, true, false),
        _ => return None,
    })
}

fn relate(
    graph: &mut Graph,
    relation: Relation,
    arguments: &Arguments<'_>,
) -> crate::StrResult<()> {
    let end = |name: &str, index: usize| -> crate::StrResult<Endpoint> {
        let id = arguments.text(name, index)?;
        graph
            .find(&id)
            .map(Endpoint::Node)
            .or_else(|| graph.group_named(&id).map(Endpoint::Group))
            .ok_or_else(|| weavon_ast::join_text!("there is no element '", id, "'").into())
    };
    let first = relation.skip;
    let (from, to) = (end("from", first)?, end("to", first + 1)?);
    let mut label = arguments.text("label", first + 2)?;
    let technology = arguments.text("techn", first + 3)?;
    if !technology.is_empty() {
        crate::util::push_parts(&mut label, &["<br>[", &technology, "]"]);
    }
    let arrow = |used: bool| used.then_some(Marker::Arrow);
    let (head, tail) = (arrow(relation.head), arrow(relation.tail));
    // The layout puts the source of an edge above its target.
    let (from, to, head, tail) = if relation.up {
        (to, from, tail, head)
    } else {
        (from, to, head, tail)
    };
    graph.edge(Edge {
        from,
        to,
        label: (!label.is_empty()).then_some(label),
        stroke: Stroke::Solid,
        head,
        tail,
    })
}

/// Reads an element statement, such as `ContainerDb_Ext`.
fn element(name: &str, arguments: &Arguments<'_>) -> crate::StrResult<Option<Element>> {
    let (base, external) = match name.strip_suffix("_Ext") {
        Some(base) => (base, true),
        None => (name, false),
    };
    let (base, form) = if let Some(base) = base.strip_suffix("Db") {
        (base, Form::Database)
    } else if let Some(base) = base.strip_suffix("Queue") {
        (base, Form::Queue)
    } else {
        (base, Form::Box)
    };
    const WHITE: &str = "#ffffff";
    let (kind, technology, colors, external_colors) = weavon_ast::match_name! { base,
        "Person" => ("Person", false, ["#08427b", "#073b6f", WHITE], ["#686868", "#5a5a5a", WHITE]),
        "System" => ("System", false, ["#1168bd", "#0f5ba7", WHITE], ["#757575", "#666666", WHITE]),
        "Container" => ("Container", true, ["#2f74c0", "#2866a8", WHITE], ["#757575", "#666666", WHITE]),
        "Component" => ("Component", true, ["#85bbf0", "#5d9bd8", "#1f1f1f"], ["#cccccc", "#a6a6a6", "#1f1f1f"]),
        "Deployment_Node" | "Node" | "Node_L" | "Node_R" => ("Node", true, [WHITE, "#707070", "#1f1f1f"], [WHITE, "#707070", "#1f1f1f"]),
        _ => return Ok(None),
    };
    let technology = if technology {
        arguments.text(if kind == "Node" { "type" } else { "techn" }, 2)?
    } else {
        String::new()
    };
    let position = if technology.is_empty() && kind != "Container" && kind != "Component" {
        2
    } else {
        3
    };
    let mut role = weavon_ast::join_text!(if external { "[External " } else { "[" }, kind);
    if !technology.is_empty() {
        crate::util::push_parts(&mut role, &[": ", &technology]);
    }
    role.push(']');
    let description = arguments.text("descr", position)?;
    let description = if description.is_empty() {
        Vec::new()
    } else {
        wrap(&description, TEXT_WIDTH, TEXT_FONT)
    };
    Ok(Some(Element {
        form: if kind == "Person" { Form::Person } else { form },
        kind,
        colors: if external { external_colors } else { colors },
        name: wrap(
            &arguments.text("label", 1)?,
            TEXT_WIDTH / BOLD_WIDTH_SCALE,
            NAME_FONT,
        ),
        role: wrap(&role, TEXT_WIDTH, SMALL_FONT),
        description,
        style: Style::EMPTY,
    }))
}

fn element_style(arguments: &Arguments<'_>) -> Style {
    let mut css = String::new();
    for (name, value) in &arguments.named {
        let property = weavon_ast::match_name! { name,
            "bgColor" => "fill:",
            "fontColor" => "color:",
            "borderColor" => "stroke:",
            _ => continue,
        };
        crate::util::push_parts(&mut css, &[property, value.trim_matches('"'), ","]);
    }
    Style::parse(&css)
}

fn measure(element: &Element) -> (f64, f64) {
    let name = text_size(&element.name, NAME_FONT);
    let role = text_size(&element.role, SMALL_FONT);
    let description = text_size(&element.description, TEXT_FONT);
    let width = (name.0 * BOLD_WIDTH_SCALE)
        .max(role.0)
        .max(description.0)
        .max(110.0);
    let mut height = name.1 + role.1 + 2.0 * PAD;
    if !element.description.is_empty() {
        height += description.1 + 8.0;
    }
    let width = width + 2.0 * PAD;
    match element.form {
        Form::Person => (width, height + FIGURE),
        Form::Database => (width, height + 2.0 * CURVE),
        Form::Queue => (width + 3.0 * CURVE, height),
        Form::Box => (width, height),
    }
}

fn draw_element(svg: &mut Svg, element: &Element, node: NodeBox) {
    let (x, y) = node.center;
    let (width, height) = node.size;
    let (left, top) = (x - width / 2.0, y - height / 2.0);
    let (right, bottom) = (left + width, top + height);
    let [fill, border, ink] = element.colors;
    let fill = element.style.get(Property::Fill).unwrap_or(fill);
    let ink = element.style.get(Property::Color).unwrap_or(ink);
    let paint = Paint {
        stroke: element.style.get(Property::Stroke).or(Some(border)),
        ..Paint::default()
    };
    // The front edge of a database or of a queue.
    let rim = Paint {
        stroke: Some(ink),
        opacity: Some("0.6"),
        ..Paint::default()
    };
    let bounds = (left, top, width, height);
    let mut text_top = top + PAD;
    match element.form {
        Form::Box => {
            let radius = if element.kind == "Component" {
                4.0
            } else {
                6.0
            };
            svg.rect_painted(left, top, width, height, radius, fill, paint, false);
        }
        Form::Person => {
            svg.rect_painted(left, top, width, height, 14.0, fill, paint, false);
            svg.circle(x, top + 15.0, 7.0, ink, ink);
            let mut data = String::new();
            let (low, high) = (top + 38.0, top + 24.0);
            push_command(&mut data, 'M', &[(x - 14.0, low)]);
            push_command(
                &mut data,
                'C',
                &[(x - 13.0, high), (x + 13.0, high), (x + 14.0, low)],
            );
            data.push_str(" Z");
            let paint = Paint {
                stroke: Some(ink),
                ..Paint::default()
            };
            svg.raw_path(&data, ink, paint, (x - 14.0, high, 28.0, 14.0));
            text_top += FIGURE;
        }
        Form::Database => {
            let (high, low) = (top + CURVE, bottom - CURVE);
            let (up, down) = (top - CURVE / 3.0, bottom + CURVE / 3.0);
            let mut data = String::new();
            push_command(&mut data, 'M', &[(left, high)]);
            push_command(&mut data, 'C', &[(left, up), (right, up), (right, high)]);
            push_command(&mut data, 'L', &[(right, low)]);
            push_command(&mut data, 'C', &[(right, down), (left, down), (left, low)]);
            data.push_str(" Z");
            svg.raw_path(&data, fill, paint, bounds);
            let back = 2.0 * high - up;
            let mut data = String::new();
            push_command(&mut data, 'M', &[(left, high)]);
            push_command(
                &mut data,
                'C',
                &[(left, back), (right, back), (right, high)],
            );
            svg.raw_path(&data, "none", rim, bounds);
            text_top += CURVE * 1.6;
        }
        Form::Queue => {
            let (near, far) = (left + CURVE, right - CURVE);
            let (out, beyond) = (left - CURVE / 3.0, right + CURVE / 3.0);
            let mut data = String::new();
            push_command(&mut data, 'M', &[(near, top)]);
            push_command(&mut data, 'L', &[(far, top)]);
            push_command(
                &mut data,
                'C',
                &[(beyond, top), (beyond, bottom), (far, bottom)],
            );
            push_command(&mut data, 'L', &[(near, bottom)]);
            push_command(&mut data, 'C', &[(out, bottom), (out, top), (near, top)]);
            svg.raw_path(&data, fill, paint, bounds);
            let back = 2.0 * far - beyond;
            let mut data = String::new();
            push_command(&mut data, 'M', &[(far, top)]);
            push_command(
                &mut data,
                'C',
                &[(back, top), (back, bottom), (far, bottom)],
            );
            svg.raw_path(&data, "none", rim, bounds);
        }
    }
    let x = if element.form == Form::Queue {
        x - CURVE / 2.0
    } else {
        x
    };
    let mut y = text_top;
    for (lines, font, bold) in [
        (&element.name, NAME_FONT, true),
        (&element.role, SMALL_FONT, false),
        (&element.description, TEXT_FONT, false),
    ] {
        if lines.is_empty() {
            continue;
        }
        if font == TEXT_FONT {
            y += 8.0;
        }
        let height = text_size(lines, font).1;
        let paint = TextPaint {
            fill: Some(ink),
            font_size: Some(font),
            bold,
            ..TextPaint::default()
        };
        svg.text_painted(x, y + height / 2.0, lines, Anchor::Middle, paint);
        y += height;
    }
}
