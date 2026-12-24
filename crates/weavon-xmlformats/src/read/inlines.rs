use super::*;
use weavon_ast::slicing::SliceExt as _;
use weavon_ast::source::{NodeKind, SourceSpan};

impl<'a> Read<'a, '_> {
    pub(crate) fn inlines(&mut self, nodes: &'a [Node], depth: usize) -> Result<Vec<Inline>> {
        let mut result = self.inline_content(nodes, depth)?;
        if self.dialect != Dialect::Fb2 {
            trim(&mut result);
        }
        Ok(result)
    }

    pub(super) fn inline_content(
        &mut self,
        nodes: &'a [Node],
        depth: usize,
    ) -> Result<Vec<Inline>> {
        struct Frame<'a> {
            nodes: std::slice::Iter<'a, Node>,
            wrap: Option<fn(Vec<Inline>) -> Inline>,
            out: Vec<Inline>,
            depth: usize,
            element: Option<&'a Element>,
            last: Option<(NodeKind, SourceSpan)>,
        }
        let in_link = std::mem::take(&mut self.in_link);
        let mut stack = vec![Frame {
            nodes: nodes.iter(),
            wrap: None,
            out: Vec::new(),
            depth,
            element: None,
            last: None,
        }];
        loop {
            let in_link = in_link && stack.len() == 1;
            let Some(frame) = stack.last_mut() else {
                break;
            };
            match frame.nodes.next() {
                Some(node) => {
                    self.check(frame.depth)?;
                    match node {
                        Node::Text(value) if self.literal_layout => {
                            docbook::layout_text(&mut frame.out, value);
                        }
                        Node::Text(value) => text(&mut frame.out, value),
                        Node::Element(el) if self.skips_fb2_inline(el, in_link) => {}
                        Node::Element(el) => {
                            let depth = frame.depth + 1;
                            if let Some(wrap) = inline_wrapper(el) {
                                stack.push(Frame {
                                    nodes: el.children.iter(),
                                    wrap: Some(wrap),
                                    out: Vec::new(),
                                    depth,
                                    element: Some(el),
                                    last: None,
                                });
                            } else {
                                let last = frame.last.take();
                                self.mark_nested(last);
                                self.inline(el, depth, &mut frame.out)?;
                            }
                        }
                    }
                }
                None => {
                    let Some(finished) = stack.pop() else {
                        break;
                    };
                    self.mark_nested(finished.last);
                    let Some(parent) = stack.last_mut() else {
                        return Ok(finished.out);
                    };
                    if let (Some(wrap), Some(el)) = (finished.wrap, finished.element) {
                        let before = parent.out.len();
                        let mark = wrap(finished.out);
                        let kind = NodeKind::of_inline(&mark);
                        append(&mut parent.out, [mark]);
                        let span = self.trace.as_ref().and_then(|trace| trace.element(el));
                        if let Some(span) = span {
                            let joined = parent.out.len() == before;
                            let last = parent.last.replace((kind, span));
                            match &mut parent.last {
                                Some((_, mark)) if joined => {
                                    *mark = last.map_or(span, |(_, last)| last.cover(span));
                                }
                                _ => self.mark_nested(last),
                            }
                        }
                    }
                }
            }
        }
        Ok(Vec::new())
    }

    pub(super) fn inline(
        &mut self,
        el: &'a Element,
        depth: usize,
        out: &mut Vec<Inline>,
    ) -> Result<()> {
        self.enter()?;
        let result = self.convert_inline(el, depth, out);
        self.call_depth -= 1;
        result
    }

    fn convert_inline(
        &mut self,
        el: &'a Element,
        depth: usize,
        out: &mut Vec<Inline>,
    ) -> Result<()> {
        let tag = name(el);
        let docbook = self.dialect.docbook();
        let item = match tag {
            "indexterm" if docbook => Inline::span(self.index_term(el), Vec::new()),
            "anchor" if docbook => Inline::span(id(el), Vec::new()),
            "phrase" if docbook && el.attr_local("role").is_some() => {
                let role = attr(el, "role");
                let mut attributes = id(el);
                add_class(&mut attributes, role);
                set(&mut attributes, "role", role);
                Inline::span(attributes, self.inline_content(&el.children, depth)?)
            }
            "email" => {
                let addr = el.all_text();
                Inline::link(
                    self.with_role(Attr::default(), el),
                    words(&addr),
                    Target::new(weavon_data::concat2("mailto:", &addr), ""),
                )
            }
            "equation" | "informalequation" if docbook => {
                let math = self.docbook_equation(el);
                if !math.is_empty() {
                    self.mark(NodeKind::Math, el);
                }
                if let Some(role) = el.attr_local("role") {
                    self.mark(NodeKind::Span, el);
                    out.push(Inline::span(docbook::role_wrapper(role), math));
                } else {
                    out.extend(math);
                }
                return Ok(());
            }
            // Pandoc reads a DocBook formula only in an equation.
            "math" if docbook => {
                append(out, self.inline_content(&el.children, depth)?);
                return Ok(());
            }
            "inlineequation" | "informalequation" | "equation" | "inline-formula"
            | "disp-formula" | "math" | "alternatives" => {
                if let Some(math) = self.math(el) {
                    math
                } else if let Some(image) = self.inline_formula_image(el, depth)? {
                    image
                } else {
                    return Ok(());
                }
            }
            "imagedata" | "inlinemediaobject" | "mediaobject" | "graphic" | "inline-graphic"
            | "image" => {
                if self.dialect == Dialect::Fb2 {
                    self.mark(NodeKind::Image, el);
                    out.push(fb2::image(el, false));
                    return Ok(());
                }
                self.image(el, depth)?
            }
            "footnote" | "fn" => Inline::Note(self.blocks(&el.children, 1, depth)?),
            "xref" => self.xref(el, depth)?,
            "link" | "ulink" | "ext-link" | "uri" | "a" => self.link(el, depth)?,
            "sbr" | "break" | "br" if self.literal_layout => return Ok(()),
            "sbr" | "break" | "br" => Inline::LineBreak,
            "quote" if docbook => {
                let kind = if self.quote_depth.is_multiple_of(2) {
                    QuoteType::DoubleQuote
                } else {
                    QuoteType::SingleQuote
                };
                self.quote_depth += 1;
                let inlines = self.inline_content(&el.children, depth);
                self.quote_depth -= 1;
                Inline::Quoted(kind, inlines?)
            }
            "replaceable" if docbook => {
                append(out, [str("<")]);
                append(out, self.inlines(&el.children, depth)?);
                append(out, [str(">")]);
                return Ok(());
            }
            "simplelist" if docbook && attr(el, "type") == "inline" => {
                let mut first = true;
                for member in el.children_local("member") {
                    if !first {
                        append(out, [str(","), Inline::Space]);
                    }
                    first = false;
                    append(out, self.inlines(&member.children, depth)?);
                }
                return Ok(());
            }
            "optional" if docbook => {
                append(out, [str("[")]);
                append(out, self.inline_content(&el.children, depth)?);
                append(out, [str("]")]);
                return Ok(());
            }
            "citerefentry" if docbook => {
                let text = |tag| {
                    el.child_local(tag)
                        .map(Element::all_text)
                        .unwrap_or_default()
                };
                let (title, volume) = (text("refentrytitle"), text("manvolnum"));
                Inline::code(
                    class("citerefentry"),
                    weavon_core::shared::text_owned(weavon_data::concat4(
                        &title, "(", &volume, ")",
                    )),
                )
            }
            _ if docbook && docbook_code(tag) => Inline::code(
                Attr::default(),
                weavon_core::shared::text_owned(docbook_literal(el)),
            ),
            "code" if self.dialect == Dialect::Fb2 && self.context.compat_mode().is_compat() => {
                Inline::code(Attr::default(), el.text())
            }
            "monospace" | "code" | "literal" => Inline::code(Attr::default(), el.all_text()),
            "style" if self.dialect == Dialect::Fb2 => Inline::span(
                class(attr(el, "name")),
                self.inline_content(&el.children, depth)?,
            ),
            _ => {
                if let Some(wrap) = inline_wrapper(el) {
                    wrap(self.inline_content(&el.children, depth)?)
                } else {
                    append(out, self.inline_content(&el.children, depth)?);
                    return Ok(());
                }
            }
        };
        self.mark(NodeKind::of_inline(&item), el);
        append(out, [item]);
        Ok(())
    }

    fn index_term(&self, el: &Element) -> Attr {
        let mut result = id(el);
        add_class(&mut result, "indexterm");
        if let Some(role) = el.attr_local("role") {
            add_class(&mut result, role);
        }
        for key in &["role", "significance", "startref", "scope", "class"] {
            if let Some(value) = el.attr_local(key) {
                set(&mut result, key, value);
            }
        }
        if self.context.compat_mode().is_native() {
            for child in el.elements() {
                set(&mut result, name(child), &child.all_text());
            }
        }
        result
    }

    fn inline_formula_image(&mut self, el: &'a Element, depth: usize) -> Result<Option<Inline>> {
        if !self.dialect.jats()
            || name(el) != "inline-formula"
            || !self.context.compat_mode().is_native()
        {
            return Ok(None);
        }
        let source = |parent: &'a Element, tag: &str| {
            let mut graphics = parent.children_local(tag);
            graphics.find(|graphic| !attr(graphic, "href").is_empty())
        };
        let graphic = source(el, "inline-graphic").or_else(|| {
            let alternatives = el.child_local("alternatives")?;
            source(alternatives, "inline-graphic").or_else(|| source(alternatives, "graphic"))
        });
        let Some(graphic) = graphic else {
            return Ok(None);
        };
        let mut image = self.image(graphic, depth)?;
        if let Inline::Image(image) = &mut image
            && image.1.is_empty()
            && let Some(alt) = el.child_local("alt-text")
        {
            image.1 = self.inlines(&alt.children, depth)?;
        }
        Ok(Some(image))
    }

    /// Pandoc keeps an empty formula of the MathML namespace, and it reads no
    /// other `math` element (I-XML-03).
    pub(super) fn mathml(&self, math: &Element) -> Option<String> {
        let in_mathml = math.name.ns.as_deref() == Some("http://www.w3.org/1998/Math/MathML");
        match mathml_to_tex(math, self.depth) {
            None if in_mathml && self.dialect.jats() => Some(String::new()),
            tex => tex.filter(|tex| in_mathml || !tex.is_empty()),
        }
    }

    pub(super) fn math(&self, el: &Element) -> Option<Inline> {
        let formula = el.child_local("alternatives").unwrap_or(el);
        let math = if name(formula) == "math" {
            Some(formula)
        } else {
            formula.child_local("math")
        };
        let kind =
            if weavon_ast::is_name!(name(el), "disp-formula" | "informalequation" | "equation") {
                MathType::DisplayMath
            } else {
                MathType::InlineMath
            };
        let value = if let Some(tex) = formula
            .child_local("tex-math")
            .or_else(|| formula.child_local("mathphrase"))
        {
            let tex = tex.all_text();
            let tex = tex.trim();
            [("$$", "$$"), ("$", "$"), ("\\(", "\\)"), ("\\[", "\\]")]
                .iter()
                .find_map(|(left, right)| tex.strip_prefix(left)?.strip_suffix(right))
                .unwrap_or(tex)
                .trim()
                .into()
        } else {
            self.mathml(math?)?
        };
        Some(Inline::Math(kind, value.into()))
    }

    fn link(&mut self, el: &'a Element, depth: usize) -> Result<Inline> {
        let tag = name(el);
        let docbook = self.dialect.docbook();
        self.in_link = true;
        let mut label = self.inline_content(&el.children, depth)?;
        const XLINK: &str = "http://www.w3.org/1999/xlink";
        let destination = match tag {
            "link" if docbook => Some((el.attr_local("href"), attr(el, "linkend"), "")),
            "ext-link" if self.dialect.jats() => Some((
                el.attr(XLINK, "href"),
                attr(el, "rid"),
                el.attr(XLINK, "title").unwrap_or_default(),
            )),
            _ => None,
        };
        if let Some((href, fragment, title)) = destination {
            let target = href.map_or_else(|| weavon_data::concat2("#", &*fragment), str::to_owned);
            if label.is_empty() {
                label.push(Inline::Str(target.clone().into()));
            }
            let mut attributes = self.with_role(id(el), el);
            if docbook {
                add_classes(&mut attributes, attr(el, "role"));
            }
            return Ok(Inline::link(attributes, label, Target::new(target, title)));
        }

        let href = el
            .attr_local("href")
            .or_else(|| el.attr_local("url"))
            .unwrap_or_default();
        let target = if let Some(linkend) = el.attr_local("linkend") {
            if label.is_empty() {
                label = self.docbook_label(el, linkend)?;
            }
            weavon_data::concat2("#", linkend)
        } else {
            if self.dialect == Dialect::Fb2
                && attr(el, "type") == "note"
                && let Some(key) = href.strip_prefix('#')
                && let Some(note) = self.note(key, depth)?
            {
                return Ok(note);
            }
            if href.is_empty() && tag == "uri" {
                el.all_text().into_string()
            } else {
                href.into()
            }
        };
        Ok(Inline::link(
            self.with_role(id(el), el),
            label,
            Target::new(target, attr(el, "title")),
        ))
    }

    fn with_role(&self, mut attributes: Attr, el: &Element) -> Attr {
        let role = attr(el, "role");
        if self.dialect.docbook() && !role.is_empty() {
            set(&mut attributes, "role", role);
        }
        attributes
    }

    fn xref(&mut self, el: &'a Element, depth: usize) -> Result<Inline> {
        let key = el
            .attr_local("linkend")
            .or_else(|| el.attr_local("rid"))
            .unwrap_or_default();
        if self.dialect.docbook() {
            return Ok(Inline::link(
                self.with_role(Attr::default(), el),
                self.docbook_label(el, key)?,
                Target::new(weavon_data::concat2("#", key), ""),
            ));
        }
        let typ = attr(el, "ref-type");
        let mut label = self.inline_content(&el.children, depth)?;
        if typ == "bibr" {
            let citations = key
                .split_whitespace()
                .map(|id| Citation {
                    id: weavon_core::shared::text_from(id.strip_prefix("ref-").unwrap_or(id)),
                    prefix: Vec::new(),
                    suffix: Vec::new(),
                    mode: CitationMode::NormalCitation,
                    note_num: 0,
                    hash: 0,
                })
                .collect();
            return Ok(Inline::cite(citations, label));
        }
        if typ == "fn"
            && let Some(note) = self.note(key, depth)?
        {
            return Ok(note);
        }
        if label.is_empty() && self.id_element(key).is_none() {
            label.push(str("???"));
        }
        let mut attributes = id(el);
        if !typ.is_empty() {
            set(&mut attributes, "ref-type", typ);
        }
        Ok(Inline::link(
            attributes,
            label,
            Target::new(weavon_data::concat2("#", key), ""),
        ))
    }

    fn docbook_label(&mut self, el: &'a Element, key: &'a str) -> Result<Vec<Inline>> {
        let label_key = el.attr_local("endterm").unwrap_or(key);
        let explicit = el.attr_local("endterm").is_some();
        let idx = if let Some(idx) = self
            .reference_labels
            .iter()
            .position(|&(k, _)| k == (label_key, explicit))
        {
            idx
        } else {
            let computed = if let Some(target) = self.id_element(label_key) {
                if explicit {
                    target.all_text().into_string()
                } else if let Some(label) = target.attr_local("xreflabel") {
                    label.into()
                } else {
                    let tag = name(target);
                    let title = weavon_ast::match_name! { tag,
                        "book" | "chapter" | "part" | "figure" | "table" | "section" | "sect1"
                        | "sect2" | "sect3" | "sect4" | "sect5" => Some(
                            target
                                .child_local("title")
                                .or_else(|| target.child_local("info")?.child_local("title")),
                        ),
                        "cmdsynopsis" => Some(target.child_local("command")),
                        "funcsynopsis" => Some(descendant(target, "function")),
                        _ => None,
                    };
                    match title {
                        Some(Some(title)) => title.all_text().into_string(),
                        Some(None) => "???".into(),
                        None => weavon_data::concat2(tag, "_title"),
                    }
                }
            } else {
                "???".into()
            };
            self.reference_labels
                .push(((label_key, explicit), computed));
            self.reference_labels.len() - 1
        };
        let label = self.reference_labels.at(idx).1.as_str();
        consume_expansion(&mut self.expansions_left, label.len())?;
        Ok(words(label))
    }

    fn note(&mut self, key: &'a str, depth: usize) -> Result<Option<Inline>> {
        let Some(el) = self
            .id_element(key)
            .filter(|el| matches!(name(el), "fn" | "section"))
        else {
            return Ok(None);
        };
        if self.active.contains(&key) {
            return Ok(None);
        }
        self.active.push(key);
        let cost = if let Some(&(_, cost)) = self.note_costs.iter().find(|&&(k, _)| k == key) {
            cost
        } else {
            let cost = subtree_cost(&el.children);
            self.note_costs.push((key, cost));
            cost
        };
        consume_expansion(&mut self.expansions_left, cost)?;
        let trace = self.trace.take();
        let result = self.blocks_skipping(&el.children, 1, depth, &["label", "title"]);
        self.trace = trace;
        self.active.pop();
        Ok(Some(Inline::Note(result?)))
    }

    pub(super) fn image(&mut self, el: &'a Element, depth: usize) -> Result<Inline> {
        let docbook = self.dialect.docbook();
        let graphic = if docbook && name(el) != "imagedata" {
            descendant(el, "imagedata").unwrap_or(el)
        } else {
            el
        };
        let url = if docbook {
            attr(graphic, "fileref")
        } else {
            attr(graphic, "href")
        };
        let url = if self.dialect == Dialect::Fb2 {
            url.strip_prefix('#').unwrap_or(url)
        } else {
            url
        };
        let alt = if docbook {
            descendant(el, "phrase").or_else(|| el.child_local("alt"))
        } else {
            el.child_local("alt-text")
        };
        let alt = if let Some(alt) = alt {
            self.inlines(&alt.children, depth)?
        } else {
            words(attr(el, "alt"))
        };
        let mut attributes = id(graphic);
        if self.dialect.jats() {
            add_classes(&mut attributes, attr(graphic, "role"));
        }
        let height = if docbook { "depth" } else { "height" };
        for (field, key) in [("width", "width"), (height, "height")] {
            if let Some(value) = graphic.attr_local(field) {
                set(&mut attributes, key, value);
            }
        }
        let title = el
            .child_local("imageobject")
            .filter(|_| docbook)
            .and_then(|image| image.child_local("objectinfo"))
            .and_then(|info| info.child_local("title"))
            .map_or_else(
                || weavon_core::shared::text_from(attr(graphic, "title")),
                Element::all_text,
            );
        Ok(Inline::image(attributes, alt, Target::new(url, title)))
    }
}

