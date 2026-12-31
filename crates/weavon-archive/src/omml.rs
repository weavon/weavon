//! Office Math Markup Language (OMML) to TeX conversion.
//!
//! The output is the TeX that Pandoc writes for the same equation.

mod tex;

use crate::gather::{Gather as _, Put as _, one};
use weavon_ast::Text;

use crate::mathml::is_known_func;
use crate::xml::{XmlElement, XmlNode};

/// The math namespace of OOXML Transitional.
pub const M_NS_TRANSITIONAL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/math";
/// The math namespace of OOXML Strict.
pub const M_NS_STRICT: &str = "http://purl.oclc.org/ooxml/officeDocument/math";

/// The namespace of an element in an equation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OmmlNamespace {
    /// The math namespace.
    Math,
    /// The namespace of the prefix `w` at the root, WordprocessingML in a
    /// Word file.
    Word,
    /// A different namespace, or no namespace.
    Other,
}

/// An element of an XML tree that holds an equation.
pub trait OmmlNode<'a>: Copy {
    /// The child elements, in document order.
    fn children(self) -> impl Iterator<Item = Self> + 'a;
    /// The namespace of the element name.
    fn namespace(self) -> OmmlNamespace;
    /// The local part of the element name.
    fn local(self) -> &'a str;
    /// The attribute `local` in the math namespace, else the attribute
    /// `local` with no namespace.
    fn math_attr(self, local: &str) -> Option<&'a str>;
    /// Appends the text of the direct text children.
    fn push_text(self, out: &mut String);
}

/// Converts an `m:oMath` element of the tree of [`crate::xml`] into a TeX
/// string. Returns `None` when the element is not `m:oMath`.
pub fn omml_element_to_tex(math: &XmlElement, max_depth: usize) -> Option<Text> {
    let root = XmlMath {
        el: math,
        m_uri: root_binding(math, "m"),
        w_uri: root_binding(math, "w"),
    };
    (root.namespace() == OmmlNamespace::Math && root.local() == "oMath")
        .then(|| omml_to_tex(root, max_depth))
}

/// Converts an `m:oMath` element into a TeX string.
pub fn omml_to_tex<'a>(el: impl OmmlNode<'a>, max_depth: usize) -> Text {
    let mut reader = Reader {
        max_depth,
        text: String::new(),
    };
    // A cell of a matrix is one level deeper than the depth that `Reader`
    // counts for it, and a property is two levels below its element.
    let levels = max_depth.saturating_mul(2).saturating_add(3);
    let mut root = Vec::new();
    reader.copy(el, levels, false, &mut root);
    Text::new(tex::write(&joined(reader.list(&root, 0))))
}

/// Converts plain OMML runs into a TeX string. Each run is its `m:sty`
/// value and its text.
pub fn omml_runs_to_tex<'s>(runs: impl IntoIterator<Item = (Option<&'s str>, &'s str)>) -> Text {
    let mut items = Vec::new();
    for (sty, text) in runs {
        push_run(&mut items, text, RunStyle::Math(Style::of(None, sty)));
    }
    Text::new(tex::write(&joined(items)))
}

