//! Converts presentation MathML to TeX.

mod fences;
mod symbols;

use weavon_ast::slicing::SliceExt as _;
use weavon_core::Limits;

use crate::xml::{self, XmlElement, XmlLimits, XmlNode, XmlOptions};
use fences::{fence, has_middle, plain_fence, resolve_fences, stretched_fence};
use symbols::{
    command_needs_space, escape_tex_text, math_chars, math_space, mathvariant_cmd, operator,
    over_accent_cmd, plain_math_letter, styled_unicode_ident, under_accent_cmd,
};
pub use symbols::{is_known_func, tex_delim};

/// Parses a MathML element and converts it to TeX within the XML limits.
pub fn mathml_str_to_tex(src: &str, limits: &XmlLimits, html_entities: bool) -> Option<String> {
    let options = XmlOptions {
        html_entities,
        ..XmlOptions::default()
    };
    let doc = xml::parse(src, limits, options).ok()?;
    mathml_to_tex(&doc.root, limits.max_depth)
}

/// Converts a `math` element into a TeX string. Returns `None` where
/// [`mathml_content_to_tex`] does. It also returns `None` for an empty result
/// when Pandoc does not read a child, such as a `semantics` element with only
/// an annotation.
pub fn mathml_to_tex(math: &XmlElement, max_depth: usize) -> Option<String> {
    mathml_content_to_tex(math, max_depth)
        .filter(|tex| !tex.is_empty() || math.elements().all(is_supported))
}

/// Converts a MathML element into TeX, which is empty for an element that
/// shows nothing. Returns `None` for an element with no TeX and for
/// elements nested deeper than `max_depth`, with `el` as the first level.
pub fn mathml_content_to_tex(el: &XmlElement, max_depth: usize) -> Option<String> {
    let mut ctx = MmlCtx {
        max_depth,
        in_script: false,
        unsupported: false,
    };
    // The content of an only row is the content of the formula.
    let (mut row, mut depth) = (el, 2);
    while let Some(child) = only_row(row) {
        row = child;
        depth += 1;
    }
    let tokens = ctx.parse_row_content(row, depth);
    (!ctx.unsupported).then(|| render_content(&tokens))
}

/// Returns the child that `maction` shows, or `None` when it has no child at
/// the position of its `selection` attribute. The first child is the default,
/// also for zero and for a negative position. The lowest number of 64 bits
/// wraps to a position without a child, as in Pandoc.
fn action_child(el: &XmlElement) -> Option<&XmlElement> {
    let position = el.attr_local("selection").and_then(selection_position);
    let index = position.unwrap_or_default().wrapping_sub(1).max(0);
    el.elements().nth(usize::try_from(index).ok()?)
}

/// Reads a decimal, `0x` or `0o` number as Pandoc does. A minus sign can come
/// before the number, and parentheses can enclose both. The number wraps at
/// 64 bits.
fn selection_position(text: &str) -> Option<i64> {
    let is_space = |c: char| c.is_whitespace() && !matches!(c, '\u{85}' | '\u{2028}' | '\u{2029}');
    let mut text = text.trim_matches(is_space);
    while let Some(inner) = text.strip_prefix('(').and_then(|t| t.strip_suffix(')')) {
        text = inner.trim_matches(is_space);
    }
    let (sign, number) = match text.strip_prefix('-') {
        Some(number) => (-1, number.trim_start_matches(is_space)),
        None => (1, text),
    };
    let (radix, digits) = match number.as_bytes() {
        [b'0', b'x' | b'X', ..] => (16, number.at(2..)),
        [b'0', b'o' | b'O', ..] => (8, number.at(2..)),
        _ => (10, number),
    };
    if digits.is_empty() {
        return None;
    }
    digits.chars().try_fold(0i64, |position, c| {
        let digit = sign * i64::from(c.to_digit(radix)?);
        Some(position.wrapping_mul(radix.into()).wrapping_add(digit))
    })
}

/// Tells whether Pandoc reads the element. The rules are from runs of the
/// oracle with each element name and with each number of children.
pub fn is_supported(element: &XmlElement) -> bool {
    let children = || element.elements();
    let is_row = |row: &XmlElement, labels: usize| {
        row.elements()
            .skip(labels)
            .all(|cell| cell.name.local == "mtd" && cell.elements().all(is_supported))
    };
    match element.name.local.as_str() {
        "mi" | "mn" | "mo" | "ms" | "mtext" | "mspace" | "merror" | "maligngroup"
        | "malignmark" => true,
        "mrow" | "mstyle" | "mpadded" | "mphantom" | "menclose" | "msqrt" | "mfenced" => {
            children().all(is_supported)
        }
        "mfrac" | "mroot" | "msub" | "msup" | "munder" | "mover" => {
            children().count() == 2 && children().all(is_supported)
        }
        "msubsup" | "munderover" => children().count() == 3 && children().all(is_supported),
        "semantics" => children().next().is_some_and(is_supported),
        "maction" => action_child(element).is_some_and(is_supported),
        "mmultiscripts" => children().all(|child| {
            matches!(child.name.local.as_str(), "none" | "mprescripts") || is_supported(child)
        }),
        "mtable" => children().all(|child| match child.name.local.as_str() {
            "mtr" => is_row(child, 0),
            "mlabeledtr" => is_row(child, 1),
            _ => false,
        }),
        _ => false,
    }
}

fn only_row(el: &XmlElement) -> Option<&XmlElement> {
    let mut children = el.elements();
    let child = match el.name.local.as_str() {
        "semantics" => children.next(),
        "maction" => action_child(el),
        "mmultiscripts" => None,
        _ => children.next().filter(|_| children.next().is_none()),
    };
    child.filter(|child| is_row(child))
}

fn is_row(el: &XmlElement) -> bool {
    match el.name.local.as_str() {
        "mrow" | "mstyle" | "mpadded" | "mmultiscripts" | "semantics" | "maction" => true,
        "menclose" => !is_box(el),
        _ => false,
    }
}

fn is_box(menclose: &XmlElement) -> bool {
    menclose.attr_local("notation") == Some("box")
}

/// Returns the text of a token element. Pandoc drops an element in it.
fn token_text(el: &XmlElement) -> String {
    let text: String = el
        .children
        .iter()
        .filter_map(|node| match node {
            XmlNode::Text(text) => Some(text.as_str()),
            XmlNode::Element(_) => None,
        })
        .collect();
    text.trim_matches(|ch: char| ch.is_ascii_whitespace())
        .to_owned()
}

