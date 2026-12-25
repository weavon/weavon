use super::*;
use weavon_ast::slicing::SliceExt as _;
use weavon_core::shared::{IntoText, text_from};

mod accents;
mod classify;
mod glue;
mod language;

pub(super) use accents::code_inlines_into;
pub(crate) use accents::letter_symbol;
use classify::is_size_or_fill;
pub(crate) use classify::{is_block_only, is_unknown_command};
pub(super) use classify::{
    is_latex_block_only, is_latex_unknown_command, is_meta_command, is_unknown_to_pandoc,
};
use language::language_command;
pub(super) use language::{babel_language, dir_attr, language_attr};

fn push_raw_latex_inline(out: &mut Inlines, raw: Text) {
    out.push(Inline::raw_inline(Format::new("latex"), raw));
}

impl<'a, 'c> Cold<'_, 'a, 'c> {
    pub(super) fn command(
        &mut self,
        name: &str,
        source: &str,
        depth: u32,
        out: &mut Inlines,
        until: Until,
    ) -> R<()> {
        if self.peek_raw().is_some_and(|tok| tok.is_other('*')) {
            let star_is_a_mode = citation_mode(name).is_some()
                || multi_citation_mode(name).is_some()
                || weavon_ast::is_name!(
                    name,
                    "enquote"
                        | "foreignquote"
                        | "hyphenquote"
                        | "noindent"
                        | "newpage"
                        | "clearpage"
                        | "pagebreak"
                        | "resizebox"
                )
                || self.native_features && name == "nocite";
            if !is_latex_unknown_command(name, self.native_features)
                && !star_is_a_mode
                && name != "verb"
            {
                self.bump();
                self.skip_word_spaces();
            }
        }
        if !self.native_features && is_unknown_to_pandoc(name) {
            return self.unknown_inline(source, out);
        }
        if let Some(text) = static_inline_text(name) {
            self.skip_word_spaces();
            out.push_str(text);
            return Ok(());
        }
        if let Some((wrap, extract, block_capable)) = wrapped_command_kind(name) {
            return self.wrapped_command(wrap, extract, block_capable, out);
        }
        weavon_ast::match_name! { name,
            "em" | "it" | "itshape" | "sl" | "slshape" => {
                return self.declaration(until, out, Inline::Emph);
            },
            "bf" | "bfseries" => return self.declaration(until, out, Inline::Strong),
            "scshape" => return self.declaration(until, out, Inline::SmallCaps),
            "enquote" | "foreignquote" | "hyphenquote" => {
                return self.quoted_argument(name, out);
            },
            _ => {}
        }
        if self.try_text_command(name, source, out, until)?
            || self.try_reference_command(name, source, out)?
            || self.try_semantic_command(name, out)?
        {
            return Ok(());
        }
        self.command_with_own_locals(name, source, depth, out)
    }

    fn require_style_argument(&mut self) -> R<()> {
        if self.raw_tex() {
            self.require_text_argument()
        } else {
            self.require_link_text()
        }
    }

    fn span_class_command(&mut self, class: &str, require_arg: bool, out: &mut Inlines) -> R<()> {
        if require_arg {
            self.require_style_argument()?;
        }
        let content = self.argument_inlines_untrimmed()?;
        out.push(Inline::span(
            Attr::new("", vec![text_from(class)], vec![]),
            content,
        ));
        Ok(())
    }

    #[inline(never)]
    fn command_with_own_locals(
        &mut self,
        name: &str,
        source: &str,
        depth: u32,
        out: &mut Inlines,
    ) -> R<()> {
        weavon_ast::match_name! { name,
            "alert" => self.span_class_command("alert", false, out),
            "hl" => self.span_class_command("mark", false, out),
            "lettrine" => {
                self.skip_options()?;
                self.span_class_command("lettrine", false, out)?;
                let text = self.argument_inlines_untrimmed()?;
                out.push(Inline::SmallCaps(text));
                Ok(())
            },
            "passthrough" | "pandocbounded" => {
                let mut content = self.argument_inlines_untrimmed()?;
                if name == "passthrough" {
                    for inline in &mut content {
                        if let Inline::Code(b) = inline {
                            let (_, text) = &mut **b;
                            *text = unescape_checked(text, PASSTHROUGH_ESCAPES, self.context)?;
                        }
                    }
                }
                out.append(Inlines(content));
                Ok(())
            },
            "footnote" | "thanks" => {
                self.skip_options()?;
                self.note_count += 1;
                let note_count = self.note_count;
                let previous = self.active_note.replace(note_count);
                let content = self.argument_blocks();
                self.active_note = previous;
                out.push(Inline::Note(content?));
                Ok(())
            },
            "foreignlanguage" => {
                let language = babel_language(&self.argument_text()?, self.native_features);
                let text = self.argument_inlines_untrimmed()?;
                if let Some(language) = language {
                    out.push(Inline::span(language_attr(language), text));
                } else {
                    out.append(Inlines(text));
                }
                Ok(())
            },
            "RL" | "LR" => {
                if self.native_features {
                    let dir = if name == "RL" { "rtl" } else { "ltr" };
                    let text = self.argument_inlines_untrimmed()?;
                    out.push(Inline::span(dir_attr(dir), text));
                    Ok(())
                } else {
                    self.other_inline_command(name, source, depth, out)
                }
            },
            _ => {
                if self.field.is_none()
                    && let Some(term) = caption_term(name)
                {
                    self.skip_word_spaces();
                    out.push_str(&self.context.term(term));
                    return Ok(());
                }
                if let Some(language) = language_command(name, self.native_features) {
                    self.skip_options()?;
                    let text = self.argument_inlines_untrimmed()?;
                    out.push(Inline::span(language_attr(language), text));
                    return Ok(());
                }
                self.other_inline_command(name, source, depth, out)
            }
        }
    }

    fn wrapped_command(
        &mut self,
        wrap: fn(Vec<Inline>) -> Inline,
        extract_spaces: bool,
        block_capable: bool,
        out: &mut Inlines,
    ) -> R<()> {
        if block_capable {
            self.require_style_argument()?;
        } else {
            self.require_text_argument()?;
        }
        let mut content = self.argument_inlines_buf()?;
        if extract_spaces {
            push_extracting_spaces_from(out, &mut content, wrap);
            self.recycle_inlines(content);
        } else {
            let exact = self.finish_inlines(content);
            out.push(wrap(exact));
        }
        Ok(())
    }

    #[inline(never)]
    fn try_text_command(
        &mut self,
        name: &str,
        source: &str,
        out: &mut Inlines,
        until: Until,
    ) -> R<bool> {
        if is_size_or_fill(name) {
            if self.raw_tex() && name != "rm" {
                self.start_record();
                self.skip_word_spaces();
                let gap = self.stop_record();
                push_raw_latex_inline(out, weavon_ast::join_text!(source, gap).into());
            } else {
                self.skip_word_spaces();
            }
            return Ok(true);
        }
        weavon_ast::match_name! { name,
            "tt" | "ttfamily" => {
                self.skip_word_spaces();
                let mut rest = self.inlines(until)?;
                if name == "ttfamily" {
                    let mut trimmed = self.finish_inlines_trimmed(rest);
                    code_inlines_into(&mut trimmed, out);
                } else {
                    code_inlines_into(&mut rest.0, out);
                    self.recycle_inlines(rest);
                }
            },
            "textup" => self.span_class_command("upright", true, out)?,
            "textmd" => self.span_class_command("medium", true, out)?,
            "textnormal" => self.span_class_command("nodecor", true, out)?,
            "vbox" => {
                if self.raw_tex() {
                    self.unknown_inline(source, out)?;
                } else {
                    self.skip_word_spaces();
                    if self
                        .peek_raw()
                        .is_some_and(|tok| tok.tag() == KindTag::Open)
                    {
                        let mut content = self.argument_inlines_buf()?;
                        out.append_from(&mut content);
                        self.recycle_inlines(content);
                    }
                }
            },
            "texttt" | "textnhtt" | "nhttfamily" => {
                let is_tt = name == "texttt";
                if is_tt {
                    self.require_style_argument()?;
                    self.code_text += 1;
                } else {
                    self.require_text_argument()?;
                }
                let content = self.argument_inlines_buf();
                if is_tt {
                    self.code_text -= 1;
                }
                let mut content = content?;
                code_inlines_into(&mut content.0, out);
                self.recycle_inlines(content);
            },
            "nohyphens" => {
                self.require_text_argument()?;
                let mut content = self.argument_inlines_buf()?;
                out.append_from(&mut content);
                self.recycle_inlines(content);
            },
            "mbox" | "hbox" => {
                if self.raw_tex() {
                    self.unknown_inline(source, out)?;
                } else {
                    self.require_link_text()?;
                    let mut content = self.argument_inlines_untrimmed()?;
                    walk_inlines_mut(&mut content, |inline| match inline {
                        Inline::Space | Inline::SoftBreak => {
                            *inline = Inline::Str(NBSP.into_text());
                        }
                        Inline::LineBreak => *inline = Inline::Str(Text::default()),
                        _ => {}
                    });
                    out.append(Inlines(content));
                }
            },
            "centerline" => {
                self.star();
                self.skip_options()?;
                let content = self.argument_inlines()?;
                out.append(Inlines(content));
            },
            "rule" => {
                if self.raw_tex() {
                    self.start_record();
                    let res = self.consume_rule_args();
                    let rest = self.stop_record();
                    res?;
                    push_raw_latex_inline(out, weavon_ast::join_text!(source, rest).into());
                } else {
                    self.consume_rule_args()?;
                }
            },
            "newline" => {
                self.skip_word_spaces();
                out.push(Inline::LineBreak);
            },
            "NeedsTeXFormat" => {
                if !self.raw_tex() {
                    self.unknown_inline(source, out)?;
                } else {
                    let argument = self.argument_source_text();
                    push_raw_latex_inline(
                        out,
                        weavon_ast::join_text!(source, "{", argument, "}").into(),
                    );
                }
            },
            _ => return Ok(false),
        }
        Ok(true)
    }

    #[inline(never)]
    fn try_semantic_command(&mut self, name: &str, out: &mut Inlines) -> R<bool> {
        if let Some(form) = acronym_form(name) {
            let label = self.argument_text()?;
            let display = if form.starts_with("plural") {
                let mut plural = label.clone();
                plural.push('s');
                plural
            } else {
                label.clone()
            };
            let attr = Attr::new(
                "",
                vec![],
                vec![
                    ("acronym-label".into_text(), label),
                    ("acronym-form".into_text(), form.into_text()),
                ],
            );
            out.push(Inline::span(attr, vec![Inline::Str(display)]));
            return Ok(true);
        }
        weavon_ast::match_name! { name,
            "textcolor" | "colorbox" => {
                let attr = self.color_attributes(name)?;
                self.require_link_text()?;
                out.push(Inline::span(attr, self.argument_inlines_untrimmed()?));
            },
            "MakeUppercase" | "uppercase" | "MakeLowercase" | "lowercase" | "MakeTitlecase" => {
                let options = self.bracket_tokens()?.unwrap_or_default();
                self.case_depth += 1;
                let content = self.argument_inlines_untrimmed();
                self.case_depth -= 1;
                let mut content = content?;
                let title = name == "MakeTitlecase";
                let all_words = title
                    && self.tokens_text(&options).split(',').any(|option| {
                        option.split_once('=').is_some_and(|(key, value)| {
                            key.trim() == "words" && value.trim() == "all"
                        })
                    });
                let upper = matches!(name, "MakeUppercase" | "uppercase");
                let mut first = true;
                change_case(
                    &mut content,
                    &mut |text| {
                        if title {
                            if (first
                                || all_words && {
                                    let lower = text.as_str().to_lowercase();
                                    self.titlecase_exclusions
                                        .binary_search_by(|s| s.as_str().cmp(lower.as_str()))
                                        .is_err()
                                })
                                && let Some((index, ch)) =
                                    text.char_indices().find(|(_, ch)| ch.is_alphabetic())
                            {
                                let upper: Text = ch.to_uppercase().collect();
                                text.replace_range(index..index + ch.len_utf8(), &upper);
                            }
                            if text.chars().any(char::is_alphabetic) {
                                first = false;
                            }
                        } else if upper {
                            *text = weavon_core::shared::text_owned(text.as_str().to_uppercase());
                        } else {
                            *text = weavon_core::shared::text_owned(text.as_str().to_lowercase());
                        }
                    },
                    self.case_depth == 0,
                );
                out.append(Inlines(content));
            },
            "NoCaseChange" => {
                let content = self.argument_inlines_untrimmed()?;
                let attr = if self.case_depth == 0 {
                    Attr::new("", vec!["nocasechange".into_text()], vec![])
                } else {
                    Attr::new(
                        "",
                        vec![],
                        vec![(CASE_PROTECTION.into_text(), Text::default())],
                    )
                };
                out.push(Inline::span(attr, content));
            },
            "SI" | "qty" | "si" | "unit" | "num" | "ang" | "SIlist" | "SIrange" | "qtylist"
            | "qtyrange" | "numlist" | "numrange" => self.measurement(name, out)?,
            "ensuremath" => {
                let text = self.argument_text()?;
                out.push(Inline::Math(MathType::InlineMath, text.trim().into_text()));
            },
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn other_inline_command(
        &mut self,
        name: &str,
        source: &str,
        depth: u32,
        out: &mut Inlines,
    ) -> R<()> {
        if let Some(&b0) = name.as_bytes().first()
            && b0.is_ascii_uppercase()
            && name.len() >= 2
            && !matches!(b0, b'A' | b'C' | b'O' | b'P' | b'T')
        {
            return self.unknown_inline(source, out);
        }
        weavon_ast::match_name! { name,
            "centering" => {
                if !self.raw_tex() {
                    self.centering_command()?;
                } else {
                    self.unknown_inline_command(name, source, out)?;
                }
            },
            "noindent" | "newpage" | "clearpage" | "pagebreak" => {
                let has_opt = name == "pagebreak";
                if let Some(raw) = self.consume_no_arg_command(source, has_opt)? {
                    push_raw_latex_inline(out, raw);
                }
            },
            "footnotemark" => self.footnotemark_command(false, out)?,
            "footnotetext" => self.footnotetext_command(false)?,
            "pandocfootnotemark" => self.footnotemark_command(true, out)?,
            "pandocfootnotetext" => self.footnotetext_command(true)?,
            "c" | "v" | "u" | "H" | "r" | "k" | "d" | "b" | "t" => self.letter_accent(name, out)?,
            "verb" => {
                if !(depth > 0 && self.expanded_verb(out)?) {
                    self.verb_command()?;
                }
            },
            "lstinline" | "mintinline" => self.inline_listing_command(name)?,
            "hskip" | "vskip" | "kern" => self.skip_dimension(name, source, out)?,
            "font" => self.font_declaration(source, out)?,
            "resizebox" | "scalebox" | "rotatebox" | "adjustbox" => {
                self.box_command(name, source, out)?;
            },
            "include" => {
                if self.field.is_some() {
                    self.include_file(depth, false)?;
                } else {
                    self.unknown_inline_command(name, source, out)?;
                }
            },
            "today" => {
                if self.field.is_some() {
                    self.unknown_inline(source, out)?;
                } else {
                    self.today_command(out)?;
                }
            },
            "input" => {
                if self.raw_tex() {
                    self.unknown_inline(source, out)?;
                } else {
                    self.skip_options()?;
                    self.include_file(depth, false)?;
                }
            },
            "nocite" => self.nocite_command(source)?,
            "texorpdfstring" => self.texorpdfstring_command(out)?,
            "char" => {
                if self.raw_tex() {
                    self.raw_char_command(source, out)?;
                } else {
                    self.skip_options()?;
                    self.char_code();
                }
            },
            "ifdim" => self.ifdim_command(source, out)?,
            "citetext" => self.citetext(source, out)?,
            "footcite" => self.footcite_command(source, out)?,
            "begin" => self.begin_inline_command(source, out)?,
            _ => self.unknown_inline_command(name, source, out)?,
        }
        Ok(())
    }

    pub(super) fn consume_no_arg_command(
        &mut self,
        source: &str,
        has_opt: bool,
    ) -> R<Option<Text>> {
        if self.raw_tex() {
            self.start_record();
            let starred = self.star();
            if starred {
                let rest = self.stop_record();
                self.skip_word_spaces();
                let opt = if has_opt && self.option_is_closed() == Some(true) {
                    self.start_record();
                    let r = self.skip_bracket_tokens();
                    self.skip_word_spaces();
                    let opt_raw = self.stop_record();
                    r?;
                    opt_raw
                } else {
                    Text::default()
                };
                let mut out = Text::with_capacity(source.len() + rest.len() + opt.len());
                out.push_str(source);
                out.push_str(&rest);
                out.push_str(&opt);
                return Ok(Some(out));
            }
            self.skip_word_spaces();
            if has_opt && self.option_is_closed() == Some(true) {
                let r = self.skip_bracket_tokens();
                self.skip_word_spaces();
                let rest = self.stop_record();
                r?;
                return Ok(Some(weavon_ast::join_text!(source, rest).into()));
            }
            let rest = self.stop_record();
            return Ok(Some(weavon_ast::join_text!(source, rest).into()));
        }
        self.skip_word_spaces();
        if self.star() {
            self.skip_word_spaces();
        }
        if has_opt {
            self.skip_options()?;
            self.skip_word_spaces();
        }
        Ok(None)
    }

    fn centering_command(&mut self) -> R<()> {
        self.star();
        self.skip_options()?;
        self.skip_group();
        Ok(())
    }

    fn footnotemark_command(&mut self, pandoc: bool, out: &mut Inlines) -> R<()> {
        let key = if pandoc {
            self.argument_tokens()
                .map_or_else(Text::default, |tokens| self.tokens_text(&tokens))
        } else {
            let option = self.bracket_tokens()?;
            if option.is_none() && self.bracket_gap().is_some() {
                self.ends_inside("unexpected end of input")?;
            }
            option.map_or_else(Text::default, |tokens| self.tokens_text(&tokens))
        };
        if self.field.is_some() {
            out.push(Inline::Str(Text::default()));
        } else {
            let index = if pandoc && let Some(&existing) = self.footnote_marks.get(&key) {
                existing
            } else {
                let index = self.footnote_text.len();
                self.footnote_text.push(None);
                self.footnote_marks.insert(key, index);
                index
            };
            out.push(Inline::raw_inline(
                Format::new(FOOTNOTE_MARK),
                weavon_core::shared::text_owned(index.to_string()),
            ));
        }
        Ok(())
    }

    fn footnotetext_command(&mut self, pandoc: bool) -> R<()> {
        let tokens = if pandoc {
            self.argument_tokens()
        } else {
            self.bracket_tokens()?
        };
        let key = tokens.map_or_else(Text::default, |tokens| self.tokens_text(&tokens));
        let content = self.argument_blocks()?;
        if let Some(&index) = self.footnote_marks.get(&key) {
            *self.footnote_text.at_mut(index) = Some(content);
        } else if pandoc {
            let index = self.footnote_text.len();
            self.footnote_text.push(Some(content));
            self.footnote_marks.insert(key, index);
        }
        Ok(())
    }

    fn verb_command(&mut self) -> R<()> {
        match self.peek_raw() {
            Some(tok) if matches!(tok.kind(), Kind::Verb { .. }) => {}
            Some(tok)
                if matches!(tok.tag(), KindTag::Newline | KindTag::Par)
                    && self.tok_text(tok).starts_with('\n') =>
            {
                return Err(self.error_at(tok, "unexpected \n"));
            }
            Some(tok) => {
                let (line, _) = self.tok_position(tok);
                self.stop_at(line + 1, 1, "unexpected ()")?;
            }
            None => self.ends_inside("unexpected ()")?,
        }
        Ok(())
    }

    fn inline_listing_command(&mut self, name: &str) -> R<()> {
        self.commit_body();
        if !self
            .peek_raw()
            .is_some_and(|tok| matches!(tok.kind(), Kind::InlineCode(_)))
        {
            self.malformed_inline_listing(name)?;
        }
        Ok(())
    }

    fn today_command(&mut self, out: &mut Inlines) -> R<()> {
        self.skip_word_spaces();
        let fixed = self
            .context
            .host()
            .environment_variable("SOURCE_DATE_EPOCH")
            .and_then(|text| text.trim().parse::<i64>().ok());
        let seconds = fixed.unwrap_or_else(|| {
            let time = self.context.host().current_time();
            time.unix_seconds + i64::from(time.utc_offset_minutes) * 60
        });
        out.push_str(&iso_date(seconds));
        Ok(())
    }

    fn nocite_command(&mut self, source: &str) -> R<()> {
        // LaTeX has no `\nocite*`. LaTeX reads the star as the argument, as
        // in `\nocite{*}`. Pandoc reads a star and then an argument.
        if self.native_features && self.peek_raw().is_some_and(|tok| tok.is_other('*')) {
            let open = self.synthetic(Kind::Open, "{")?;
            let close = self.synthetic(Kind::Close, "}")?;
            if let Some(star) = self.bump() {
                self.unread(vec![open, star, close]);
            }
        }
        let mut cite = Inlines::default();
        self.citation(source, CitationMode::NormalCitation, false, &mut cite)?;
        let mut inlines = match self.meta.0.remove("nocite") {
            Some(MetaValue::MetaInlines(inlines)) => Inlines(inlines),
            _ => Inlines::default(),
        };
        inlines.append(cite);
        self.meta
            .insert(text_from("nocite"), MetaValue::MetaInlines(inlines.0));
        Ok(())
    }

    fn texorpdfstring_command(&mut self, out: &mut Inlines) -> R<()> {
        let content = self.argument_inlines()?;
        self.require_text_argument()?;
        self.argument_tokens();
        out.append(Inlines(content));
        Ok(())
    }

    fn raw_char_command(&mut self, source: &str, out: &mut Inlines) -> R<()> {
        self.start_record();
        self.char_code();
        let rest = self.stop_record();
        let mut raw = Text::with_capacity(source.len() + rest.len());
        raw.push_str(source);
        raw.push_str(&rest);
        push_raw_latex_inline(out, raw);
        Ok(())
    }

    fn ifdim_command(&mut self, source: &str, out: &mut Inlines) -> R<()> {
        self.skip_word_spaces();
        let mut raw = text_from(source);
        let mut rounds = Rounds::default();
        loop {
            self.round(&mut rounds)?;
            self.expand()?;
            let Some(tok) = self.bump() else {
                self.ends_inside("unexpected end of input")?;
                break;
            };
            raw.push_str(self.tok_text(&tok));
            if self.is_word(&tok, "fi") {
                self.skip_word_spaces();
                break;
            }
        }
        push_raw_latex_inline(out, raw);
        Ok(())
    }

    fn footcite_command(&mut self, source: &str, out: &mut Inlines) -> R<()> {
        let mut cite = Inlines::default();
        self.citation(source, CitationMode::NormalCitation, true, &mut cite)?;
        cite.push_str(".");
        out.push(Inline::Note(vec![Block::Para(cite.0)]));
        Ok(())
    }

    fn begin_inline_command(&mut self, source: &str, out: &mut Inlines) -> R<()> {
        let environment = self.argument_text()?;
        let class = self.classify_environment(&environment);
        if class.kind == EnvironmentKind::Math {
            self.group(|parser| parser.inline_environment(&environment, out))?;
        } else {
            self.block_environment_in_inlines(source, &environment, class, out)?;
        }
        Ok(())
    }

    fn unknown_inline_command(&mut self, name: &str, source: &str, out: &mut Inlines) -> R<()> {
        if let Some(text) = letter_symbol(name) {
            self.skip_word_spaces();
            out.push_str(text);
        } else if let Some(mode) = citation_mode(name) {
            let starred = self.peek_raw().is_some_and(|tok| tok.is_other('*'));
            let star = citation_star(name);
            let mode = if starred && star == Star::SuppressAuthor {
                CitationMode::SuppressAuthor
            } else {
                mode
            };
            self.citation(source, mode, star == Star::NotInRaw, out)?;
        } else if let Some(first_mode) = multi_citation_mode(name) {
            self.multi_citation(source, name, first_mode, out)?;
        } else {
            self.unknown_inline(source, out)?;
        }
        Ok(())
    }

    fn malformed_inline_listing(&mut self, name: &str) -> R<()> {
        let mut had_option = false;
        self.skip_word_spaces();
        let saw_newline = name == "mintinline"
            && self
                .peek_raw()
                .is_some_and(|tok| matches!(tok.tag(), KindTag::Newline | KindTag::Par));
        if saw_newline {
            self.bump();
            self.skip_word_spaces();
        }
        if self.peek_raw().is_some_and(|tok| tok.is_other('[')) {
            self.bump();
            let mut closed = false;
            while let Some(tok) = self.bump() {
                if tok.is_other(']') {
                    closed = true;
                    break;
                }
                if matches!(tok.tag(), KindTag::Newline | KindTag::Par) {
                    break;
                }
            }
            if !closed {
                return self.ends_inside("unexpected end of input");
            }
            had_option = true;
            self.skip_word_spaces();
        } else if saw_newline {
            return match self.peek_raw() {
                None => self.ends_inside("unexpected ()"),
                Some(tok) => {
                    let shown = self.tok_first_text(tok);
                    Err(self.error_at(tok, &weavon_ast::join_text!("unexpected ", shown)))
                }
            };
        }
        if had_option {
            match self.peek_raw() {
                Some(tok) if tok.tag() == KindTag::Newline => {
                    self.bump();
                    self.skip_word_spaces();
                }
                Some(tok) if tok.tag() == KindTag::Par => {
                    self.bump();
                    self.skip_word_spaces();
                    return match self.peek_raw() {
                        None => self.ends_inside("unexpected ()"),
                        Some(next) => Err(self.error_at(next, "unexpected ()")),
                    };
                }
                None => return self.ends_inside("unexpected ()"),
                _ => {}
            }
        }
        if name == "mintinline" {
            match self.peek_raw() {
                Some(tok) if tok.tag() == KindTag::Open => {
                    self.bump();
                    if !self.skip_until_close_or_end_checked()? {
                        return self.ends_inside("unexpected end of input");
                    }
                }
                Some(tok) => {
                    let shown = match tok.kind() {
                        Kind::Newline | Kind::Par => "\n",
                        _ => self.tok_first_text(tok),
                    };
                    return Err(self.error_at(tok, &weavon_ast::join_text!("unexpected ", shown)));
                }
                None => return self.ends_inside("unexpected ()"),
            }
        }
        match self.peek_raw() {
            None => self.ends_inside(if had_option {
                "unexpected ()"
            } else {
                "unexpected end of input"
            }),
            Some(tok) if matches!(tok.tag(), KindTag::Newline | KindTag::Par) => {
                Err(self.error_at(tok, "unexpected \n"))
            }
            Some(tok) if tok.tag() == KindTag::Space => Err(self.error_at(tok, "unexpected  ")),
            Some(tok) => {
                let first = self.tok_first_text(tok);
                if first.chars().next().is_some_and(char::is_alphanumeric) {
                    Err(self.error_at(tok, &weavon_ast::join_text!("unexpected ", first)))
                } else {
                    self.ends_inside("unexpected end of input")
                }
            }
        }
    }

    /// `\char65` drops the command and its decimal code, as Pandoc does.
    /// A code with letters after it (`\char65x`) stays text.
    pub(super) fn skip_dimension(&mut self, name: &str, source: &str, out: &mut Inlines) -> R<()> {
        if name == "kern" && !self.has_tex_length_ahead(0, true) {
            return self.unknown_inline(source, out);
        }
        self.start_record();
        let result: R<()> = (|| {
            if name == "kern" {
                self.skip_options()?;
                return self.tex_length();
            }
            self.skip_glue()
        })();
        let captured = self.stop_record();
        result?;
        if self.raw_tex() {
            let mut raw = Text::with_capacity(source.len() + captured.len());
            raw.push_str(source);
            raw.push_str(&captured);
            push_raw_latex_inline(out, raw);
        }
        Ok(())
    }

    fn font_declaration(&mut self, source: &str, out: &mut Inlines) -> R<()> {
        self.split_text_runs();
        self.start_record();
        self.skip_word_spaces();
        if !self
            .peek_raw()
            .is_some_and(|tok| matches!(tok.kind(), Kind::Word | Kind::Symbol(_)))
        {
            let _ = self.stop_record();
            return self.unknown_inline(source, out);
        }
        self.bump();
        self.skip_word_spaces();
        if self.peek_raw().is_some_and(|tok| tok.is_other('=')) {
            self.bump();
            self.skip_word_spaces();
        }
        let mut rounds = Rounds::default();
        while let Some(&tok) = self.peek_raw() {
            self.round(&mut rounds)?;
            if matches!(
                tok.tag(),
                KindTag::Space
                    | KindTag::Newline
                    | KindTag::Par
                    | KindTag::Comment
                    | KindTag::Open
                    | KindTag::Close
            ) {
                break;
            }
            self.bump();
        }
        let mut look = self.ahead();
        let mut sp = 0usize;
        while look.next_if(|tok| tok.tag() == KindTag::Space).is_some() {
            sp += 1;
        }
        if let Some(kw) = look.next()
            && kw.kind() == Kind::Letters
        {
            let kw_text = self.tok_text(kw);
            if kw_text == "scaled" {
                let mut sp2 = 0usize;
                while look.next_if(|tok| tok.tag() == KindTag::Space).is_some() {
                    sp2 += 1;
                }
                let valid = match look.next() {
                    Some(tok) if tok.kind() == Kind::Letters => {
                        let t = self.tok_text(tok);
                        !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit())
                    }
                    Some(tok) if tok.tag() == KindTag::Word => true,
                    _ => false,
                };
                if valid {
                    for _ in 0..sp + 1 + sp2 {
                        self.bump();
                    }
                    if let Some(tok) = self.bump()
                        && tok.tag() == KindTag::Word
                        && self.peek_raw().is_some_and(|t| {
                            t.kind() == Kind::Letters
                                && self.tok_text(t).bytes().all(|b| b.is_ascii_digit())
                        })
                    {
                        self.bump();
                    }
                }
            } else if kw_text == "at" && self.has_tex_length_ahead(sp + 1, false) {
                for _ in 0..sp + 1 {
                    self.bump();
                }
                self.tex_length()?;
            }
        }
        let captured = self.stop_record();
        if self.raw_tex() {
            let mut raw = Text::with_capacity(source.len() + captured.len());
            raw.push_str(source);
            raw.push_str(&captured);
            push_raw_latex_inline(out, raw);
        }
        Ok(())
    }

    fn box_command(&mut self, name: &str, source: &str, out: &mut Inlines) -> R<()> {
        if self.raw_tex() {
            return self.unknown_inline(source, out);
        }
        match name {
            "resizebox" => {
                self.star();
                self.argument_tokens();
                self.argument_tokens();
            }
            "scalebox" => {
                self.argument_tokens();
                self.skip_options()?;
            }
            "rotatebox" => {
                self.skip_options()?;
                self.argument_tokens();
            }
            "adjustbox" => {
                self.argument_tokens();
            }
            _ => {}
        }
        let content = self.argument_inlines_untrimmed()?;
        out.append(Inlines(content));
        Ok(())
    }
}

