use super::*;
use weavon_ast::slicing::{EditExt as _, SliceExt as _};
use weavon_core::FormatId;
use weavon_core::shared::Dimension;
use weavon_core::shared::IntoText as _;

impl Write<'_> {
    pub(super) fn code(&mut self, a: &Attr, value: &str) -> Result<Doc> {
        let source = value.strip_suffix('\n').unwrap_or(value);
        let contents = self.esc(if self.dialect.jats() { value } else { source });
        Ok(if self.dialect.docbook() {
            let attrs = self.code_language(a);
            literal(weavon_data::concat3("<programlisting", &attrs, ">"))
                + flush(literal("\n") + contents + literal("\n</programlisting>"))
        } else if self.dialect.jats() {
            let language = self.code_language(a);
            let tag = if language.is_empty() {
                "preformat"
            } else {
                "code"
            };
            let attrs = self.id(&a.id) + &language;
            literal(weavon_data::concat4("<", tag, &attrs, ">"))
                + flush(contents)
                + literal(weavon_data::concat3("</", tag, ">"))
        } else if self.fb() {
            self.fb2_code(value, "")?
        } else {
            let classes =
                escape(languages::known_language(&a.classes), false).replace('\'', "&apos;");
            literal(weavon_data::concat3("<ab type='codeblock ", &classes, "'>"))
                + flush(literal("\n") + contents + literal("\n</ab>"))
        })
    }

    /// The `language` attribute of code. Pandoc writes only a language that it
    /// can highlight.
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

    pub(super) fn inlines(&mut self, inlines: &[Inline]) -> Result<Doc> {
        self.inlines_with_breaks(inlines, false)
    }

    pub(super) fn inlines_with_breaks(
        &mut self,
        inlines: &[Inline],
        allow_break: bool,
    ) -> Result<Doc> {
        let mut result = Vec::new();
        for inline in inlines {
            result.push(self.inline(inline, allow_break)?);
        }
        Ok(hcat(result))
    }

    fn inline(&mut self, inline: &Inline, allow_break: bool) -> Result<Doc> {
        let (tag, attrs, content) = match inline {
            Inline::Str(value) if self.fb2_upper => return Ok(self.esc(&value.to_uppercase())),
            Inline::Str(value) => return Ok(self.esc(value)),
            Inline::Space => return Ok(if self.fb() { literal(" ") } else { space() }),
            Inline::SoftBreak => {
                return Ok(match self.opts.wrap_text {
                    _ if self.fb() => literal("\n"),
                    WrapOption::WrapPreserve if self.dialect.jats() => literal("\n"),
                    WrapOption::WrapAuto => space(),
                    _ => literal(" "),
                });
            }
            Inline::LineBreak => {
                self.hard_break = true;
                return Ok(if self.dialect == Dialect::Tei {
                    empty_tag("lb", "")
                } else if self.dialect.jats() && allow_break {
                    literal("<break/>")
                } else if self.dialect.jats() {
                    cr()
                } else {
                    literal("\n")
                });
            }
            Inline::Code(b) => {
                let (a, value) = &**b;
                let (tag, attrs) = self.dialect.inline_code();
                let value = self.esc(value);
                return Ok(if self.dialect.jats() {
                    tagged(tag, &(self.id(&a.id) + &self.code_language(a)), value)
                } else {
                    tagged(tag, attrs, value)
                });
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
            Inline::RawInline(b) if self.raw(&b.0, true) => return Ok(literal(b.1.clone())),
            Inline::RawInline(..) => return Ok(Doc::default()),
            Inline::Quoted(kind, contents) => {
                let content = self.inlines(contents)?;
                return Ok(if self.dialect.docbook() || self.dialect == Dialect::Tei {
                    tagged("quote", "", content)
                } else {
                    let (left, right) = match kind {
                        QuoteType::SingleQuote => ("‘", "’"),
                        QuoteType::DoubleQuote => ("“", "”"),
                    };
                    literal(left) + content + literal(right)
                });
            }
            Inline::Span(b) => {
                let (a, content) = &**b;
                let text = self.inlines(content)?;
                return Ok(if !a.id.is_empty() && self.dialect.docbook() {
                    empty_tag("anchor", &self.id(&a.id)) + text
                } else if self.dialect.jats() {
                    let mut attrs = self.id(&a.id) + &self.language(a);
                    if let Some(class) = a.classes.first() {
                        self.push_attr(&mut attrs, "content-type", class);
                        tagged("named-content", &attrs, text)
                    } else {
                        if let Some(style) = a.get("style") {
                            self.push_attr(&mut attrs, "style", style);
                        }
                        if attrs.is_empty() {
                            text
                        } else {
                            tagged("styled-content", &attrs, text)
                        }
                    }
                } else {
                    text
                });
            }
            Inline::Emph(content) => (["emphasis", "italic", "emphasis", "italic"], "", content),
            Inline::Strong(content) => (["emphasis", "bold", "strong", "bold"], "strong", content),
            Inline::Strikeout(content) => (
                ["emphasis", "strike", "strikethrough", "strikethrough"],
                "strikethrough",
                content,
            ),
            Inline::Underline(content) => (
                ["emphasis", "underline", "underline", "underline"],
                "underline",
                content,
            ),
            Inline::Superscript(content) => {
                (["superscript", "sup", "sup", "superscript"], "", content)
            }
            Inline::Subscript(content) => (["subscript", "sub", "sub", "subscript"], "", content),
            Inline::SmallCaps(content) => {
                (["emphasis", "sc", "", "smallcaps"], "smallcaps", content)
            }
        };
        let content = if self.fb() && matches!(inline, Inline::SmallCaps(_)) {
            // FB2 has no small capitals: <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> writes the text in capitals.
            let outer = std::mem::replace(&mut self.fb2_upper, true);
            let content = self.inlines(content);
            self.fb2_upper = outer;
            content?
        } else {
            self.inlines(content)?
        };
        Ok(if self.dialect.docbook() {
            tagged(
                tag[0],
                &if attrs.is_empty() {
                    String::new()
                } else {
                    self.attr("role", attrs)
                },
                content,
            )
        } else if self.dialect.jats() {
            tagged(tag[1], "", content)
        } else if self.fb() {
            if tag[2].is_empty() {
                content
            } else {
                compact_tag(tag[2], "", content)
            }
        } else {
            tagged(
                "hi",
                &self.attr("rendition", &weavon_data::concat2("simple:", tag[3])),
                content,
            )
        })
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

    fn link(&mut self, a: &Attr, label: &[Inline], target: &Target) -> Result<Doc> {
        let id = self.id(&a.id);
        let mut attrs = String::new();
        if (self.dialect.docbook() || self.dialect == Dialect::Tei)
            && let Some(address) = target.url.strip_prefix("mailto:")
        {
            let address_text = if self.dialect.docbook() {
                tagged("email", "", self.esc(address))
            } else {
                self.esc(address)
            };
            return if stringify(label) == address {
                Ok(address_text)
            } else {
                let address = literal("(") + address_text + literal(")");
                Ok(hsep([self.inlines(label)?, address]))
            };
        }
        if self.dialect.jats()
            && let Some(address) = target.url.strip_prefix("mailto:")
            && stringify(label) == address
        {
            return Ok(tagged("email", "", self.esc(address)));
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
                    return Ok(empty_tag("xref", &attrs));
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
        let label = self.inlines(label)?;
        Ok(if self.fb() {
            compact_tag(tag, &attrs, label)
        } else {
            tagged(tag, &attrs, label)
        })
    }

    pub(super) fn math(&mut self, kind: MathType, value: &str) -> Result<Doc> {
        let display = kind == MathType::DisplayMath;
        if self.fb() {
            return Ok(tagged("code", "", self.esc(value)));
        }
        if self.dialect == Dialect::Tei {
            // <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> writes the TeX without escapes.
            let tex = if self.context.compat_mode().is_compat() {
                literal(value)
            } else {
                self.esc(value)
            };
            let formula = tagged("formula", " notation=\"TeX\"", tex);
            return Ok(if display {
                container("figure", " type=\"math\"", formula)
            } else {
                formula
            });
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
            Ok(math) => Some(literal(math)),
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
            return Ok(tagged(tag, "", math));
        }
        let tag = if display {
            "disp-formula"
        } else {
            "inline-formula"
        };
        let cdata = weavon_data::concat3(
            "<![CDATA[",
            &(value.replace("]]>", "]]]]><![CDATA[>")),
            "]]>",
        );
        let tex_math = || literal(weavon_data::concat3("<tex-math>", &cdata, "</tex-math>"));
        Ok(match (self.dialect == Dialect::ArticleAuthoring, math) {
            (true, Some(math)) => tagged(tag, "", math),
            (true, None) => tagged(tag, "", literal(cdata)),
            (false, None) => tagged(tag, "", tex_math()),
            (false, Some(math)) => tagged(
                tag,
                "",
                literal("<alternatives>\n")
                    + tex_math()
                    + literal("\n")
                    + math
                    + literal("</alternatives>"),
            ),
        })
    }

    fn note(&mut self, blocks: &[Block]) -> Result<Doc> {
        if self.dialect.docbook() {
            // A line break in a note does not change the paragraph around it.
            let saved = self.hard_break;
            let body = self.blocks(blocks, 0)?;
            self.hard_break = saved;
            return Ok(container("footnote", "", body));
        }
        if self.dialect == Dialect::Tei {
            return Ok(container("note", "", self.blocks(blocks, 0)?));
        }
        if self.dialect == Dialect::ArticleAuthoring {
            return Ok(container(
                "fn",
                "",
                self.jats_blocks(blocks, 0, jats::is_paragraph)?,
            ));
        }
        let number = self.notes.len() + 1;
        if !self.compat {
            self.notes.push(Doc::default());
        }
        let saved = std::mem::replace(&mut self.in_note, true);
        let body = if self.dialect.jats() {
            self.jats_blocks(blocks, 0, jats::is_paragraph)?
        } else {
            self.blocks(blocks, 0)?
        };
        self.in_note = saved;
        // Pandoc loses the text of a note in a note.
        self.notes
            .truncate_at(if self.compat { number - 1 } else { usize::MAX });
        self.notes
            .resize_with(self.notes.len().max(number), Doc::default);
        if self.fb() {
            let title = literal(weavon_data::wrap_u64(
                "<title><p>",
                (number) as u64,
                "</p></title>",
            ));
            *self.notes.at_mut(number - 1) = tagged(
                "section",
                &weavon_data::wrap_u64(" id=\"n", (number) as u64, "\""),
                title + body,
            );
            Ok(literal(weavon_data::concat5(
                "<a l:href=\"#n",
                &weavon_data::usize_str(number),
                "\" type=\"note\">[",
                &weavon_data::usize_str(number),
                "]</a>",
            )))
        } else {
            *self.notes.at_mut(number - 1) = container(
                "fn",
                &self.id(&weavon_data::prefix_u64("fn", (number) as u64)),
                literal(weavon_data::wrap_u64(
                    "<label>",
                    (number) as u64,
                    "</label>",
                )) + body,
            );
            Ok(literal(weavon_data::concat5(
                "<xref ref-type=\"fn\"",
                &(self.attr(
                    "rid",
                    &self.prefixed_id(&weavon_ast::join_text!("fn", number)),
                )),
                ">",
                &weavon_data::usize_str(number),
                "</xref>",
            )))
        }
    }

    pub(super) fn image(
        &mut self,
        a: &Attr,
        alt: &[Inline],
        target: &Target,
        block: bool,
    ) -> Result<Doc> {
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
            let mut alt = alt.to_vec();
            weavon_ast::walk::walk_inlines_mut(&mut alt, |inline| {
                if matches!(inline, Inline::Note(_)) {
                    *inline = Inline::Space;
                }
            });
            weavon_ast::walk::query_inlines(&alt, |inline| {
                self.hard_break |= matches!(inline, Inline::LineBreak);
            });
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
            // Pandoc gives the title only to an inline image.
            let info = if target.title.is_empty() || block {
                Doc::default()
            } else {
                container(
                    "objectinfo",
                    "",
                    tagged("title", "", self.esc(&target.title)),
                )
            };
            let image = container(
                "imageobject",
                "",
                vcat([info, empty_tag("imagedata", &attrs)]),
            );
            let phrase = tagged("phrase", "", self.esc(&text));
            let desc = if alt.is_empty() {
                Doc::default()
            } else if block {
                tagged("textobject", "", phrase)
            } else {
                container("textobject", "", phrase)
            };
            return Ok(container(
                if block {
                    "mediaobject"
                } else {
                    "inlinemediaobject"
                },
                "",
                vcat([image, desc]),
            ));
        }
        if self.dialect == Dialect::Tei {
            let mut attrs = self.attr("url", &target.url) + &self.id(&a.id);
            // <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> writes each valid length in CSS form, for example
            // `50.0%` or `7px`, and drops an invalid length. Weavon also
            // drops an infinite length, which Pandoc writes as `Infinity`.
            for key in ["width", "height"] {
                if let Some(value) = a.get(key).and_then(Dimension::parse_finite) {
                    self.push_attr(&mut attrs, key, &value.css());
                }
            }
            let description = if target.title.is_empty() {
                Doc::default()
            } else {
                tagged("figDesc", "", self.esc(&target.title))
            };
            let head = if alt.is_empty() {
                Doc::default()
            } else {
                tagged("head", "", self.inlines(alt)?)
            };
            return Ok(container(
                "figure",
                "",
                vcat([head, empty_tag("graphic", &attrs), description]),
            ));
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
        Ok(if alt.is_empty() {
            empty_tag(tag, &attrs)
        } else {
            let text = hsep(text.split_whitespace().map(|word| self.esc(word)));
            container(tag, &attrs, tagged("alt-text", "", text))
        })
    }
}