#[derive(Debug, Clone)]
enum Tok {
    /// Identifier / variable (`x`, `\alpha`).
    Ident(String),
    /// Number (`2`, `12.5`).
    Num(String),
    /// Binary operator (`+`, `-`, `\cdot`, `\times`).
    Bin(String),
    /// Relation operator (`=`, `<`, `\leq`).
    Rel(String),
    /// Punctuation (`,`, `;`, `:`).
    Punct(String),
    /// Large operator (`\sum`, `\int`).
    Op(String),
    /// Opening delimiter (`(`, `[`, `\{`).
    Open(String),
    /// Closing delimiter (`)`, `]`, `\}`).
    Close(String),
    /// The delimiter `|` or `\|`. Its place in the row makes it an opening or
    /// a closing delimiter. Only `|` can also divide a fence.
    Bar(&'static str),
    Fence(String),
    /// The script of the delimiter before it, with its `^` or `_`.
    Script(String),
    /// Function (`\sin`, `\cos`, `\lim`).
    Func(String),
    Text(String),
    /// Explicit MathML spacing.
    Space(String),
    Raw(String),
    /// An expression that needs braces as the base of a script (`c^{2}`, `\sqrt{a}`).
    Compound(String),
    Empty,
}

impl Tok {
    fn text(&self) -> &str {
        match self {
            Self::Ident(s)
            | Self::Num(s)
            | Self::Bin(s)
            | Self::Rel(s)
            | Self::Punct(s)
            | Self::Op(s)
            | Self::Open(s)
            | Self::Close(s)
            | Self::Fence(s)
            | Self::Script(s)
            | Self::Func(s)
            | Self::Text(s)
            | Self::Space(s)
            | Self::Raw(s)
            | Self::Compound(s) => s,
            Self::Bar(s) => s,
            Self::Empty => "{}",
        }
    }

    /// The MathML specification ignores space-like elements for the form of an
    /// operator.
    fn has_place(&self) -> bool {
        !matches!(
            self,
            Self::Space(_) | Self::Text(_) | Self::Empty | Self::Script(_)
        )
    }

    fn is_fence(&self) -> bool {
        matches!(self, Self::Open(_) | Self::Close(_) | Self::Fence(_))
    }

    /// Pandoc reads the delimiter of a nested element as a symbol of the outer
    /// row.
    fn into_symbol(self) -> Self {
        match self {
            Self::Open(tex) | Self::Close(tex) | Self::Fence(tex) => Self::Raw(tex),
            Self::Bar(tex) => Self::Ident(tex.to_owned()),
            token => token,
        }
    }

    fn affects_spacing(&self) -> bool {
        matches!(self, Self::Space(_)) || !self.text().is_empty()
    }
}

struct MmlCtx {
    max_depth: usize,
    /// Pandoc does not stretch a fence in a script.
    in_script: bool,
    unsupported: bool,
}

impl MmlCtx {
    fn parse_node(&mut self, el: &XmlElement, depth: usize, out: &mut Vec<Tok>) {
        if depth > self.max_depth {
            self.unsupported = true;
            return;
        }
        weavon_ast::match_name! { el.name.local.as_str(),
            "semantics" => self.parse_semantics(el, depth, out),
            "annotation" | "annotation-xml" | "none" => {},
            "merror" | "maligngroup" | "malignmark" => out.push(Tok::Empty),
            "mrow" | "mstyle" | "mpadded" | "mmultiscripts" => {
                let content = self.parse_row_content(el, depth + 1);
                push_row(content, out);
            },
            "math" => out.extend(self.parse_children(el, depth + 1)),
            "maction" => match action_child(el) {
                Some(child) => self.parse_symbol(child, depth + 1, out),
                None => self.unsupported = true,
            },
            "mi" => self.parse_mi(el, out),
            "mn" => self.parse_mn(el, out),
            "mo" => self.parse_mo(el, out),
            "mtext" => self.parse_mtext(el, out),
            "ms" => self.parse_ms(el, out),
            "mspace" => self.parse_mspace(el, out),
            "msup" => self.parse_msup(el, depth, out),
            "msub" => self.parse_msub(el, depth, out),
            "msubsup" => self.parse_msubsup(el, depth, out),
            "mfrac" => self.parse_mfrac(el, depth, out),
            "msqrt" => self.parse_msqrt(el, depth, out),
            "mroot" => self.parse_mroot(el, depth, out),
            "mover" => self.parse_mover(el, depth, out),
            "munder" => self.parse_munder(el, depth, out),
            "munderover" => self.parse_munderover(el, depth, out),
            "mfenced" => self.parse_mfenced(el, depth, out),
            "mtable" => self.parse_mtable(el, depth, out),
            "mphantom" => self.parse_mphantom(el, depth, out),
            "menclose" => self.parse_menclose(el, depth, out),
            "mlongdiv" | "mstack" => self.unsupported = true,
            _ => self.parse_unknown(el, depth, out),
        }
    }

    fn parse_symbol(&mut self, el: &XmlElement, depth: usize, out: &mut Vec<Tok>) {
        let tokens = self.parse_single(el, depth);
        out.extend(tokens.into_iter().map(Tok::into_symbol));
    }

    fn parse_semantics(&mut self, el: &XmlElement, depth: usize, out: &mut Vec<Tok>) {
        // Only convert the first presentation child; ignore `<annotation>` / `<annotation-xml>`.
        if let Some(first) = el.elements().next()
            && !matches!(first.name.local.as_str(), "annotation" | "annotation-xml")
        {
            self.parse_symbol(first, depth + 1, out);
        }
    }

    fn parse_row_content(&mut self, el: &XmlElement, child_depth: usize) -> Vec<Tok> {
        if el.name.local == "mrow"
            && let Some(table) = self.fenced_matrix(el, child_depth)
        {
            vec![Tok::Raw(table)]
        } else {
            match el.name.local.as_str() {
                "mmultiscripts" => self.parse_mmultiscripts(el, child_depth),
                "semantics" | "maction" => self.parse_single(el, child_depth - 1),
                _ => self.parse_children(el, child_depth),
            }
        }
    }

    fn parse_mn(&self, el: &XmlElement, out: &mut Vec<Tok>) {
        out.push(Tok::Num(math_chars(&token_text(el))));
    }

    fn parse_mtext(&self, el: &XmlElement, out: &mut Vec<Tok>) {
        let text = token_text(el);
        out.push(match text.as_str() {
            "" => Tok::Text(String::new()),
            "\u{a0}" => Tok::Space("\\ ".to_owned()),
            "\u{2003}" => Tok::Space("\\quad".to_owned()),
            text => {
                let command = match el.attr_local("mathvariant") {
                    Some("bold" | "bold-italic") => "textbf",
                    Some("italic") => "textit",
                    _ => "text",
                };
                Tok::Text(format!("\\{command}{{{}}}", escape_tex_text(text)))
            }
        });
    }

