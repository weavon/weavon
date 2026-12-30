//! The MathML of `weavon_math` as a tree of layout nodes.

use weavon_tagsoup::{BorrowedAttr, BorrowedTokenKind, BorrowedTokens, tokenize_borrowed};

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
    Scripts {
        base: Box<Node>,
        sub: Option<Box<Node>>,
        sup: Option<Box<Node>>,
    },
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

fn element(
    name: &str,
    attrs: &Attributes<'_>,
    content: Content,
    out: &mut Vec<Child>,
) -> Option<()> {
    let idx = crate::cold_tables::word_index(crate::cold_tables::MATHML_TAGS, name)?;
    let node = match idx {
        0 => return Some(()),
        1 => {
            let lines = content.children.into_iter().map(|child| match child {
                Child::Line(cells) => Some(cells),
                Child::Node(_) | Child::Cell(_) => None,
            });
            Node::Table(lines.collect::<Option<_>>()?)
        }
        2 => {
            let cells = content.children.into_iter().map(|child| match child {
                Child::Cell(cell) => Some(cell),
                Child::Node(_) | Child::Line(_) => None,
            });
            out.push(Child::Line(cells.collect::<Option<_>>()?));
            return Some(());
        }
        3 => {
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
        }
        4 => {
            if attrs.get("minsize").is_empty() {
                Node::Identifier {
                    italic: attrs.get("mathvariant").is_empty()
                        && content.text.chars().count() == 1,
                    text: content.text,
                }
            } else {
                return operator(&content.text, attrs, out);
            }
        }
        5 => Node::Number(content.text),
        6 => Node::Text(content.text),
        7 => return operator(&content.text, attrs, out),
        8 => Node::Space(attrs.number("width", "em")?),
        _ => composite(idx, attrs, content.nodes()?)?,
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

fn composite(idx: usize, attrs: &Attributes<'_>, nodes: Vec<Node>) -> Option<Node> {
    if matches!(idx, 9..=11) {
        return Some(row(nodes));
    }
    let mut parts = if matches!(idx, 12 | 14..=16) {
        vec![row(nodes)]
    } else {
        nodes
    }
    .into_iter()
    .map(Box::new);
    let base = parts.next()?;
    let mut next = |present: bool| match (present, parts.next()) {
        (true, None) | (false, Some(_)) => None,
        (_, part) => Some(part),
    };
    Some(match idx {
        12 | 13 => Node::Radical {
            body: base,
            degree: next(idx == 13)?,
        },
        14 => Node::Styled {
            display: attrs.get("displaystyle") == "true",
            body: base,
        },
        15 => Node::Phantom(base),
        16 => {
            let notation = attrs.get("notation");
            Node::Enclosed(
                Enclosure {
                    frame: notation == "box",
                    rising: notation.contains("updiagonalstrike"),
                    falling: notation.contains("downdiagonalstrike"),
                },
                base,
            )
        }
        17 => Node::Fraction {
            numerator: base,
            denominator: next(true)??,
            bar: attrs.get("linethickness") != "0",
        },
        18..=20 => Node::Scripts {
            base,
            sub: if idx == 19 { None } else { next(true)? },
            sup: next(idx != 18)?,
        },
        21..=23 => Node::Limits {
            base,
            under: if idx == 22 { None } else { next(true)? },
            over: next(idx != 21)?,
        },
        _ => return None,
    })
}
