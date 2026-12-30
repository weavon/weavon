//! The Presentation MathML tree, its reader, its writer and its canonical form.

use crate::error::SourceError;
use crate::symbols::{self, Class};
use crate::xml;

pub(crate) use fence::next_bars;
pub(crate) use normalize::{script_base, starts_argument};

mod fence;
mod normalize;
mod read;

/// The position of a formula in the text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Display {
    /// The formula is part of a line of text.
    #[default]
    Inline,
    /// The formula is a paragraph of its own.
    Block,
}

/// One node of a Presentation MathML tree.
///
/// A `Vec` holds a row of nodes, and a `Box` holds one argument. An argument
/// with no content is an empty [`Mrow`](Self::Mrow).
///
/// The tree keeps what changes the meaning of a formula. Attributes that only
/// change the layout, such as `lspace` and `mathsize`, have no place in it.
/// The Unicode math alphabets hold the styles bold, script, fraktur and so on,
/// so `<mi mathvariant="bold">x</mi>` is `Mi` with the text `𝐱`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MathNode {
    /// A complete formula.
    Math {
        /// The position of the formula in the text.
        display: Display,
        /// The content.
        body: Vec<MathNode>,
    },
    /// A group.
    Mrow(Vec<MathNode>),
    /// An identifier.
    Mi {
        /// The name.
        text: String,
        /// A single letter is upright, not italic. Longer names are always
        /// upright, and the flag is not set for them.
        upright: bool,
    },
    /// A number.
    Mn(String),
    /// An operator, a fence or a separator.
    Mo(String),
    /// Text. A space at the start or at the end is part of it.
    Mtext(String),
    /// White space.
    Mspace {
        /// The width as a MathML length.
        width: String,
    },
    /// A fraction.
    Mfrac {
        /// The upper part.
        numerator: Box<MathNode>,
        /// The lower part.
        denominator: Box<MathNode>,
        /// The fraction has a bar. A binomial coefficient has none.
        bar: bool,
    },
    /// A base with a superscript.
    Msup {
        /// The base.
        base: Box<MathNode>,
        /// The superscript.
        superscript: Box<MathNode>,
    },
    /// A base with a subscript.
    Msub {
        /// The base.
        base: Box<MathNode>,
        /// The subscript.
        subscript: Box<MathNode>,
    },
    /// A base with a subscript and a superscript.
    Msubsup {
        /// The base.
        base: Box<MathNode>,
        /// The subscript.
        subscript: Box<MathNode>,
        /// The superscript.
        superscript: Box<MathNode>,
    },
    /// A square root.
    Msqrt(Vec<MathNode>),
    /// A root with an index.
    Mroot {
        /// The content of the root.
        radicand: Box<MathNode>,
        /// The index, for example 3 for a cube root.
        index: Box<MathNode>,
    },
    /// A base with a limit or a mark below it.
    Munder {
        /// The base.
        base: Box<MathNode>,
        /// The part below the base.
        under: Box<MathNode>,
    },
    /// A base with a limit or a mark above it.
    Mover {
        /// The base.
        base: Box<MathNode>,
        /// The part above the base.
        over: Box<MathNode>,
    },
    /// A base with parts below and above it.
    Munderover {
        /// The base.
        base: Box<MathNode>,
        /// The part below the base.
        under: Box<MathNode>,
        /// The part above the base.
        over: Box<MathNode>,
    },
    /// Content with a line around it or through it.
    Menclose {
        /// The value of the `notation` attribute, for example `box`.
        notation: String,
        /// The content.
        body: Vec<MathNode>,
    },
    /// A table. Its children are [`Mtr`](Self::Mtr) nodes.
    Mtable(Vec<MathNode>),
    /// A table row. Its children are [`Mtd`](Self::Mtd) nodes.
    Mtr(Vec<MathNode>),
    /// A table cell.
    Mtd(Vec<MathNode>),
    /// A node with the MathML 4 attributes that state its meaning.
    Intent {
        /// The value of the `intent` attribute.
        intent: Option<String>,
        /// The value of the `arg` attribute.
        arg: Option<String>,
        /// The node that has the attributes.
        node: Box<MathNode>,
    },
}

impl Default for MathNode {
    /// An empty group.
    fn default() -> Self {
        Self::Mrow(Vec::new())
    }
}

impl MathNode {
    /// An identifier. A single letter is italic.
    #[must_use]
    pub fn mi(text: impl Into<String>) -> Self {
        Self::Mi {
            text: text.into(),
            upright: false,
        }
    }