    fn parse_ms(&self, el: &XmlElement, out: &mut Vec<Tok>) {
        let left = el.attr_local("lquote").unwrap_or("“");
        let right = el.attr_local("rquote").unwrap_or("”");
        let text = [left, &token_text(el), right].concat();
        out.push(Tok::Raw(format!("\\text{{{}}}", escape_tex_text(&text))));
    }

    fn parse_mspace(&self, el: &XmlElement, out: &mut Vec<Tok>) {
        out.push(Tok::Space(math_space(
            el.attr_local("width").unwrap_or_default(),
        )));
    }

    fn parse_msup(&mut self, el: &XmlElement, depth: usize, out: &mut Vec<Tok>) {
        let elems: Vec<&XmlElement> = el.elements().collect();
        if elems.len() >= 2 {
            let sup = superscript(self.render_script(elems.copy_at(1), depth + 1));
            self.push_script(elems.copy_at(0), sup, depth + 1, out);
        }
    }

    fn parse_msub(&mut self, el: &XmlElement, depth: usize, out: &mut Vec<Tok>) {
        let elems: Vec<&XmlElement> = el.elements().collect();
        if elems.len() >= 2 {
            let sub = self.render_script(elems.copy_at(1), depth + 1);
            self.push_script(elems.copy_at(0), format!("_{{{sub}}}"), depth + 1, out);
        }
    }

    fn push_script(&mut self, base: &XmlElement, script: String, depth: usize, out: &mut Vec<Tok>) {
        let base = self.parse_single(base, depth);
        let is_delimiter = matches!(
            base.as_slice(),
            [Tok::Open(_) | Tok::Close(_) | Tok::Bar(_)]
        );
        if is_delimiter && !self.in_script {
            out.extend(base);
            out.push(Tok::Script(script));
        } else {
            out.push(Tok::Compound(render_script_base(&base) + &script));
        }
    }

    fn parse_msubsup(&mut self, el: &XmlElement, depth: usize, out: &mut Vec<Tok>) {
        let elems: Vec<&XmlElement> = el.elements().collect();
        if elems.len() >= 3 {
            let base = render_script_base(&self.parse_single(elems.copy_at(0), depth + 1));
            let sub = self.render_script(elems.copy_at(1), depth + 1);
            let sup = superscript(self.render_script(elems.copy_at(2), depth + 1));
            out.push(Tok::Compound(format!("{base}_{{{sub}}}{sup}")));
        }
    }

    fn parse_mmultiscripts(&mut self, el: &XmlElement, depth: usize) -> Vec<Tok> {
        let children: Vec<&XmlElement> = el.elements().collect();
        let mut lists = children.split(|child| child.name.local == "mprescripts");
        let after = lists.next().unwrap_or_default();
        let before = lists.next().unwrap_or_default();
        self.unsupported |= lists.next().is_some();

        let mut content = Vec::new();
        content.push(match before {
            [] => Tok::Empty,
            _ => Tok::Compound(self.render_scripts("{}", before, depth)),
        });
        match after {
            [] => content.push(Tok::Empty),
            [base] => content.extend(self.parse_single(base, depth)),
            [base, after @ ..] => {
                let base = render_script_base(&self.parse_single(base, depth));
                content.push(Tok::Compound(self.render_scripts(&base, after, depth)));
            }
        }
        content
    }

    fn render_scripts(&mut self, base: &str, scripts: &[&XmlElement], depth: usize) -> String {
        let mut lists = [Vec::new(), Vec::new()];
        for pair in scripts.chunks(2) {
            for (list, script) in lists.iter_mut().zip(pair) {
                list.extend(self.parse_single(script, depth));
            }
        }
        let [sub, sup] = lists.map(render_group);
        let mut tex = format!("{base}_{{{sub}}}");
        if scripts.len() > 1 {
            tex.push_str(&superscript(sup));
        }
        tex
    }

    fn parse_mfrac(&mut self, el: &XmlElement, depth: usize, out: &mut Vec<Tok>) {
        let elems: Vec<&XmlElement> = el.elements().collect();
        if elems.len() >= 2 {
            let num = self.render_argument(elems.copy_at(0), depth + 1);
            let den = self.render_argument(elems.copy_at(1), depth + 1);
            out.push(Tok::Raw(format!("\\frac{{{num}}}{{{den}}}")));
        }
    }

    fn parse_msqrt(&mut self, el: &XmlElement, depth: usize, out: &mut Vec<Tok>) {
        let body = render_group(self.parse_children(el, depth + 1));
        out.push(Tok::Compound(format!("\\sqrt{{{body}}}")));
    }

    fn parse_mroot(&mut self, el: &XmlElement, depth: usize, out: &mut Vec<Tok>) {
        let elems: Vec<&XmlElement> = el.elements().collect();
        if elems.len() >= 2 {
            let body = self.render_argument(elems.copy_at(0), depth + 1);
            let deg = render_ungrouped(&self.parse_single(elems.copy_at(1), depth + 1));
            out.push(Tok::Compound(format!("\\sqrt[{deg}]{{{body}}}")));
        }
    }

    fn parse_mover(&mut self, el: &XmlElement, depth: usize, out: &mut Vec<Tok>) {
        let elems: Vec<&XmlElement> = el.elements().collect();
        if elems.len() >= 2 {
            let base_toks = self.parse_single(elems.copy_at(0), depth + 1);
            if elems.at(1).name.local == "mo"
                && let Some(cmd) = over_accent_cmd(&token_text(elems.copy_at(1)))
            {
                let base = render_content(&base_toks);
                out.push(Tok::Compound(format!("{cmd}{{{base}}}")));
            } else {
                let over = self.render_script(elems.copy_at(1), depth + 1);
                let tex = if matches!(base_toks.as_slice(), [Tok::Op(_) | Tok::Func(_)]) {
                    format!("{}\\limits^{{{over}}}", render_tokens(&base_toks))
                } else {
                    let base = render_content(&base_toks);
                    format!("\\overset{{{over}}}{{{base}}}")
                };
                out.push(Tok::Compound(tex));
            }
        }
    }

