//! The MathML of `weavon_math` as a tree of layout nodes.

use weavon_tagsoup::{BorrowedAttr, BorrowedTokenKind, BorrowedTokens, tokenize_borrowed};

/// The deepest element nesting that the tree keeps.
const MAX_DEPTH: usize = 96;

pub(super) enum Node {
    Row(Vec<Node>),
    Identifier {
        text: String,
        /// A single letter with no alphabet of its own.
        italic: bool,
    },
    Number(String),
    Text(String),
    Operator(Operator),
    /// A width in em.
    Space(f64),
    Fraction {
        numerator: Box<Node>,
        denominator: Box<Node>,
        bar: bool,
    },
    Radical {
        body: Box<Node>,
        degree: Option<Box<Node>>,
    },
    /// Scripts after the base.
    Scripts {
        base: Box<Node>,
        sub: Option<Box<Node>>,
        sup: Option<Box<Node>>,
    },
    /// Scripts and marks above and below the base.
    Limits {
        base: Box<Node>,
        under: Option<Box<Node>>,
        over: Option<Box<Node>>,
    },
    Styled {
        display: bool,
        body: Box<Node>,
    },
    Phantom(Box<Node>),
    Enclosed(Enclosure, Box<Node>),
    Table(Vec<Vec<Cell>>),
}

