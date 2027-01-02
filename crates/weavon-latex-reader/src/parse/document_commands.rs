use super::*;
use weavon_ast::SortCold as _;
use weavon_ast::slicing::SliceExt as _;
use weavon_core::shared::{IntoText, text_from};

pub(super) fn push_raw_latex(blocks: &mut Vec<Block>, raw: Text) {
    blocks.push(Block::raw_block(Format::new("latex"), raw));
}

pub(super) fn class_div(class: &str, content: Vec<Block>) -> Block {
    Block::div(Attr::new("", vec![text_from(class)], vec![]), content)
}

impl<'a, 'c> Cold<'_, 'a, 'c> {
    pub(super) fn start_command_options(&mut self) -> R<()> {
        self.bump();
        self.star();
        self.skip_options()
    }

    /// Handles a command that makes a block. Returns false for other commands.
    pub(super) fn block_command(&mut self, name: &str, blocks: &mut Vec<Block>) -> R<bool> {
        if self.section_command(name, blocks)? {
            return Ok(true);
        }
        let handled = weavon_ast::match_name! { name,
            "newpage" | "clearpage" | "pagebreak" => {
                Some(self.no_arg_block_command(name, blocks))
            },
            "rule" => Some(self.rule_command(blocks)),
            "hypertarget" => Some(self.hypertarget_command(blocks)),
            "centerline" => Some(self.centerline_command(blocks)),
            "resizebox" | "scalebox" | "rotatebox" | "adjustbox" => {
                (!self.native_features).then(|| self.box_block_command(name, blocks))
            },
            "caption" => Some(self.caption_command()),
            "label" => (self.floats.last().is_some_and(|float| float.is_figure)
                && !self.starred_label_at(1))
            .then(|| self.figure_label_command()),
            "item" | "raggedright" => Some(self.item_command(name)),
            "bibliography" | "addbibresource" => Some(self.bibliography_command()),
            "epigraph" => Some(self.epigraph_command(name, blocks)),
            "parbox" => Some(self.parbox_command(blocks)),
            "write" => self.write_stream().then(|| self.write_command(blocks)),
            "endinput" => (!self.raw_tex()).then(|| {
                if let Some(index) = self
                    .pending_origins
                    .iter()
                    .rposition(|&(_, origin)| matches!(origin, Origin::Included))
                {
                    let floor = self.pending_origins[index].0;
                    let dropped = self.pending.len().saturating_sub(floor);
                    self.pending.truncate(floor);
                    self.pending_origins.truncate(index);
                    self.truncate_pending_tables(floor);
                    self.bumps += dropped.max(1);
                    self.expansion_call = None;
                } else {
                    self.finished = true;
                }
                Ok(true)
            }),
            "subfile" => Some(self.subfile_command(blocks)),
            "include" | "input" => Some(if !self.raw_tex() {
                self.include_command()
            } else {
                self.include_raw_command(blocks)
            }),
            "newtheorem" | "theoremstyle" => Some({
                self.theorem_definition(name)?;
                Ok(true)
            }),
            "lstinputlisting" => Some(self.lstinputlisting_command(blocks)),
            "setmainlanguage" | "setdefaultlanguage" => Some(self.main_language_command()),
            "graphicspath" => Some(self.graphicspath_command()),
            "addtocounter" => Some(self.addtocounter_command(blocks)),
            "maketitle" | "bibliographystyle" | "listoffigures" | "listoftables" => {
                Some(self.title_list_command(name, blocks))
            },
            "usepackage" => Some(self.usepackage_command(blocks)),
            "documentclass" => Some(self.documentclass_command(blocks)),
            "textcolor" | "colorbox" => self
                .color_holds_block()
                .then(|| self.color_block_command(name, blocks)),
            "blockquote" | "blockcquote" | "foreignblockquote" => {
                Some(self.blockquote_command(name, blocks))
            },
            "newcolumntype" => Some(self.newcolumntype_command(blocks)),
            "newtcolorbox" | "renewtcolorbox" => Some(self.tcolorbox_def_command(blocks)),
            "titleformat" => Some(self.titleformat_command(blocks)),
            "and" => Some(self.and_command(blocks)),
            "DeclareTitlecaseExclusions" => Some(self.titlecase_exclusions_command()),
            "ExplSyntaxOn" | "ExplSyntaxOff" => {
                (!self.raw_tex()).then(|| self.expl_syntax_command())
            },
            "emph" | "textit" | "textsl" | "textbf" | "underline" | "textsc" | "textsf"
            | "textrm" | "textup" | "textmd" | "textnormal" | "texttt" | "mbox" | "hbox"
            | "vbox" => {
                let probe = self.as_ref().probe_inline_cmd_block(name);
                if self.late.get() {
                    Some(Err(Stop::Late))
                } else {
                    match probe {
                        block_probe::ArgBlockProbe::Inline => None,
                        block_probe::ArgBlockProbe::Block => {
                            Some(self.block_inline_command(name, blocks))
                        }
                        block_probe::ArgBlockProbe::HasInclude => {
                            Some(self.try_block_inline_with_include(name, blocks))
                        }
                    }
                }
            },
            _ => None,
        };
        if let Some(res) = handled {
            return res;
        }
        if is_meta_command(name) {
            self.meta_command(name)
        } else if self.is_active_definition(name) {
            if !plain_scans()
                && name == "def"
                && self.extensions.contains(Extension::LatexMacros)
                && !self.global
                && self.pending.is_empty()
                && self.skips.is_empty()
                && self.recorders.is_empty()
                && self.spans.is_none()
                && !self.finished
                && self.field.is_none()
                && self.fast_def()?
            {
                return Ok(true);
            }
            self.active_definition_command(name)
        } else if is_definition(name) && name != "global" {
            self.definition_command(blocks)
        } else if is_raw_block_command(name, self.native_features) {
            if !plain_scans()
                && !is_spacing_block(name)
                && !self.raw_tex()
                && !self.context.records_info()
                && !(self.native_features && !self.in_preamble)
                && self.flags.is_empty()
                && self.toggles.is_empty()
                && self.pending.is_empty()
                && self.skips.is_empty()
                && self.recorders.is_empty()
                && self.spans.is_none()
                && self.field.is_none()
                && !self.finished
                && self.copies == 0
                && !known_words::is_maybe_known_word_for(name.as_bytes(), self.native_features)
            {
                if self.position < self.failed_unknown_block_end {
                    return Ok(false);
                }
                if let Some(consumed_block) = self.try_fast_unknown_block_command()? {
                    return Ok(consumed_block);
                }
            }
            self.unknown_block_command(blocks)
        } else {
            Ok(false)
        }
    }

    fn no_arg_block_command(&mut self, name: &str, blocks: &mut Vec<Block>) -> R<bool> {
        let source = self
            .bump()
            .map(|tok| self.tok_text_cow(&tok))
            .unwrap_or_default();
        if let Some(raw) = self.consume_no_arg_command(&source, name == "pagebreak")? {
            push_raw_latex(blocks, raw);
        }
        Ok(true)
    }

    pub(super) fn consume_rule_args(&mut self) -> R<()> {
        self.star();
        self.skip_options()?;
        for _ in 0..2 {
            self.skip_spaces();
            match self.peek_raw() {
                Some(tok) if self.is_word(tok, "end") => {
                    return Err(self.error_at(tok, "unexpected \\end"));
                }
                Some(tok) if tok.tag() == KindTag::Open => {
                    self.bump();
                    if !self.tokens_until_close_or_end_checked()?.1 {
                        self.ends_inside("unexpected ()")?;
                    }
                }
                _ => {
                    if self.argument_tokens().is_none() {
                        self.ends_inside("unexpected end of input")?;
                    }
                }
            }
        }
        Ok(())
    }

    fn rule_command(&mut self, blocks: &mut Vec<Block>) -> R<bool> {
        self.bump();
        self.consume_rule_args()?;
        blocks.push(Block::HorizontalRule);
        Ok(true)
    }

    fn try_block_inline_with_include(&mut self, name: &str, blocks: &mut Vec<Block>) -> R<bool> {
        let Some(snapshot) = self.snapshot() else {
            return Ok(false);
        };
        let trial = (|| -> R<()> {
            self.bump();
            self.skip_overlay(true);
            self.skip_word_spaces();
            self.star();
            self.skip_blank();
            let buf = self.argument_inlines_buf()?;
            self.recycle_inlines(buf);
            Ok(())
        })();
        self.restore(snapshot);
        match trial {
            Ok(()) => Ok(false),
            Err(Stop::Unexpected(_)) => self.block_inline_command(name, blocks),
            Err(err) => Err(err),
        }
    }

    fn block_inline_command(&mut self, name: &str, blocks: &mut Vec<Block>) -> R<bool> {
        self.bump();
        self.skip_overlay(true);
        self.skip_word_spaces();
        self.star();
        self.skip_blank();
        if matches!(name, "mbox" | "hbox" | "vbox") {
            self.argument_blocks_into(blocks)?;
            return Ok(true);
        }
        let mut body = if name == "texttt" {
            self.code_text += 1;
            let res = self.argument_blocks();
            self.code_text -= 1;
            res?
        } else {
            self.argument_blocks()?
        };
        let wrap = BlockInlineWrap::from_name(name);
        walk_blocks_mut(&mut body, |block| {
            if let Block::Para(inlines) | Block::Plain(inlines) = block {
                wrap.apply(inlines);
            }
        });
        blocks.extend(body);
        Ok(true)
    }

    fn hypertarget_command(&mut self, blocks: &mut Vec<Block>) -> R<bool> {
        // Only take the block path when the body is a `{...}` group or missing;
        // an unbraced body like `\hypertarget{a} b` stays an inline Span.
        let has_block_body = {
            let mut look = self.ahead_from(1);
            let _ = look.next_if(|tok| tok.is_other('*'));
            skip_option_gap(&mut look, usize::MAX);
            if look.peek().is_some_and(|tok| tok.tag() == KindTag::Open) {
                read_token_group(&mut look, |_| {});
                while look
                    .next_if(|tok| is_option_space(tok.tag()) || tok.tag() == KindTag::Par)
                    .is_some()
                {}
                look.peek().is_none_or(|tok| tok.tag() == KindTag::Open)
            } else {
                true
            }
        };
        if !has_block_body {
            return Ok(false);
        }
        self.bump();
        self.star();
        let label = self.argument_text()?;
        self.require_link_text()?;
        let body = self.argument_blocks()?;
        if matches!(body.as_slice(), [Block::Header(b)] if b.1.id == label) {
            blocks.extend(body);
        } else {
            blocks.push(Block::div(Attr::new(label, vec![], vec![]), body));
        }
        Ok(true)
    }

    fn centerline_command(&mut self, blocks: &mut Vec<Block>) -> R<bool> {
        self.bump();
        self.centerline_options()?;
        if !self.raw_tex() && self.as_ref().argument_holds_block_at(0) {
            blocks.push(class_div("center", self.argument_blocks()?));
        } else {
            blocks.push(Block::Para(self.argument_inlines()?));
        }
        Ok(true)
    }

    /// Skips the star and the options of a `\centerline`, up to its argument.
    pub(super) fn centerline_options(&mut self) -> R<()> {
        self.star();
        self.skip_options()?;
        if !self.native_features {
            self.skip_blank();
        }
        if self.peek_raw().is_none() {
            self.ends_inside("unexpected ()")?;
        }
        Ok(())
    }

    fn caption_command(&mut self) -> R<bool> {
        self.bump();
        self.star();
        let has_short = {
            let mut look = self.ahead();
            skip_option_gap(&mut look, 1);
            look.peek().is_some_and(|tok| tok.is_other('['))
        };
        let short = if has_short {
            self.inlines_until_bracket(false)?
        } else {
            None
        };
        self.skip_blank();
        // Pandoc reads one token as the caption, and a `}` is not one.
        match self.peek_raw() {
            None => self.ends_inside("unexpected end of input")?,
            Some(tok) if !self.native_features && tok.literal_tag() == KindTag::Close => {
                return Err(self.error_at(tok, "unexpected }"));
            }
            Some(_) => {}
        }
        let long = if self.as_ref().argument_holds_block_at(0) {
            self.argument_blocks()?
        } else {
            vec![Block::Plain(self.argument_inlines_untrimmed()?)]
        };
        if let Some(float) = self.floats.last_mut() {
            float.caption = Some((short, long));
        }
        self.skip_blank();
        let takes_label = self
            .ahead()
            .next()
            .is_some_and(|tok| self.is_word(tok, "label"))
            && !self.starred_label_at(1);
        if takes_label {
            self.bump();
            self.star();
            self.skip_options()?;
            let label = self.argument_text()?;
            if let Some(float) = self.floats.last_mut() {
                float.label = Some(label);
            }
        }
        Ok(true)
    }

    fn figure_label_command(&mut self) -> R<bool> {
        self.bump();
        self.star();
        self.skip_options()?;
        let label = self.argument_text()?;
        if let Some(float) = self.floats.last_mut() {
            float.label = Some(label);
        }
        Ok(true)
    }

    fn item_command(&mut self, name: &str) -> R<bool> {
        self.bump();
        self.skip_overlay(true);
        self.skip_word_spaces();
        self.star();
        if name == "item" {
            self.skip_options()?;
        }
        Ok(true)
    }

    #[inline(never)]
    fn bibliography_command(&mut self) -> R<bool> {
        self.start_command_options()?;
        let names = self.argument_text()?;
        if names.is_empty() {
            self.meta
                .0
                .entry("bibliography".into_text())
                .or_insert_with(|| MetaValue::MetaList(Vec::new()));
        } else {
            for entry in names.trim_end_matches(',').split(',').map(str::trim) {
                let filename = if entry.is_empty() {
                    text_from(".bib")
                } else {
                    let path = std::path::Path::new(entry).with_extension("bib");
                    text_from(path.to_string_lossy().as_ref())
                };
                let value = MetaValue::MetaInlines(vec![Inline::Str(filename)]);
                self.meta
                    .0
                    .entry("bibliography".into_text())
                    .and_modify(|entries| {
                        if let MetaValue::MetaList(entries) = entries {
                            entries.push(value.clone());
                        }
                    })
                    .or_insert_with(|| MetaValue::MetaList(vec![value]));
            }
        }
        Ok(true)
    }

    fn epigraph_command(&mut self, name: &str, blocks: &mut Vec<Block>) -> R<bool> {
        self.bump();
        let mut content = self.argument_blocks()?;
        content.extend(self.argument_blocks()?);
        blocks.push(class_div(name, content));
        Ok(true)
    }

    fn parbox_command(&mut self, blocks: &mut Vec<Block>) -> R<bool> {
        self.start_command_options()?;
        self.closed_argument()?;
        self.as_ref().require_group_arg()?;
        self.argument_blocks_into(blocks)?;
        Ok(true)
    }

    fn write_command(&mut self, blocks: &mut Vec<Block>) -> R<bool> {
        self.start_record();
        self.bump();
        self.bump();
        let res = self.closed_argument();
        let raw = self.stop_record();
        res?;
        if self.raw_tex() {
            push_raw_latex(blocks, raw);
        } else if self.field.is_none() && self.context.records_info() {
            let pos = self.position_of_next();
            self.context.report(LogMessage::SkippedContent(raw, pos));
        }
        Ok(true)
    }

    #[inline(never)]
    fn subfile_command(&mut self, blocks: &mut Vec<Block>) -> R<bool> {
        if self.raw_tex() {
            let raw = self.unknown_command_raw()?;
            push_raw_latex(blocks, raw);
            return Ok(true);
        }
        let depth = self.next_depth();
        self.bump();
        self.skip_options()?;
        self.include_file(depth, true)?;
        Ok(true)
    }

    fn include_command(&mut self) -> R<bool> {
        let depth = self.next_depth();
        self.start_command_options()?;
        self.include_file(depth, false)?;
        Ok(true)
    }

    #[inline(never)]
    fn lstinputlisting_command(&mut self, blocks: &mut Vec<Block>) -> R<bool> {
        self.bump();
        let options = match self.bracket_tokens()? {
            Some(tokens) => self.tokens_text_checked(&tokens)?,
            None => Text::default(),
        };
        let path = self.argument_text()?;
        let mut attr = code_attributes(
            "lstlisting",
            &weavon_ast::join_text!("[", options, "]"),
            self.context,
        )?
        .0;
        if attr.classes.is_empty()
            && let Some(class) = listing_extension(&path)
        {
            attr.classes.push(class.into_text());
        }
        let limit = usize::try_from(self.context.limits.max_input_size).unwrap_or(usize::MAX);
        let text = self.file_contents.get(&path).cloned().or_else(|| {
            self.context
                .read_file_limited(&path, limit)
                .ok()
                .map(|bytes| Text::new(String::from_utf8_lossy(&bytes)))
        });
        if let Some(text) = text {
            blocks.push(Block::code_block(
                attr,
                text.trim_end_matches(['\r', '\n']).into_text(),
            ));
        } else {
            let pos = self.position_of_next();
            self.context
                .report(LogMessage::CouldNotLoadIncludeFile(path, pos));
        }
        Ok(true)
    }

    fn main_language_command(&mut self) -> R<bool> {
        self.bump();
        self.star();
        self.caption_language()?;
        Ok(true)
    }

    #[inline(never)]
    fn graphicspath_command(&mut self) -> R<bool> {
        self.bump();
        self.expand()?;
        self.star();
        self.skip_spaces();
        if !self
            .peek_raw()
            .is_some_and(|tok| tok.literal_tag() == KindTag::Open)
        {
            self.argument_tokens();
            return Ok(true);
        }
        self.bump();
        loop {
            self.skip_blank();
            self.expand()?;
            match self.peek_raw().map(Tok::literal_kind) {
                Some(Kind::Close) => {
                    self.bump();
                    return Ok(true);
                }
                Some(Kind::Open) => {
                    let folder = self.argument_text_with(|_| true)?;
                    self.context.state.resource_path.push(folder);
                }
                Some(_) => return Err(self.unexpected_word()),
                None => {
                    self.ends_inside("unexpected end of input")?;
                    return Ok(true);
                }
            }
        }
    }

    fn addtocounter_command(&mut self, blocks: &mut Vec<Block>) -> R<bool> {
        self.bump();
        self.skip_word_spaces();
        self.star();
        self.skip_word_spaces();
        self.start_record();
        let result = self.closed_argument().and_then(|_| {
            if !self.native_features {
                self.as_ref().require_group_arg()?;
            }
            self.closed_argument()
        });
        let rest = self.stop_record();
        result?;
        if self.raw_tex() && !self.in_preamble {
            push_raw_latex(
                blocks,
                weavon_ast::join_text!("\\addtocounter", rest).into_text(),
            );
        }
        Ok(true)
    }

    fn title_list_command(&mut self, name: &str, blocks: &mut Vec<Block>) -> R<bool> {
        let raw = self.unknown_command_raw()?;
        if self.raw_tex() && (!self.in_preamble || name == "maketitle") {
            push_raw_latex(blocks, raw);
        } else if !self.raw_tex() && self.field.is_none() && self.context.records_info() {
            let pos = self.position_of_next();
            self.context.report(LogMessage::SkippedContent(raw, pos));
        }
        Ok(true)
    }

    fn usepackage_command(&mut self, blocks: &mut Vec<Block>) -> R<bool> {
        if self.raw_tex() {
            let raw = self.unknown_command_raw()?;
            if !self.in_preamble {
                push_raw_latex(blocks, raw);
            }
            return Ok(true);
        }
        self.start_command_options()?;
        let packages = self.argument_text()?;
        if self.field.is_none() {
            for (idx, package) in packages
                .split(',')
                .map(str::trim)
                .filter(|p| !p.is_empty())
                .enumerate()
            {
                if idx & 255 == 255 && self.context.check_deadline().is_err() {
                    return Err(Stop::Late);
                }
                self.use_package(package)?;
            }
        }
        Ok(true)
    }

    fn include_raw_command(&mut self, blocks: &mut Vec<Block>) -> R<bool> {
        let raw = self.unknown_command_raw()?;
        if self.raw_tex() && !self.in_preamble {
            push_raw_latex(blocks, raw);
        }
        Ok(true)
    }

    fn documentclass_command(&mut self, blocks: &mut Vec<Block>) -> R<bool> {
        self.unknown_command_raw()?;
        if !self.in_preamble {
            self.preamble(blocks)?;
        }
        Ok(true)
    }

    fn color_block_command(&mut self, name: &str, blocks: &mut Vec<Block>) -> R<bool> {
        self.bump();
        let attr = self.color_attributes(name)?;
        blocks.push(Block::div(attr, self.argument_blocks()?));
        Ok(true)
    }

    #[inline(never)]
    fn blockquote_command(&mut self, name: &str, blocks: &mut Vec<Block>) -> R<bool> {
        self.bump();
        self.skip_word_spaces();
        let language = if name == "foreignblockquote" {
            babel_language(&self.argument_text()?, self.native_features)
        } else {
            None
        };
        let citation = if name == "blockcquote" {
            let first = self.bracket_inlines()?;
            let second = if first.is_some() {
                self.bracket_inlines()?
            } else {
                None
            };
            let keys = self.argument_text()?;
            Some(key_group(
                CitationMode::NormalCitation,
                (first, second),
                &keys,
                self.context,
            )?)
        } else {
            None
        };
        let attribution = if citation.is_none() {
            let text = self.bracket_inlines()?;
            if text.is_some() {
                self.bracket_inlines()?;
            }
            text
        } else {
            None
        };
        let mut body = self.argument_blocks()?;
        if let Some(text) = attribution.filter(|text| !text.is_empty()) {
            body.push(Block::Para(text));
        }
        if let Some(language) = language {
            body = vec![Block::div(language_attr(language), body)];
        }
        if let Some(citations) = citation {
            body.push(Block::Para(vec![Inline::cite(citations, vec![])]));
        }
        blocks.push(Block::BlockQuote(body));
        Ok(true)
    }

    fn titlecase_exclusions_command(&mut self) -> R<bool> {
        self.bump();
        let mut exclusions: Vec<Text> = self
            .argument_text()?
            .split(',')
            .map(|word| weavon_core::shared::text_owned(word.trim().to_lowercase()))
            .collect();
        exclusions.sort_cold();
        exclusions.dedup();
        self.titlecase_exclusions = exclusions;
        Ok(true)
    }

    fn expl_syntax_command(&mut self) -> R<bool> {
        self.bump();
        self.skip_spaces();
        Ok(true)
    }

    fn active_definition_command(&mut self, name: &str) -> R<bool> {
        if let Some(tok) = self.bump() {
            let origin = self.tok_origin(&tok);
            self.definition(name, origin)?;
        }
        Ok(true)
    }

    fn definition_command(&mut self, blocks: &mut Vec<Block>) -> R<bool> {
        let raw = self.definition_raw()?;
        push_raw_latex(blocks, raw);
        Ok(true)
    }

    /// The file name of `\input name`, without braces. TeX reads it up to
    /// a space, a line end or a command.
    fn bare_file_name(&mut self) -> Text {
        let mut name = Text::default();
        while self
            .peek_raw()
            .is_some_and(|tok| matches!(tok.kind(), Kind::Letters | Kind::Other(_)))
        {
            if let Some(tok) = self.bump() {
                name.push_str(self.tok_text(&tok));
            }
        }
        name
    }

    pub(super) fn include_file(&mut self, depth: u32, subfile: bool) -> R<()> {
        if self.native_features {
            self.skip_spaces();
        }
        let argument = if self.native_features
            && self
                .peek_raw()
                .is_some_and(|tok| tok.tag() != KindTag::Open)
        {
            self.bare_file_name()
        } else {
            self.argument_text_with(|tok| tok.tag() != KindTag::Comment)?
        };
        if self.field.is_some() {
            return Ok(());
        }
        let name = argument.trim();
        let pos = self.position_of_next();
        let path = if std::path::Path::new(name).extension().is_some() {
            text_from(name)
        } else {
            let mut p = text_from(name);
            p.push_str(".tex");
            p
        };
        let remaining = self.max_input_bytes.saturating_sub(self.included_bytes);
        let bytes = match self.context.read_file_limited(&path, remaining) {
            Ok(bytes) => bytes,
            Err(weavon_core::Error::Io(ref msg)) if msg.contains("is larger than ") => {
                return Err(Stop::InputLimit);
            }
            Err(_) => {
                let warning = LogMessage::CouldNotLoadIncludeFile(path, pos);
                if self.cell_copies > 0 {
                    self.context.report(warning.clone());
                }
                self.context.report(warning);
                return Ok(());
            }
        };
        self.included_bytes = self
            .included_bytes
            .checked_add(bytes.len())
            .filter(|&total| total <= self.max_input_bytes)
            .ok_or(Stop::InputLimit)?;
        let text = String::from_utf8_lossy(&bytes).replace('\r', "");
        let mut temp_pool = TextPool::with_max_bytes(self.max_input_bytes);
        let mut tokens = tokenize_for_include(
            &text,
            &mut temp_pool,
            self.extensions.contains(Extension::LiterateHaskell),
            self.context,
        )?;
        if subfile
            && let Some(begin) = tokens.iter().enumerate().find_map(|(index, tok)| {
                tok.is_word("begin", &text, &temp_pool)
                    .then(|| after_document(tokens.at(index + 1..), &text, &temp_pool))
                    .flatten()
                    .map(|length| index + 1 + length)
            })
        {
            let end = tokens
                .at(begin..)
                .iter()
                .rposition(|tok| tok.is_word("end", &text, &temp_pool))
                .filter(|&index| {
                    after_document(tokens.at(begin + index + 1..), &text, &temp_pool).is_some()
                })
                .map_or(tokens.len(), |index| begin + index);
            tokens.truncate(end);
            tokens.drain(..begin);
        }
        self.pool
            .commit_source_tokens(&path, &text, &temp_pool, &mut tokens)?;
        if tokens
            .last()
            .is_some_and(|tok| tok.tag() == KindTag::Newline)
        {
            let merge = {
                let mut look = self.ahead();
                let mut spaces = 0usize;
                while look.peek().is_some_and(|tok| tok.tag() == KindTag::Space) {
                    look.next();
                    spaces += 1;
                }
                look.peek()
                    .is_some_and(|tok| tok.tag() == KindTag::Newline)
                    .then_some(spaces)
            };
            if let Some(spaces) = merge {
                for _ in 0..=spaces {
                    self.bump();
                }
                tokens.pop();
                tokens.push(self.synthetic(Kind::Par, "\n\n")?);
            }
        }
        let floor = self.pending.len();
        self.push_tokens(&path, depth, tokens)?;
        self.pending_origins.push((floor, Origin::Included));
        Ok(())
    }

    /// Wraps the rest of the group in an element, for a declaration such as `\bf`.
    pub(super) fn declaration(
        &mut self,
        until: Until,
        out: &mut Inlines,
        wrap: fn(Vec<Inline>) -> Inline,
    ) -> R<()> {
        self.skip_word_spaces();
        let mut rest = self.inlines(until)?;
        push_extracting_spaces_from(out, &mut rest, wrap);
        self.recycle_inlines(rest);
        Ok(())
    }
}