    fn parse_munder(&mut self, el: &XmlElement, depth: usize, out: &mut Vec<Tok>) {
        let elems: Vec<&XmlElement> = el.elements().collect();
        if elems.len() >= 2 {
            let base_toks = self.parse_single(elems.copy_at(0), depth + 1);
            let base = render_content(&base_toks);
            if elems.at(1).name.local == "mo"
                && let Some(cmd) = under_accent_cmd(&token_text(elems.copy_at(1)))
            {
                out.push(Tok::Compound(format!("{cmd}{{{base}}}")));
            } else {
                let under = self.render_script(elems.copy_at(1), depth + 1);
                let tex = if matches!(base_toks.as_slice(), [Tok::Op(_) | Tok::Func(_)]) {
                    format!("{base}\\limits_{{{under}}}")
                } else {
                    format!("\\underset{{{under}}}{{{base}}}")
                };
                out.push(Tok::Compound(tex));
            }
        }
    }

    fn parse_munderover(&mut self, el: &XmlElement, depth: usize, out: &mut Vec<Tok>) {
        let elems: Vec<&XmlElement> = el.elements().collect();
        if elems.len() >= 3 {
            let base_toks = self.parse_single(elems.copy_at(0), depth + 1);
            let base = render_content(&base_toks);
            let under = self.render_script(elems.copy_at(1), depth + 1);
            let over = self.render_script(elems.copy_at(2), depth + 1);
            if matches!(base_toks.as_slice(), [Tok::Op(_) | Tok::Func(_)]) {
                out.push(Tok::Compound(format!(
                    "{base}\\limits_{{{under}}}^{{{over}}}"
                )));
            } else {
                out.push(Tok::Compound(format!(
                    "\\underset{{{under}}}{{\\overset{{{over}}}{{{base}}}}}"
                )));
            }
        }
    }

    fn parse_mfenced(&mut self, el: &XmlElement, depth: usize, out: &mut Vec<Tok>) {
        let open = el.attr_local("open").unwrap_or("(");
        let close = el.attr_local("close").unwrap_or(")");
        let separators = el.attr_local("separators").unwrap_or(",");
        let mut separators = separators.chars().filter(|ch| !ch.is_whitespace());
        let mut separator = separators.next();
        let mut parts = Vec::new();
        for (index, child) in el.elements().enumerate() {
            if index != 0
                && let Some(ch) = separator
            {
                parts.push(Tok::Punct(ch.to_string()));
                separator = separators.next().or(separator);
            }
            self.parse_node(child, depth + 1, &mut parts);
        }
        let mut parts = self.resolve_fences(parts);
        if open.is_empty() && close.is_empty() {
            push_row(parts, out);
            return;
        }
        if el.elements().next().is_none() {
            parts.push(Tok::Empty);
        }
        if self.in_script || !has_middle(&parts) {
            drop_empty_rows(&mut parts);
            if parts.len() > 1 {
                parts = vec![Tok::Raw(format!("{{{}}}", render_tokens(&parts)))];
            }
        }
        let (left, right) = (tex_delim(open), tex_delim(close));
        out.push(Tok::Raw(if self.in_script {
            format!("{{{}}}", plain_fence(left, right, parts))
        } else {
            fence(left, right, parts)
        }));
    }

    fn parse_mtable(&mut self, el: &XmlElement, depth: usize, out: &mut Vec<Tok>) {
        out.push(Tok::Raw(self.render_table(el, depth, "matrix")));
    }

    fn parse_mphantom(&mut self, el: &XmlElement, depth: usize, out: &mut Vec<Tok>) {
        let body = render_group(self.parse_children(el, depth + 1));
        out.push(Tok::Compound(format!("\\phantom{{{body}}}")));
    }

    fn parse_menclose(&mut self, el: &XmlElement, depth: usize, out: &mut Vec<Tok>) {
        let content = self.parse_children(el, depth + 1);
        if is_box(el) {
            let body = render_group(content);
            out.push(Tok::Raw(format!("\\boxed{{{body}}}")));
        } else {
            push_row(content, out);
        }
    }

    fn parse_unknown(&mut self, el: &XmlElement, depth: usize, out: &mut Vec<Tok>) {
        out.extend(self.parse_children(el, depth + 1));
    }

    fn fenced_matrix(&mut self, el: &XmlElement, depth: usize) -> Option<String> {
        let mut elements = el.elements();
        let open = elements.next()?;
        if open.name.local != "mo" || open.attr_local("stretchy") != Some("true") {
            return None;
        }
        let table = elements.next()?;
        if table.name.local != "mtable" {
            return None;
        }
        let close = elements.next().map(XmlElement::all_text);
        if elements.next().is_some() {
            return None;
        }
        let environment = match (open.all_text().as_str(), close.as_deref()) {
            ("(", Some(")")) => "pmatrix",
            ("[", Some("]")) => "bmatrix",
            ("{", Some("}")) => "Bmatrix",
            ("{", None) => "cases",
            ("∣" | "|", Some("∣" | "|")) => "vmatrix",
            ("∥", Some("∥")) => "Vmatrix",
            _ => return None,
        };
        Some(self.render_table(table, depth, environment))
    }

    fn render_table(&mut self, table: &XmlElement, depth: usize, environment: &str) -> String {
        let rows: Vec<Vec<String>> = table
            .elements()
            .filter(|row| matches!(row.name.local.as_str(), "mtr" | "mlabeledtr"))
            .map(|row| {
                // The first cell of `mlabeledtr` is its label.
                let labels = usize::from(row.name.local == "mlabeledtr");
                row.elements()
                    .skip(labels)
                    .filter(|cell| cell.name.local == "mtd")
                    .map(|cell| {
                        let mut tokens = self.parse_children(cell, depth + 3);
                        tokens.retain(|token| !matches!(token, Tok::Empty));
                        render_ungrouped(&tokens)
                    })
                    .collect()
            })
            .collect();
        let columns = rows.iter().map(Vec::len).max().unwrap_or_default();
        // Limit the number of cells that padding can add to a sparse table.
        let pad = rows.len().saturating_mul(columns) <= Limits::default().max_table_cells;
        let mut tex = format!("\\begin{{{environment}}}\n");
        for (row_index, row) in rows.iter().enumerate() {
            if row_index != 0 {
                push_after_space(&mut tex, " \\\\\n");
            }
            let width = if pad { columns } else { row.len() };
            for column in 0..width {
                let cell = row.get(column).map_or("", String::as_str);
                if column != 0 {
                    push_after_space(&mut tex, " &");
                    if !cell.is_empty() || (column + 1 == width && row_index + 1 == rows.len()) {
                        tex.push(' ');
                    }
                }
                push_after_space(&mut tex, cell);
            }
        }
        if !rows.is_empty() {
            tex.push('\n');
        }
        tex.push_str(&format!("\\end{{{environment}}}"));
        tex
    }