pub(super) struct Operator {
    pub(super) symbol: char,
    pub(super) size: OperatorSize,
    pub(super) form: Option<Form>,
    pub(super) accent: bool,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum OperatorSize {
    Normal,
    /// As tall as the row.
    Fence,
    /// A height in em.
    Fixed(f64),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Form {
    Prefix,
    Infix,
    Postfix,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Enclosure {
    pub(super) frame: bool,
    pub(super) rising: bool,
    pub(super) falling: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Align {
    Left,
    Center,
    Right,
}

pub(super) struct Cell {
    pub(super) align: Align,
    /// A column of an aligned pair, which touches the other column.
    pub(super) paired: bool,
    pub(super) body: Vec<Node>,
}

/// Reads one `<math>` element. Returns `None` for an element that the layout
/// does not know.
pub(super) fn parse(mathml: &str) -> Option<Node> {
    let tokens = tokenize_borrowed(mathml);
    let content = Reader {
        tokens: &tokens,
        next: 0,
    }
    .content(0)?;
    Some(row(content.nodes()?))
}

fn row(mut nodes: Vec<Node>) -> Node {
    if nodes.len() == 1
        && let Some(node) = nodes.pop()
    {
        return node;
    }
    Node::Row(nodes)
}

enum Child {
    Node(Node),
    Cell(Cell),
    Line(Vec<Cell>),
}

#[derive(Default)]
struct Content {
    children: Vec<Child>,
    text: String,
}

impl Content {
    fn nodes(self) -> Option<Vec<Node>> {
        self.children
            .into_iter()
            .map(|child| match child {
                Child::Node(node) => Some(node),
                Child::Cell(_) | Child::Line(_) => None,
            })
            .collect()
    }
}

struct Reader<'a> {
    tokens: &'a BorrowedTokens<'a>,
    next: usize,
}

impl Reader<'_> {
    /// Reads to the end tag of the open element.
    fn content(&mut self, depth: usize) -> Option<Content> {
        let mut content = Content::default();
        while let Some(token) = self.tokens.tokens.get(self.next) {
            self.next += 1;
            match &token.kind {
                BorrowedTokenKind::Text(text) => content.text.push_str(text),
                BorrowedTokenKind::Close(_) => break,
                BorrowedTokenKind::Comment(_) => {}
                BorrowedTokenKind::Open(name, attrs) => {
                    if depth >= MAX_DEPTH {
                        return None;
                    }
                    let attrs = Attributes(self.tokens.attrs(*attrs));
                    let inner = self.content(depth + 1)?;
                    element(name, &attrs, inner, &mut content.children)?;
                }
            }
        }
        Some(content)
    }
}

struct Attributes<'a>(&'a [BorrowedAttr<'a>]);

impl Attributes<'_> {
    fn get(&self, name: &str) -> &str {
        self.0
            .iter()
            .find(|(key, _)| key == name)
            .map_or("", |(_, value)| value)
    }

    fn number(&self, name: &str, unit: &str) -> Option<f64> {
        let value: f64 = self.get(name).strip_suffix(unit)?.parse().ok()?;
        value.is_finite().then_some(value)
    }
}

/// Adds the element `name` to `out`. An element with a wrong number of
/// children is `None`.
fn element(
    name: &str,
    attrs: &Attributes<'_>,
    content: Content,
    out: &mut Vec<Child>,
) -> Option<()> {
    let node = weavon_ast::match_name! { name,
        "annotation" => return Some(()),
        "mtable" => {
            let lines = content.children.into_iter().map(|child| match child {
                Child::Line(cells) => Some(cells),
                Child::Node(_) | Child::Cell(_) => None,
            });
            Node::Table(lines.collect::<Option<_>>()?)
        },
        "mtr" => {
            let cells = content.children.into_iter().map(|child| match child {
                Child::Cell(cell) => Some(cell),
                Child::Node(_) | Child::Line(_) => None,
            });
            out.push(Child::Line(cells.collect::<Option<_>>()?));
            return Some(());
        },
        "mtd" => {
            out.push(Child::Cell(Cell {
                align: match attrs.get("columnalign") {
                    "left" => Align::Left,
                    "right" => Align::Right,
                    _ => Align::Center,
                },
                paired: attrs.get("style").contains("padding"),
                body: content.nodes()?,
            }));
            return Some(());
        },
        "mi" => if attrs.get("minsize").is_empty() { Node::Identifier {
            italic: attrs.get("mathvariant").is_empty() && content.text.chars().count() == 1,
            text: content.text,
        } } else {
            return operator(&content.text, attrs, out);
        },
        "mn" => Node::Number(content.text),
        "mtext" => Node::Text(content.text),
        "mo" => return operator(&content.text, attrs, out),
        "mspace" => Node::Space(attrs.number("width", "em")?),
        name => composite(name, attrs, content.nodes()?)?,
    };
    out.push(Child::Node(node));
    Some(())
}

fn operator(text: &str, attrs: &Attributes<'_>, out: &mut Vec<Child>) -> Option<()> {
    let mut chars = text.chars();
    let symbol = chars.next();
    if chars.next().is_some() {
        out.push(Child::Node(Node::Text(text.to_owned())));
        return Some(());
    }
    // An empty delimiter (`\left.`) and an invisible operator draw nothing.
    let Some(symbol) = symbol.filter(|c| !matches!(c, '\u{2061}'..='\u{2064}')) else {
        return Some(());
    };
    let size = match (attrs.number("minsize", "%"), attrs.get("stretchy")) {
        (Some(percent), _) => OperatorSize::Fixed(percent / 100.0),
        (None, "true") => OperatorSize::Fence,
        (None, _) => OperatorSize::Normal,
    };
    out.push(Child::Node(Node::Operator(Operator {
        symbol,
        size,
        form: match attrs.get("form") {
            "prefix" => Some(Form::Prefix),
            "infix" => Some(Form::Infix),
            "postfix" => Some(Form::Postfix),
            _ => None,
        },
        accent: attrs.get("accent") == "true",
    })));
    Some(())
}

fn composite(name: &str, attrs: &Attributes<'_>, nodes: Vec<Node>) -> Option<Node> {
    let mut parts = match name {
        "msqrt" | "mstyle" | "mphantom" | "menclose" => vec![row(nodes)],
        "math" | "semantics" | "mrow" => return Some(row(nodes)),
        _ => nodes,
    }
    .into_iter()
    .map(Box::new);
    let base = parts.next()?;
    let mut next = |present: bool| match (present, parts.next()) {
        (true, None) | (false, Some(_)) => None,
        (_, part) => Some(part),
    };
    Some(weavon_ast::match_name! { name,
        "msqrt" => Node::Radical { body: base, degree: next(false)? },
        "mroot" => Node::Radical { body: base, degree: next(true)? },
        "mstyle" => Node::Styled { display: attrs.get("displaystyle") == "true", body: base },
        "mphantom" => Node::Phantom(base),
        "menclose" => {
            let notation = attrs.get("notation");
            let enclosure = Enclosure {
                frame: notation == "box",
                rising: notation.contains("updiagonalstrike"),
                falling: notation.contains("downdiagonalstrike"),
            };
            Node::Enclosed(enclosure, base)
        },
        "mfrac" => Node::Fraction {
            numerator: base,
            denominator: next(true)??,
            bar: attrs.get("linethickness") != "0",
        },
        "msub" => Node::Scripts { base, sub: next(true)?, sup: next(false)? },
        "msup" => Node::Scripts { base, sub: None, sup: next(true)? },
        "msubsup" => Node::Scripts { base, sub: next(true)?, sup: next(true)? },
        "munder" => Node::Limits { base, under: next(true)?, over: next(false)? },
        "mover" => Node::Limits { base, under: None, over: next(true)? },
        "munderover" => Node::Limits { base, under: next(true)?, over: next(true)? },
        _ => return None,
    })
}