pub(super) fn trim_number(value: f64) -> Text {
    let text = format!("{value:.6}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    text_from(text)
}

impl Cold<'_, '_, '_> {
    pub(super) fn skip_to_meta_argument(&mut self) -> R<()> {
        let mut line_ends = 0;
        while let Some(tok) = self.peek_raw().filter(|tok| {
            matches!(
                tok.tag(),
                KindTag::Space | KindTag::Newline | KindTag::Comment | KindTag::Par
            )
        }) {
            line_ends += self.tok_text(tok).matches('\n').count();
            self.bump();
        }
        if self.peek_raw().is_none() {
            self.ends_inside(if line_ends > 1 {
                "unexpected end of input"
            } else {
                "unexpected ()"
            })?;
        }
        Ok(())
    }

    /// Pandoc reads the argument after spaces, comments, line ends and blank
    /// lines, as one group or one token. It stops at the end of the input and
    /// at a blank line in the group.
    pub(super) fn meta_argument_tokens(&mut self) -> R<Vec<Tok>> {
        self.skip_to_meta_argument()?;
        let (tokens, closed) = self.argument_and_end()?;
        if let Some(blank) = tokens.iter().find(|tok| tok.tag() == KindTag::Par) {
            // Pandoc stops at the line after the first blank line.
            let (line, _) = self.tok_position(blank);
            self.stop_at(line + 2, 1, "unexpected ()")?;
        }
        if !closed {
            self.ends_inside("unexpected ()")?;
        }
        Ok(tokens)
    }
}