    fn render_script(&mut self, el: &XmlElement, depth: usize) -> String {
        let outer = std::mem::replace(&mut self.in_script, true);
        let tex = self.render_argument(el, depth);
        self.in_script = outer;
        tex
    }

    fn render_argument(&mut self, el: &XmlElement, depth: usize) -> String {
        render_content(&self.parse_single(el, depth))
    }

    fn parse_children(&mut self, parent: &XmlElement, depth: usize) -> Vec<Tok> {
        let mut out = Vec::new();
        for child in parent.elements() {
            self.parse_node(child, depth, &mut out);
        }
        let row = self.resolve_fences(out);
        if has_middle(&row) && !self.in_script {
            return vec![Tok::Fence(stretched_fence(".", ".", row))];
        }
        row
    }

    fn resolve_fences(&self, tokens: Vec<Tok>) -> Vec<Tok> {
        if self.in_script {
            tokens
        } else {
            resolve_fences(tokens)
        }
    }

    fn parse_single(&mut self, el: &XmlElement, depth: usize) -> Vec<Tok> {
        if el.name.local == "none" {
            return vec![Tok::Empty];
        }
        let mut out = Vec::new();
        self.parse_node(el, depth, &mut out);
        // No row resolves the tokens of a single element, so a delimiter takes
        // its script here.
        match out.as_slice() {
            [Tok::Open(_), Tok::Script(_)] => self.resolve_fences(out),
            [_, Tok::Script(_)] => vec![Tok::Compound(render_tokens(&out))],
            _ => out,
        }
    }

    fn parse_mi(&self, el: &XmlElement, out: &mut Vec<Tok>) {
        let text = token_text(el);
        let trimmed = text.as_str();
        let variant = el.attr_local("mathvariant");
        if is_known_func(trimmed) {
            let function = weavon_ast::join_text!("\\", trimmed);
            out.push(Tok::Func(if variant == Some("normal") {
                format!("{{{function}}}")
            } else {
                function
            }));
            return;
        }
        if let Some(cmd) = mathvariant_cmd(variant) {
            let plain: String = trimmed.chars().map(plain_math_letter).collect();
            out.push(Tok::Ident(format!("{cmd}{{{}}}", math_chars(&plain))));
            return;
        }
        if let Some(styled) = styled_unicode_ident(trimmed) {
            out.push(Tok::Ident(styled));
            return;
        }
        let mapped = math_chars(trimmed);
        if trimmed.chars().count() > 1 {
            out.push(Tok::Ident(format!("{{{mapped}}}")));
        } else {
            out.push(Tok::Ident(mapped));
        }
    }

