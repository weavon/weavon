use super::*;
use weavon_ast::slicing::EditExt as _;
use weavon_core::FormatId;
use weavon_core::shared::Dimension;
use weavon_core::shared::IntoText as _;

impl Write<'_> {
    pub(super) fn code(&mut self, a: &Attr, value: &str) -> Result<()> {
        if self.fb() {
            return self.fb2_code(value, "");
        }
        let source = value.strip_suffix('\n').unwrap_or(value);
        if self.dialect.jats() {
            let language = self.code_language(a);
            let tag = if language.is_empty() {
                "preformat"
            } else {
                "code"
            };
            self.open(tag, &(self.id(&a.id) + &language));
            self.out.open_flush();
            self.esc(value);
            self.out.close();
            self.close(tag);
            return Ok(());
        }
        let tag = if self.dialect.docbook() {
            let language = self.code_language(a);
            self.open("programlisting", &language);
            "programlisting"
        } else {
            let classes =
                escape(languages::known_language(&a.classes), false).replace('\'', "&apos;");
            self.out
                .text_parts(&["<ab type='codeblock ", &classes, "'>"]);
            "ab"
        };
        self.out.open_flush();
        self.out.newline();
        self.esc(source);
        self.out.newline();
        self.close(tag);
        self.out.close();
        Ok(())
    }

    /// Pandoc writes only a code language that it can highlight.
    fn code_language(&self, a: &Attr) -> String {
        let mut language = languages::known_language(&a.classes);
        if language.is_empty() && !self.compat {
            let mut classes = a.classes.iter();
            language = classes
                .find(|class| *class != "numberLines")
                .map_or("", |class| class.as_str());
        }
        if language.is_empty() {
            return String::new();
        }
        self.attr("language", language)
    }

    pub(super) fn inlines(&mut self, inlines: &[Inline]) -> Result<()> {
        self.inlines_with_breaks(inlines, false)
    }

    pub(super) fn inlines_with_breaks(
        &mut self,
        inlines: &[Inline],
        allow_break: bool,
    ) -> Result<()> {
        for inline in inlines {
            match inline {
                Inline::Str(value) if self.fb2_upper => self.esc(&value.to_uppercase()),
                Inline::Str(value) => self.esc(value),
                Inline::Space if self.fb() => self.out.text(" "),
                Inline::Space => self.out.space(),
                Inline::SoftBreak => match self.opts.wrap_text {
                    _ if self.fb() => self.out.newline(),
                    WrapOption::WrapPreserve if self.dialect.jats() => self.out.newline(),
                    WrapOption::WrapAuto => self.out.space(),
                    _ => self.out.text(" "),
                },
                _ => self.inline(inline, allow_break)?,
            }
        }
        Ok(())
    }

    fn wrapped(&mut self, tag: &str, attrs: &str, content: &[Inline]) -> Result<()> {
        self.open(tag, attrs);
        self.inlines(content)?;
        self.close(tag);
        Ok(())
    }

    fn inline(&mut self, inline: &Inline, allow_break: bool) -> Result<()> {
        let docbook = self.dialect.docbook();
        let jats = self.dialect.jats();
        let (style, content) = match inline {
            Inline::Str(_) | Inline::Space | Inline::SoftBreak => return Ok(()),
            Inline::LineBreak => {
                self.hard_break = true;
                if self.dialect == Dialect::Tei {
                    self.empty("lb", "");
                } else if jats && allow_break {
                    self.out.text("<break/>");
                } else if jats {
                    self.out.cr();
                } else {
                    self.out.newline();
                }
                return Ok(());
            }
            Inline::Code(b) => {
                let (a, value) = &**b;
                let (tag, attrs) = self.dialect.inline_code();
                if jats {
                    let attrs = self.id(&a.id) + &self.code_language(a);
                    self.element(tag, &attrs, value);
                } else {
                    self.element(tag, attrs, value);
                }
                return Ok(());
            }
            Inline::Math(kind, value) => return self.math(*kind, value),
            Inline::Link(b) => {
                let (a, label, target) = &**b;
                return self.link(a, label, target);
            }
            Inline::Image(b) => {
                let (a, alt, target) = &**b;
                return self.image(a, alt, target, false);
            }
            Inline::Note(blocks) => return self.note(blocks),
            Inline::Cite(b) => {
                let (_, content) = &**b;
                return self.inlines(content);
            }
            Inline::RawInline(b) => {
                if self.raw(&b.0, true) {
                    self.out.text(&b.1);
                }
                return Ok(());
            }
            Inline::Quoted(kind, content) => {
                if docbook || self.dialect == Dialect::Tei {
                    return self.wrapped("quote", "", content);
                }
                let (left, right) = match kind {
                    QuoteType::SingleQuote => ("‘", "’"),
                    QuoteType::DoubleQuote => ("“", "”"),
                };
                self.out.text(left);
                self.inlines(content)?;
                self.out.text(right);
                return Ok(());
            }
            Inline::Span(b) => {
                let (a, content) = &**b;
                if docbook && !a.id.is_empty() {
                    self.empty("anchor", &self.id(&a.id));
                } else if jats {
                    let mut attrs = self.id(&a.id) + &self.language(a);
                    if let Some(class) = a.classes.first() {
                        self.push_attr(&mut attrs, "content-type", class);
                        return self.wrapped("named-content", &attrs, content);
                    }
                    if let Some(style) = a.get("style") {
                        self.push_attr(&mut attrs, "style", style);
                    }
                    if !attrs.is_empty() {
                        return self.wrapped("styled-content", &attrs, content);
                    }
                }
                return self.inlines(content);
            }
            Inline::Emph(content) => (0u8, content),
            Inline::Strong(content) => (1, content),
            Inline::Strikeout(content) => (2, content),
            Inline::Underline(content) => (3, content),
            Inline::Superscript(content) => (4, content),
            Inline::Subscript(content) => (5, content),
            Inline::SmallCaps(content) => (6, content),
        };
        self.styled_inline(style, content)
    }

    #[inline(never)]
    fn styled_inline(&mut self, style: u8, content: &[Inline]) -> Result<()> {
        const STYLES: &str = "\
            emphasis|italic|emphasis|italic|\n\
            emphasis|bold|strong|bold|strong\n\
            emphasis|strike|strikethrough|strikethrough|strikethrough\n\
            emphasis|underline|underline|underline|underline\n\
            superscript|sup|sup|superscript|\n\
            subscript|sub|sub|subscript|\n\
            emphasis|sc||smallcaps|smallcaps";
        let row = STYLES.split('\n').nth(usize::from(style)).unwrap_or("");
        let mut parts = row.split('|');
        let (db, jats, fb, tei, role) = (
            parts.next().unwrap_or(""),
            parts.next().unwrap_or(""),
            parts.next().unwrap_or(""),
            parts.next().unwrap_or(""),
            parts.next().unwrap_or(""),
        );
        if self.dialect.docbook() {
            let attrs = if role.is_empty() {
                String::new()
            } else {
                self.attr("role", role)
            };
            self.wrapped(db, &attrs, content)
        } else if self.dialect.jats() {
            self.wrapped(jats, "", content)
        } else if !self.fb() {
            let attrs = self.attr("rendition", &weavon_data::concat2("simple:", tei));
            self.wrapped("hi", &attrs, content)
        } else if fb.is_empty() {
            let outer = std::mem::replace(&mut self.fb2_upper, true);
            self.inlines(content)?;
            self.fb2_upper = outer;
            Ok(())
        } else {
            self.compact_inlines(fb, "", content)
        }
    }

    pub(super) fn raw(&self, format: &Format, inline: bool) -> bool {
        match self.dialect {
            Dialect::DocBook4 => format == FormatId::Docbook || format == FormatId::Html,
            Dialect::DocBook5 => format == FormatId::Docbook || inline && format == FormatId::Html,
            Dialect::Tei => format == FormatId::Tei,
            Dialect::Fb2 => false,
            _ => format == FormatId::Jats,
        }
    }

    fn link(&mut self, a: &Attr, label: &[Inline], target: &Target) -> Result<()> {
        let id = self.id(&a.id);
        let mut attrs = String::new();
        if (self.dialect.docbook() || self.dialect == Dialect::Tei)
            && let Some(address) = target.url.strip_prefix("mailto:")
        {
            let named = stringify(label) != address;
            if named {
                let start = self.out.mark();
                self.inlines(label)?;
                if self.out.wrote_since(start) {
                    self.out.space();
                }
                self.out.text("(");
            }
            if self.dialect.docbook() {
                self.element("email", "", address);
            } else {
                self.esc(address);
            }
            if named {
                self.out.text(")");
            }
            return Ok(());
        }
        if self.dialect.jats()
            && let Some(address) = target.url.strip_prefix("mailto:")
            && stringify(label) == address
        {
            self.element("email", "", address);
            return Ok(());
        }
        let tag = if self.dialect.docbook() {
            // Pandoc writes this identifier without the prefix `xml:`.
            let id = if self.compat && !a.id.is_empty() {
                self.attr("id", &self.prefixed_id(&a.id))
            } else {
                id
            };
            let tag;
            if let Some(url) = target.url.strip_prefix('#') {
                self.push_attr(&mut attrs, "linkend", &self.prefixed_id(url));
                tag = if label.is_empty() { "xref" } else { "link" };
            } else {
                let key;
                (tag, key) = if self.dialect == Dialect::DocBook4 {
                    ("ulink", "url")
                } else {
                    ("link", "xlink:href")
                };
                self.push_attr(&mut attrs, key, &target.url);
            }
            attrs.push_str(&id);
            if !a.classes.is_empty() {
                self.push_attr(&mut attrs, "role", &a.classes.join(" "));
            }
            tag
        } else if self.dialect.jats() {
            attrs = id;
            if let Some(url) = target.url.strip_prefix('#') {
                if !label.is_empty() {
                    self.push_attr(&mut attrs, "alt", &stringify(label));
                }
                self.push_attr(&mut attrs, "rid", &self.prefixed_id(url));
                if let Some(typ) = a.get("ref-type") {
                    self.push_attr(&mut attrs, "ref-type", typ);
                }
                if label.is_empty() {
                    self.empty("xref", &attrs);
                    return Ok(());
                }
                "xref"
            } else {
                attrs.push_str(" ext-link-type=\"uri\"");
                self.push_attr(&mut attrs, "xlink:href", &target.url);
                if !target.title.is_empty() {
                    self.push_attr(&mut attrs, "xlink:title", &target.title);
                }
                "ext-link"
            }
        } else if self.fb() {
            // Pandoc loses the identifier of a link.
            if !self.compat {
                attrs = id;
            }
            self.push_attr(&mut attrs, "l:href", &target.url);
            "a"
        } else {
            let url = target
                .url
                .strip_prefix('#')
                .map(|id| weavon_data::concat2("#", &(self.prefixed_id(id))));
            self.push_attr(&mut attrs, "target", url.as_deref().unwrap_or(&target.url));
            attrs.push_str(&id);
            "ref"
        };
        if self.fb() {
            self.compact_inlines(tag, &attrs, label)
        } else {
            self.wrapped(tag, &attrs, label)
        }
    }

    pub(super) fn math(&mut self, kind: MathType, value: &str) -> Result<()> {
        let display = kind == MathType::DisplayMath;
        if self.fb() {
            self.element("code", "", value);
            return Ok(());
        }
        if self.dialect == Dialect::Tei {
            if display {
                self.open_container("figure", " type=\"math\"");
            }
            // <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> writes the TeX without escapes.
            if self.compat {
                self.open("formula", " notation=\"TeX\"");
                self.out.text(value);
                self.close("formula");
            } else {
                self.element("formula", " notation=\"TeX\"", value);
            }
            if display {
                self.close_container("figure");
            }
            return Ok(());
        }
        let docbook = self.dialect.docbook();
        let flavor = if docbook {
            MathMlFlavor::DocBook
        } else {
            MathMlFlavor::Jats
        };
        let converted = if docbook && !matches!(self.opts.html_math_method, HtmlMathMethod::MathMl)
        {
            match to_inlines(kind, value, self.depth) {
                Ok(inlines) => return self.inlines(&inlines),
                Err(error) => Err(error),
            }
        } else {
            to_mathml_flavor(kind, value, self.depth, flavor)
        };
        let math = match converted {
            Ok(math) => Some(math),
            Err(error) => {
                self.context.report(LogMessage::CouldNotConvertTexMath(
                    value.into_text(),
                    error.detail(value).into(),
                ));
                None
            }
        };
        if docbook {
            let Some(math) = math else {
                let delimiter = if display { "$$" } else { "$" };
                let tex = weavon_data::concat3(delimiter, value, delimiter);
                return self.inlines(&[Inline::Str(tex.into())]);
            };
            let tag = if display {
                "informalequation"
            } else {
                "inlineequation"
            };
            self.open(tag, "");
            self.out.text(&math);
            self.close(tag);
            return Ok(());
        }
        let tag = if display {
            "disp-formula"
        } else {
            "inline-formula"
        };
        self.open(tag, "");
        let cdata = value.replace("]]>", "]]]]><![CDATA[>");
        let cdata = ["<![CDATA[", &cdata, "]]>"];
        let tex_math =
            weavon_data::concat5("<tex-math>", cdata[0], cdata[1], cdata[2], "</tex-math>");
        match (self.dialect == Dialect::ArticleAuthoring, math) {
            (true, Some(math)) => self.out.text(&math),
            (true, None) => self.out.text_parts(&cdata),
            (false, None) => self.out.text(&tex_math),
            (false, Some(math)) => {
                self.out.text("<alternatives>\n");
                self.out.text(&tex_math);
                self.out.newline();
                self.out.text(&math);
                self.out.text("</alternatives>");
            }
        }
        self.close(tag);
        Ok(())
    }

    fn note(&mut self, blocks: &[Block]) -> Result<()> {
        if self.dialect.docbook() {
            let saved = self.hard_break;
            let res = container!(self, "footnote", "", self.blocks(blocks, 0));
            self.hard_break = saved;
            return res;
        }
        if self.dialect == Dialect::Tei {
            return container!(self, "note", "", self.blocks(blocks, 0));
        }
        if self.dialect == Dialect::ArticleAuthoring {
            return container!(
                self,
                "fn",
                "",
                self.jats_blocks(blocks, 0, jats::is_paragraph)
            );
        }
        let number = self.notes.len() + 1;
        let digits = weavon_data::usize_str(number);
        if !self.compat {
            self.notes.push(Tape::default());
        }
        let saved = std::mem::replace(&mut self.in_note, true);
        self.out.begin();
        if self.dialect.jats() {
            let id = self.id(&weavon_data::concat2("fn", &digits));
            self.open_container("fn", &id);
            self.out.text_parts(&["<label>", &digits, "</label>"]);
            self.jats_blocks(blocks, 0, jats::is_paragraph)?;
            self.close_container("fn");
        } else {
            self.open("section", &weavon_data::concat3(" id=\"n", &digits, "\""));
            self.out
                .text_parts(&["<title><p>", &digits, "</p></title>"]);
            self.blocks(blocks, 0)?;
            self.close("section");
        }
        let note = self.out.end();
        self.in_note = saved;
        // Pandoc loses the text of a note in a note.
        self.notes
            .truncate_at(if self.compat { number - 1 } else { usize::MAX });
        self.notes
            .resize_with(self.notes.len().max(number), Tape::default);
        *self.notes.at_mut(number - 1) = note;
        if self.fb() {
            self.out.text_parts(&[
                "<a l:href=\"#n",
                &digits,
                "\" type=\"note\">[",
                &digits,
                "]</a>",
            ]);
        } else {
            let rid = self.prefixed_id(&weavon_data::concat2("fn", &digits));
            let rid = self.attr("rid", &rid);
            self.out
                .text_parts(&["<xref ref-type=\"fn\"", &rid, ">", &digits, "</xref>"]);
        }
        Ok(())
    }

    pub(super) fn image(
        &mut self,
        a: &Attr,
        alt: &[Inline],
        target: &Target,
        block: bool,
    ) -> Result<()> {
        if self.fb() {
            let mut alt = alt.to_vec();
            weavon_ast::walk::walk_inlines_mut(&mut alt, |inline| match inline {
                Inline::Str(text) if self.fb2_upper => *text = text.to_uppercase(),
                Inline::LineBreak => *inline = Inline::Str("\n".into_text()),
                Inline::Quoted(_, text) if self.compat => {
                    *inline = Inline::Emph(std::mem::take(text));
                }
                Inline::Link(link) => {
                    let url = weavon_data::concat3(" <", &link.2.url, ">");
                    link.1.push(Inline::Str(url.into_text()));
                }
                _ => {}
            });
            let text = stringify(&alt);
            return self.fb2_image(target, &text, block);
        }
        let text = stringify(alt);
        if self.dialect.docbook() {
            self.hard_break |= has_line_break_outside_notes(alt);
            let mut attrs = self.attr("fileref", &target.url);
            if !a.id.is_empty() {
                self.push_attr(&mut attrs, "id", &self.prefixed_id(&a.id));
            }
            if !a.classes.is_empty() {
                self.push_attr(&mut attrs, "role", &a.classes.join(" "));
            }
            for (key, db) in [("width", "width"), ("height", "depth")] {
                if let Some(size) = a.get(key).and_then(Dimension::parse_finite) {
                    self.push_attr(&mut attrs, db, &size.css());
                }
            }
            let tag = if block {
                "mediaobject"
            } else {
                "inlinemediaobject"
            };
            self.open_container(tag, "");
            self.open_container("imageobject", "");
            // Pandoc gives the title only to an inline image.
            if !target.title.is_empty() && !block {
                self.open_container("objectinfo", "");
                self.element("title", "", &target.title);
                self.close_container("objectinfo");
                self.out.cr();
            }
            self.empty("imagedata", &attrs);
            self.close_container("imageobject");
            if !alt.is_empty() {
                self.out.cr();
                if block {
                    self.open("textobject", "");
                    self.element("phrase", "", &text);
                    self.close("textobject");
                } else {
                    self.open_container("textobject", "");
                    self.element("phrase", "", &text);
                    self.close_container("textobject");
                }
            }
            self.close_container(tag);
            return Ok(());
        }
        if self.dialect == Dialect::Tei {
            let mut attrs = self.attr("url", &target.url) + &self.id(&a.id);
            // <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> writes each valid length in CSS form, for example
            // `50.0%` or `7px`, and drops an invalid length. Weavon also
            // drops an infinite length, which Pandoc writes as `Infinity`.
            for key in ["width", "height"] {
                if let Some(value) = a.get(key).and_then(Dimension::parse_finite) {
                    self.push_attr(&mut attrs, key, &value.css());
                }
            }
            self.open_container("figure", "");
            if !alt.is_empty() {
                self.wrapped("head", "", alt)?;
                self.out.cr();
            }
            self.empty("graphic", &attrs);
            if !target.title.is_empty() {
                self.out.cr();
                self.element("figDesc", "", &target.title);
            }
            self.close_container("figure");
            return Ok(());
        }
        let tag = if block { "graphic" } else { "inline-graphic" };
        let mut attrs = self.id(&a.id);
        let (mime, subtype) = mime_from_extension(&target.url)
            .and_then(|mime| mime.split_once('/'))
            .unwrap_or(("image", ""));
        self.push_attr(&mut attrs, "mimetype", mime);
        self.push_attr(&mut attrs, "mime-subtype", subtype);
        self.push_attr(&mut attrs, "xlink:href", &target.url);
        if !target.title.is_empty() {
            self.push_attr(&mut attrs, "xlink:title", &target.title);
        }
        if alt.is_empty() {
            self.empty(tag, &attrs);
            return Ok(());
        }
        self.open_container(tag, &attrs);
        self.open("alt-text", "");
        let start = self.out.mark();
        for word in text.split_whitespace() {
            let word = escape(word, false);
            if self.out.wrote_since(start) && !word.is_empty() {
                self.out.space();
            }
            self.out.text(&word);
        }
        self.close("alt-text");
        self.close_container(tag);
        Ok(())
    }
}

fn has_line_break_outside_notes(inlines: &[Inline]) -> bool {
    inlines.iter().any(|inline| match inline {
        Inline::LineBreak => true,
        Inline::Emph(xs)
        | Inline::Underline(xs)
        | Inline::Strong(xs)
        | Inline::Strikeout(xs)
        | Inline::Superscript(xs)
        | Inline::Subscript(xs)
        | Inline::SmallCaps(xs)
        | Inline::Quoted(_, xs) => has_line_break_outside_notes(xs),
        Inline::Cite(b) => {
            b.0.iter().any(|c| {
                has_line_break_outside_notes(&c.prefix) || has_line_break_outside_notes(&c.suffix)
            }) || has_line_break_outside_notes(&b.1)
        }
        Inline::Link(b) | Inline::Image(b) => has_line_break_outside_notes(&b.1),
        Inline::Span(b) => has_line_break_outside_notes(&b.1),
        _ => false,
    })
}
