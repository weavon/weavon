use super::*;
use weavon_core::shared::{IntoText, has_image_extension, text_from};

impl<'a, 'c> Cold<'_, 'a, 'c> {
    #[inline(never)]
    pub(super) fn try_reference_command(
        &mut self,
        name: &str,
        source: &str,
        out: &mut Inlines,
    ) -> R<bool> {
        weavon_ast::match_name! { name,
            "url" => {
                let url = self.argument_text()?;
                let expanded = self.expand_text(url)?;
                let url = unescape_checked(&expanded, URL_ESCAPES, self.context)?;
                out.push(Inline::link(
                    Attr::new("", vec!["uri".into_text()], vec![]),
                    vec![Inline::Str(url.clone())],
                    Target::new(url, ""),
                ));
            },
            "nolinkurl" | "path" => {
                let raw = self.argument_text()?;
                let url = unescape_checked(&raw, URL_ESCAPES, self.context)?;
                out.push(Inline::code(Attr::default(), url));
            },
            "hyperlink" | "hypertarget" | "hyperref" => {
                let target = if name == "hyperref" {
                    if let Some(label) = self.bracket_tokens()? {
                        self.require_link_text()?;
                        weavon_ast::join_text!("#", self.tokens_text_checked(&label)?)
                    } else {
                        let url = self.argument_text()?;
                        self.as_ref().require_group_arg()?;
                        self.closed_argument()?;
                        self.as_ref().require_group_arg()?;
                        self.closed_argument()?;
                        self.require_text_argument()?;
                        url.into_string()
                    }
                } else {
                    let label = self.argument_text()?;
                    if name == "hyperlink" {
                        self.require_text_argument()?;
                        weavon_ast::join_text!("#", label)
                    } else {
                        self.require_link_text()?;
                        label.into_string()
                    }
                };
                let text = self.argument_inlines_untrimmed()?;
                if name == "hypertarget" {
                    out.push(Inline::span(Attr::new(target, vec![], vec![]), text));
                } else {
                    out.push(Inline::link(Attr::default(), text, Target::new(target, "")));
                }
            },
            "href" => {
                let url = self.argument_text()?;
                let expanded = self.expand_text(url)?;
                let url = unescape_checked(&expanded, URL_ESCAPES, self.context)?;
                self.require_link_text()?;
                let text = self.argument_inlines_untrimmed()?;
                out.push(Inline::link(Attr::default(), text, Target::new(url, "")));
            },
            "label" => {
                self.label_star();
                if self.raw_tex() {
                    self.unknown_inline(source, out)?;
                } else {
                    self.skip_options()?;
                    let label = self.argument_text()?;
                    if let Some(float) = self.floats.last_mut() {
                        float.label = Some(label.clone());
                    }
                    if let Some(number) = self.active_note {
                        self.section_numbers.push((
                            label.clone(),
                            weavon_core::shared::text_owned(number.to_string()),
                        ));
                    }
                    out.push(Inline::span(
                        Attr::new(label.clone(), vec![], vec![("label".into_text(), label)]),
                        vec![],
                    ));
                }
            },
            "ref" | "vref" | "eqref" | "autoref" | "cref" | "Cref" => {
                if self.raw_tex() {
                    self.unknown_inline(source, out)?;
                } else {
                    self.has_section_refs = true;
                    let label = self.argument_text()?;
                    let kind = match name {
                        "vref" => "ref",
                        "autoref" | "cref" => "ref+label",
                        "Cref" => "ref+Label",
                        other => other,
                    };
                    let display = weavon_ast::join_text!("[", label, "]");
                    let url = weavon_ast::join_text!("#", label);
                    out.push(Inline::link(
                        Attr::new(
                            "",
                            vec![],
                            vec![
                                ("reference-type".into_text(), text_from(kind)),
                                ("reference".into_text(), label),
                            ],
                        ),
                        vec![Inline::Str(display.into())],
                        Target::new(url, ""),
                    ));
                }
            },
            "includegraphics" => {
                self.star();
                let options = if let Some(tokens) = self.bracket_tokens()? {
                    let mut keep = without_comments();
                    let mut text = Text::default();
                    for (i, tok) in tokens.iter().enumerate() {
                        if i & (DEADLINE_STEPS - 1) == DEADLINE_STEPS - 1
                            && self.context.check_deadline().is_err()
                        {
                            return Err(Stop::Late);
                        }
                        if keep(tok) {
                            text.push_str(self.tok_text(tok));
                        }
                    }
                    Some(text)
                } else {
                    None
                };
                let mut path = self.argument_text_with(without_comments())?;
                if !has_image_extension(&path) {
                    if self.image_suffix.is_empty() {
                        for extension in ["pdf", "png", "jpg", "mps", "jpeg", "jbig2", "jb2"] {
                            let candidate = weavon_ast::join_text!(path, ".", extension);
                            if self.context.host().file_exists(&candidate) {
                                path = candidate.into();
                                break;
                            }
                        }
                    } else {
                        self.image_suffix_bytes_left = self.image_suffix_bytes_left
                            .checked_sub(self.image_suffix.len() as u64)
                            .ok_or(Stop::InputLimit)?;
                        path.push_str(&self.image_suffix);
                    }
                }
                let mut attr = Attr::default();
                let mut alt = text_from("image");
                if let Some(text) = options.as_deref() {
                    for_each_kv_option(text, Some(self.context), &mut |key, value| {
                        weavon_ast::match_name! { key,
                            "width" | "height" => {
                                attr.attributes.push((text_from(key), dimension(value)))
                            },
                            "alt" => alt = text_from(value),
                            _ => {}
                        }
                    })?;
                }
                let alt = vec![Inline::Str(alt)];
                out.push(Inline::image(attr, alt, Target::new(path, "")));
            },
            _ => return Ok(false),
        }
        Ok(true)
    }

    pub(super) fn quoted_argument(&mut self, name: &str, out: &mut Inlines) -> R<()> {
        let starred = self.star();
        let language = if matches!(name, "foreignquote" | "hyphenquote") {
            babel_language(&self.argument_text()?, self.native_features)
        } else {
            None
        };
        let single = starred != (self.quote_kinds.last() == Some(&QuoteType::DoubleQuote));
        if name == "enquote" {
            self.skip_options()?;
        }
        let kind = if single {
            QuoteType::SingleQuote
        } else {
            QuoteType::DoubleQuote
        };
        self.require_link_text()?;
        self.quote_kinds.push(kind);
        let content = self.argument_inlines_untrimmed();
        self.quote_kinds.pop();
        let mut content = content?;
        if let Some(language) = language {
            content = vec![Inline::span(language_attr(language), content)];
        }
        out.push(Inline::Quoted(kind, content));
        Ok(())
    }

    pub(super) fn color_attributes(&mut self, name: &str) -> R<Attr> {
        self.skip_options()?;
        let value = self.argument_text()?;
        let property = if name == "textcolor" {
            "color"
        } else {
            "background-color"
        };
        let mut style = Text::with_capacity(property.len() + 2 + value.len());
        style.push_str(property);
        style.push_str(": ");
        style.push_str(&value);
        Ok(Attr::new("", vec![], vec![("style".into_text(), style)]))
    }

    /// A citation command. With `star_not_in_raw`, a star is not part of
    /// the raw text, as in Pandoc for `\textcite*`.
    pub(super) fn citation(
        &mut self,
        source: &str,
        mode: CitationMode,
        star_not_in_raw: bool,
        out: &mut Inlines,
    ) -> R<()> {
        self.skip_word_spaces();
        self.start_record();
        let recorders = std::mem::take(&mut self.recorders);
        let starred = self.peek_raw().is_some_and(|tok| tok.is_other('*'));
        if starred && !star_not_in_raw {
            self.recorders = recorders;
            self.star();
            let recorders = std::mem::take(&mut self.recorders);
            self.skip_word_spaces();
            self.recorders = recorders;
        } else {
            self.star();
            self.skip_word_spaces();
            self.recorders = recorders;
        }
        let angle = self.angle_inlines()?;
        let first = self.option_inlines();
        let mut ends_a_branch = self.branch_ends_ahead();
        let second = match first {
            Ok(Some(_)) => self.option_inlines_after_option(),
            _ => Ok(None),
        };
        ends_a_branch |= self.branch_ends_ahead();
        if self.option_is_closed() == Some(false) && !self.native_features {
            // Pandoc drops the rest of an option or argument here.
            self.recorders.discard();
            while self.bump().is_some() {}
            return Ok(());
        }
        self.skip_spaces();
        let has_keys_group = self
            .peek_raw()
            .is_some_and(|tok| tok.tag() == KindTag::Open);
        // TeX reads the `\fi` after an option as the argument of the command, so a
        // character after the `\fi` is no key.
        if !has_keys_group && ends_a_branch {
            self.recorders.discard();
            return Ok(());
        }
        let keys = self.citation_keys_text()?;
        if !has_keys_group && keys.is_empty() {
            self.recorders.discard();
            return Ok(());
        }
        let rest = self.stop_record();
        let mut raw = Text::with_capacity(source.len() + rest.len());
        raw.push_str(source);
        raw.push_str(&rest);
        let (first, second) = (first?, second?);
        let options = match angle {
            Some(prefix) => (Some(prefix), Some(first.unwrap_or_default())),
            None => (first, second),
        };
        let citations = key_group(mode, options, &keys, self.context)?;
        out.push(Inline::cite(
            citations,
            vec![Inline::raw_inline(Format::new("latex"), raw)],
        ));
        Ok(())
    }

    /// `\cites(pre)(post)[p][s]{a}[p][s]{b}` and the other biblatex
    /// commands with several key groups. One `(...)` is the global suffix.
    pub(super) fn multi_citation(
        &mut self,
        source: &str,
        name: &str,
        first_mode: CitationMode,
        out: &mut Inlines,
    ) -> R<()> {
        self.skip_word_spaces();
        if name == "cites" {
            self.star();
        }
        self.start_record();
        let first = self.paren_inlines()?;
        let second = match first {
            Some(_) => self.paren_inlines()?,
            None => None,
        };
        if first.is_some() {
            let star = self.peek_raw().is_some_and(|tok| tok.is_other('*'));
            if star && !self.native_features {
                return Err(self.unexpected_word());
            }
            self.as_ref().check_argument_slow("cite", 0)?;
        }
        let (global_prefix, global_suffix) = match (first, second) {
            (Some(prefix), Some(suffix)) => (Some(prefix), Some(suffix)),
            (Some(suffix), None) => (None, Some(suffix)),
            _ => (None, None),
        };
        let mut citations: Vec<Citation> = Vec::new();
        let mut rounds = Rounds::default();
        while self.key_group_ahead() {
            self.round(&mut rounds)?;
            self.skip_spaces();
            let options = self.option_inlines()?;
            self.skip_spaces();
            let options = match options {
                Some(first) => (Some(first), self.option_inlines_after_option()?),
                None => (None, None),
            };
            let keys = self.citation_keys_text()?;
            citations.extend(key_group(
                CitationMode::NormalCitation,
                options,
                &keys,
                self.context,
            )?);
        }
        if let Some(first) = citations.first_mut() {
            first.mode = first_mode;
        }
        let rest = self.stop_record();
        let mut raw = Text::with_capacity(source.len() + rest.len());
        raw.push_str(source);
        raw.push_str(&rest);
        if let (Some(prefix), Some(first)) = (
            global_prefix.filter(|p| !p.is_empty()),
            citations.first_mut(),
        ) {
            let mut joined = prefix;
            if !first.prefix.is_empty() {
                joined.push(Inline::Space);
            }
            joined.append(&mut first.prefix);
            first.prefix = joined;
        }
        if let (Some(suffix), Some(last)) = (
            global_suffix.filter(|s| !s.is_empty()),
            citations.last_mut(),
        ) {
            last.suffix.push(Inline::Str(",".into_text()));
            last.suffix.push(Inline::Space);
            last.suffix.extend(suffix);
        }
        let cite = Inline::cite(
            citations,
            vec![Inline::raw_inline(Format::new("latex"), raw)],
        );
        if name == "footcites" {
            out.push(Inline::Note(vec![Block::Para(vec![
                cite,
                Inline::Str(".".into_text()),
            ])]));
        } else {
            out.push(cite);
        }
        Ok(())
    }

    pub(super) fn citetext(&mut self, source: &str, out: &mut Inlines) -> R<()> {
        self.as_ref().require_group_arg()?;
        self.skip_word_spaces();
        self.start_record();
        self.skip_spaces();
        let Some(&open) = self.peek_raw() else {
            let _ = self.stop_record();
            return self.ends_inside("unexpected ()");
        };
        self.bump();
        if self.peek_kind()? == Some(Kind::Close)
            && let Some(&close) = self.peek_raw()
        {
            let _ = self.stop_record();
            return Err(self.error_at(&close, "unexpected }"));
        }
        let mut citations: Vec<Citation> = Vec::new();
        let mut nesting = 0usize;
        let mut rounds = Rounds::default();
        loop {
            self.round(&mut rounds)?;
            if self.peek_kind()?.is_none() {
                return self.ends_inside("unexpected ()");
            }
            let Some(tok) = self.bump() else {
                break;
            };
            match tok.kind() {
                Kind::Close if nesting == 0 => break,
                Kind::Close => nesting -= 1,
                Kind::Open => nesting += 1,
                Kind::Par if self.tok_text(&tok).matches('\n').count() > 1 => {
                    let (line, _) = self.tok_position(&tok);
                    self.stop_at(line + 2, 1, "unexpected ()")?;
                }
                Kind::Word if nesting == 0 => {
                    let Some(name) = self.tok_word(&tok).filter(|name| {
                        *name == "citetext"
                            || citation_mode(name).is_some()
                            || multi_citation_mode(name).is_some()
                    }) else {
                        continue;
                    };
                    let name = name.to_owned();
                    let command = self.tok_text(&tok).to_owned();
                    let mut cite = Inlines::default();
                    self.command(
                        &name,
                        &command,
                        u32::from(tok.depth),
                        &mut cite,
                        Until::Close,
                    )?;
                    for inline in cite.0 {
                        if let Inline::Cite(found) = inline {
                            citations.extend(found.0);
                        }
                    }
                }
                _ => {}
            }
        }
        let rest = self.stop_record();
        let Some(first) = citations.first_mut() else {
            return Err(self.error_at(&open, "unexpected {"));
        };
        first.mode = CitationMode::NormalCitation;
        let mut raw = Text::with_capacity(source.len() + rest.len());
        raw.push_str(source);
        raw.push_str(&rest);
        out.push(Inline::cite(
            citations,
            vec![Inline::raw_inline(Format::new("latex"), raw)],
        ));
        Ok(())
    }

    /// Reads a `{keys}` citation argument after macro expansion, rejecting
    /// unexpanded control sequences and special TeX tokens as Pandoc does.
    pub(super) fn citation_keys_text(&mut self) -> R<Text> {
        self.skip_spaces();
        if !self
            .peek_raw()
            .is_some_and(|tok| tok.tag() == KindTag::Open)
        {
            return Ok(self.argument_source_text());
        }
        self.bump();
        let mut text = Text::default();
        let mut brace_depth = 0usize;
        let mut rounds = Rounds::default();
        while let Some(kind) = self.peek_kind()? {
            self.round(&mut rounds)?;
            match kind {
                Kind::Close if brace_depth == 0 => {
                    self.bump();
                    return Ok(text);
                }
                Kind::Close => {
                    brace_depth -= 1;
                    if let Some(tok) = self.bump() {
                        text.push_str(self.tok_text(&tok));
                    }
                }
                Kind::Open => {
                    brace_depth += 1;
                    if let Some(tok) = self.bump() {
                        text.push_str(self.tok_text(&tok));
                    }
                }
                Kind::Word | Kind::Symbol(_) | Kind::Param(1..) => {
                    if let Some(tok) = self.peek_raw() {
                        let shown = self.tok_first_text(tok);
                        return Err(
                            self.error_at(tok, &weavon_ast::join_text!("unexpected ", shown))
                        );
                    }
                }
                _ => {
                    if let Some(tok) = self.bump()
                        && tok.tag() != KindTag::Comment
                    {
                        text.push_str(self.tok_text(&tok));
                    }
                }
            }
        }
        self.ends_inside("unexpected ()")?;
        Ok(text)
    }

    fn angle_inlines(&mut self) -> R<Option<Vec<Inline>>> {
        if !self.peek_raw().is_some_and(|tok| tok.is_other('<')) {
            return Ok(None);
        }
        let mut look = self.ahead_from(1);
        let mut depth = 0usize;
        let mut closed = false;
        for (i, tok) in look.by_ref().enumerate() {
            if i & (DEADLINE_STEPS - 1) == DEADLINE_STEPS - 1 && self.is_late() {
                return Err(Stop::Late);
            }
            match tok.literal_kind() {
                Kind::Open => depth += 1,
                Kind::Close => depth = depth.saturating_sub(1),
                Kind::Other('>') if depth == 0 => {
                    closed = true;
                    break;
                }
                Kind::Par => break,
                _ => {}
            }
        }
        if !closed {
            return Ok(None);
        }
        self.bump();
        let inlines = self.nested(|parser| parser.inlines(Until::Delimiter('>')))?;
        if self.peek_raw().is_some_and(|tok| tok.is_other('>')) {
            self.bump();
        }
        Ok(Some(self.finish_inlines(inlines)))
    }

    /// The inlines of a `(...)` argument of `\cites`.
    fn paren_inlines(&mut self) -> R<Option<Vec<Inline>>> {
        if !self.peek_raw().is_some_and(|tok| tok.is_other('(')) {
            return Ok(None);
        }
        self.bump();
        let inlines = self.nested(|parser| parser.inlines(Until::Delimiter(')')))?;
        match self.peek_raw().map(|tok| tok.kind()) {
            Some(Kind::Other(')')) => {
                self.bump();
            }
            Some(_) if self.native_features => {}
            Some(_) => return Err(self.unexpected_word()),
            None => self.ends_inside("unexpected ()")?,
        }
        Ok(Some(self.finish_inlines(inlines)))
    }

    fn branch_ends_ahead(&self) -> bool {
        let blank = [KindTag::Space, KindTag::Newline, KindTag::Comment];
        self.ahead()
            .find(|tok| tok.follows_branch || !blank.contains(&tok.tag()))
            .is_some_and(|tok| tok.follows_branch)
    }

    fn key_group_ahead(&self) -> bool {
        let mut tokens = self.ahead();
        skip_option_gap(&mut tokens, usize::MAX);
        let options = tokens.clone();
        for _ in 0..3 {
            match tokens.next().map(|tok| tok.kind()) {
                Some(Kind::Open) => return true,
                Some(Kind::Other('[')) => {
                    let Some(end) = self.option_end_of(&tokens) else {
                        return false;
                    };
                    tokens.nth(end);
                    self.as_ref()
                        .skip_gap_after_option(&mut tokens, &options, true);
                }
                _ => return false,
            }
        }
        false
    }
}