    fn parse_mo(&self, el: &XmlElement, out: &mut Vec<Tok>) {
        let text = token_text(el);
        let trimmed = text.as_str();
        if trimmed.is_empty() {
            out.push(Tok::Func("\\operatorname{}".to_owned()));
            return;
        }
        let is_stretchy = el.attr_local("stretchy") != Some("false");
        if matches!(trimmed, "|" | "‖") {
            let tex = if trimmed == "|" { "|" } else { "\\|" };
            out.push(match el.attr_local("form") {
                _ if !is_stretchy && tex == "|" => Tok::Ident(tex.to_owned()),
                _ if !is_stretchy => Tok::Raw(tex.to_owned()),
                Some("prefix") => Tok::Open(tex.to_owned()),
                Some("postfix") => Tok::Close(tex.to_owned()),
                _ => Tok::Bar(tex),
            });
            return;
        }
        if let Some((class, tex)) = operator(trimmed) {
            let tex = tex.to_owned();
            out.push(match class {
                1 => Tok::Bin(tex),
                2 => Tok::Rel(tex),
                3 => Tok::Ident(tex),
                4 => Tok::Op(tex),
                5 => Tok::Punct(tex),
                _ => Tok::Raw(tex),
            });
            return;
        }
        weavon_ast::match_name! { trimmed,
            "+" | "-" | "\u{2212}" => {
                let s = if trimmed == "\u{2212}" { "-" } else { trimmed };
                out.push(Tok::Bin(s.to_owned()));
            },
            "(" | "[" | "{" | "⟨" | "〈" | "⌊" | "⌈" | "⌋" | "⌉" | ")" | "]" | "}" | "⟩" | "〉" => {
                let tex = tex_delim(trimmed).to_owned();
                if !is_stretchy {
                    out.push(Tok::Raw(tex));
                } else if weavon_ast::is_name!(trimmed, "(" | "[" | "{" | "⟨" | "〈" | "⌊" | "⌈") {
                    out.push(Tok::Open(tex));
                } else {
                    out.push(Tok::Close(tex));
                }
            },
            "\u{2061}" | "\u{2062}" | "\u{2063}" | "\u{2064}" => {
                out.push(Tok::Ident(String::new()));
            },
            other => {
                if is_known_func(other) {
                    out.push(Tok::Func(weavon_ast::join_text!("\\", other)));
                } else if other.chars().count() > 1 && other.chars().any(char::is_alphanumeric) {
                    let name = math_chars(other);
                    out.push(Tok::Func(format!("\\operatorname{{{name}}}")));
                } else {
                    out.push(Tok::Ident(math_chars(other)));
                }
            }
        }
    }
}

fn push_row(mut tokens: Vec<Tok>, out: &mut Vec<Tok>) {
    drop_empty_rows(&mut tokens);
    match tokens.len() {
        0 => out.push(Tok::Empty),
        1 => out.extend(tokens.pop().map(Tok::into_symbol)),
        _ => out.push(Tok::Raw(format!("{{{}}}", render_content(&tokens)))),
    }
}

fn drop_empty_rows(tokens: &mut Vec<Tok>) {
    if tokens.len() > 1 {
        tokens.retain(|token| !matches!(token, Tok::Empty));
    }
}

fn render_group(mut tokens: Vec<Tok>) -> String {
    drop_empty_rows(&mut tokens);
    render_content(&tokens)
}

fn render_ungrouped(tokens: &[Tok]) -> String {
    match tokens {
        [Tok::Bin(operator) | Tok::Rel(operator)] => format!(" {operator} "),
        [] | [_] => render_tokens(tokens),
        _ => format!("{{{}}}", render_content(tokens)),
    }
}

fn render_script_base(base: &[Tok]) -> String {
    match base {
        [Tok::Bin(base) | Tok::Rel(base)] => format!(" {base}"),
        [base] if !matches!(base, Tok::Compound(_)) => base.text().to_owned(),
        tokens => format!("{{{}}}", render_content(tokens)),
    }
}

fn push_after_space(tex: &mut String, part: &str) {
    let part = part
        .strip_prefix(' ')
        .filter(|_| tex.ends_with(' '))
        .unwrap_or(part);
    tex.push_str(part);
}

fn superscript(tex: String) -> String {
    if tex == "'" {
        tex
    } else {
        format!("^{{{tex}}}")
    }
}

fn render_content(tokens: &[Tok]) -> String {
    let tex = render_tokens(tokens);
    if tokens
        .iter()
        .filter(|token| token.affects_spacing())
        .count()
        > 1
    {
        return tex;
    }
    strip_outer_braces(tex)
}

fn render_tokens(tokens: &[Tok]) -> String {
    let mut out = String::new();
    let mut previous: Option<&Tok> = None;
    for tok in tokens.iter().filter(|token| token.affects_spacing()) {
        let text = tok.text();
        // A space without a width does not end the space after an operator.
        if text.is_empty() && matches!(previous, Some(Tok::Bin(_) | Tok::Rel(_))) {
            continue;
        }
        let Some(p) = previous.replace(tok) else {
            out.push_str(text.strip_prefix(' ').unwrap_or(text));
            continue;
        };
        if text.is_empty() {
            continue;
        }
        let need_space = match (p, tok) {
            (Tok::Bin(_) | Tok::Rel(_), _) => true,
            (_, Tok::Bin(_) | Tok::Rel(_)) => true,
            (_, _) if p.text() == "\\parallel" || text == "\\parallel" => true,
            (Tok::Space(space), _) => {
                !space.ends_with(' ') && text.starts_with(char::is_alphanumeric)
            }
            _ => command_needs_space(p.text(), text),
        };
        if need_space && (!out.ends_with(' ') || matches!(p, Tok::Space(_))) {
            out.push(' ');
        }
        push_after_space(&mut out, text);
    }
    out
}

fn strip_outer_braces(tex: String) -> String {
    if !tex.starts_with('{') || !tex.ends_with('}') {
        return tex;
    }
    let mut depth = 0usize;
    let mut chars = tex.char_indices();
    while let Some((index, ch)) = chars.next() {
        match ch {
            '\\' => {
                chars.next();
            }
            '{' => depth += 1,
            '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    let is_whole = index + 1 == tex.len();
                    return if is_whole {
                        tex.at(1..index).to_owned()
                    } else {
                        tex
                    };
                }
            }
            _ => {}
        }
    }
    tex
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_row_of_open_delimiters_keeps_each_delimiter() {
        let limits = XmlLimits::default();
        let count = 5_000;
        let row = "<mo>(</mo>".repeat(count) + "<mi>x</mi>" + &"<mo>)</mo>".repeat(count);
        let tex = mathml_str_to_tex(&format!("<math>{row}</math>"), &limits, false).unwrap();
        assert_eq!(tex.matches('(').count(), count);
        assert_eq!(tex.matches(')').count(), count);
        assert_eq!(
            tex.matches("\\left").count(),
            tex.matches("\\right").count()
        );
        assert!(tex.len() < 20 * count);
    }

    #[test]
    fn mathml_string_accepts_local_names_and_optional_html_entities() {
        let limits = XmlLimits::default();
        for source in [
            "<math><msup><mi>x</mi><mn>2</mn></msup></math>",
            r#"<mml:math xmlns:mml="http://www.w3.org/1998/Math/MathML"><mml:msup><mml:mi>x</mml:mi><mml:mn>2</mml:mn></mml:msup></mml:math>"#,
        ] {
            assert_eq!(
                mathml_str_to_tex(source, &limits, false).as_deref(),
                Some("x^{2}")
            );
            assert_eq!(
                mathml_str_to_tex(
                    source,
                    &XmlLimits {
                        max_depth: 2,
                        ..limits
                    },
                    false
                ),
                None
            );
        }
        let source = "<math><mi>&alpha;</mi></math>";
        assert_eq!(
            mathml_str_to_tex(source, &limits, true).as_deref(),
            Some(r"\alpha")
        );
        assert_eq!(mathml_str_to_tex(source, &limits, false), None);
        assert_eq!(mathml_str_to_tex("<math><mi></math>", &limits, false), None);
    }

    /// Each expected child is from a run of the oracle.
    #[test]
    fn the_selection_of_an_action_is_a_number_of_64_bits() {
        let limits = XmlLimits::default();
        for (child, selections) in [
            (
                Some("a"),
                &[
                    "",
                    "0",
                    "1",
                    "-1",
                    "-2",
                    "+2",
                    "2.0",
                    "2e0",
                    "2_0",
                    "2 3",
                    "0x",
                    "0x2g",
                    "0o9",
                    "0b10",
                    "- - 2",
                    "--18446744073709551614",
                    "-(18446744073709551614)",
                    "(2",
                    "2)",
                    "(2)(3)",
                    "()",
                    "-",
                    "18446744073709551615",
                    "\u{ff12}",
                    "\u{85}2",
                    "2\u{2028}",
                    "(\u{2029}2)",
                ][..],
            ),
            (
                Some("b"),
                &[
                    "2",
                    "002",
                    " 2\n",
                    "\u{a0}2",
                    "\u{3000}2",
                    "0x2",
                    "0X02",
                    "0o2",
                    "0O2",
                    "(2)",
                    "( (0x2) )",
                    "18446744073709551618",
                    "0x10000000000000002",
                    "-18446744073709551614",
                    "-\n18446744073709551614",
                    "-0xffffffffFFFFFFFE",
                    "(-0o1777777777777777777776)",
                ],
            ),
            (Some("c"), &["3", "-18446744073709551613"]),
            (
                None,
                &[
                    "4",
                    "0xA",
                    "0x2e0",
                    "9223372036854775807",
                    "9223372036854775808",
                    "0x8000000000000000",
                    "-9223372036854775808",
                    "-9223372036854775809",
                    "-18446744073709551612",
                ],
            ),
        ] {
            for selection in selections {
                let mut action = xml::parse(
                    "<maction selection=''><mi>a</mi><mi>b</mi><mi>c</mi></maction>",
                    &limits,
                    XmlOptions::default(),
                )
                .unwrap()
                .root;
                action.attrs[0].1 = (*selection).into();
                let shown = action_child(&action).map(XmlElement::text);
                assert_eq!(shown.as_deref(), child, "{selection:?}");
            }
        }
    }

    #[test]
    fn each_element_is_one_nesting_level() {
        let limits = XmlLimits::default();
        for (source, levels) in [
            ("<math><mi>x</mi></math>", 2),
            ("<math><mrow><mi>x</mi></mrow></math>", 3),
            (
                "<math><mfrac><mrow><mi>x</mi></mrow><mi>y</mi></mfrac></math>",
                4,
            ),
            (
                "<math><mtable><mtr><mtd><mi>x</mi></mtd></mtr></mtable></math>",
                5,
            ),
        ] {
            let root = xml::parse(source, &limits, XmlOptions::default())
                .unwrap()
                .root;
            assert!(mathml_to_tex(&root, levels).is_some(), "{source}");
            assert_eq!(mathml_to_tex(&root, levels - 1), None, "{source}");
        }
    }
}

