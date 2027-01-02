use super::*;
use weavon_core::shared::{IntoText, text_from};

/// The form in which two reference labels are equal: lower case, with each
/// run of white space as one space, as Pandoc compares them (oracle: `A B`,
/// `A  B`, `A\tB` and `a\u{a0}b` are one label; `Straße` and `STRASSE`
/// are two).
pub(crate) fn reference_key(label: &str) -> Text {
    label
        .split(is_haskell_space)
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
        .into_text()
}

/// Returns `true` when a text can be the label of a reference: it is not
/// empty and has no brackets, or it is one pair of brackets around a text
/// without brackets, as `[@key]`.
fn valid_label(text: &str) -> bool {
    let inner = text
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .filter(|inner| !inner.is_empty())
        .unwrap_or(text);
    !text.trim_matches(is_haskell_space).is_empty() && !inner.contains(['[', ']'])
}

impl W<'_> {
    /// Writes the end of an inline link or image after its content.
    pub(super) fn write_destination(&mut self, target: &Target, attr: Option<&Attr>) {
        let url = crate::url_text(&target.url);
        if target.title.is_empty() {
            self.out.parts(&["](", &url, ")"]);
        } else {
            self.out.parts(&["](", &url, " \"", &target.title, "\")"]);
        }
        if let Some(attr) = attr {
            self.write_attr(attr);
        }
    }

    /// Writes a link. `collapsed` asks for the `[text][]` form of a
    /// reference whose label is its text.
    pub(super) fn link(
        &mut self,
        attr: &Attr,
        content: &[Inline],
        target: &Target,
        collapsed: bool,
    ) -> Result<()> {
        if !self.plain()
            && (self.has(Extension::WikilinksTitleAfterPipe)
                || self.has(Extension::WikilinksTitleBeforePipe))
            && attr.classes.iter().any(|c| c == "wikilink")
        {
            return self.wikilink(attr, content, target);
        }
        if self.try_autolink(attr, content, target)? {
            return Ok(());
        }
        let outer_no_shortcut = self.no_shortcut;
        self.no_shortcut |= collapsed;
        let markdown = !self.plain() && self.variant != Variant::Markua;
        if self.opts.reference_links {
            let images = self.images;
            let links = self.links;
            let inner = self.tape(&mut |w| w.write_inlines(content, false))?;
            self.no_shortcut = outer_no_shortcut;
            let has_nested = self.images != images || self.links != links;
            self.link_with_inner(attr, &inner, has_nested, target, collapsed);
        } else if markdown
            && !attr.is_empty()
            && !self.link_attributes()
            && self.has(Extension::RawHtml)
        {
            // The notes of the content stay in the note list.
            self.tape(&mut |w| w.write_inlines(content, false))?;
            self.no_shortcut = outer_no_shortcut;
            let link = Inline::link(attr.clone(), content.to_vec(), target.clone());
            self.write_html(&[weavon_ast::Block::Plain(vec![link])])?;
        } else {
            if !self.plain() {
                self.out.text("[");
            }
            self.write_inlines(content, false)?;
            self.no_shortcut = outer_no_shortcut;
            self.write_link_end(attr, target);
        }
        Ok(())
    }

    /// Writes the part of an inline link after its content. A link in
    /// `plain` has no such part.
    fn write_link_end(&mut self, attr: &Attr, target: &Target) {
        if self.variant == Variant::Markua {
            let attrs = self
                .markua_attrs(attr, "", &target.title)
                .unwrap_or_default();
            self.out.parts(&["](", &target.url, ")", &attrs]);
        } else if !self.plain() {
            self.links += 1;
            let shown = self.prefixed(attr);
            let has_attrs = !attr.is_empty() && self.link_attributes();
            self.write_destination(target, has_attrs.then_some(&*shown));
        }
    }

    #[inline(never)]
    pub(super) fn wikilink(
        &mut self,
        attr: &Attr,
        content: &[Inline],
        target: &Target,
    ) -> Result<()> {
        let after_pipe = self.has(Extension::WikilinksTitleAfterPipe);
        let text = self.shown_text(content);
        let url = &target.url;
        if self.opts.reference_links {
            // The definition takes the Markdown form of the text.
            let label = self
                .tape(&mut |w| w.write_inlines(content, false))?
                .render(None);
            let ref_attr = if self.link_attributes() {
                self.prefixed(attr).into_owned()
            } else {
                Attr::default()
            };
            self.add_reference(&label, false, target, attr, ref_attr);
        }
        self.out.text(&if text == *url {
            weavon_ast::join_text!("[[", url, "]]")
        } else if after_pipe {
            weavon_ast::join_text!("[[", url, "|", text, "]]")
        } else {
            weavon_ast::join_text!("[[", text, "|", url, "]]")
        });
        Ok(())
    }

    /// Writes the short form of a link whose text is its URL, or returns
    /// `false` for another link.
    fn try_autolink(&mut self, attr: &Attr, content: &[Inline], target: &Target) -> Result<bool> {
        // MDX has no autolinks: `<` starts a component.
        if let [Inline::Str(text)] = content
            && !self.has(Extension::XMdxSafe)
            && let Some(label) = crate::uri::autolink_label(&target.url)
            && attr.id.is_empty()
            && attr.attributes.is_empty()
            && attr.classes.iter().all(|c| c == "uri" || c == "email")
        {
            // The text is compared after the case conversion of its position.
            let upper;
            let shown = if self.upper {
                upper = text.to_uppercase();
                &upper
            } else {
                text
            };
            if label == shown || label == weavon_core::shared::escape_uri(shown) {
                match self.variant {
                    Variant::Plain => self.out.text(label),
                    // Markua has no autolink form. The link has no reference.
                    Variant::Markua => {
                        self.enclosed(content, "[", "")?;
                        self.write_link_end(attr, target);
                    }
                    Variant::Markdown | Variant::Commonmark => {
                        self.out.text(&weavon_ast::join_text!("<", label, ">"));
                    }
                }
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(crate) fn markua_attrs(&self, attr: &Attr, alt: &str, title: &str) -> Option<Text> {
        let attr = self.prefixed(attr);
        let mut parts = Vec::new();
        if !attr.id.is_empty() {
            parts.push(weavon_ast::join_text!("id: ", attr.id));
        }
        for class in &attr.classes {
            parts.push(weavon_ast::join_text!("class: ", class));
        }
        if !alt.is_empty() {
            parts.push(weavon_ast::join_text!("alt: \"", alt, "\""));
        }
        if !title.is_empty() {
            parts.push(weavon_ast::join_text!("title: \"", title, "\""));
        }
        for (key, value) in &attr.attributes {
            if weavon_ast::is_name!(key.as_str(), "alt" | "title" | "caption") {
                parts.push(weavon_ast::join_text!(key, ": \"", value, "\""));
            } else {
                parts.push(weavon_ast::join_text!(key, ": ", value));
            }
        }
        (!parts.is_empty()).then(|| format!("{{{}}}", parts.join(", ")).into_text())
    }

    /// Writes a link with recorded content: in `plain` the content alone,
    /// else a reference or an inline link. `numbered` is `true` when the
    /// content holds a link or an image, which gives a reference a numbered
    /// label.
    pub(crate) fn link_with_inner(
        &mut self,
        attr: &Attr,
        inner: &Tape,
        numbered: bool,
        target: &Target,
        collapsed: bool,
    ) {
        let inline = self.plain() || self.variant == Variant::Markua;
        if self.opts.reference_links {
            let ref_attr = if self.variant != Variant::Markua && self.link_attributes() {
                self.prefixed(attr).into_owned()
            } else {
                Attr::default()
            };
            let text = inner.render(None);
            // Markua writes the inline form also with reference links, but
            // the references still list the link.
            let label = self.add_reference(&text, numbered, target, attr, ref_attr);
            if !inline {
                self.links += 1;
                self.write_reference("[", inner, &text, &label, collapsed);
                return;
            }
        }
        if !self.plain() {
            self.out.text("[");
        }
        self.out.append(inner);
        self.write_link_end(attr, target);
    }

    /// Writes a reference to `label` with the content `inner`, whose text is
    /// `text`.
    pub(super) fn write_reference(
        &mut self,
        open: &str,
        inner: &Tape,
        text: &str,
        label: &str,
        collapsed: bool,
    ) {
        self.out.text(open);
        self.out.append(inner);
        if reference_key(label) != reference_key(text) {
            self.out.text(&weavon_ast::join_text!("][", label, "]"));
        } else {
            self.out.text(if collapsed { "][]" } else { "]" });
        }
    }

    /// Stores a link reference and returns its label. `attr` gives the
    /// attributes of the element, and `ref_attr` the prefixed attributes that
    /// the definition shows.
    pub(crate) fn add_reference(
        &mut self,
        text: &str,
        numbered: bool,
        target: &Target,
        attr: &Attr,
        ref_attr: Attr,
    ) -> Text {
        let attr_key = if attr.is_empty() {
            Text::default()
        } else {
            self.attr_text(attr)
        };
        let key = (target.url.clone(), target.title.clone(), attr_key);
        let key_hash = self.hash_value((key.0.as_str(), key.1.as_str(), key.2.as_str()));
        if let Some(idx) = self
            .pending_target_index
            .find(key_hash, |i| self.pending_targets[i].0 == key)
        {
            return self.pending_targets.at(idx).1.clone();
        }
        let normalized = reference_key(text);
        // A label with a bracket would not read back as a label.
        let text_label = !numbered && valid_label(text);
        let target_hash = self.hash_value((
            normalized.as_str(),
            key.0.as_str(),
            key.1.as_str(),
            key.2.as_str(),
        ));
        let find_target = |w: &Self| {
            w.ref_target_index
                .find(target_hash, |i| {
                    let (l, k, _) = w.ref_targets.at(i);
                    l == normalized && k == &key
                })
                .map(|i| w.ref_targets.at(i).2)
        };
        let (norm_hash, known) = if text_label {
            let norm_hash = self.hash_value(normalized.as_str());
            let known = self
                .ref_label_index
                .find(norm_hash, |i| self.ref_labels[i] == normalized)
                .map(|_| find_target(self));
            (norm_hash, known)
        } else {
            (0, find_target(self).map(Some))
        };
        let label: Text = match known {
            Some(Some(0)) => text_from(text),
            Some(Some(number)) => weavon_ast::join_text!(text, number).into_text(),
            Some(None) => {
                let number = self.next_free_number();
                self.ref_targets.push((normalized, key.clone(), number));
                self.ref_target_index.push(target_hash);
                number.to_string().into_text()
            }
            None if text_label => {
                self.ref_labels.push(normalized.clone());
                self.ref_label_index.push(norm_hash);
                if !text.starts_with('0')
                    && text.bytes().all(|b| b.is_ascii_digit())
                    && let Ok(num) = text.parse::<u64>()
                {
                    self.used_ref_numbers.insert(num);
                }
                self.ref_targets.push((normalized, key.clone(), 0));
                self.ref_target_index.push(target_hash);
                text_from(text)
            }
            // Numbered labels stay out of `ref_labels`, but `ref_targets`
            // remembers the assigned number so a later block reuses `textN`.
            None => {
                let number = self.next_free_number();
                self.ref_targets.push((normalized, key.clone(), number));
                self.ref_target_index.push(target_hash);
                number.to_string().into_text()
            }
        };
        self.refs.push(LinkRef {
            label: label.clone(),
            target: target.clone(),
            attr: ref_attr,
        });
        if let Some(idx) = self
            .pending_target_index
            .find(key_hash, |i| self.pending_targets[i].0 == key)
        {
            self.pending_targets[idx].1 = label.clone();
        } else {
            self.pending_targets.push((key, label.clone()));
            self.pending_target_index.push(key_hash);
        }
        label
    }

    /// The next number that no exact-integer text label has, for a numbered label.
    pub(super) fn next_free_number(&mut self) -> u64 {
        while self.used_ref_numbers.contains(&self.next_ref_number) {
            self.next_ref_number += 1;
        }
        let number = self.next_ref_number;
        self.next_ref_number += 1;
        number
    }
}
