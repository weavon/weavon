use super::*;
use weavon_ast::source::{NodeKind, SourceSpan};

const XLINK: &str = "http://www.w3.org/1999/xlink";

#[derive(Clone, Copy)]
pub(super) enum Skip {
    None,
    Section,
    Label,
    Title,
    LabelTitle,
    DispFormula,
    DocBookRoot,
    Front,
    TitleGroup,
    AttributionTitle,
    Fb2Cite,
    Fb2Verse,
}

impl Skip {
    fn contains(self, tag: &str) -> bool {
        match self {
            Self::None => false,
            Self::Section => weavon_ast::is_name!(
                tag,
                "title"
                    | "titleabbrev"
                    | "info"
                    | "label"
                    | "index-title-group"
                    | "toc-title-group"
            ),
            Self::Label => tag == "label",
            Self::Title => tag == "title",
            Self::LabelTitle => matches!(tag, "label" | "title"),
            Self::DispFormula => matches!(tag, "label" | "tex-math" | "math"),
            Self::DocBookRoot => weavon_ast::is_name!(
                tag,
                "title" | "subtitle" | "info" | "articleinfo" | "bookinfo"
            ),
            Self::Front => matches!(tag, "article-meta" | "journal-meta"),
            Self::TitleGroup => tag == "title-group",
            Self::AttributionTitle => matches!(tag, "attribution" | "title"),
            Self::Fb2Cite => matches!(tag, "cite" | "image"),
            Self::Fb2Verse => tag == "v",
        }
    }
}