#[cfg(test)]
mod features_tests {
    use super::*;

    fn assert_tex(source: &str, expected: &str) {
        let limits = XmlLimits::default();
        let math = format!("<math>{source}</math>");
        assert_eq!(
            mathml_str_to_tex(&math, &limits, true).as_deref(),
            Some(expected)
        );
    }

    #[test]
    fn integral_with_thin_space() {
        assert_tex(
            r#"<msubsup><mo>∫</mo><mrow><mo>−</mo><mi>∞</mi></mrow><mi>∞</mi></msubsup>
               <msup><mi>e</mi><mrow><mo>−</mo><msup><mi>x</mi><mn>2</mn></msup></mrow></msup>
               <mspace width="thinmathspace"/><mi>d</mi><mi>x</mi><mo>=</mo>
               <msqrt><mi>π</mi></msqrt>"#,
            r"\int_{- \infty}^{\infty}e^{- x^{2}}\, dx = \sqrt{\pi}",
        );
    }

    #[test]
    fn sum_with_limits() {
        assert_tex(
            "<munderover><mo>∑</mo><mrow><mi>n</mi><mo>=</mo><mn>1</mn></mrow><mi>∞</mi></munderover>
             <mfrac><mn>1</mn><msup><mi>n</mi><mn>2</mn></msup></mfrac><mo>=</mo>
             <mfrac><msup><mi>π</mi><mn>2</mn></msup><mn>6</mn></mfrac>",
            r"\sum\limits_{n = 1}^{\infty}\frac{1}{n^{2}} = \frac{\pi^{2}}{6}",
        );
    }

    #[test]
    fn quadratic_formula_with_leading_minus() {
        assert_tex(
            "<mi>x</mi><mo>=</mo><mfrac>
               <mrow><mo>−</mo><mi>b</mi><mo>±</mo>
                 <msqrt><msup><mi>b</mi><mn>2</mn></msup><mo>−</mo><mn>4</mn><mi>a</mi><mi>c</mi></msqrt>
               </mrow>
               <mrow><mn>2</mn><mi>a</mi></mrow>
             </mfrac>",
            r"x = \frac{- b \pm \sqrt{b^{2} - 4ac}}{2a}",
        );
    }

    fn assert_basic_rows(number_attr: &str, ident_attr: &str, operator_attr: &str) {
        let source = format!(
            "<mrow><mn{number_attr}>2</mn><mo{operator_attr}> &#x2061;</mo><mi{ident_attr}>x</mi></mrow>
             <mrow><mo{operator_attr}>+</mo><mi{ident_attr}>y</mi><mo{operator_attr}>-</mo><mi{ident_attr}>z</mi></mrow>"
        );
        assert_tex(&source, "{2x}{+ y - z}");
    }

    #[test]
    fn groups_sibling_rows() {
        assert_basic_rows("", "", "");
    }

