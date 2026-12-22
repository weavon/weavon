//! Converts presentation MathML to TeX.

mod symbols;

use weavon_ast::slicing::SliceExt as _;
use weavon_core::Limits;

use crate::xml::{self, XmlElement, XmlLimits, XmlNode, XmlOptions};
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

/// Converts a MathML element into a TeX string.
/// Returns `None` if the element has no convertible MathML content (e.g. StarMath-only `<semantics>`).
pub fn mathml_to_tex(el: &XmlElement, max_depth: usize) -> Option<String> {
    mathml_content_to_tex(el, max_depth).filter(|tex| !tex.is_empty())
}

/// Converts a MathML element into TeX, which is empty for an element that
/// shows nothing. Returns `None` for an element with no TeX and for
/// elements nested deeper than `max_depth`, with `el` as the first level.
pub fn mathml_content_to_tex(el: &XmlElement, max_depth: usize) -> Option<String> {
    let mut ctx = MmlCtx {
        max_depth,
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
/// the position of its `selection` attribute. A position that is no positive
/// integer is the first one.
pub fn action_child(el: &XmlElement) -> Option<&XmlElement> {
    let selection = el.attr_local("selection").unwrap_or_default().trim();
    let selection = selection.parse::<usize>().unwrap_or_default().max(1);
    el.elements().nth(selection - 1)
}

/// Returns the only child element of `el` when it is a row.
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

/// Tells whether `el` groups its content and draws nothing.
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
    /// Function (`\sin`, `\cos`, `\lim`).
    Func(String),
    /// Explicit MathML spacing.
    Space(String),
    /// Pre-formatted TeX expression (`\frac{a}{b}`, `{...}`).
    Raw(String),
    /// An expression that needs braces as the base of a script (`c^{2}`, `\sqrt{a}`).
    Compound(String),
    /// A row without content. A row drops it when it has other content.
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
            | Self::Func(s)
            | Self::Space(s)
            | Self::Raw(s)
            | Self::Compound(s) => s,
            Self::Empty => "{}",
        }
    }

    /// Tells whether the token takes part in the spacing, as a space without
    /// a width does.
    fn is_visible(&self) -> bool {
        matches!(self, Self::Space(_)) || !self.text().is_empty()
    }
}

/// Each `depth` of a method is the nesting level of its first argument, and
/// for `parse_children` the level of the children.
struct MmlCtx {
    max_depth: usize,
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
                Some(child) => self.parse_node(child, depth + 1, out),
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

    fn parse_semantics(&mut self, el: &XmlElement, depth: usize, out: &mut Vec<Tok>) {
        // Only convert the first presentation child; ignore `<annotation>` / `<annotation-xml>`.
        if let Some(first) = el.elements().next()
            && !matches!(first.name.local.as_str(), "annotation" | "annotation-xml")
        {
            self.parse_node(first, depth + 1, out);
        }
    }

    /// Returns the content of a row with its empty rows.
    fn parse_row_content(&mut self, el: &XmlElement, depth: usize) -> Vec<Tok> {
        if el.name.local == "mrow"
            && let Some(table) = self.fenced_matrix(el, depth)
        {
            vec![Tok::Raw(table)]
        } else {
            match el.name.local.as_str() {
                "mmultiscripts" => self.parse_mmultiscripts(el, depth),
                "semantics" | "maction" => self.parse_single(el, depth - 1),
                _ => self.parse_children(el, depth),
            }
        }
    }

    fn parse_mn(&self, el: &XmlElement, out: &mut Vec<Tok>) {
        out.push(Tok::Num(math_chars(&token_text(el))));
    }