/// One item of an equation, in the shape that decides its TeX.
#[derive(Debug, PartialEq)]
enum Exp {
    /// One character of a run.
    Char(char),
    /// A run of ASCII digits.
    Number(String),
    /// A run whose whole text is an operator name, for example `sin`.
    Operator(String),
    /// The text of runs with `m:nor` or `m:lit`.
    Text(String),
    /// The items of runs in one math alphabet.
    Styled(Style, Vec<Exp>),
    Frac {
        num: Vec<Exp>,
        den: Vec<Exp>,
        bar: bool,
    },
    Root {
        degree: Vec<Exp>,
        body: Vec<Exp>,
    },
    Scripts {
        base: Vec<Exp>,
        sub: Option<Vec<Exp>>,
        sup: Option<Vec<Exp>>,
    },
    /// The scripts of `m:sPre`. The base follows as an [`Exp::Arg`].
    PreScripts {
        sub: Vec<Exp>,
        sup: Vec<Exp>,
    },
    /// The items of `m:box` other than one item. A part that joins runs
    /// (see [`Reader::list`]) holds its items instead.
    Group(Vec<Exp>),
    /// A list that is one item as it is and is in braces otherwise: the
    /// operand of `m:nary`, the name and the operand of `m:func`, the base
    /// of `m:sPre`.
    Arg(Vec<Exp>),
    /// The operator of `m:nary` with its limits.
    Nary {
        chr: String,
        sub: Vec<Exp>,
        sup: Vec<Exp>,
    },
    Delim {
        open: String,
        close: String,
        sep: String,
        parts: Vec<Vec<Exp>>,
    },
    /// A character above the body: `m:acc`, or `m:groupChr` at the top.
    Over {
        mark: String,
        body: Vec<Exp>,
    },
    /// `m:groupChr` at the bottom: the body is above the character.
    Under {
        mark: String,
        body: Vec<Exp>,
    },
    Bar {
        top: bool,
        body: Vec<Exp>,
    },
    Limit {
        base: Vec<Exp>,
        limit: Vec<Exp>,
        upper: bool,
    },
    /// A command with one argument, for example `\boxed`.
    Command(&'static str, Vec<Exp>),
    /// `m:m`: the rows of cells.
    Matrix(Vec<Vec<Vec<Exp>>>),
    /// `m:eqArr`: the rows. A `&` in a row separates two columns.
    EqArray(Vec<Vec<Exp>>),
}

/// A math alphabet of a run. Two adjacent runs in one alphabet share one
/// command, for example `\mathbf{ab}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Style {
    Roman,
    Bold,
    Italic,
    BoldItalic,
    Script,
    BoldScript,
    Fraktur,
    BoldFraktur,
    DoubleStruck,
    SansSerif,
    SansSerifBold,
    SansSerifItalic,
    SansSerifBoldItalic,
    Monospace,
}

impl Style {
    /// The alphabet of `m:scr` and `m:sty`. `None` is the plain alphabet.
    fn of(scr: Option<&str>, sty: Option<&str>) -> Option<Style> {
        let sty = match sty {
            Some(sty @ ("p" | "b" | "i" | "bi")) => Some(sty),
            _ => None,
        };
        Some(match (scr, sty) {
            (Some("script"), Some("b" | "bi")) => Style::BoldScript,
            (Some("script"), _) => Style::Script,
            (Some("fraktur"), Some("b" | "bi")) => Style::BoldFraktur,
            (Some("fraktur"), _) => Style::Fraktur,
            (Some("double-struck"), _) => Style::DoubleStruck,
            (Some("monospace"), _) => Style::Monospace,
            (Some("sans-serif"), Some("b")) => Style::SansSerifBold,
            (Some("sans-serif"), Some("i")) => Style::SansSerifItalic,
            (Some("sans-serif"), Some("bi")) => Style::SansSerifBoldItalic,
            (Some("sans-serif"), _) => Style::SansSerif,
            (_, Some("p")) => Style::Roman,
            (_, Some("b")) => Style::Bold,
            (_, Some("i")) => Style::Italic,
            (_, Some("bi")) => Style::BoldItalic,
            _ => return None,
        })
    }

    fn command(self) -> &'static str {
        match self {
            Style::Roman => "\\mathrm",
            Style::Bold | Style::BoldItalic | Style::SansSerifBold | Style::SansSerifBoldItalic => {
                "\\mathbf"
            }
            Style::Italic => "\\mathit",
            Style::Script | Style::BoldScript => "\\mathcal",
            Style::Fraktur | Style::BoldFraktur => "\\mathfrak",
            Style::DoubleStruck => "\\mathbb",
            Style::SansSerif | Style::SansSerifItalic => "\\mathsf",
            Style::Monospace => "\\mathtt",
        }
    }
}