    #[test]
    fn groups_rows_with_operator_classes() {
        assert_basic_rows("", "", r#" class="test""#);
    }

    #[test]
    fn groups_rows_with_identifier_classes() {
        assert_basic_rows("", r#" class="test""#, "");
    }

    #[test]
    fn groups_rows_with_number_classes() {
        assert_basic_rows(r#" class="test""#, "", "");
    }

    #[test]
    fn complex_number_with_labeled_braces() {
        assert_tex(
            r#"<mrow><mi>c</mi><mo>=</mo><mover><mover><mrow>
                 <munder><munder>
                   <mrow><mspace width="1.1em"/><mi>a</mi><mspace width="1.1em"/></mrow>
                   <mo>⏟</mo>
                 </munder><mtext>real</mtext></munder>
                 <mo>+</mo>
                 <munder><munder>
                   <mrow><mspace width="1em"/><mi>b</mi><mo>&#x2062;</mo><mi>ⅈ</mi><mspace width="1em"/></mrow>
                   <mo>⏟</mo>
                 </munder><mtext>imaginary</mtext></munder>
               </mrow><mo>⏞</mo></mover><mtext>complex number</mtext></mover></mrow>"#,
            concat!(
                r"c = \overset{\text{complex number}}{\overbrace{",
                r"\underset{\text{real}}{\underbrace{\mspace{20mu} a\mspace{20mu}}}",
                r" + \underset{\text{imaginary}}{\underbrace{\quad b{\mathbb{i}}\quad}}}}",
            ),
        );
    }

    #[test]
    fn matrix_with_spans_and_named_operators() {
        let arrow = "<mtd><mo>⟶</mo></mtd>";
        let up = "<mtd><mo>↑</mo></mtd>";
        let operator = |name, argument| {
            format!("<mtd><mo>{name}</mo><mfenced><mi>{argument}</mi></mfenced></mtd>")
        };
        let source = format!(
            r#"<mtable>
             <mtr><mtd columnspan="2"/>{cov_l}{arrow}{non_k}{arrow}{cof_k}{arrow}{cof_l}{arrow}
               <mtd><msup><mn>2</mn><msub><mi>ℵ</mi><mn>0</mn></msub></msup></mtd>
             </mtr>
             <mtr><mtd columnspan="2"/><mtd rowspan="3"><mo>↑</mo></mtd><mtd/>{up}<mtd/>{up}
               <mtd/><mtd rowspan="3"><mo>↑</mo></mtd><mtd columnspan="2"/>
             </mtr>
             <mtr><mtd columnspan="4"/><mtd><mi>𝔟</mi></mtd>{arrow}<mtd><mi>𝔡</mi></mtd><mtd columnspan="5"/></mtr>
             <mtr><mtd columnspan="4"/>{up}<mtd/>{up}<mtd columnspan="5"/></mtr>
             <mtr><mtd><msub><mi>ℵ</mi><mn>1</mn></msub></mtd>
               {arrow}{add_l}{arrow}{add_k}{arrow}{cov_k}{arrow}{non_l}<mtd columnspan="2"/>
             </mtr>
             </mtable>"#,
            cov_l = operator("cov", "ℒ"),
            non_k = operator("non", "𝒦"),
            cof_k = operator("cof", "𝒦"),
            cof_l = operator("cof", "ℒ"),
            add_l = operator("add", "ℒ"),
            add_k = operator("add", "𝒦"),
            cov_k = operator("cov", "𝒦"),
            non_l = operator("non", "ℒ"),
        );
        assert_tex(
            &source,
            concat!(
                "\\begin{matrix}\n",
                r" & {\operatorname{cov}(\mathcal{L})} & \longrightarrow & {\operatorname{non}(\mathcal{K})}",
                r" & \longrightarrow & {\operatorname{cof}(\mathcal{K})} & \longrightarrow & {\operatorname{cof}(\mathcal{L})}",
                " & \\longrightarrow & 2^{\\aleph_{0}} \\\\\n",
                " & \\uparrow & & \\uparrow & & \\uparrow & & \\uparrow & & \\\\\n",
                " & {\\mathfrak{b}} & \\longrightarrow & {\\mathfrak{d}} & & & & & & \\\\\n",
                " & \\uparrow & & \\uparrow & & & & & & \\\\\n",
                r"\aleph_{1} & \longrightarrow & {\operatorname{add}(\mathcal{L})} & \longrightarrow & {\operatorname{add}(\mathcal{K})}",
                " & \\longrightarrow & {\\operatorname{cov}(\\mathcal{K})} & \\longrightarrow & {\\operatorname{non}(\\mathcal{L})} & \n",
                r"\end{matrix}",
            ),
        );
    }

    #[test]
    fn arabic_piecewise_function() {
        assert_tex(
            r#"<mrow>
             <mrow><mi>د</mi><mo>&#x2061;</mo><mrow><mo>(</mo><mi>س</mi><mo>)</mo></mrow></mrow>
             <mo>=</mo><mrow><mo>{</mo><mtable>
               <mtr>
                 <mtd><mrow><munderover><mo movablelimits="false">∑</mo>
                   <mrow><mi>ٮ</mi><mo>=</mo><mn>1</mn></mrow><mi>ص</mi></munderover>
                   <mo>&#x2061;</mo><msup><mi>س</mi><mi>ٮ</mi></msup></mrow></mtd>
                 <mtd><mrow><mtext>إذاكان </mtext><mi>س</mi><mo>&gt;</mo><mn>0</mn></mrow></mtd>
               </mtr>
               <mtr>
                 <mtd><mrow><msubsup><mo>∫</mo><mn>1</mn><mi>ص</mi></msubsup>
                   <mo>&#x2061;</mo><mrow><msup><mi>س</mi><mi>ٮ</mi></msup>
                     <mo>&#x2062;</mo><mi>ء</mi><mo>&#x2061;</mo><mi>س</mi></mrow></mrow></mtd>
                 <mtd><mrow><mtext>إذاكان </mtext><mi>س</mi><mo>∈</mo><mi>م</mi></mrow></mtd>
               </mtr>
               <mtr>
                 <mtd><mrow><mi>طا</mi><mo>&#x2061;</mo><mi>π</mi></mrow></mtd>
                 <mtd><mrow><mtext>غيرذلك </mtext><mrow>
                   <mo>(</mo><mtext>مع</mtext><mi>π</mi><mo>≃</mo><mn>3,141</mn><mo>)</mo>
                 </mrow></mrow></mtd>
               </mtr>
             </mtable></mrow></mrow>"#,
            concat!(
                "{د(س)} = \\left\\{ \\begin{matrix}\n",
                "{\\sum\\limits_{ٮ = 1}^{ص}س^{ٮ}} & {\\text{إذاكان}س > 0} \\\\\n",
                "{\\int_{1}^{ص}{س^{ٮ}ءس}} & {\\text{إذاكان}س \\in م} \\\\\n",
                "{{طا}\\pi} & {\\text{غيرذلك}\\left( \\text{مع}\\pi \\simeq 3,141 \\right)}\n",
                r"\end{matrix} \right.",
            ),
        );
    }

    #[test]
    fn reads_styled_letters_and_function_arguments() {
        assert_tex(
            r#"<mi mathvariant="bold-italic">𝒙</mi><mi mathvariant="script">ℒ</mi>
               <mi mathvariant="double-struck">ℝ</mi><mtext mathvariant="italic">𝑥</mtext>"#,
            r"\mathbf{x}\mathcal{L}\mathbb{R}\textit{𝑥}",
        );
        assert_tex(
            r#"<msub><mi mathvariant="normal">lim</mi><mrow><mi>x</mi><mo>→</mo><mn>0</mn></mrow></msub><mi>f</mi>"#,
            r"{\lim}_{x\rightarrow 0}f",
        );
    }

    #[test]
    fn reads_matrix_fences_and_nested_scripts() {
        assert_tex(
            r#"<mrow><mo stretchy="true">[</mo><mtable><mtr><mtd><mi>a</mi></mtd></mtr>
               <mtr><mtd><mi>b</mi></mtd></mtr></mtable><mo stretchy="true">]</mo></mrow>"#,
            "\\begin{bmatrix}\na \\\\\nb\n\\end{bmatrix}",
        );
        assert_tex(
            "<msup><msup><mi>x</mi><mi>y</mi></msup><mi>z</mi></msup>",
            "{x^{y}}^{z}",
        );
        assert_tex("<msup><mi>x</mi><mo>′</mo></msup>", "x'");
        assert_tex("<msup><mi>x</mi><mo>″</mo></msup>", "x^{''}");
    }

    #[test]
    fn long_division_requests_reader_fallback() {
        let math = r#"<math><mlongdiv longdivstyle="lefttop">
            <mn>3</mn><mn>435.3</mn><mn>1306</mn>
            <msgroup position="2" shift="-1">
              <msgroup><mn>12</mn><msline length="2"/></msgroup>
              <msgroup><mn>10</mn><mn>9</mn><msline length="2"/></msgroup>
              <msgroup><mn>16</mn><mn>15</mn><msline length="2"/><mn>1.0</mn></msgroup>
              <msgroup position="-1"><mn>9</mn><msline length="3"/><mn>1</mn></msgroup>
            </msgroup></mlongdiv></math>"#;
        assert_eq!(mathml_str_to_tex(math, &XmlLimits::default(), true), None);
    }
}
