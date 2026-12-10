//! Office Math Markup Language (OMML) to TeX conversion.
//!
//! The reader builds an [`Exp`] tree from the `m:oMath` element, and
//! [`tex::write`] writes the TeX that Pandoc writes for the same equation.

mod tex;

use weavon_archive::mathml::is_known_func;
use weavon_archive::xml::XmlLimits;
use weavon_ast::Text;

use crate::ns::DocxNs;
use crate::xml::{CompactDoc, ElemRef};

/// Converts the serialized XML of one `m:oMath` element into a TeX string.
///
/// Other OOXML formats (for example PPTX) use this function. The XML must
/// declare each prefix that it uses. Returns `None` when the XML is not
/// well-formed or its root element is not `m:oMath`.
pub fn omml_xml_to_tex(xml: &str, limits: &XmlLimits, max_depth: usize) -> Option<Text> {
    let doc = CompactDoc::parse_bytes(xml.as_bytes().to_vec(), limits).ok()?;
    let ns = DocxNs::from_doc(&doc);
    let root = doc.root();
    ns.is_m(root, "oMath")
        .then(|| omml_to_tex(root, &ns, max_depth))
}

/// Converts an `m:oMath` element into a TeX string.
pub fn omml_to_tex(el: ElemRef<'_>, ns: &DocxNs, max_depth: usize) -> Text {
    let reader = Reader { ns, max_depth };
    Text::new(tex::write(&joined(reader.list(el, 0))))
}

/// Converts the pre-validated body of a simple `<m:oMath>...</m:oMath>` containing
/// only `<m:r>[<m:rPr><m:sty m:val="..." /></m:rPr>]<m:t>TEXT</m:t></m:r>` runs
/// directly into a TeX string without building an XML DOM.
pub(crate) fn omml_fast_runs_to_tex(body: &str) -> Text {
    let bytes = body.as_bytes();
    let len = bytes.len();
    let mut p = 0usize;
    let mut items = Vec::with_capacity(8);
    while p < len {
        // Expect `<m:r>`
        p += 5;
        let mut sty: Option<&str> = None;
        if bytes.get(p..p + 7) == Some(b"<m:rPr>") {
            p += 7;
            // Expect `<m:sty m:val="..."/>` or `<m:sty m:val="..." />`
            p += 14; // `<m:sty m:val="`
            let vs = p;
            while p < len && bytes[p] != b'"' {
                p += 1;
            }
            sty = body.get(vs..p);
            p += 1; // closing `"`
            if bytes.get(p) == Some(&b' ') {
                p += 1;
            }
            p += 2; // `/>`
            p += 8; // `</m:rPr>`
        }
        // Expect `<m:t>` or `<m:t xml:space="preserve">`
        if bytes.get(p..p + 5) == Some(b"<m:t>") {
            p += 5;
        } else {
            p += 26; // `<m:t xml:space="preserve">`
        }
        let ts = p;
        while p < len && bytes[p] != b'<' {
            p += 1;
        }
        let text = body.get(ts..p).unwrap_or_default();
        p += 12; // `</m:t></m:r>`
        push_run(&mut items, text, RunStyle::Math(Style::of(None, sty)));
    }
    Text::new(tex::write(&joined(items)))
}

/// One item of an equation, in the shape that decides its TeX.
#[derive(Debug, Clone, PartialEq)]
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
            Some(sty @ ("b" | "i" | "bi")) => Some(sty),
            _ => None,
        };
        Some(match (scr, sty) {
            (Some("script"), Some("b")) => Style::BoldScript,
            (Some("fraktur"), Some("b")) => Style::BoldFraktur,
            (Some("sans-serif"), Some("b")) => Style::SansSerifBold,
            (Some("sans-serif"), Some("i")) => Style::SansSerifItalic,
            (Some("sans-serif"), Some("bi")) => Style::SansSerifBoldItalic,
            (Some("sans-serif"), None) => Style::SansSerif,
            (_, Some("i")) => Style::Italic,
            (Some("script"), _) => Style::Script,
            (Some("fraktur"), _) => Style::Fraktur,
            (Some("double-struck"), Some("b")) => Style::Bold,
            (Some("double-struck"), _) => Style::DoubleStruck,
            (Some("monospace"), Some("b")) => Style::Bold,
            (Some("monospace"), _) => Style::Monospace,
            (_, Some("b")) => Style::Bold,
            (_, Some("bi")) => Style::BoldItalic,
            _ => return None,
        })
    }

    fn command(self) -> &'static str {
        match self {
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
            (_, Exp::Group(inner)) => pending.extend(inner.into_iter().rev()),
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
        return vec![Exp::Operator(text.to_owned())];
    }
    let mut items = Vec::new();
    let mut digits = String::new();
    for ch in text.chars() {
        if ch.is_ascii_digit() {
            digits.push(ch);
            continue;
        }
        if !digits.is_empty() {
            items.push(Exp::Number(std::mem::take(&mut digits)));
        }
        items.push(Exp::Char(ch));
    }
    if !digits.is_empty() {
        items.push(Exp::Number(digits));
    }
    items
}

struct Reader<'a> {
    ns: &'a DocxNs,
    max_depth: usize,
}