fn is_roman_ident(ch: char) -> bool {
    matches!(
        ch,
        'A'..='Z'
            | 'a'..='z'
            | '\u{00B5}'
            | '\u{00F0}'
            | '\u{0131}'
            | '\u{0237}'
            | '\u{02C6}'..='\u{02C7}'
            | '\u{03B1}'..='\u{03C9}'
            | '\u{03D0}'..='\u{03D2}'
            | '\u{03D5}'..='\u{03D6}'
            | '\u{03DA}'..='\u{03E1}'
            | '\u{03F0}'..='\u{03F1}'
            | '\u{03F4}'..='\u{03F5}'
            | '\u{0428}'
            | '\u{2102}'
            | '\u{210A}'..='\u{210D}'
            | '\u{210F}'..='\u{2113}'
            | '\u{2115}'
            | '\u{2119}'..='\u{211D}'
            | '\u{2124}'
            | '\u{2126}'
            | '\u{2128}'
            | '\u{212B}'..='\u{212D}'
            | '\u{212F}'..='\u{2131}'
            | '\u{2133}'..='\u{2138}'
            | '\u{213D}'..='\u{213F}'
    ) || ('\u{1D400}'..='\u{1D7CB}').contains(&ch)
        && !matches!(
            ch,
            '\u{1D455}'
                | '\u{1D49D}'
                | '\u{1D4A0}'..='\u{1D4A1}'
                | '\u{1D4A3}'..='\u{1D4A4}'
                | '\u{1D4A7}'..='\u{1D4A8}'
                | '\u{1D4AD}'
                | '\u{1D4BA}'
                | '\u{1D4BC}'
                | '\u{1D4C4}'
                | '\u{1D506}'
                | '\u{1D50B}'..='\u{1D50C}'
                | '\u{1D515}'
                | '\u{1D51D}'
                | '\u{1D53A}'
                | '\u{1D53F}'
                | '\u{1D545}'
                | '\u{1D547}'..='\u{1D549}'
                | '\u{1D551}'
                | '\u{1D6A6}'..='\u{1D6A7}'
                | '\u{1D6C1}'
                | '\u{1D6DB}'
                | '\u{1D6FB}'
                | '\u{1D715}'
                | '\u{1D735}'
                | '\u{1D74F}'
                | '\u{1D76F}'
                | '\u{1D789}'
                | '\u{1D7A9}'
                | '\u{1D7C3}'
        )
}

/// How the text of a run is read.
#[derive(Clone, Copy)]
enum RunStyle {
    /// `m:nor` or `m:lit`: the text is `\text`.
    Text,
    /// Math in an alphabet. `None` is the plain alphabet.
    Math(Option<Style>),
}

fn push_run(out: &mut Vec<Exp>, text: &str, style: RunStyle) {
    if text.is_empty() {
        return;
    }
    match style {
        RunStyle::Text => out.push(Exp::Text(text.to_owned())),
        RunStyle::Math(None) => out.extend(run_items(text)),
        RunStyle::Math(Some(Style::Roman)) => {
            for item in run_items(text) {
                match item {
                    Exp::Char(ch) if is_roman_ident(ch) => {
                        out.push(Exp::Styled(Style::Roman, one(Exp::Char(ch))));
                    }
                    other => out.push(other),
                }
            }
        }
        RunStyle::Math(Some(style)) => out.push(Exp::Styled(style, run_items(text))),
    }
}

/// The items of a part that joins runs: the top level, `m:num`, `m:den`,
/// `m:sub`, `m:sup`, `m:lim` and `m:deg`. The items of a group join the
/// list, and adjacent runs in one alphabet, or adjacent text runs, become
/// one item. An `m:e` or an `m:fName` keeps its items as they are.
fn joined(items: Vec<Exp>) -> Vec<Exp> {
    let mut out: Vec<Exp> = Vec::with_capacity(items.len());
    let mut pending = items;
    pending.reverse();
    while let Some(item) = pending.pop() {
        match (out.last_mut(), item) {
            (_, Exp::Group(inner)) => pending.put_all(inner.into_iter().rev()),
            (Some(Exp::Text(previous)), Exp::Text(text)) => previous.push_str(&text),
            (Some(Exp::Styled(previous, list)), Exp::Styled(style, items))
                if *previous == style =>
            {
                list.extend(items);
            }
            (_, item) => out.push(item),
        }
    }
    out
}

fn run_items(text: &str) -> Vec<Exp> {
    if is_known_func(text) {
        return one(Exp::Operator(text.to_owned()));
    }
    let mut items = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch.is_ascii_digit() {
            let mut number = String::new();
            number.push(ch);
            let mut has_dot = false;
            while let Some(&next) = chars.peek() {
                if next.is_ascii_digit() {
                    number.push(next);
                    chars.next();
                } else if next == '.' && !has_dot {
                    let mut look = chars.clone();
                    look.next();
                    if look.peek().is_some_and(char::is_ascii_digit) {
                        has_dot = true;
                        number.push('.');
                        chars.next();
                    } else {
                        break;
                    }
                } else {
                    break;
                }
            }
            items.push(Exp::Number(number));
        } else {
            items.push(Exp::Char(ch));
        }
    }
    items
}

