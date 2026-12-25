use super::*;
use weavon_html_core::{Batch, Tags};

/// Returns `Some(checked)` when the item starts with a task box: `☐` or `☒` and a space.
fn task_marker(item: &[Block]) -> Option<bool> {
    let (Block::Plain(inlines) | Block::Para(inlines)) = item.first()? else {
        return None;
    };
    match inlines.as_slice() {
        [Inline::Str(marker)] | [Inline::Str(marker), Inline::Space, ..] => match marker.as_str() {
            "\u{2610}" => Some(false),
            "\u{2612}" => Some(true),
            _ => None,
        },
        _ => None,
    }
}

impl Html<'_> {
    pub(crate) fn start_tag(&mut self, tag: &str) {
        if let Some((name, attribute)) = tag.split_once(' ') {
            self.out.text_sized_space(name, name.len());
            self.out.text_sized(attribute, attribute.len());
        } else {
            self.out.text_sized(tag, tag.len());
        }
    }

    pub(crate) fn items<T>(
        &mut self,
        (mut open, close): Tags<'_>,
        items: &[T],
        batch: Option<impl Fn(&mut Sink, &mut String, Tags<'_>, &[T]) -> Batch>,
        mut item: impl FnMut(&mut Self, &T) -> Result<()>,
    ) -> Result<()> {
        let start = |w: &mut Self, open: &mut &str| {
            let tag = std::mem::take(open);
            if !tag.is_empty() {
                w.start_tag(tag);
                w.out.newline();
            }
        };
        if open.contains(' ') {
            start(self, &mut open);
        }
        let mut next = 0;
        while next < items.len() {
            self.check_deadline()?;
            if let Some(batch) = &batch {
                let tags = (open, close);
                let batch = batch(&mut self.out, &mut self.math_buf, tags, items.at(next..));
                next += batch.done;
                if batch.done > 0 {
                    open = "";
                }
                if batch.full && next < items.len() {
                    continue;
                }
            }
            let Some(one) = items.get(next) else {
                return Ok(());
            };
            start(self, &mut open);
            self.out.cr();
            item(self, one)?;
            next += 1;
        }
        start(self, &mut open);
        if !close.is_empty() {
            self.out.cr();
            self.out.text_sized(close, close.len());
        }
        Ok(())
    }

    #[inline(never)]
    pub(super) fn definition_list(
        &mut self,
        items: &[(Vec<Inline>, Vec<Vec<Block>>)],
        depth: usize,
        extra: Attrs,
    ) -> Result<()> {
        let no_dl_class = !(self.incremental && !self.revealjs()) && extra.is_empty();
        let no_item_class = !(self.incremental && self.revealjs());
        let open = if no_dl_class {
            "<dl>"
        } else {
            let mut attrs = self.list_class();
            attrs.extend(extra);
            self.open("dl", &attrs);
            self.out.newline();
            ""
        };
        let simple = no_item_class && self.slides.is_none();
        let batch = self.fill_config(depth).filter(|_| simple).map(|cfg| {
            move |out: &mut Sink, buf: &mut String, tags: Tags<'_>, items: &[_]| {
                weavon_html_core::render_simple_definitions(out, buf, tags, items, cfg)
            }
        });
        self.items((open, "</dl>"), items, batch, |w, item| {
            let (term, definitions) = item;
            if no_item_class {
                w.out.text_sized("<dt>", 4);
                w.inlines(term, depth)?;
                w.out.text_sized("</dt>", 5);
            } else {
                let class = w.list_item_class();
                w.inline_element("dt", &class, |w| w.inlines(term, depth))?;
            }
            w.out.newline();
            for definition in definitions {
                w.out.cr();
                if no_item_class
                    && w.slides.is_none()
                    && let [Block::Plain(inlines)] = definition.as_slice()
                    && w.inlines_present(inlines)
                {
                    let def_depth = w.enter(depth)?;
                    w.out.text_sized("<dd>", 4);
                    w.out.newline();
                    w.lone_plain(inlines, def_depth)?;
                    w.out.newline();
                    w.out.text_sized("</dd>", 5);
                } else {
                    let class = w.list_item_class();
                    w.block_element("dd", &class, |w| w.blocks(definition, depth))?;
                }
            }
            w.out.newline();
            Ok(())
        })
    }

    fn list_items(&mut self, tags: Tags<'_>, items: &[Vec<Block>], depth: usize) -> Result<()> {
        let no_li_class = !(self.incremental && self.revealjs());
        let nested = !self.incremental && self.slides.is_none();
        let batch = self.fill_config(depth).filter(|_| no_li_class).map(|cfg| {
            move |out: &mut Sink, buf: &mut String, tags: Tags<'_>, items: &[_]| {
                weavon_html_core::render_simple_list_items(out, buf, tags, items, nested, cfg)
            }
        });
        self.items(tags, items, batch, |w, item| {
            if no_li_class
                && w.slides.is_none()
                && let [Block::Plain(inlines)] = item.as_slice()
                && task_marker(item).is_none()
                && w.inlines_present(inlines)
            {
                let item_depth = w.enter(depth)?;
                w.out.text_sized("<li>", 4);
                w.lone_plain(inlines, item_depth)?;
                w.out.text_sized("</li>", 5);
                Ok(())
            } else {
                let class = w.list_item_class();
                w.inline_element("li", &class, |w| w.task_item(item, depth))
            }
        })
    }

    /// Returns the first attribute of a list: the class `incremental`, or none.
    fn list_class(&self) -> Attrs {
        if self.incremental && !self.revealjs() {
            vec![("class".to_owned(), "incremental".to_owned())]
        } else {
            Attrs::new()
        }
    }

    pub(in super::super) fn list(
        &mut self,
        name: &str,
        attrs: &[(String, String)],
        body: impl FnOnce(&mut Self) -> Result<()>,
    ) -> Result<()> {
        self.open(name, attrs);
        self.out.newline();
        body(self)?;
        self.out.cr();
        self.close(name);
        Ok(())
    }

    #[inline(never)]
    pub(super) fn bullet_list(
        &mut self,
        items: &[Vec<Block>],
        depth: usize,
        extra: Attrs,
    ) -> Result<()> {
        let tasks = items.iter().all(|item| task_marker(item).is_some());
        if !tasks && extra.is_empty() && (!self.incremental || self.revealjs()) {
            return self.list_items(("<ul>", "</ul>"), items, depth);
        }
        let mut attrs = self.list_class();
        if tasks {
            attrs.push(("class".to_owned(), "task-list".to_owned()));
        }
        attrs.extend(extra);
        self.list("ul", &attrs, |w| w.list_items(("", ""), items, depth))
    }

    fn task_item(&mut self, item: &[Block], depth: usize) -> Result<()> {
        let Some((first, rest)) = item.split_first() else {
            return self.blocks(item, depth);
        };
        let (Block::Plain(inlines) | Block::Para(inlines)) = first else {
            return self.blocks(item, depth);
        };
        let Some(checked) = task_marker(item) else {
            return self.blocks(item, depth);
        };
        let para = matches!(first, Block::Para(_));
        if para {
            self.out.text("<p>");
        }
        self.out.text("<label>");
        if checked {
            self.void(
                "input",
                &[
                    ("type".into(), "checkbox".into()),
                    ("checked".into(), String::new()),
                ],
            );
        } else {
            self.void("input", &[("type".into(), "checkbox".into())]);
        }
        self.inlines(inlines.get(2..).unwrap_or_default(), depth)?;
        self.out.text("</label>");
        if para {
            self.out.text("</p>");
        }
        if self.slides.is_some() {
            self.stream_then_lines(|w| w.blocks(rest, depth))?;
        } else {
            for block in rest {
                self.out.cr();
                self.block(block, depth)?;
            }
        }
        Ok(())
    }

    #[inline(never)]
    pub(super) fn ordered_list(
        &mut self,
        list_attrs: &ListAttributes,
        items: &[Vec<Block>],
        depth: usize,
        extra: Attrs,
    ) -> Result<()> {
        if list_attrs.start == 1
            && list_attrs.style != ListNumberStyle::Example
            && !(self.incremental && !self.revealjs())
            && extra.is_empty()
        {
            let open = match (list_attrs.style, self.html5()) {
                (ListNumberStyle::DefaultStyle, _) => "<ol>",
                (ListNumberStyle::Example | ListNumberStyle::Decimal, true) => "<ol type=\"1\">",
                (ListNumberStyle::LowerRoman, true) => "<ol type=\"i\">",
                (ListNumberStyle::UpperRoman, true) => "<ol type=\"I\">",
                (ListNumberStyle::LowerAlpha, true) => "<ol type=\"a\">",
                (ListNumberStyle::UpperAlpha, true) => "<ol type=\"A\">",
                (ListNumberStyle::Example | ListNumberStyle::Decimal, false) => {
                    "<ol style=\"list-style-type: decimal\">"
                }
                (ListNumberStyle::LowerRoman, false) => {
                    "<ol style=\"list-style-type: lower-roman\">"
                }
                (ListNumberStyle::UpperRoman, false) => {
                    "<ol style=\"list-style-type: upper-roman\">"
                }
                (ListNumberStyle::LowerAlpha, false) => {
                    "<ol style=\"list-style-type: lower-alpha\">"
                }
                (ListNumberStyle::UpperAlpha, false) => {
                    "<ol style=\"list-style-type: upper-alpha\">"
                }
            };
            return self.list_items((open, "</ol>"), items, depth);
        }
        let mut attrs = self.list_class();
        if list_attrs.start != 1 {
            attrs.push(("start".into(), list_attrs.start.to_string()));
        }
        if list_attrs.style == ListNumberStyle::Example {
            attrs.push(("class".into(), "example".into()));
        }
        let style = match list_attrs.style {
            ListNumberStyle::DefaultStyle => None,
            ListNumberStyle::Example | ListNumberStyle::Decimal => Some(("1", "decimal")),
            ListNumberStyle::LowerRoman => Some(("i", "lower-roman")),
            ListNumberStyle::UpperRoman => Some(("I", "upper-roman")),
            ListNumberStyle::LowerAlpha => Some(("a", "lower-alpha")),
            ListNumberStyle::UpperAlpha => Some(("A", "upper-alpha")),
        };
        if let Some((letter, css)) = style {
            if self.html5() {
                attrs.push(("type".into(), letter.into()));
            } else {
                attrs.push((
                    "style".into(),
                    weavon_ast::join_text!("list-style-type: ", css),
                ));
            }
        }
        attrs.extend(extra);
        self.list("ol", &attrs, |w| w.list_items(("", ""), items, depth))
    }
}