    fn parse_mtext(&self, el: &XmlElement, out: &mut Vec<Tok>) {
        let text = token_text(el);
        out.push(match text.as_str() {
            "" => Tok::Raw(String::new()),
            "\u{a0}" => Tok::Space("\\ ".to_owned()),
            "\u{2003}" => Tok::Space("\\quad".to_owned()),
            text => {
                let command = match el.attr_local("mathvariant") {
                    Some("bold" | "bold-italic") => "textbf",
                    Some("italic") => "textit",
                    _ => "text",
                };
                Tok::Raw(format!("\\{command}{{{}}}", escape_tex_text(text)))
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
            let base = self.render_script_base(elems.copy_at(0), depth + 1);
            let sup = self.render_argument(elems.copy_at(1), depth + 1);
            out.push(Tok::Compound(weavon_ast::join_text!(
                base,
                superscript(sup)
            )));
        }
    }

    fn parse_msub(&mut self, el: &XmlElement, depth: usize, out: &mut Vec<Tok>) {
        let elems: Vec<&XmlElement> = el.elements().collect();
        if elems.len() >= 2 {
            let base = self.render_script_base(elems.copy_at(0), depth + 1);
            let sub = self.render_argument(elems.copy_at(1), depth + 1);
            out.push(Tok::Compound(format!("{base}_{{{sub}}}")));
        }
    }

    fn parse_msubsup(&mut self, el: &XmlElement, depth: usize, out: &mut Vec<Tok>) {
        let elems: Vec<&XmlElement> = el.elements().collect();
        if elems.len() >= 3 {
            let base = self.render_script_base(elems.copy_at(0), depth + 1);
            let sub = self.render_argument(elems.copy_at(1), depth + 1);
            let sup = superscript(self.render_argument(elems.copy_at(2), depth + 1));
            out.push(Tok::Compound(format!("{base}_{{{sub}}}{sup}")));
        }
    }

    /// Returns the scripts before the base, or an empty row without them, and
    /// then the base with its other scripts.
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
                let base = self.render_script_base(base, depth);
                content.push(Tok::Compound(self.render_scripts(&base, after, depth)));
            }
        }
        content
    }

    /// Joins the subscripts and the superscripts, which `scripts` holds in turn.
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

    fn render_script_base(&mut self, el: &XmlElement, depth: usize) -> String {
        match self.parse_single(el, depth).as_slice() {
            // The operator keeps the space before it.
            [Tok::Bin(base) | Tok::Rel(base)] => format!(" {base}"),
            [base] if !matches!(base, Tok::Compound(_)) => base.text().to_owned(),
            tokens => format!("{{{}}}", render_content(tokens)),
        }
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
            let deg = render_alone(&self.parse_single(elems.copy_at(1), depth + 1));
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
                let over = self.render_argument(elems.copy_at(1), depth + 1);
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
                let under = self.render_argument(elems.copy_at(1), depth + 1);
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
            let under = self.render_argument(elems.copy_at(1), depth + 1);
            let over = self.render_argument(elems.copy_at(2), depth + 1);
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
        resolve_row_fence(&mut parts);
        if open.is_empty() && close.is_empty() {
            push_row(parts, out);
            return;
        }
        if el.elements().next().is_none() {
            parts.push(Tok::Empty);
        }
        drop_empty_rows(&mut parts);
        let left = tex_delim(open);
        let right = tex_delim(close);
        let tex = format_fence(left, right, &parts, parts.len() > 1);
        out.push(Tok::Raw(tex));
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
                        render_alone(&tokens)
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

    fn render_argument(&mut self, el: &XmlElement, depth: usize) -> String {
        render_content(&self.parse_single(el, depth))
    }

    fn parse_children(&mut self, parent: &XmlElement, depth: usize) -> Vec<Tok> {
        let mut out = Vec::new();
        for child in parent.elements() {
            self.parse_node(child, depth, &mut out);
        }
        resolve_row_fence(&mut out);
        out
    }

    fn parse_single(&mut self, el: &XmlElement, depth: usize) -> Vec<Tok> {
        if el.name.local == "none" {
            return vec![Tok::Empty];
        }
        let mut out = Vec::new();
        self.parse_node(el, depth, &mut out);
        out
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
            "(" | "[" | "{" | "⟨" | "〈" | ")" | "]" | "}" | "⟩" | "〉" => {
                let tex = tex_delim(trimmed).to_owned();
                if el.attr_local("stretchy") == Some("false") {
                    out.push(Tok::Raw(tex));
                } else if weavon_ast::is_name!(trimmed, "(" | "[" | "{" | "⟨" | "〈") {
                    out.push(Tok::Open(tex));
                } else {
                    out.push(Tok::Close(tex));
                }
            },
            "⌊" | "⌋" | "⌈" | "⌉" => out.push(Tok::Ident(tex_delim(trimmed).to_owned())),
            "\u{2061}" | "\u{2062}" | "\u{2063}" | "\u{2064}" => {
                // Invisible FunctionApplication / InvisibleTimes / InvisibleSeparator / InvisiblePlus.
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

fn resolve_row_fence(tokens: &mut Vec<Tok>) {
    let [Tok::Open(left), rest @ ..] = tokens.as_slice() else {
        return;
    };
    // A fence without content is no fence.
    if matches!(rest, [] | [Tok::Close(_)]) {
        return;
    }
    let mut depth = 1usize;
    for (index, token) in rest.iter().enumerate() {
        match token {
            Tok::Open(_) => depth += 1,
            Tok::Close(right) => {
                depth -= 1;
                if depth == 0 {
                    if index + 1 == rest.len() {
                        let tex = format_fence(left, right, rest.at(..index), false);
                        *tokens = vec![Tok::Raw(tex)];
                    }
                    return;
                }
            }
            _ => {}
        }
    }
    let tex = format_fence(left, ".", rest, false);
    *tokens = vec![Tok::Raw(tex)];
}

fn format_fence(left: &str, right: &str, body: &[Tok], group: bool) -> String {
    let stretch = group
        || matches!(left, "." | "\\{")
        || matches!(right, "." | "\\}")
        || body.iter().any(|token| {
            matches!(
                token,
                Tok::Raw(_) | Tok::Compound(_) | Tok::Func(_) | Tok::Empty
            )
        });
    if stretch {
        let tex = render_tokens(body);
        let tex = tex.strip_prefix(' ').unwrap_or(&tex);
        if group {
            format!("\\left{left} {{{tex}}} \\right{right}")
        } else if tex.is_empty() {
            format!("\\left{left} \\right{right}")
        } else {
            format!("\\left{left} {tex} \\right{right}")
        }
    } else {
        let tex = match body {
            [Tok::Bin(operator) | Tok::Rel(operator)] => format!(" {operator} "),
            _ => render_tokens(body),
        };
        let space = if command_needs_space(left, &tex) {
            " "
        } else {
            ""
        };
        format!("{left}{space}{tex}{right}")
    }
}

/// Adds a row with the content `tokens` to `out`.
fn push_row(mut tokens: Vec<Tok>, out: &mut Vec<Tok>) {
    drop_empty_rows(&mut tokens);
    match tokens.len() {
        0 => out.push(Tok::Empty),
        1 => out.append(&mut tokens),
        _ => out.push(Tok::Raw(format!("{{{}}}", render_content(&tokens)))),
    }
}

/// Drops the empty rows next to other content.
fn drop_empty_rows(tokens: &mut Vec<Tok>) {
    if tokens.len() > 1 {
        tokens.retain(|token| !matches!(token, Tok::Empty));
    }
}

/// Renders the content of a TeX group.
fn render_group(mut tokens: Vec<Tok>) -> String {
    drop_empty_rows(&mut tokens);
    render_content(&tokens)
}

/// Renders tokens at a place that has no group of its own.
fn render_alone(tokens: &[Tok]) -> String {
    match tokens {
        [Tok::Bin(operator) | Tok::Rel(operator)] => format!(" {operator} "),
        [] | [_] => render_tokens(tokens),
        _ => format!("{{{}}}", render_content(tokens)),
    }
}

/// Adds `part` to `tex` without a second space between them.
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

/// Renders the content of braces, which replace the braces of an only token.
fn render_content(tokens: &[Tok]) -> String {
    let tex = render_tokens(tokens);
    if tokens.iter().filter(|token| token.is_visible()).count() > 1 {
        return tex;
    }
    strip_outer_braces(tex)
}

fn render_tokens(tokens: &[Tok]) -> String {
    let mut out = String::new();
    let mut previous: Option<&Tok> = None;
    for tok in tokens.iter().filter(|token| token.is_visible()) {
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
            (Tok::Space(_), _) => text.starts_with(char::is_alphanumeric),
            (_, _) if weavon_ast::is_name!(p.text(), "\\{" | "\\_" | "\\parallel") => true,
            (_, _) if text == "\\parallel" => true,
            _ => command_needs_space(p.text(), text),
        };
        if need_space && !out.ends_with(' ') {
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