    /// A number.
    #[must_use]
    pub fn mn(text: impl Into<String>) -> Self {
        Self::Mn(text.into())
    }

    /// An operator.
    #[must_use]
    pub fn mo(text: impl Into<String>) -> Self {
        Self::Mo(text.into())
    }

    /// Reads a formula from MathML source.
    ///
    /// The source is one element, normally `math`. Namespace prefixes, HTML
    /// entity names, `semantics`, `mfenced`, `mmultiscripts`, `mstyle` and
    /// `mathvariant` are permitted, and so is HTML markup inside a text, such
    /// as a link. The result is not in canonical form.
    ///
    /// # Errors
    ///
    /// The source is not well-formed, an element has the wrong number of
    /// children, or an element is not Presentation MathML.
    pub fn parse(source: &str) -> Result<Self, SourceError> {
        xml::parse_with(source, read::formula)
    }

    /// Writes the MathML element of the node.
    #[must_use]
    pub fn to_mathml(&self) -> String {
        self.to_mathml_with("")
    }

    pub(crate) fn to_mathml_with(&self, attributes: &str) -> String {
        let mut out = String::new();
        self.write(&mut out, attributes);
        out
    }

    fn intent_body(self) -> Self {
        match self {
            Self::Intent { .. } => Self::Mrow(vec![self]),
            _ => self,
        }
    }

    pub(crate) fn without_intent(&self) -> &Self {
        let mut current = self;
        while let Self::Intent { node, .. } = current {
            current = node;
        }
        current
    }

    pub(crate) fn operator_char(&self) -> Option<char> {
        match self.without_intent() {
            Self::Mo(text) => single_char(text),
            _ => None,
        }
    }

    pub(crate) fn operator_class(&self) -> Option<Class> {
        self.operator_char().and_then(symbols::class)
    }

    /// Gives the children in MathML order. An empty argument keeps its position.
    /// An intent describes its node and adds no navigation step.
    pub fn children(&self) -> impl DoubleEndedIterator<Item = &Self> {
        let empty: &[Self] = &[];
        let (row, slots) = match self.without_intent() {
            Self::Math { body, .. }
            | Self::Mrow(body)
            | Self::Msqrt(body)
            | Self::Menclose { body, .. }
            | Self::Mtable(body)
            | Self::Mtr(body)
            | Self::Mtd(body) => (body.as_slice(), [None; 3]),
            Self::Mfrac {
                numerator: first,
                denominator: second,
                ..
            }
            | Self::Msup {
                base: first,
                superscript: second,
            }
            | Self::Msub {
                base: first,
                subscript: second,
            }
            | Self::Mroot {
                radicand: first,
                index: second,
            }
            | Self::Munder {
                base: first,
                under: second,
            }
            | Self::Mover {
                base: first,
                over: second,
            } => (empty, [Some(first.as_ref()), Some(second.as_ref()), None]),
            Self::Msubsup {
                base: first,
                subscript: second,
                superscript: third,
            }
            | Self::Munderover {
                base: first,
                under: second,
                over: third,
            } => (
                empty,
                [
                    Some(first.as_ref()),
                    Some(second.as_ref()),
                    Some(third.as_ref()),
                ],
            ),
            Self::Mi { .. }
            | Self::Mn(_)
            | Self::Mo(_)
            | Self::Mtext(_)
            | Self::Mspace { .. }
            | Self::Intent { .. } => (empty, [None; 3]),
        };
        row.iter().chain(slots.into_iter().flatten())
    }

    pub(crate) fn depth(&self) -> usize {
        let mut depth = 1;
        let mut stack = vec![self.children()];
        while let Some(children) = stack.last_mut() {
            if let Some(child) = children.next() {
                stack.push(child.children());
                depth = depth.max(stack.len());
            } else {
                stack.pop();
            }
        }
        depth
    }

