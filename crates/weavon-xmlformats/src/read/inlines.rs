use super::*;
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
        let in_link = std::mem::take(&mut self.in_link);
        self.inline_content_inner(nodes, depth, in_link)
    }

    fn inline_content_inner(
        &mut self,
        nodes: &'a [Node],
        depth: usize,
        in_link: bool,
    ) -> Result<Vec<Inline>> {
        let mut out = Vec::new();
        let mut last: Option<(NodeKind, SourceSpan)> = None;
        for node in nodes {
            self.check(depth)?;
            match node {
                Node::Text(value) if self.literal_layout => {
                    docbook::layout_text(&mut out, value);
                }
                Node::Text(value) => text(&mut out, value),
                Node::Element(el) if self.skips_fb2_inline(el, in_link) => {}
                Node::Element(el) => {
                    let next_depth = depth + 1;
                    if let Some(wrap) = inline_wrapper(el) {
                        let inner = self.inline_content_inner(&el.children, next_depth, false)?;
                        let before = out.len();
                        let mark = wrap_inline(wrap, inner);
                        let kind = NodeKind::of_inline(&mark);
                        push_inline(&mut out, mark);
                        if let Some(span) = self.trace.as_ref().and_then(|trace| trace.element(el))
                        {
                            let joined = out.len() == before;
                            let prev = last.replace((kind, span));
                            match &mut last {
                                Some((_, mark)) if joined => {
                                    *mark = prev.map_or(span, |(_, prev)| prev.cover(span));
                                }
                                _ => self.mark_nested(prev),
                            }
                        }
                    } else {
                        let prev = last.take();
                        self.mark_nested(prev);
                        self.inline(el, next_depth, &mut out)?;
                    }
                }
            }
        }
        self.mark_nested(last);
        Ok(out)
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
        let item = weavon_ast::match_name! { tag,
            "indexterm" => docbook.then(|| Inline::span(self.index_term(el), Vec::new())),
            "anchor" => docbook.then(|| Inline::span(id(el), Vec::new())),
            "phrase" => {
                if docbook && el.attr_local("role").is_some() {
                    let role = attr(el, "role");
                    let mut attributes = id(el);
                    add_class(&mut attributes, role);
                    set(&mut attributes, "role", role);
                    Some(Inline::span(
                        attributes,
                        self.inline_content(&el.children, depth)?,
                    ))
                } else {
                    None
                }
            },
            "email" => {
                let addr = el.all_text();
                Some(Inline::link(
                    self.with_role(Attr::default(), el),
                    words(&addr),
                    Target::new(weavon_data::concat2("mailto:", &addr), ""),
                ))
            },
            "equation" | "informalequation" | "math" | "inlineequation" | "inline-formula"
            | "disp-formula" | "alternatives" => {
                if docbook && matches!(tag, "equation" | "informalequation") {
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
                if docbook && tag == "math" {
                    extend_inlines(out, self.inline_content(&el.children, depth)?);
                    return Ok(());
                }
                if let Some(math) = self.math(el) {
                    Some(math)
                } else if let Some(image) = self.inline_formula_image(el, depth)? {
                    Some(image)
                } else {
                    return Ok(());
                }
            },
            "imagedata" | "inlinemediaobject" | "mediaobject" | "graphic" | "inline-graphic"
            | "image" => {
                if self.dialect == Dialect::Fb2 {
                    self.mark(NodeKind::Image, el);
                    out.push(fb2::image(el, false));
                    return Ok(());
                }
                Some(self.image(el, depth)?)
            },
            "footnote" | "fn" => Some(Inline::Note(self.blocks(&el.children, 1, depth)?)),
            "xref" => Some(self.xref(el, depth)?),
            "link" | "ulink" | "ext-link" | "uri" | "a" => Some(self.link(el, depth)?),
            "sbr" | "break" | "br" => {
                if self.literal_layout {
                    return Ok(());
                }
                Some(Inline::LineBreak)
            },
            "quote" => {
                if docbook {
                    let kind = if self.quote_depth.is_multiple_of(2) {
                        QuoteType::DoubleQuote
                    } else {
                        QuoteType::SingleQuote
                    };
                    self.quote_depth += 1;
                    let inlines = self.inline_content(&el.children, depth);
                    self.quote_depth -= 1;
                    Some(Inline::Quoted(kind, inlines?))
                } else {
                    None
                }
            },
            "replaceable" => {
                if docbook {
                    push_inline(out, str("<"));
                    extend_inlines(out, self.inlines(&el.children, depth)?);
                    push_inline(out, str(">"));
                    return Ok(());
                }
                None
            },
            "simplelist" => {
                if docbook && attr(el, "type") == "inline" {
                    let mut first = true;
                    for member in el.children_local("member") {
                        if !first {
                            push_inline(out, str(","));
                            push_inline(out, Inline::Space);
                        }
                        first = false;
                        extend_inlines(out, self.inlines(&member.children, depth)?);
                    }
                    return Ok(());
                }
                None
            },
            "optional" => {
                if docbook {
                    push_inline(out, str("["));
                    extend_inlines(out, self.inline_content(&el.children, depth)?);
                    push_inline(out, str("]"));
                    return Ok(());
                }
                None
            },
            "citerefentry" => docbook.then(|| {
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
            }),
            "monospace" | "code" | "literal" => {
                if docbook && docbook_code(tag) {
                    None
                } else if tag == "code"
                    && self.dialect == Dialect::Fb2
                    && self.context.compat_mode().is_compat()
                {
                    Some(Inline::code(Attr::default(), el.text()))
                } else {
                    Some(Inline::code(Attr::default(), el.all_text()))
                }
            },
            "style" => {
                if self.dialect == Dialect::Fb2 {
                    Some(Inline::span(
                        class(attr(el, "name")),
                        self.inline_content(&el.children, depth)?,
                    ))
                } else {
                    None
                }
            },
            _ => None,
        };
        let item = if let Some(item) = item {
            item
        } else if docbook && docbook_code(tag) {
            Inline::code(
                Attr::default(),
                weavon_core::shared::text_owned(docbook_literal(el)),
            )
        } else if let Some(wrap) = inline_wrapper(el) {
            wrap_inline(wrap, self.inline_content(&el.children, depth)?)
        } else {
            extend_inlines(out, self.inline_content(&el.children, depth)?);
            return Ok(());
        };
        self.mark(NodeKind::of_inline(&item), el);
        push_inline(out, item);
        Ok(())
    }

    fn index_term(&self, el: &Element) -> Attr {
        let mut result = id(el);
        add_class(&mut result, "indexterm");
        if let Some(role) = el.attr_local("role") {
            add_class(&mut result, role);
            set(&mut result, "role", role);
        }
        if self.context.compat_mode().is_native() {
            for child in el.elements() {
                set(&mut result, name(child), &child.all_text());
            }
        } else {
            for key in "primary secondary tertiary see seealso".split(' ') {
                if let Some(term) = el.child("http://docbook.org/ns/docbook", key) {
                    set(&mut result, key, &term.all_text());
                }
            }
        }
        for key in "significance startref scope class".split(' ') {
            if let Some(value) = el.attr_local(key) {
                set(&mut result, key, value);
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
            let inner = tex
                .strip_prefix("$$")
                .and_then(|s| s.strip_suffix("$$"))
                .or_else(|| tex.strip_prefix('$').and_then(|s| s.strip_suffix('$')))
                .or_else(|| tex.strip_prefix("\\(").and_then(|s| s.strip_suffix("\\)")))
                .or_else(|| tex.strip_prefix("\\[").and_then(|s| s.strip_suffix("\\]")))
                .unwrap_or(tex);
            inner.trim().into()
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
        if label.is_empty() && find_named(&mut self.ids, key).is_none() {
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
        let endterm = el.attr_local("endterm");
        let label = match find_named(&mut self.ids, endterm.unwrap_or(key)) {
            Some(named) if endterm.is_some() => named
                .text
                .get_or_insert_with(|| named.el.all_text().into_string()),
            Some(named) => named.title.get_or_insert_with(|| docbook_title(named.el)),
            None => "???",
        };
        consume_expansion(&mut self.expansions_left, label.len())?;
        Ok(words(label))
    }

    fn note(&mut self, key: &'a str, depth: usize) -> Result<Option<Inline>> {
        let Some(named) = find_named(&mut self.ids, key)
            .filter(|named| matches!(name(named.el), "fn" | "section"))
        else {
            return Ok(None);
        };
        if self.active.contains(&key) {
            return Ok(None);
        }
        self.active.push(key);
        let el = named.el;
        let cost = *(named.note_cost).get_or_insert_with(|| subtree_cost(&el.children));
        consume_expansion(&mut self.expansions_left, cost)?;
        let trace = self.trace.take();
        let result = self.blocks_skipping(&el.children, 1, depth, super::blocks::Skip::LabelTitle);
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

fn inline_wrapper(el: &Element) -> Option<u8> {
    Some(weavon_ast::match_name! { name(el),
        "emphasis" => weavon_ast::match_name! { attr(el, "role"),
            "strong" | "bold" => 1,
            "underline" => 2,
            "strikethrough" => 3,
            _ => 0,
        },
        "italic" | "firstterm" => 0,
        "bold" | "strong" => 1,
        "underline" => 2,
        "strike" | "strikethrough" => 3,
        "sup" | "superscript" => 4,
        "sub" | "subscript" => 5,
        "sc" | "smallcaps" => 6,
        _ => return None,
    })
}

fn wrap_inline(kind: u8, inner: Vec<Inline>) -> Inline {
    match kind {
        0 => Inline::Emph(inner),
        1 => Inline::Strong(inner),
        2 => Inline::Underline(inner),
        3 => Inline::Strikeout(inner),
        4 => Inline::Superscript(inner),
        5 => Inline::Subscript(inner),
        _ => Inline::SmallCaps(inner),
    }
}

fn docbook_title(target: &Element) -> String {
    if let Some(label) = target.attr_local("xreflabel") {
        return label.into();
    }
    let tag = name(target);
    let title = weavon_ast::match_name! { tag,
        "book" | "chapter" | "part" | "figure" | "table" | "section" | "sect1"
        | "sect2" | "sect3" | "sect4" | "sect5" => target
            .child_local("title")
            .or_else(|| target.child_local("info")?.child_local("title")),
        "cmdsynopsis" => target.child_local("command"),
        "funcsynopsis" => descendant(target, "function"),
        _ => return weavon_data::concat2(tag, "_title"),
    };
    title.map_or_else(|| "???".into(), |title| title.all_text().into_string())
}

fn docbook_literal(el: &Element) -> String {
    let text = el.all_text();
    if !text.contains(['\r', '\n']) {
        return text.into_string();
    }
    let mut out = String::with_capacity(text.len());
    for (index, line) in text.lines().enumerate() {
        if index > 0 {
            out.push(' ');
        }
        out.push_str(line.trim());
    }
    out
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