/// The citations of one key group: `[prefix][suffix]{keys}`. One optional
/// argument is the suffix.
pub(super) fn key_group(
    mode: CitationMode,
    options: (Option<Vec<Inline>>, Option<Vec<Inline>>),
    keys: &str,
    context: &Context,
) -> R<Vec<Citation>> {
    let (prefix, suffix) = match options {
        (Some(prefix), Some(suffix)) => (prefix, suffix),
        (Some(suffix), None) => (Vec::new(), suffix),
        _ => (Vec::new(), Vec::new()),
    };
    let mut out = Vec::new();
    for (index, key) in keys
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|key| !key.is_empty())
        .enumerate()
    {
        if index & (DEADLINE_STEPS - 1) == DEADLINE_STEPS - 1 && context.check_deadline().is_err() {
            return Err(Stop::Late);
        }
        out.push(Citation {
            id: Text::new(key),
            prefix: Vec::new(),
            suffix: Vec::new(),
            mode: if index > 0 && mode == CitationMode::AuthorInText {
                CitationMode::NormalCitation
            } else {
                mode
            },
            note_num: 0,
            hash: 0,
        });
    }
    if let Some(first) = out.first_mut() {
        first.prefix = prefix;
    }
    if let Some(last) = out.last_mut() {
        last.suffix = suffix;
    }
    Ok(out)
}