/// An element of an equation, so that [`Reader`] has one copy for each kind
/// of [`OmmlNode`].
#[derive(Clone, Copy)]
struct Node<'a> {
    namespace: OmmlNamespace,
    local: &'a str,
    /// The `m:val` of a child of a property element.
    val: Option<&'a str>,
    /// The place of the text of `t` in [`Reader::text`].
    text: (usize, usize),
    /// The number of nodes of the element, with the element itself.
    len: usize,
}

/// Returns `true` for a Word element that holds parts of an equation.
fn is_wrapper(local: &str) -> bool {
    weavon_ast::is_name!(local, "ins" | "sdt" | "sdtContent" | "smartTag")
}

/// An element: its node, and then the nodes of its descendants.
type Element<'n, 'a> = &'n [Node<'a>];

fn children<'n, 'a>(el: Element<'n, 'a>) -> impl Iterator<Item = Element<'n, 'a>> {
    let mut rest = el.get(1..).unwrap_or_default();
    std::iter::from_fn(move || {
        let (child, after) = rest.split_at_checked(rest.first()?.len)?;
        rest = after;
        Some(child)
    })
}

fn is_m(el: Element<'_, '_>, local: &str) -> bool {
    el.first()
        .is_some_and(|node| node.namespace == OmmlNamespace::Math && node.local == local)
}

fn m_child<'n, 'a>(el: Element<'n, 'a>, local: &str) -> Option<Element<'n, 'a>> {
    children(el).find(|child| is_m(child, local))
}

struct Reader {
    max_depth: usize,
    /// The text of each `t` of the equation.
    text: String,
}