impl<'a> Read<'a, '_> {
    pub(crate) fn blocks(
        &mut self,
        nodes: &'a [Node],
        level: i64,
        depth: usize,
    ) -> Result<Vec<Block>> {
        self.blocks_skipping(nodes, level, depth, Skip::None)
    }

    pub(super) fn blocks_skipping(
        &mut self,
        nodes: &'a [Node],
        level: i64,
        depth: usize,
        skip: Skip,
    ) -> Result<Vec<Block>> {
        let mut plain = Vec::new();
        let mut plain_span = None;
        let mut out = Vec::new();
        for node in nodes {
            self.check(depth)?;
            let Node::Element(el) = node else {
                if let Node::Text(value) = node
                    && (self.dialect != Dialect::Fb2 || self.context.compat_mode().is_native())
                {
                    text(&mut plain, value);
                    let span = self
                        .trace
                        .as_ref()
                        .and_then(|trace| trace.span(std::slice::from_ref(node)));
                    plain_span = plain_span.or(span);
                }
                continue;
            };
            let tag = name(el);
            if skip.contains(tag) {
                continue;
            }
            let span = plain_span.take();
            if flush_plain(&mut plain, &mut out) {
                self.mark_span(NodeKind::Plain, span);
            }
            let next_depth = depth + 1;
            let previous_base = self.section_base;
            if self.dialect == Dialect::Fb2 && tag == "section" {
                let mut a = id(el);
                add_class(&mut a, "section");
                let children =
                    self.blocks_skipping(&el.children, level + 1, next_depth, Skip::None)?;
                self.section_base = previous_base;
                self.mark(NodeKind::Div, el);
                out.push(Block::div(a, children));
            } else if self.dialect != Dialect::Fb2 && self.is_section(tag) {
                let (_, inner_level) = self.section_start(el, level, next_depth, &mut out)?;
                let children =
                    self.blocks_skipping(&el.children, inner_level, next_depth, Skip::Section)?;
                self.section_base = previous_base;
                out.extend(children);
            } else {
                self.block(el, level, next_depth, &mut out)?;
            }
        }
        if flush_plain(&mut plain, &mut out) {
            self.mark_span(NodeKind::Plain, plain_span);
        }
        Ok(out)
    }

    pub(super) fn enter(&mut self) -> Result<()> {
        if self.call_depth == self.depth {
            return Err(limit_error("XML conversion call depth", self.depth));
        }
        self.call_depth += 1;
        Ok(())
    }

    fn block(
        &mut self,
        el: &'a Element,
        level: i64,
        depth: usize,
        out: &mut Vec<Block>,
    ) -> Result<()> {
        self.enter()?;
        let result = self.convert_block(el, level, depth, out);
        self.call_depth -= 1;
        result
    }

    fn convert_block(
        &mut self,
        el: &'a Element,
        level: i64,
        depth: usize,
        out: &mut Vec<Block>,
    ) -> Result<()> {
        if self.dialect == Dialect::Fb2 {
            return self.fb2_block(el, level, depth, out);
        }
        let docbook = self.dialect.docbook();
        let tag = name(el);
        if tag == "p" && attr(el, "specific-use") == "wrapper" {
            let container = InlineContainer::JatsWrapper;
            return self.split_children(el, level, depth, out, container);
        }
        let paragraph = match (tag, docbook) {
            ("p", false) => Some(InlineContainer::JatsParagraph),
            ("para", true) => Some(InlineContainer::DocBookParagraph),
            _ => None,
        };
        if let Some(container) = paragraph
            && el
                .elements()
                .any(|child| container.is_block(child) || self.supplement_href(child).is_some())
        {
            return self.split_children(el, level, depth, out, container);
        }
        let block = weavon_ast::match_name! { tag,
            "para" | "simpara" | "p" | "bibliomisc" => {
                Some(Block::Para(self.inlines(&el.children, depth)?))
            },
            "blockquote" | "disp-quote" | "epigraph" => {
                if !docbook && let Some(title) = el.child_local("title") {
                    self.block(title, level, depth, out)?;
                }
                Some(self.quote(el, level, depth)?)
            },
            "itemizedlist" | "orderedlist" | "list" | "simplelist" | "calloutlist"
            | "procedure" | "substeps" => Some(self.list(el, level, depth)?),
            "abstract" => docbook
                .then(|| self.blocks(&el.children, level, depth).map(Block::BlockQuote))
                .transpose()?,
            "disp-formula" => {
                if !docbook {
                    return self.display_formula(el, level, depth, out);
                }
                None
            },
            "equation" | "informalequation" => {
                if docbook {
                    let equation = Block::Para(self.docbook_equation(el));
                    self.mark(NodeKind::Math, el);
                    Some(if tag == "informalequation" {
                        self.mark(NodeKind::Para, el);
                        Block::div(docbook::element_attr(el), vec![equation])
                    } else {
                        equation
                    })
                } else {
                    None
                }
            },
            "variablelist" | "def-list" | "glosslist" => Some(self.definitions(el, level, depth)?),
            "table" | "informaltable" => Some(crate::table::read(self, el, level, depth)?),
            "figure" | "informalfigure" | "fig" => Some(self.figure(el, level, depth)?),
            "table-wrap" | "caption" | "note" | "tip" | "caution" | "warning" | "important" => {
                Some(self.captioned_div(el, level, depth)?)
            },
            "boxed-text" => (self.dialect.jats()
                && self.context.compat_mode().is_native()
                && !attr(el, "id").is_empty())
            .then(|| self.captioned_div(el, level, depth))
            .transpose()?,
            "example" | "informalexample" | "formalpara" | "sidebar" => docbook
                .then(|| self.titled_div(el, level, depth))
                .transpose()?,
            "question" | "answer" => {
                if docbook {
                    return self.question_answer(el, level, depth, out);
                }
                None
            },
            _ => None,
        };
        let Some(block) = block else {
            if self.other_block(el, level, depth, out)? {
                return Ok(());
            }
            return self.container_children(el, level, depth, out);
        };
        if matches!(&block, Block::Para(content) if content.is_empty()) && tag != "equation" {
            return Ok(());
        }
        let block = if docbook
            && let Some(role) = el.attr_local("role")
            && (weavon_ast::is_name!(
                tag,
                "para" | "simpara" | "blockquote" | "abstract" | "equation"
            ) || matches!(tag, "orderedlist" | "itemizedlist")
                && el.child_local("title").is_none())
        {
            self.mark(NodeKind::of_block(&block), el);
            Block::div(docbook::role_wrapper(role), vec![block])
        } else {
            block
        };
        self.mark(NodeKind::of_block(&block), el);
        out.push(block);
        Ok(())
    }

    fn display_formula(
        &mut self,
        el: &'a Element,
        level: i64,
        depth: usize,
        out: &mut Vec<Block>,
    ) -> Result<()> {
        let has_math = el.elements().any(is_math);
        let math = if has_math { self.math(el) } else { None };
        let math = math.map(|math| Block::Para(vec![math]));
        if has_math && self.context.compat_mode().is_compat() {
            if math.is_some() {
                self.mark(NodeKind::Math, el);
                self.mark(NodeKind::Para, el);
            }
            out.extend(math);
            return Ok(());
        }
        let mut content = self.blocks_skipping(&el.children, level, depth, Skip::DispFormula)?;
        if math.is_some() {
            self.mark(NodeKind::Math, el);
            self.mark(NodeKind::Para, el);
        }
        content.extend(math);
        self.mark(NodeKind::Div, el);
        let mut attributes = id(el);
        add_class(&mut attributes, "disp-formula");
        out.push(Block::div(attributes, content));
        Ok(())
    }

    fn captioned_div(&mut self, el: &'a Element, level: i64, depth: usize) -> Result<Block> {
        let tag = name(el);
        let docbook = self.dialect.docbook();
        let mut attributes = id(el);
        add_class(&mut attributes, tag);
        let mut children = Vec::new();
        if docbook {
            children.push(self.title_div(el, depth)?);
        }
        children.extend(self.blocks_skipping(
            &el.children,
            if tag == "caption" { 6 } else { level },
            depth,
            if tag == "caption" && !docbook {
                Skip::Label
            } else {
                Skip::LabelTitle
            },
        )?);
        Ok(Block::div(attributes, children))
    }

    #[inline(never)]
    fn other_block(
        &mut self,
        el: &'a Element,
        level: i64,
        depth: usize,
        out: &mut Vec<Block>,
    ) -> Result<bool> {
        let docbook = self.dialect.docbook();
        let tag = name(el);
        if let Some(href) = self.supplement_href(el) {
            let mut label = match el.child_local("label") {
                Some(label) => self.inlines(&label.children, depth)?,
                None => Vec::new(),
            };
            if label.is_empty() {
                label.push(str(href));
            }
            let title = el.attr(XLINK, "title").unwrap_or_default();
            let link = Inline::link(Attr::default(), label, Target::new(href, title));
            let mut children = vec![Block::Para(vec![link])];
            self.mark_open(NodeKind::Link, el);
            self.mark_open(NodeKind::Para, el);
            children.extend(self.blocks_skipping(&el.children, level, depth, Skip::LabelTitle)?);
            self.mark(NodeKind::Div, el);
            out.push(Block::div(id(el), children));
            return Ok(true);
        }
        let block = weavon_ast::match_name! { tag,
            "info" | "articleinfo" | "bookinfo" => {
                if docbook {
                    self.docbook_meta(el, depth)?;
                    return Ok(true);
                }
                None
            },
            "article-meta" | "book-meta" | "book-part-meta" => {
                if !docbook {
                    self.jats_meta(el, depth)?;
                    return Ok(true);
                }
                None
            },
            "title" => {
                if docbook || attr(el, "suppress") == "yes" {
                    return Ok(true);
                }
                Some(Block::header(
                    weavon_data::parse_i64(attr(el, "display-as")).unwrap_or(level),
                    id(el),
                    self.inlines(&el.children, depth)?,
                ))
            },
            "programlisting" | "screen" | "synopsis" | "preformat" | "code" => {
                Some(code_block(el))
            },
            "mediaobject" | "graphic" => {
                if docbook == (tag == "mediaobject") {
                    let image = self.image(el, depth)?;
                    self.mark(NodeKind::Image, el);
                    Some(Block::Para(vec![image]))
                } else {
                    None
                }
            },
            "alternatives" => {
                if !docbook {
                    let Some(Inline::Math(_, tex)) = self.math(el) else {
                        return Ok(false);
                    };
                    self.mark(NodeKind::Math, el);
                    Some(Block::Para(vec![Inline::Math(MathType::DisplayMath, tex)]))
                } else {
                    None
                }
            },
            "bridgehead" => {
                if docbook {
                    let title = self.inlines(&el.children, depth)?;
                    self.mark(NodeKind::Strong, el);
                    Some(Block::Para(vec![Inline::Strong(title)]))
                } else {
                    None
                }
            },
            "literallayout" => docbook
                .then(|| self.literal_layout(el, depth))
                .transpose()?,
            "ref-list" => {
                if !docbook {
                    self.references(el, depth, out)?;
                    return Ok(true);
                }
                None
            },
            "label" | "fn-group" | "titleabbrev" | "processing-meta" | "include" => {
                return Ok(true);
            },
            "indexterm" => {
                if self.context.compat_mode().is_native() {
                    return Ok(true);
                }
                None
            },
            _ => None,
        };
        let Some(block) = block else {
            if is_inline_element(tag, docbook) && self.context.compat_mode().is_native() {
                self.inline_block(el, depth, out)?;
                return Ok(true);
            }
            return Ok(false);
        };
        self.mark(NodeKind::of_block(&block), el);
        out.push(block);
        Ok(true)
    }

    fn supplement_href(&self, el: &'a Element) -> Option<&'a str> {
        (name(el) == "supplementary-material"
            && self.dialect.jats()
            && self.context.compat_mode().is_native())
        .then(|| el.attr(XLINK, "href"))
        .flatten()
        .filter(|href| !href.trim().is_empty())
    }

    fn inline_block(&mut self, el: &'a Element, depth: usize, out: &mut Vec<Block>) -> Result<()> {
        let mut lines = Vec::new();
        self.inline(el, depth, &mut lines)?;
        if flush_plain(&mut lines, out) {
            self.mark(NodeKind::Plain, el);
        }
        Ok(())
    }

    fn container_children(
        &mut self,
        el: &'a Element,
        level: i64,
        depth: usize,
        out: &mut Vec<Block>,
    ) -> Result<()> {
        let previous = self.section_base;
        let tag = name(el);
        let (level, skip) = if self.is_section(tag) {
            let (_, inner_level) = self.section_start(el, level, depth, out)?;
            (inner_level, Skip::Section)
        } else {
            weavon_ast::match_name! { tag,
                "article" | "book" => {
                    if self.dialect.docbook() {
                        self.docbook_meta(el, depth)?;
                        let level = if tag == "book" && el.child_local("part").is_some() {
                            level + 1
                        } else {
                            level
                        };
                        (level, Skip::DocBookRoot)
                    } else {
                        (level, Skip::None)
                    }
                },
                "front" => {
                    if let Some(meta) = el.child_local("article-meta") {
                        self.jats_meta(meta, depth)?;
                    }
                    (level, Skip::Front)
                },
                "book-part" | "front-matter-part" => (level + 1, Skip::None),
                "book-back" => {
                    if self.dialect.jats() {
                        (
                            level + i64::from(el.child_local("title").is_none()),
                            Skip::Title,
                        )
                    } else {
                        (level, Skip::None)
                    }
                },
                "supplementary-material" | "boxed-text" | "sec-meta" => {
                    if self.dialect.jats() {
                        (level, Skip::LabelTitle)
                    } else {
                        (level, Skip::None)
                    }
                },
                "collection-meta" => (level, Skip::TitleGroup),
                _ => (level, Skip::None),
            }
        };
        let children = self.blocks_skipping(&el.children, level, depth, skip);
        self.section_base = previous;
        out.extend(children?);
        Ok(())
    }

    pub(crate) fn cell_blocks(
        &mut self,
        el: &'a Element,
        level: i64,
        depth: usize,
    ) -> Result<Vec<Block>> {
        let mut out = Vec::new();
        self.split_children(el, level, depth, &mut out, InlineContainer::TableCell)?;
        Ok(out)
    }

    fn split_children(
        &mut self,
        el: &'a Element,
        level: i64,
        depth: usize,
        out: &mut Vec<Block>,
        container: InlineContainer,
    ) -> Result<()> {
        let part = |state: &mut Self, nodes: &'a [Node], out: &mut Vec<Block>| -> Result<()> {
            let inlines = state.inlines(nodes, depth)?;
            if !inlines.is_empty() {
                let block = match container {
                    InlineContainer::TableCell => Block::Plain(inlines),
                    _ => Block::Para(inlines),
                };
                state.mark_nodes(NodeKind::of_block(&block), nodes);
                out.push(block);
            }
            Ok(())
        };
        let mut start = 0;
        for (index, node) in el.children.iter().enumerate() {
            if let Node::Element(child) = node
                && (container.is_block(child) || self.supplement_href(child).is_some())
            {
                part(self, el.children.get(start..index).unwrap_or_default(), out)?;
                self.check(depth)?;
                if matches!(container, InlineContainer::JatsWrapper) && name(child) == "title" {
                    out.push(Block::Para(self.inlines(&child.children, depth)?));
                    self.mark(NodeKind::Para, child);
                } else {
                    self.block(child, level, depth + 1, out)?;
                }
                start = index + 1;
            }
        }
        part(self, el.children.get(start..).unwrap_or_default(), out)
    }

    fn is_section(&self, name: &str) -> bool {
        weavon_ast::is_name!(
            name,
            "chapter"
                | "appendix"
                | "part"
                | "section"
                | "sect1"
                | "sect2"
                | "sect3"
                | "sect4"
                | "sect5"
                | "simplesect"
                | "refsect1"
                | "refsect2"
                | "refsect3"
                | "sec"
                | "bibliography"
                | "bibliodiv"
                | "index-group"
                | "index"
                | "index-div"
                | "toc-group"
                | "toc"
                | "toc-div"
                | "toc-entry"
                | "dedication"
                | "foreword"
                | "preface"
        ) || self.dialect.jats() && weavon_ast::is_name!(name, "back" | "ack" | "app" | "app-group")
            || self.dialect.docbook() && name == "qandadiv"
    }

    fn section_start(
        &mut self,
        el: &'a Element,
        level: i64,
        depth: usize,
        out: &mut Vec<Block>,
    ) -> Result<(i64, i64)> {
        let tag = name(el);
        let docbook = self.dialect.docbook();
        let level = if docbook && tag == "part" {
            1
        } else if docbook
            && let Some(number) = tag
                .strip_prefix("sect")
                .or_else(|| tag.strip_prefix("refsect"))
            && let Some(number) = weavon_data::parse_i64(number)
        {
            self.section_base.saturating_add(number)
        } else {
            level
        };
        let title = el
            .child_local("title")
            .or_else(|| el.child_local("info")?.child_local("title"))
            .or_else(|| el.child_local("index-title-group")?.child_local("title"))
            .or_else(|| el.child_local("toc-title-group")?.child_local("title"));
        if let Some(title) = title {
            let text = self.inlines(&title.children, depth)?;
            let is_dropped = text.is_empty() && !docbook && self.context.compat_mode().is_compat();
            if attr(title, "suppress") != "yes" && !is_dropped {
                self.mark(NodeKind::Header, title);
                out.push(Block::header(
                    weavon_data::parse_i64(attr(title, "display-as")).unwrap_or(level),
                    heading_attr(el, docbook),
                    text,
                ));
            }
        } else if docbook {
            self.mark_open(NodeKind::Header, el);
            out.push(Block::header(level, heading_attr(el, docbook), Vec::new()));
        } else if weavon_ast::is_name!(tag, "dedication" | "foreword" | "preface") {
            let mut title = tag.to_owned();
            if let Some(first) = title.get_mut(..1) {
                first.make_ascii_uppercase();
            }
            self.mark_open(NodeKind::Header, el);
            out.push(Block::header(level, id(el), words(&title)));
        }
        let previous = self.section_base;
        if docbook && matches!(tag, "chapter" | "appendix") {
            self.section_base = level;
        }
        Ok((previous, level.saturating_add(1)))
    }

    fn quote(&mut self, el: &'a Element, level: i64, depth: usize) -> Result<Block> {
        let docbook = self.dialect.docbook();
        let key = if docbook { "attribution" } else { "attrib" };
        let mut blocks = self.blocks_skipping(
            &el.children,
            level,
            depth,
            if docbook {
                Skip::AttributionTitle
            } else {
                Skip::Title
            },
        )?;
        if let Some(attribution) = el.child_local(key) {
            let mut label = vec![str("— ")];
            extend_inlines(&mut label, self.inlines(&attribution.children, depth)?);
            self.mark(NodeKind::Para, attribution);
            blocks.push(Block::Para(label));
        }
        Ok(Block::BlockQuote(blocks))
    }

    fn list(&mut self, el: &'a Element, level: i64, depth: usize) -> Result<Block> {
        let tag = name(el);
        let typ = attr(el, "list-type");
        let title = if self.dialect.docbook()
            && !matches!(tag, "procedure" | "substeps")
            && el.child_local("title").is_some()
        {
            Some(self.title_div(el, depth)?)
        } else {
            None
        };
        let mut items = Vec::new();
        let mut span: Option<SourceSpan> = None;
        for child in el.elements().filter(|child| {
            weavon_ast::is_name!(
                name(child),
                "listitem" | "list-item" | "member" | "callout" | "step"
            )
        }) {
            self.check(depth)?;
            let mut item = self.blocks_skipping(&child.children, level, depth + 1, Skip::Label)?;
            if attr(el, "spacing") == "compact" {
                for block in &mut item {
                    if let Block::Para(lines) = block {
                        *block = Block::Plain(std::mem::take(lines));
                    }
                }
            }
            items.push(item);
            self.mark(NodeKind::Item, child);
            let item = self.trace.as_ref().and_then(|trace| trace.element(child));
            span = span.map_or(item, |span| item.map(|item| span.cover(item)));
        }
        let jats_style = style(typ);
        let list = if weavon_ast::is_name!(tag, "orderedlist" | "procedure" | "substeps")
            || jats_style != ListNumberStyle::DefaultStyle
        {
            Block::ordered_list(
                ListAttributes {
                    start: weavon_data::parse_i64(attr(el, "startingnumber")).unwrap_or(1),
                    style: if typ == "order" {
                        ListNumberStyle::DefaultStyle
                    } else if self.dialect.jats() {
                        jats_style
                    } else {
                        match style(attr(el, "numeration")) {
                            ListNumberStyle::DefaultStyle if tag == "orderedlist" => {
                                ListNumberStyle::Decimal
                            }
                            other => other,
                        }
                    },
                    delim: ListNumberDelim::DefaultDelim,
                },
                items,
            )
        } else {
            Block::BulletList(items)
        };
        if let Some(title) = title {
            self.mark_span(NodeKind::of_block(&list), span);
            let mut attributes = docbook::element_attr(el);
            attributes.classes.clear();
            Ok(Block::div(attributes, vec![title, list]))
        } else {
            Ok(list)
        }
    }

    fn definitions(&mut self, el: &'a Element, level: i64, depth: usize) -> Result<Block> {
        let mut items = Vec::new();
        let term_tag = if name(el) == "glosslist" {
            "glossterm"
        } else {
            "term"
        };
        for entry in el
            .elements()
            .filter(|el| weavon_ast::is_name!(name(el), "varlistentry" | "def-item" | "glossentry"))
        {
            let mut terms = Vec::new();
            let mut span: Option<SourceSpan> = None;
            for element in entry.children_local(term_tag) {
                let term = self.inlines(&element.children, depth)?;
                if self.dialect.docbook() {
                    if !terms.is_empty() {
                        push_inline(&mut terms, str("; "));
                    }
                    extend_inlines(&mut terms, term);
                } else {
                    if !terms.is_empty() {
                        terms.extend([str(","), Inline::Space]);
                    }
                    terms.extend(term);
                }
                span = self.trace.as_ref().and_then(|trace| {
                    let term = trace.element(element)?;
                    Some(span.map_or(term, |span| span.cover(term)))
                });
            }
            self.mark_span(NodeKind::Term, span);
            let mut definitions = Vec::new();
            for def in entry
                .elements()
                .filter(|el| weavon_ast::is_name!(name(el), "def" | "listitem" | "glossdef"))
            {
                definitions.push(self.blocks(&def.children, level, depth)?);
                self.mark(NodeKind::Item, def);
            }
            self.mark(NodeKind::DefItem, entry);
            items.push((terms, definitions));
        }
        Ok(Block::DefinitionList(items))
    }

    fn figure(&mut self, el: &'a Element, level: i64, depth: usize) -> Result<Block> {
        let docbook = self.dialect.docbook();
        let mut caption = Caption::default();
        if let Some(title) = el.child_local(if docbook { "title" } else { "caption" }) {
            let contents = if docbook {
                self.inlines(&title.children, depth)?
            } else {
                self.join_inlines(&title.children, None, depth)?
            };
            caption.long = plain_caption(contents);
            if !caption.long.is_empty() {
                self.mark(NodeKind::Plain, title);
                self.mark(NodeKind::Caption, title);
            }
        }
        let mut figure_alt = None;
        if self.dialect.jats() && self.context.compat_mode().is_native() {
            let mut graphics = el.children_local("graphic");
            let mut alternatives = el.children_local("alt-text");
            if let (Some(graphic), None, Some(alt), None) = (
                graphics.next(),
                graphics.next(),
                alternatives.next(),
                alternatives.next(),
            ) && !attr(graphic, "href").is_empty()
                && graphic.child_local("alt-text").is_none()
                && graphic.attr_local("alt").is_none()
                && !el.elements().any(|child| {
                    matches!(name(child), "alternatives" | "media" | "fig" | "fig-group")
                })
            {
                let text = self.inlines(&alt.children, depth)?;
                if !text.is_empty() {
                    figure_alt = Some(text);
                }
            }
        }
        let use_figure_alt = figure_alt.is_some();
        let mut body = Vec::new();
        for child in el.elements() {
            let handled = weavon_ast::match_name! { name(child),
                "title" | "caption" | "label" => true,
                "alt-text" => use_figure_alt,
                "mediaobject" => {
                    if docbook {
                        let image = self.image(child, depth)?;
                        self.mark(NodeKind::Image, child);
                        self.mark(NodeKind::Plain, child);
                        body.push(Block::Plain(vec![image]));
                        true
                    } else {
                        false
                    }
                },
                "graphic" | "alternatives" => {
                    if !docbook {
                        let own = (name(child) == "graphic").then_some(child);
                        for graphic in own.into_iter().chain(child.children_local("graphic")) {
                            let mut image = self.image(graphic, depth)?;
                            if let Inline::Image(image) = &mut image
                                && let Some(alt) = figure_alt.take()
                            {
                                image.1 = alt;
                            }
                            self.mark(NodeKind::Image, graphic);
                            self.mark(NodeKind::Para, graphic);
                            body.push(Block::Para(vec![image]));
                        }
                        true
                    } else {
                        false
                    }
                },
                "legend" => {
                    body.extend(self.blocks(&child.children, level, depth)?);
                    true
                },
                _ => false,
            };
            if !handled {
                self.check(depth)?;
                self.block(child, level, depth + 1, &mut body)?;
            }
        }
        Ok(Block::figure(id(el), caption, body))
    }

    #[inline(never)]
    pub(super) fn join_inlines(
        &mut self,
        nodes: &'a [Node],
        filter_tag: Option<&str>,
        depth: usize,
    ) -> Result<Vec<Inline>> {
        let mut lines = Vec::new();
        let mut any = false;
        for node in nodes {
            let Node::Element(child) = node else { continue };
            if filter_tag.is_some_and(|tag| name(child) != tag) {
                continue;
            }
            let line = self.inlines(&child.children, depth)?;
            if any {
                push_inline(&mut lines, Inline::LineBreak);
            }
            any = true;
            extend_inlines(&mut lines, line);
        }
        Ok(lines)
    }
}