/// The section number for the text of a `\ref`, `\autoref` or `\cref` link.
pub(super) fn section_reference(attr: &Attr, numbers: &HashMap<Text, Text>) -> Option<Text> {
    let value = |key: &str| {
        attr.attributes
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value)
    };
    if !weavon_ast::is_name!(
        value("reference-type")?.as_str(),
        "ref" | "ref+label" | "ref+Label"
    ) {
        return None;
    }
    numbers.get(value("reference")?).cloned()
}

/// What a star after a citation command does.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Star {
    /// The citation suppresses the author: `\parencite*`.
    SuppressAuthor,
    /// The star is not part of the raw text: `\textcite*`.
    NotInRaw,
    /// The star stays in the raw text and changes nothing: `\citep*`.
    Kept,
}

pub(super) fn citation_star(name: &str) -> Star {
    weavon_ast::match_name! { name,
        "cite" | "Cite" | "parencite" | "Parencite" | "autocite" | "Autocite" => {
            Star::SuppressAuthor
        },
        "textcite" | "Textcite" | "citeauthor" | "citeyear" => Star::NotInRaw,
        _ => Star::Kept,
    }
}

#[inline]
pub(super) fn citation_mode(name: &str) -> Option<CitationMode> {
    if !matches!(name.as_bytes().first(), Some(b'c' | b'C')) && !name.ends_with("cite") {
        return None;
    }
    Some(weavon_ast::match_name! { name,
        "cite" | "citep" | "citealp" | "parencite" | "autocite" | "Cite" | "Parencite"
        | "Autocite" => CitationMode::NormalCitation,
        "citet" | "citealt" | "textcite" | "Textcite" | "Citet" | "Citep" | "citeauthor" => {
            CitationMode::AuthorInText
        },
        "citeyear" | "citeyearpar" => CitationMode::SuppressAuthor,
        _ => return None,
    })
}
/// The mode of the first citation of a biblatex command with several key
/// groups, such as `\cites`. The other citations are normal.
#[inline]
pub(super) fn multi_citation_mode(name: &str) -> Option<CitationMode> {
    if !name.ends_with("cites") && name != "Cites" {
        return None;
    }
    Some(weavon_ast::match_name! { name,
        "cites" | "Cites" | "parencites" | "Parencites" | "autocites" | "Autocites"
        | "supercites" | "footcites" => CitationMode::NormalCitation,
        "textcites" | "Textcites" => CitationMode::AuthorInText,
        _ => return None,
    })
}