const CASE_PROTECTION: &str = r"\NoCaseChange";

/// The characters that Pandoc reads without their `\` in the code of
/// `\passthrough`.
const PASSTHROUGH_ESCAPES: &str = r"%\{}";

type InlineWrap = fn(Vec<Inline>) -> Inline;

fn wrapped_command_kind(name: &str) -> Option<(InlineWrap, bool, bool)> {
    fn span_sans(content: Vec<Inline>) -> Inline {
        Inline::span(
            Attr::new("", vec!["sans-serif".into_text()], vec![]),
            content,
        )
    }
    fn span_roman(content: Vec<Inline>) -> Inline {
        Inline::span(Attr::new("", vec!["roman".into_text()], vec![]), content)
    }
    Some(weavon_ast::match_name! { name,
        "emph" | "textit" | "textsl" => (Inline::Emph as InlineWrap, true, true),
        "textbf" => (Inline::Strong, true, true),
        "underline" => (Inline::Underline, false, true),
        "uline" | "ul" => (Inline::Underline, false, false),
        "sout" | "st" => (Inline::Strikeout, true, false),
        "textsc" => (Inline::SmallCaps, true, true),
        "textsuperscript" => (Inline::Superscript, true, false),
        "textsubscript" => (Inline::Subscript, true, false),
        "textsf" => (span_sans, true, true),
        "textrm" => (span_roman, true, true),
        _ => return None,
    })
}