impl Reader {
    /// Copies the parts of an element that the other methods read. In a
    /// property element, which has a name that ends in `Pr`, they read only
    /// the values of the children.
    #[inline(never)]
    fn copy<'a>(
        &mut self,
        el: impl OmmlNode<'a>,
        levels: usize,
        in_property: bool,
        nodes: &mut Vec<Node<'a>>,
    ) {
        let at = nodes.len();
        let mut node = Node {
            namespace: el.namespace(),
            local: el.local(),
            val: None,
            text: (0, 0),
            len: 1,
        };
        if in_property {
            node.val = el.math_attr("val");
        } else if node.local == "t" {
            let start = self.text.len();
            el.push_text(&mut self.text);
            node.text = (start, self.text.len());
        }
        nodes.push(node);
        if !in_property
            && levels > 0
            && match node.namespace {
                OmmlNamespace::Math => node.local != "t",
                OmmlNamespace::Word => is_wrapper(node.local),
                OmmlNamespace::Other => false,
            }
        {
            let is_property = node.local.ends_with("Pr");
            for child in el.children() {
                self.copy(child, levels - 1, is_property, nodes);
            }
            let len = nodes.len() - at;
            if let Some(node) = nodes.get_mut(at) {
                node.len = len;
            }
        }
    }

    /// The items of the children of `parent`.
    fn list(&self, parent: Element<'_, '_>, depth: usize) -> Vec<Exp> {
        let mut out = Vec::new();
        if depth <= self.max_depth {
            for child in children(parent) {
                self.node(child, depth + 1, &mut out);
            }
        }
        out
    }

    /// The items of the `m:{local}` child of `el`, or `None` when it is
    /// missing.
    fn part(&self, el: Element<'_, '_>, local: &str, depth: usize) -> Option<Vec<Exp>> {
        let items = self.list(m_child(el, local)?, depth + 1);
        Some(if matches!(local, "e" | "fName") {
            items
        } else {
            joined(items)
        })
    }

    /// The `m:val` of the `m:{local}` child of the property element of `el`.
    fn property<'a>(&self, el: Element<'_, 'a>, pr: &str, local: &str) -> Option<&'a str> {
        m_child(m_child(el, pr)?, local)?.first()?.val
    }

    fn on(&self, el: Element<'_, '_>, pr: &str, local: &str) -> bool {
        m_child(el, pr)
            .and_then(|pr| m_child(pr, local)?.first())
            .is_some_and(|flag| !matches!(flag.val, Some("0" | "off" | "false")))
    }

    fn node(&self, el: Element<'_, '_>, depth: usize, out: &mut Vec<Exp>) {
        let Some(node) = el.first().filter(|_| depth <= self.max_depth) else {
            return;
        };
        if node.namespace == OmmlNamespace::Math {
            // An element without a part that it needs gives nothing.
            let _ = self.element(node.local, el, depth, out);
        } else {
            // Only a wrapper of Word has children here.
            for child in children(el) {
                self.node(child, depth + 1, out);
            }
        }
    }

    fn element(
        &self,
        local: &str,
        el: Element<'_, '_>,
        depth: usize,
        out: &mut Vec<Exp>,
    ) -> Option<()> {
        let part = |local| self.part(el, local, depth);
        match local {
            "r" => self.run(el, out),
            "f" => out.push(Exp::Frac {
                num: part("num")?,
                den: part("den")?,
                bar: self.property(el, "fPr", "type") != Some("noBar"),
            }),
            "sSup" => out.push(Exp::Scripts {
                base: part("e")?,
                sub: None,
                sup: Some(part("sup").unwrap_or_default()),
            }),
            "sSub" => out.push(Exp::Scripts {
                base: part("e")?,
                sub: Some(part("sub").unwrap_or_default()),
                sup: None,
            }),
            "sSubSup" => out.push(Exp::Scripts {
                base: part("e")?,
                sub: Some(part("sub").unwrap_or_default()),
                sup: Some(part("sup").unwrap_or_default()),
            }),
            "sPre" => {
                let (sub, sup, base) = (part("sub")?, part("sup")?, part("e")?);
                out.push(Exp::PreScripts { sub, sup });
                out.push(Exp::Arg(base));
            }
            "rad" => out.push(Exp::Root {
                degree: part("deg").unwrap_or_default(),
                body: part("e")?,
            }),
            "nary" => {
                let (sub, sup) = (
                    part("sub").unwrap_or_default(),
                    part("sup").unwrap_or_default(),
                );
                let chr = self.property(el, "naryPr", "chr").unwrap_or("∫");
                out.push(Exp::Nary {
                    chr: chr.to_owned(),
                    sub,
                    sup,
                });
                if let Some(body) = part("e") {
                    out.push(Exp::Arg(body));
                }
            }
            "d" => out.push(self.delimiter(el, depth)),
            "func" => {
                let (name, body) = (part("fName")?, part("e")?);
                out.push(Exp::Arg(name));
                out.push(Exp::Arg(body));
            }
            "acc" => out.push(Exp::Over {
                mark: self
                    .property(el, "accPr", "chr")
                    .unwrap_or("\u{302}")
                    .to_owned(),
                body: part("e")?,
            }),
            "bar" => out.push(Exp::Bar {
                top: self.property(el, "barPr", "pos") == Some("top"),
                body: part("e")?,
            }),
            "groupChr" => {
                let body = part("e")?;
                let top = self.property(el, "groupChrPr", "pos") == Some("top");
                let mark = self
                    .property(el, "groupChrPr", "chr")
                    .unwrap_or(if top { "⏞" } else { "⏟" })
                    .to_owned();
                out.push(if top {
                    Exp::Over { mark, body }
                } else {
                    Exp::Under { mark, body }
                });
            }
            "limLow" | "limUpp" => out.push(Exp::Limit {
                base: part("e")?,
                limit: part("lim")?,
                upper: local == "limUpp",
            }),
            "box" => {
                let mut items = part("e")?;
                match items.len() {
                    1 => out.append(&mut items),
                    _ => out.push(Exp::Group(items)),
                }
            }
            "borderBox" => {
                let body = part("e")?;
                let rising = self.on(el, "borderBoxPr", "strikeBLTR");
                let falling = self.on(el, "borderBoxPr", "strikeTLBR");
                let command = match (rising, falling) {
                    (true, true) => "\\xcancel",
                    (true, false) => "\\cancel",
                    (false, true) => "\\bcancel",
                    (false, false) => "\\boxed",
                };
                out.push(Exp::Command(command, body));
            }
            "phant" => out.push(Exp::Command("\\phantom", part("e")?)),
            "m" => out.push(Exp::Matrix(
                children(el)
                    .filter(|row| is_m(row, "mr"))
                    .map(|row| self.cells(row, depth))
                    .gather(),
            )),
            "eqArr" => out.push(Exp::EqArray(self.cells(el, depth))),
            "e" | "oMath" => out.extend(self.list(el, depth)),
            _ => {}
        }
        Some(())
    }

    /// The items of each `m:e` child of `el`.
    fn cells(&self, el: Element<'_, '_>, depth: usize) -> Vec<Vec<Exp>> {
        children(el)
            .filter(|cell| is_m(cell, "e"))
            .map(|cell| self.list(cell, depth + 1))
            .gather()
    }

    fn delimiter(&self, el: Element<'_, '_>, depth: usize) -> Exp {
        let chr = |local, default: &str| {
            self.property(el, "dPr", local)
                .unwrap_or(default)
                .to_owned()
        };
        Exp::Delim {
            open: chr("begChr", "("),
            close: chr("endChr", ")"),
            sep: chr("sepChr", "|"),
            parts: self.cells(el, depth),
        }
    }

    fn run(&self, el: Element<'_, '_>, out: &mut Vec<Exp>) {
        let mut text = String::new();
        for child in children(el).filter_map(<[_]>::first) {
            if child.namespace != OmmlNamespace::Other {
                let (start, end) = child.text;
                text.push_str(self.text.get(start..end).unwrap_or_default());
            }
        }
        let rpr = m_child(el, "rPr");
        let flag = |local| m_child(rpr?, local)?.first();
        let value = |local| flag(local).and_then(|child| child.val);
        let style = if flag("nor").is_some() || flag("lit").is_some() {
            RunStyle::Text
        } else {
            RunStyle::Math(Style::of(value("scr"), value("sty")))
        };
        push_run(out, &text, style);
    }
}