fn inline_wrapper(el: &Element) -> Option<fn(Vec<Inline>) -> Inline> {
    match name(el) {
        "emphasis" if matches!(attr(el, "role"), "strong" | "bold") => Some(Inline::Strong),
        "emphasis" if attr(el, "role") == "underline" => Some(Inline::Underline),
        "emphasis" if attr(el, "role") == "strikethrough" => Some(Inline::Strikeout),
        "emphasis" | "italic" | "firstterm" => Some(Inline::Emph),
        "bold" | "strong" => Some(Inline::Strong),
        "underline" => Some(Inline::Underline),
        "strike" | "strikethrough" => Some(Inline::Strikeout),
        "sup" | "superscript" => Some(Inline::Superscript),
        "sub" | "subscript" => Some(Inline::Subscript),
        "sc" | "smallcaps" => Some(Inline::SmallCaps),
        _ => None,
    }
}

fn docbook_literal(el: &Element) -> String {
    let text = el.all_text();
    if !text.contains(['\r', '\n']) {
        return text.into_string();
    }
    text.lines().map(str::trim).collect::<Vec<_>>().join(" ")
}

pub(super) fn is_math(el: &Element) -> bool {
    name(el) == "tex-math" || name(el) == "math" && el.elements().next().is_some()
}

/// A display formula stays in the paragraph when math is its only element
/// (oracle).
fn is_lone_math(formula: &Element) -> bool {
    let mut children = formula.elements();
    let (Some(only), None) = (children.next(), children.next()) else {
        return false;
    };
    is_math(only) || name(only) == "alternatives" && only.elements().any(is_math)
}

pub(super) fn jats_nested_block(el: &Element) -> bool {
    (name(el) == "disp-formula" && !is_lone_math(el))
        || weavon_ast::is_name!(
            name(el),
            "p" | "disp-quote" | "list" | "def-list" | "table-wrap" | "fig" | "preformat" | "code"
        )
}

pub(super) fn is_inline_element(tag: &str, docbook: bool) -> bool {
    weavon_data::cold::contains_line(weavon_data::cold::XMLF_INLINES, tag)
        || docbook && tag == "citerefentry"
}