fn static_inline_text(name: &str) -> Option<&'static str> {
    Some(weavon_ast::match_name! { name,
        "faCheck" => "✓",
        "faClose" | "faTimes" | "faRemove" => "✗",
        "LaTeX" => "LaTeX",
        "TeX" => "TeX",
        "ldots" | "dots" => "\u{2026}",
        "vdots" => "\u{22ee}",
        _ => return None,
    })
}

fn change_case(
    inlines: &mut Vec<Inline>,
    change: &mut dyn FnMut(&mut Text),
    remove_protection: bool,
) {
    let mut out = Inlines::default();
    for mut inline in std::mem::take(inlines) {
        match &mut inline {
            Inline::Span(b) if b.0.attributes.iter().any(|(key, _)| key == CASE_PROTECTION) => {
                if remove_protection {
                    out.append(Inlines(std::mem::take(&mut b.1)));
                    continue;
                }
            }
            Inline::Str(text) => change(text),
            Inline::Emph(children)
            | Inline::Strong(children)
            | Inline::Underline(children)
            | Inline::Strikeout(children)
            | Inline::Superscript(children)
            | Inline::Subscript(children)
            | Inline::SmallCaps(children)
            | Inline::Quoted(_, children) => {
                change_case(children, change, remove_protection);
            }
            Inline::Span(b) => {
                let (_, children) = &mut **b;
                change_case(children, change, remove_protection);
            }
            Inline::Link(b) | Inline::Image(b) => {
                let (_, children, _) = &mut **b;
                change_case(children, change, remove_protection);
            }
            Inline::Cite(b) => {
                let (_, children) = &mut **b;
                change_case(children, change, remove_protection);
            }
            _ => {}
        }
        out.push(inline);
    }
    *inlines = out.0;
}

#[inline]
fn acronym_form(name: &str) -> Option<&'static str> {
    if !matches!(name.as_bytes().first(), Some(b'a' | b'A' | b'g' | b'G')) {
        return None;
    }
    Some(weavon_ast::match_name! { name,
        "gls" | "Gls" | "ac" => "singular+short",
        "glspl" | "Glspl" | "acp" => "plural+short",
        "glsdesc" | "Glsdesc" | "acrlong" | "Acrlong" => "singular+long",
        "acrfull" | "Acrfull" => "singular+full",
        "acrshort" | "Acrshort" => "singular+abbrv",
        _ => return None,
    })
}