impl Reader<'_> {
    /// The items of the children of `parent`.
    fn list(&self, parent: ElemRef<'_>, depth: usize) -> Vec<Exp> {
        let mut out = Vec::new();
        if depth <= self.max_depth {
            for child in parent.elements() {
                self.node(child, depth + 1, &mut out);
            }
        }
        out
    }

    /// The items of the `m:{local}` child of `el`, or `None` when it is
    /// missing.
    fn part(&self, el: ElemRef<'_>, local: &str, depth: usize) -> Option<Vec<Exp>> {
        let items = self.list(self.ns.m_child(el, local)?, depth + 1);
        Some(if matches!(local, "e" | "fName") {
            items
        } else {
            joined(items)
        })
    }

    /// The `m:val` of the `m:{local}` child of the property element of `el`.
    fn property<'x>(&self, el: ElemRef<'x>, pr: &str, local: &str) -> Option<&'x str> {
        let pr = self.ns.m_child(el, pr)?;
        self.ns.m_attr(self.ns.m_child(pr, local)?, "val")
    }

    fn on(&self, el: ElemRef<'_>, pr: &str, local: &str) -> bool {
        self.ns
            .m_child(el, pr)
            .and_then(|pr| self.ns.m_child(pr, local))
            .is_some_and(|flag| !matches!(self.ns.m_attr(flag, "val"), Some("0" | "off" | "false")))
    }

    fn node(&self, el: ElemRef<'_>, depth: usize, out: &mut Vec<Exp>) {
        if depth > self.max_depth {
            return;
        }
        if !self.ns.in_m(el) {
            if self.ns.is_w(el, "ins")
                || self.ns.is_w(el, "sdt")
                || self.ns.is_w(el, "sdtContent")
                || self.ns.is_w(el, "smartTag")
            {
                for child in el.elements() {
                    self.node(child, depth + 1, out);
                }
            }
            return;
        }
        // An element without a part that it needs gives nothing.
        let _ = self.element(el, depth, out);
    }

    fn element(&self, el: ElemRef<'_>, depth: usize, out: &mut Vec<Exp>) -> Option<()> {
        let part = |local| self.part(el, local, depth);
        match el.local() {
            "r" => self.run(el, out),
            "f" => out.push(Exp::Frac {
                num: part("num")?,
                den: part("den")?,
                bar: self.property(el, "fPr", "type") != Some("noBar"),
            }),
            "sSup" => out.push(Exp::Scripts {
                base: part("e")?,
                sub: None,
                sup: Some(part("sup")?),
            }),
            "sSub" => out.push(Exp::Scripts {
                base: part("e")?,
                sub: Some(part("sub")?),
                sup: None,
            }),
            "sSubSup" => out.push(Exp::Scripts {
                base: part("e")?,
                sub: Some(part("sub")?),
                sup: Some(part("sup")?),
            }),
            "sPre" => {
                let (sub, sup, base) = (part("sub")?, part("sup")?, part("e")?);
                out.push(Exp::PreScripts { sub, sup });
                out.push(Exp::Arg(base));
            }
            "rad" => out.push(Exp::Root {
                degree: part("deg")?,
                body: part("e")?,
            }),
            "nary" => {
                let (sub, sup) = (part("sub")?, part("sup")?);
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
                    .unwrap_or(if top { "\u{FE37}" } else { "\u{FE38}" })
                    .to_owned();
                out.push(if top {
                    Exp::Over { mark, body }
                } else {
                    Exp::Under { mark, body }
                });
            }
            local @ ("limLow" | "limUpp") => out.push(Exp::Limit {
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
                el.elements()
                    .filter(|&row| self.ns.is_m(row, "mr"))
                    .map(|row| self.cells(row, depth))
                    .collect(),
            )),
            "eqArr" => out.push(Exp::EqArray(self.cells(el, depth))),
            "e" | "oMath" => out.extend(self.list(el, depth)),
            _ => {}
        }
        Some(())
    }

    /// The items of each `m:e` child of `el`.
    fn cells(&self, el: ElemRef<'_>, depth: usize) -> Vec<Vec<Exp>> {
        el.elements()
            .filter(|&cell| self.ns.is_m(cell, "e"))
            .map(|cell| self.list(cell, depth + 1))
            .collect()
    }

    fn delimiter(&self, el: ElemRef<'_>, depth: usize) -> Exp {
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

    fn run(&self, el: ElemRef<'_>, out: &mut Vec<Exp>) {
        let mut text = String::new();
        for child in el.elements() {
            if self.ns.is_m(child, "t") || self.ns.is_w(child, "t") {
                for chunk in child.text_chunks() {
                    text.push_str(chunk);
                }
            }
        }
        let rpr = self.ns.m_child(el, "rPr");
        let flag = |local| rpr.and_then(|pr| self.ns.m_child(pr, local));
        let value = |local| flag(local).and_then(|child| self.ns.m_attr(child, "val"));
        let style = if flag("nor").is_some() || flag("lit").is_some() {
            RunStyle::Text
        } else {
            RunStyle::Math(Style::of(value("scr"), value("sty")))
        };
        push_run(out, &text, style);
    }
}

#[cfg(test)]
mod tests;
