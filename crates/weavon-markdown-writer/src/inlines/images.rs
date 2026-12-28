use super::*;

/// The alternative text of an image for the HTML writer: one `Str` with the
/// text of `content`, or nothing for empty content. The HTML writer uses only
/// the text, so the result is the same as for `content`.
pub(crate) fn alt_inlines(text: Text, content: &[Inline]) -> Vec<Inline> {
    if content.is_empty() {
        Vec::new()
    } else {
        vec![Inline::Str(text)]
    }
}

impl W<'_> {
    /// Writes an image in Markdown syntax with recorded alternative text.
    pub(crate) fn write_image(
        &mut self,
        attr: &Attr,
        inner: &Tape,
        has_nested: bool,
        target: &Target,
    ) {
        let shown = self.prefixed(attr);
        let has_attrs = !attr.is_empty() && self.link_attributes();
        let label = self.opts.reference_links.then(|| {
            let text = inner.render(None);
            let ref_attr = if has_attrs {
                shown.clone().into_owned()
            } else {
                Attr::default()
            };
            let label = self.add_reference(&text, has_nested, target, attr, ref_attr);
            (text, label)
        });
        if self.plain() {
            self.out.text("[");
            self.out.append(inner);
            self.out.text("]");
        } else if let Some((text, label)) = label {
            let collapsed = !self.shortcut_references();
            self.write_reference("![", inner, &text, &label, collapsed);
        } else {
            self.out.text("![");
            self.out.append(inner);
            self.write_destination(target, has_attrs.then_some(&*shown));
        }
    }

    pub(super) fn image(&mut self, attr: &Attr, content: &[Inline], target: &Target) -> Result<()> {
        let same_as_url = match content {
            [Inline::Str(text)] => {
                if self.upper {
                    text.to_uppercase() == target.url
                } else {
                    *text == target.url
                }
            }
            _ => false,
        };
        if self.variant == Variant::Markua {
            return self.markua_image(attr, content, target, same_as_url);
        }
        if !attr.is_empty() && !self.link_attributes() && self.has(Extension::RawHtml) {
            // The HTML writer uses only the text of the description.
            let alt = alt_inlines(self.shown_text(content), content);
            let image = Inline::image(attr.clone(), alt, target.clone());
            return self.write_html(&[weavon_ast::Block::Plain(vec![image])]);
        }
        self.images += 1;
        let images = self.images;
        let links = self.links;
        let inner = if same_as_url {
            Tape::default()
        } else {
            self.repeated(true, &mut |w| w.write_inlines(content, false))?
                .0
        };
        let has_nested = self.images != images || self.links != links;
        if self.is_wikilink_image(attr) {
            let text = if same_as_url {
                Text::default()
            } else {
                self.shown_text(content)
            };
            self.wikilink_image(attr, &inner, &text, target);
        } else {
            self.write_image(attr, &inner, has_nested, target);
        }
        Ok(())
    }

    pub(crate) fn shown_text(&self, content: &[Inline]) -> Text {
        let text = stringify(content);
        if self.upper {
            text.to_uppercase()
        } else {
            text
        }
    }

    fn markua_image(
        &mut self,
        attr: &Attr,
        content: &[Inline],
        target: &Target,
        same_as_url: bool,
    ) -> Result<()> {
        self.images += 1;
        let (first, second) = self.repeated(true, &mut |w| w.write_inlines(content, false))?;
        if self.opts.reference_links {
            let label = if same_as_url {
                String::new()
            } else {
                first.render(None)
            };
            self.add_reference(&label, false, target, attr, Attr::default());
        }
        let alt = second
            .unwrap_or(first)
            .render(Some(crate::run_length(self.opts.columns)));
        self.out.cr();
        if let Some(attrs) = self.markua_attrs(attr, &alt, &target.title) {
            self.out.text(&attrs);
            self.out.cr();
        }
        self.out
            .text(&weavon_ast::join_text!("![](", target.url, ")"));
        self.out.cr();
        Ok(())
    }

    pub(crate) fn is_wikilink_image(&self, attr: &Attr) -> bool {
        !self.plain()
            && (self.has(Extension::WikilinksTitleAfterPipe)
                || self.has(Extension::WikilinksTitleBeforePipe))
            && attr.classes.iter().any(|c| c == "wikilink")
    }

    /// Writes a wikilink image (`![[url|text]]` or `![[text|url]]`).
    pub(crate) fn wikilink_image(
        &mut self,
        attr: &Attr,
        inner: &Tape,
        text: &str,
        target: &Target,
    ) {
        let after_pipe = self.has(Extension::WikilinksTitleAfterPipe);
        let url = &target.url;
        if self.opts.reference_links {
            let ref_attr = if self.link_attributes() {
                self.prefixed(attr).into_owned()
            } else {
                Attr::default()
            };
            self.add_reference(&inner.render(None), false, target, attr, ref_attr);
        }
        self.out.text(&if text == *url {
            weavon_ast::join_text!("![[", url, "]]")
        } else if after_pipe {
            weavon_ast::join_text!("![[", url, "|", text, "]]")
        } else {
            weavon_ast::join_text!("![[", text, "|", url, "]]")
        });
    }

    /// Pandoc writes an image label and an underline two times when they hold
    /// a note or a formula that it cannot convert. Images and figures show the
    /// first output. Markua images and underlines show the second output.
    /// `label` is `true` for an image label, whose first output counts as
    /// nested too.
    pub(crate) fn repeated(
        &mut self,
        label: bool,
        render: &mut dyn FnMut(&mut Self) -> Result<()>,
    ) -> Result<(Tape, Option<Tape>)> {
        // Each repeat can double the number of notes in a nested image label.
        const MAX_REPEAT_DEPTH: usize = 3;
        const MAX_LABEL_REPEATS: usize = 64;
        let notes = self.note_count;
        let messages = self.messages.len();
        let depth = self.image_label_depth;
        self.image_label_depth += usize::from(label);
        let first = self.tape(render)?;
        let mut second = None;
        if (self.note_count != notes
            || self
                .messages
                .at(messages..)
                .iter()
                .any(|m| matches!(m, LogMessage::CouldNotConvertTexMath(..))))
            && depth < MAX_REPEAT_DEPTH
            && self.image_label_repeats < MAX_LABEL_REPEATS
        {
            self.image_label_depth = depth + 1;
            self.image_label_repeats += 1;
            let messages = self.messages.len();
            second = Some(self.tape(render)?);
            let repeated = self.messages.split_from(messages);
            self.messages.extend(repeated.into_iter().filter(|message| {
                !matches!(
                    message,
                    LogMessage::BlockNotRendered(_) | LogMessage::InlineNotRendered(_)
                )
            }));
        }
        self.image_label_depth = depth;
        Ok((first, second))
    }
}