#[derive(Clone, Copy)]
struct XmlMath<'a> {
    el: &'a XmlElement,
    m_uri: Option<&'a str>,
    w_uri: Option<&'a str>,
}

impl<'a> OmmlNode<'a> for XmlMath<'a> {
    fn children(self) -> impl Iterator<Item = Self> + 'a {
        self.el.elements().map(move |el| XmlMath { el, ..self })
    }

    fn namespace(self) -> OmmlNamespace {
        match self.el.name.ns.as_deref() {
            Some(ns) if ns == M_NS_TRANSITIONAL || ns == M_NS_STRICT || Some(ns) == self.m_uri => {
                OmmlNamespace::Math
            }
            Some(ns) if Some(ns) == self.w_uri => OmmlNamespace::Word,
            _ => OmmlNamespace::Other,
        }
    }

    fn local(self) -> &'a str {
        &self.el.name.local
    }

    fn math_attr(self, local: &str) -> Option<&'a str> {
        self.m_uri
            .and_then(|uri| self.el.attr(uri, local))
            .or_else(|| self.el.attr(M_NS_TRANSITIONAL, local))
            .or_else(|| self.el.attr(M_NS_STRICT, local))
            .or_else(|| self.el.attr_unqualified(local))
    }

    fn push_text(self, out: &mut String) {
        for node in &self.el.children {
            if let XmlNode::Text(text) = node {
                out.push_str(text);
            }
        }
    }
}

fn root_binding<'a>(math: &'a XmlElement, prefix: &str) -> Option<&'a str> {
    if let Some((_, uri)) = math
        .ns_decls
        .iter()
        .find(|(known, _)| known.as_deref() == Some(prefix))
    {
        return Some(uri);
    }
    let mut stack = one(math);
    while let Some(el) = stack.pop() {
        let names = std::iter::once(&el.name).chain(el.attrs.iter().map(|(name, _)| name));
        for name in names {
            if name.prefix.as_deref() == Some(prefix)
                && let Some(ns) = name.ns.as_deref()
            {
                return Some(ns);
            }
        }
        stack.extend(el.elements());
    }
    None
}

#[cfg(test)]
mod tests;