    fn write(&self, out: &mut String, attributes: &str) {
        match self {
            Self::Math { display, body } => {
                let display = match display {
                    Display::Inline => "",
                    Display::Block => " display=\"block\"",
                };
                let namespace = " xmlns=\"http://www.w3.org/1998/Math/MathML\"";
                element(out, "math", &[namespace, display, attributes], |out| {
                    write_all(out, body);
                });
            }
            Self::Mrow(body) => row(out, "mrow", attributes, body),
            Self::Mi { text, upright } => {
                let variant = if *upright {
                    " mathvariant=\"normal\""
                } else {
                    ""
                };
                element(out, "mi", &[variant, attributes], |out| {
                    escape_mathml(out, text)
                });
            }
            Self::Mn(text) => element(out, "mn", &[attributes], |out| escape_mathml(out, text)),
            Self::Mo(text) => element(out, "mo", &[attributes], |out| escape_mathml(out, text)),
            Self::Mtext(text) => element(out, "mtext", &[attributes], |out| {
                let inner = text.trim_matches(' ');
                let start = text.len() - text.trim_start_matches(' ').len();
                let end = text.len() - start - inner.len();
                out.extend(std::iter::repeat_n('\u{a0}', start));
                escape_mathml(out, inner);
                out.extend(std::iter::repeat_n('\u{a0}', end));
            }),
            Self::Mspace { width } => {
                let width = attribute("width", width);
                element(out, "mspace", &[&width, attributes], |_| {});
            }
            Self::Mfrac {
                numerator,
                denominator,
                bar,
            } => {
                let line = if *bar { "" } else { " linethickness=\"0\"" };
                element(out, "mfrac", &[line, attributes], |out| {
                    numerator.write(out, "");
                    denominator.write(out, "");
                });
            }
            Self::Msup { base, superscript } => {
                slots(out, "msup", attributes, &[base, superscript]);
            }
            Self::Msub { base, subscript } => slots(out, "msub", attributes, &[base, subscript]),
            Self::Msubsup {
                base,
                subscript,
                superscript,
            } => slots(out, "msubsup", attributes, &[base, subscript, superscript]),
            Self::Msqrt(body) => row(out, "msqrt", attributes, body),
            Self::Mroot { radicand, index } => {
                slots(out, "mroot", attributes, &[radicand, index]);
            }
            Self::Munder { base, under } => {
                let accent = accent_attribute(under, " accentunder=\"true\"");
                slots(
                    out,
                    "munder",
                    &format!("{accent}{attributes}"),
                    &[base, under],
                );
            }
            Self::Mover { base, over } => {
                let accent = accent_attribute(over, " accent=\"true\"");
                slots(
                    out,
                    "mover",
                    &format!("{accent}{attributes}"),
                    &[base, over],
                );
            }
            Self::Munderover { base, under, over } => {
                slots(out, "munderover", attributes, &[base, under, over]);
            }
            Self::Menclose { notation, body } => {
                let notation = attribute("notation", notation);
                row(out, "menclose", &format!("{notation}{attributes}"), body);
            }
            Self::Mtable(body) => row(out, "mtable", attributes, body),
            Self::Mtr(body) => row(out, "mtr", attributes, body),
            Self::Mtd(body) => row(out, "mtd", attributes, body),
            Self::Intent { intent, arg, node } => {
                let mut own = String::new();
                for (name, value) in [("intent", intent), ("arg", arg)] {
                    if let Some(value) = value {
                        own.push_str(&attribute(name, value));
                    }
                }
                node.write(out, &format!("{own}{attributes}"));
            }
        }
    }
}

pub(crate) fn single_char(text: &str) -> Option<char> {
    let mut chars = text.chars();
    chars.next().filter(|_| chars.next().is_none())
}

fn accent_attribute(mark: &MathNode, attribute: &'static str) -> &'static str {
    match mark.operator_char().and_then(symbols::accent_mark) {
        Some(_) => attribute,
        None => "",
    }
}

fn element(out: &mut String, name: &str, attributes: &[&str], body: impl FnOnce(&mut String)) {
    out.push('<');
    out.push_str(name);
    for attribute in attributes {
        out.push_str(attribute);
    }
    out.push('>');
    body(out);
    out.push_str("</");
    out.push_str(name);
    out.push('>');
}

fn row(out: &mut String, name: &str, attributes: &str, body: &[MathNode]) {
    element(out, name, &[attributes], |out| write_all(out, body));
}

fn slots(out: &mut String, name: &str, attributes: &str, nodes: &[&MathNode]) {
    element(out, name, &[attributes], |out| {
        for node in nodes {
            node.write(out, "");
        }
    });
}

fn write_all(out: &mut String, nodes: &[MathNode]) {
    for node in nodes {
        node.write(out, "");
    }
}

pub(crate) fn attribute(name: &str, value: &str) -> String {
    let mut out = format!(" {name}=\"");
    escape_mathml(&mut out, value);
    out.push('"');
    out
}

fn escape_mathml(out: &mut String, text: &str) {
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ if !xml::xml_char(ch) => out.push(char::REPLACEMENT_CHARACTER),
            _ => out.push(ch),
        }
    }
}