#[derive(Clone, Copy)]
enum BlockInlineWrap {
    Emph,
    Strong,
    Underline,
    SmallCaps,
    SansSerif,
    Roman,
    Upright,
    Medium,
    Nodecor,
    Code,
}

impl BlockInlineWrap {
    fn from_name(name: &str) -> Self {
        match name {
            "emph" | "textit" | "textsl" => Self::Emph,
            "textbf" => Self::Strong,
            "underline" => Self::Underline,
            "textsc" => Self::SmallCaps,
            "textsf" => Self::SansSerif,
            "textrm" => Self::Roman,
            "textup" => Self::Upright,
            "textmd" => Self::Medium,
            "textnormal" => Self::Nodecor,
            _ => Self::Code,
        }
    }

    fn apply(self, inlines: &mut Vec<Inline>) {
        if inlines.is_empty() {
            return;
        }
        match self {
            Self::Code => {
                let mut out = Inlines::default();
                code_inlines_into(inlines, &mut out);
                *inlines = out.0;
            }
            other => {
                let taken = std::mem::take(inlines);
                let wrapped = match other {
                    Self::Emph => Inline::Emph(taken),
                    Self::Strong => Inline::Strong(taken),
                    Self::Underline => Inline::Underline(taken),
                    Self::SmallCaps => Inline::SmallCaps(taken),
                    Self::SansSerif => {
                        Inline::span(Attr::new("", vec!["sans-serif".into_text()], vec![]), taken)
                    }
                    Self::Roman => {
                        Inline::span(Attr::new("", vec!["roman".into_text()], vec![]), taken)
                    }
                    Self::Upright => {
                        Inline::span(Attr::new("", vec!["upright".into_text()], vec![]), taken)
                    }
                    Self::Medium => {
                        Inline::span(Attr::new("", vec!["medium".into_text()], vec![]), taken)
                    }
                    Self::Nodecor | Self::Code => {
                        Inline::span(Attr::new("", vec!["nodecor".into_text()], vec![]), taken)
                    }
                };
                inlines.push(wrapped);
            }
        }
    }
}