pub(super) fn code_block(el: &Element) -> Block {
    let mut attributes = id(el);
    if let Some(language) = el.attr_local("language") {
        add_class(&mut attributes, language);
    }
    if attr(el, "linenumbering") == "numbered" {
        add_class(&mut attributes, "numberLines");
    }
    let code = el.all_text();
    Block::code_block(
        attributes,
        weavon_core::shared::text_from(code.trim_matches('\n')),
    )
}

#[derive(Clone, Copy)]
enum InlineContainer {
    DocBookParagraph,
    JatsParagraph,
    JatsWrapper,
    TableCell,
}

impl InlineContainer {
    fn is_block(self, child: &Element) -> bool {
        match self {
            Self::DocBookParagraph => docbook_nested_block(child),
            Self::JatsParagraph => jats_nested_block(child),
            Self::JatsWrapper => true,
            Self::TableCell => {
                jats_nested_block(child)
                    || weavon_ast::is_name!(
                        name(child),
                        "para"
                            | "simpara"
                            | "itemizedlist"
                            | "orderedlist"
                            | "blockquote"
                            | "informaltable"
                            | "table"
                    )
            }
        }
    }
}

fn docbook_nested_block(el: &Element) -> bool {
    weavon_ast::is_name!(
        name(el),
        "para"
            | "simpara"
            | "itemizedlist"
            | "orderedlist"
            | "variablelist"
            | "blockquote"
            | "table"
            | "informaltable"
            | "programlisting"
            | "screen"
            | "note"
            | "tip"
            | "caution"
            | "warning"
            | "important"
            | "example"
            | "informalexample"
            | "figure"
            | "informalfigure"
            | "mediaobject"
            | "literallayout"
            | "bridgehead"
            | "formalpara"
            | "abstract"
            | "glosslist"
            | "epigraph"
            | "calloutlist"
            | "procedure"
            | "substeps"
            | "bibliography"
            | "chapter"
            | "part"
            | "preface"
            | "section"
            | "sect1"
            | "sect2"
            | "sect3"
            | "sect4"
            | "sect5"
    )
}
