use super::*;

impl<'a, 'c> Cold<'_, 'a, 'c> {
    /// Handles a command that makes a block. Returns false for other commands.
    pub(super) fn block_command(&mut self, name: &str, blocks: &mut Vec<Block>) -> R<bool> {
        if name == "minisec" {
            self.bump();
            self.skip_word_spaces();
            self.star();
            let title = self.argument_inlines_untrimmed()?;
            self.heading(6, None, title, blocks)?;
            if let Some(Block::Header(b)) = blocks.last_mut() {
                b.1.classes.push("unlisted".into());
            }
            return Ok(true);
        }
        if let Some(unit) = SectionUnit::from_name(name) {
            self.bump();
            self.skip_overlay(true);
            self.skip_word_spaces();
            let star = self.star();
            self.skip_options()?;
            let title = self.argument_inlines_untrimmed()?;
            self.heading(
                unit.header_level() + self.level_offset,
                Some(Sectioning { unit, star }),
                title,
                blocks,
            )?;
            return Ok(true);
        }
        match name {
            "rule" => {
                self.bump();
                self.star();
                self.skip_options()?;
                for _ in 0..2 {
                    self.skip_spaces();
                    match self.peek_raw() {
                        Some(tok) if self.is_word(tok, "end") => {
                            return Err(self.error_at(tok, "unexpected \\end"));
                        }
                        Some(tok) if tok.kind() == Kind::Open => {
                            self.bump();
                            if !self.tokens_until_close_or_end().1 {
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
                blocks.push(Block::HorizontalRule);
                Ok(true)
            }
            "hypertarget" => {
                // Only take the block path when the body is a `{...}` group or missing;
                // an unbraced body like `\hypertarget{a} b` stays an inline Span.
                let has_block_body = {
                    let mut look = self.scan().skip(1).peekable();
                    if look
                        .peek()
                        .is_some_and(|tok| tok.kind() == Kind::Other('*'))
                    {
                        look.next();
                    }
                    while look.peek().is_some_and(|tok| {
                        matches!(tok.kind(), Kind::Space | Kind::Newline | Kind::Comment)
                    }) {
                        look.next();
                    }
                    if look.peek().is_some_and(|tok| tok.kind() == Kind::Open) {
                        look.next();
                        let mut depth = 1usize;
                        for tok in look.by_ref() {
                            match tok.kind() {
                                Kind::Open => depth += 1,
                                Kind::Close => {
                                    depth -= 1;
                                    if depth == 0 {
                                        break;
                                    }
                                }
                                _ => {}
                            }
                        }
                        while look.peek().is_some_and(|tok| {
                            matches!(
                                tok.kind(),
                                Kind::Space | Kind::Newline | Kind::Comment | Kind::Par
                            )
                        }) {
                            look.next();
                        }
                        look.peek().is_none_or(|tok| tok.kind() == Kind::Open)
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
            name if is_meta_command(name) => {
                self.bump();
                self.star();
                self.skip_options()?;
                let value = match name {
                    "author" => self.author_meta_value()?,
                    "title" => {
                        let tokens = self.argument_tokens().unwrap_or_default();
                        MetaValue::MetaInlines(self.inlines_of_untrimmed(tokens)?)
                    }
                    _ => {
                        let tokens = self.meta_argument_tokens()?;
                        MetaValue::MetaInlines(self.inlines_of_untrimmed(tokens)?)
                    }
                };
                self.append_meta(name, value);
                Ok(true)
            }
            "centerline" => {
                self.bump();
                self.star();
                self.skip_options()?;
                blocks.push(Block::Para(self.argument_inlines()?));
                Ok(true)
            }
            "caption" => {
                self.bump();
                self.star();
                let short = if self.bracket_gap().is_some_and(|(_, line_end)| line_end) {
                    None
                } else {
                    self.bracket_inlines_untrimmed()?
                };
                self.skip_blank();
                let long = self.argument_inlines_untrimmed()?;
                if let Some(float) = self.floats.last_mut() {
                    float.caption = Some((short, long));
                }
                self.skip_blank();
                let takes_label = self
                    .scan()
                    .next()
                    .is_some_and(|tok| self.is_word(tok, "label"))
                    && !self.starred_label_at(1);
                if takes_label {
                    self.bump();
                    self.star();
                    let label = self.argument_text()?;
                    if let Some(float) = self.floats.last_mut() {
                        float.label = Some(label);
                    }
                }
                Ok(true)
            }
            "label"
                if self.floats.last().is_some_and(|float| float.is_figure)
                    && !self.starred_label_at(1) =>
            {
                self.bump();
                self.star();
                let label = self.argument_text()?;
                if let Some(float) = self.floats.last_mut() {
                    float.label = Some(label);
                }
                Ok(true)
            }
            "item" | "raggedright" => {
                self.bump();
                self.skip_overlay(true);
                self.skip_word_spaces();
                self.star();
                if name == "item" {
                    self.skip_options()?;
                }
                Ok(true)
            }
            "bibliography" | "addbibresource" => {
                self.bump();
                self.star();
                self.skip_options()?;
                let names = self.argument_text()?;
                if names.is_empty() {
                    self.meta
                        .0
                        .entry("bibliography".into())
                        .or_insert_with(|| MetaValue::MetaList(Vec::new()));
                } else {
                    for entry in names.trim_end_matches(',').split(',').map(str::trim) {
                        let filename = if entry.is_empty() {
                            Text::new(".bib")
                        } else {
                            let path = std::path::Path::new(entry).with_extension("bib");
                            Text::new(path.to_string_lossy().as_ref())
                        };
                        let value = MetaValue::MetaInlines(vec![Inline::Str(filename)]);
                        self.meta
                            .0
                            .entry("bibliography".into())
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
            "epigraph" => {
                self.bump();
                let mut content = self.argument_blocks()?;
                content.extend(self.argument_blocks()?);
                blocks.push(Block::div(
                    Attr::new("", vec![name.into()], vec![]),
                    content,
                ));
                Ok(true)
            }
            "parbox" => {
                self.bump();
                self.star();
                self.skip_options()?;
                self.argument_tokens();
                self.as_ref().require_group_arg(false, true)?;
                blocks.extend(self.argument_blocks()?);
                Ok(true)
            }
            "write" if self.write_stream() => {
                self.start_record();
                self.bump();
                self.bump();
                self.argument_tokens();
                let raw = self.stop_record();
                if self.raw_tex() {
                    blocks.push(Block::raw_block(Format::new("latex"), raw));
                }
                Ok(true)
            }
            "hskip" | "kern" if self.raw_tex() && self.field.is_none() => {
                if name == "kern" && !self.has_tex_length_ahead(1, true) {
                    self.start_record();
                    let mut consumed = Vec::new();
                    self.unknown_command_tokens(&mut consumed);
                    let raw = self.stop_record();
                    if matches!(
                        self.peek_raw().map(|tok| tok.kind()),
                        Some(Kind::Par | Kind::Newline)
                    ) {
                        blocks.push(Block::raw_block(Format::new("latex"), raw));
                        return Ok(true);
                    }
                    self.unread(consumed);
                    return Ok(false);
                }
                let source = self
                    .bump()
                    .map(|token| self.tok_text_cow(&token))
                    .unwrap_or_default();
                let mut content = self.take_inlines();
                if let Err(err) = self.skip_dimension(name, &source, &mut content) {
                    self.recycle_inlines(content);
                    return Err(err);
                }
                if matches!(
                    self.scan()
                        .find(|tok| tok.kind() != Kind::Space)
                        .map(|tok| tok.kind()),
                    None | Some(Kind::Newline | Kind::Par)
                ) && let [Inline::RawInline(b)] = content.0.as_mut_slice()
                {
                    let (_, text) = &mut **b;
                    blocks.push(Block::raw_block(Format::new("latex"), std::mem::take(text)));
                    self.recycle_inlines(content);
                } else {
                    let read = self.inlines_into_trimmed(&mut content, Until::Paragraph);
                    let trimmed = self.finish_inlines_trimmed(content);
                    if !trimmed.is_empty() {
                        blocks.push(Block::Para(trimmed));
                    }
                    read?;
                }
                Ok(true)
            }
            "endinput" if !self.raw_tex() => {
                self.finished = true;
                Ok(true)
            }
            "subfile" if self.raw_tex() => {
                let raw = self.unknown_command_raw()?;
                blocks.push(Block::raw_block(Format::new("latex"), raw));
                Ok(true)
            }
            "subfile" => {
                let depth = self.next_depth();
                self.bump();
                self.skip_options()?;
                self.include_file(depth, true)?;
                Ok(true)
            }
            "include" if !self.raw_tex() => {
                let depth = self.next_depth();
                self.bump();
                self.star();
                self.skip_options()?;
                self.include_file(depth, false)?;
                Ok(true)
            }
            "newtheorem" | "theoremstyle" => {
                self.theorem_definition(name)?;
                Ok(true)
            }
            "lstinputlisting" => {
                self.bump();
                let options = self
                    .bracket_tokens()
                    .map_or_else(Text::default, |tokens| self.tokens_text(&tokens));
                let path = self.argument_text()?;
                let mut attr = code_attributes("lstlisting", &format!("[{options}]")).0;
                if attr.classes.is_empty()
                    && let Some(class) = listing_extension(&path)
                {
                    attr.classes.push(class.into());
                }
                let limit =
                    usize::try_from(self.context.limits.max_input_size).unwrap_or(usize::MAX);
                let text = self.file_contents.get(&path).cloned().or_else(|| {
                    self.context
                        .read_file_limited(&path, limit)
                        .ok()
                        .map(|bytes| Text::new(String::from_utf8_lossy(&bytes)))
                });
                if let Some(text) = text {
                    blocks.push(Block::code_block(
                        attr,
                        text.trim_end_matches(['\r', '\n']).into(),
                    ));
                } else {
                    let pos = self.position_of_next();
                    self.context
                        .report(LogMessage::CouldNotLoadIncludeFile(path, pos));
                }
                Ok(true)
            }
            "setmainlanguage" | "setdefaultlanguage" => {
                self.bump();
                self.caption_language()?;
                Ok(true)
            }
            "graphicspath" => {
                self.bump();
                self.expand()?;
                self.star();
                self.argument_tokens();
                Ok(true)
            }
            "addtocounter" => {
                self.start_record();
                self.bump();
                self.skip_word_spaces();
                self.star();
                self.argument_tokens();
                let check = self.as_ref().require_group_arg(true, false);
                if let Err(err) = check {
                    let _ = self.stop_record();
                    return Err(err);
                }
                self.argument_tokens();
                let raw = self.stop_record();
                if self.raw_tex() && !self.in_preamble {
                    blocks.push(Block::raw_block(Format::new("latex"), raw));
                }
                Ok(true)
            }
            "maketitle" | "bibliographystyle" | "listoffigures" | "listoftables" => {
                let raw = self.unknown_command_raw()?;
                if self.raw_tex() && (!self.in_preamble || name == "maketitle") {
                    blocks.push(Block::raw_block(Format::new("latex"), raw));
                } else if !self.raw_tex() && self.field.is_none() && self.context.records_info() {
                    let pos = self.position_of_next();
                    self.context.report(LogMessage::SkippedContent(raw, pos));
                }
                Ok(true)
            }
            "usepackage" => {
                if self.raw_tex() {
                    let raw = self.unknown_command_raw()?;
                    if !self.in_preamble {
                        blocks.push(Block::raw_block(Format::new("latex"), raw));
                    }
                    return Ok(true);
                }
                let depth = self.next_depth();
                self.bump();
                self.star();
                self.skip_options()?;
                let packages = self.argument_text()?;
                if self.field.is_none() {
                    let mut all_tokens = Vec::new();
                    let lhs = self.extensions.contains(Extension::LiterateHaskell);
                    for pkg in packages.split(',').map(str::trim).filter(|p| !p.is_empty()) {
                        let mut path = Text::new(pkg);
                        if !pkg.ends_with(".sty") {
                            path.push_str(".sty");
                        }
                        let remaining = self.max_input_bytes.saturating_sub(self.included_bytes);
                        if let Ok(bytes) = self.context.read_file_limited(&path, remaining) {
                            self.included_bytes = self
                                .included_bytes
                                .checked_add(bytes.len())
                                .filter(|&total| total <= self.max_input_bytes)
                                .ok_or(Stop::InputLimit)?;
                            let text = String::from_utf8_lossy(&bytes).replace('\r', "");
                            let mut temp_pool = TextPool::with_max_bytes(self.max_input_bytes);
                            let mut tokens = tokenize_for_include(&text, &mut temp_pool, lhs)?;
                            self.pool
                                .commit_source_tokens(&text, &temp_pool, &mut tokens)?;
                            all_tokens.extend(tokens);
                        }
                    }
                    if !all_tokens.is_empty() {
                        self.push_tokens("usepackage", depth, all_tokens)?;
                    }
                }
                Ok(true)
            }
            "include" => {
                let raw = self.unknown_command_raw()?;
                if self.raw_tex() && !self.in_preamble {
                    blocks.push(Block::raw_block(Format::new("latex"), raw));
                }
                Ok(true)
            }
            "documentclass" => {
                self.unknown_command_raw()?;
                if !self.in_preamble {
                    self.preamble(blocks)?;
                }
                Ok(true)
            }
            "textcolor" | "colorbox" if self.color_holds_block() => {
                self.bump();
                let attr = self.color_attributes(name)?;
                blocks.push(Block::div(attr, self.argument_blocks()?));
                Ok(true)
            }
            "blockquote" | "blockcquote" | "foreignblockquote" => {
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
                    ))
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
            "DeclareTitlecaseExclusions" => {
                self.bump();
                self.titlecase_exclusions = self
                    .argument_text()?
                    .split(',')
                    .map(|word| Text::from(word.trim().to_lowercase()))
                    .collect();
                Ok(true)
            }
            "ExplSyntaxOn" | "ExplSyntaxOff" if !self.raw_tex() => {
                self.bump();
                self.skip_spaces();
                Ok(true)
            }
            _ if self.is_active_definition(name) => {
                if let Some(tok) = self.bump() {
                    let origin = self.tok_origin(&tok);
                    self.definition(name, origin)?;
                }
                Ok(true)
            }
            _ if is_definition(name) => {
                let raw = self.definition_raw();
                blocks.push(Block::raw_block(Format::new("latex"), raw));
                Ok(true)
            }
            _ if is_latex_unknown_command(name, self.native_features)
                && !self.is_active_definition(name) =>
            {
                let need_raw =
                    self.raw_tex() || (self.field.is_none() && self.context.records_info());
                if need_raw {
                    self.start_record();
                }
                let mut consumed = Vec::new();
                self.unknown_command_tokens(&mut consumed);
                let raw = need_raw.then(|| self.stop_record());
                let alone = matches!(
                    self.peek_raw().map(|tok| tok.kind()),
                    Some(Kind::Par | Kind::Newline)
                );
                if alone {
                    if let Some(raw) = raw {
                        if self.raw_tex() {
                            let raw = if consumed
                                .iter()
                                .skip(1)
                                .any(|tok| self.expands_raw_token(tok))
                            {
                                let expanded = self.expand_tokens(consumed)?;
                                self.tokens_text(&expanded)
                            } else {
                                raw
                            };
                            blocks.push(Block::raw_block(Format::new("latex"), raw));
                        } else if self.field.is_none() && self.context.records_info() {
                            let pos = self.position_of_next();
                            self.context.report(LogMessage::SkippedContent(raw, pos));
                        }
                    }
                    return Ok(true);
                }
                self.unread(consumed);
                Ok(false)
            }
            _ => Ok(false),
        }
    }

    fn author_meta_value(&mut self) -> R<MetaValue> {
        self.skip_spaces();
        if !self.peek_raw().is_some_and(|tok| tok.kind() == Kind::Open) {
            let tokens = self.argument_tokens().unwrap_or_default();
            if tokens.is_empty() {
                return Ok(MetaValue::MetaList(Vec::new()));
            }
            return Ok(MetaValue::MetaList(vec![MetaValue::MetaInlines(
                self.inlines_of(tokens)?,
            )]));
        }
        self.bump();
        let mut tokens = Vec::new();
        let mut close_tok = None;
        let mut depth = 0usize;
        while let Some(tok) = self.bump() {
            match tok.kind() {
                Kind::Open => {
                    depth += 1;
                    tokens.push(tok);
                }
                Kind::Close if depth == 0 => {
                    close_tok = Some(tok);
                    break;
                }
                Kind::Close => {
                    depth -= 1;
                    tokens.push(tok);
                }
                _ => tokens.push(tok),
            }
        }
        if tokens.is_empty() {
            return Ok(MetaValue::MetaList(Vec::new()));
        }
        let mut parts: Vec<Vec<Tok>> = vec![Vec::new()];
        let mut brace_depth = 0usize;
        let mut after_and = false;
        let mut idx = 0usize;
        while idx < tokens.len() {
            let tok = tokens[idx];
            if after_and && matches!(tok.kind(), Kind::Space | Kind::Newline | Kind::Comment) {
                idx += 1;
                continue;
            }
            if tok.is_word("and", self.input, &self.pool) {
                let trailing_space = tokens
                    .get(idx + 1)
                    .is_some_and(|next| next.kind() == Kind::Space);
                let msg = if trailing_space {
                    "unexpected \\and "
                } else {
                    "unexpected \\and"
                };
                if brace_depth > 0 || after_and || parts.last().is_some_and(Vec::is_empty) {
                    return Err(self.error_at(&tok, msg));
                }
                parts.push(Vec::new());
                after_and = true;
                idx += 1;
                continue;
            }
            after_and = false;
            match tok.kind() {
                Kind::Open => brace_depth += 1,
                Kind::Close => brace_depth = brace_depth.saturating_sub(1),
                _ => {}
            }
            if let Some(part) = parts.last_mut() {
                part.push(tok);
            }
            idx += 1;
        }
        if after_and {
            if let Some(tok) = close_tok {
                return Err(self.error_at(&tok, "unexpected }"));
            }
            self.ends_inside("unexpected end of input")?;
        }
        let mut authors = Vec::with_capacity(parts.len());
        for part in parts {
            authors.push(MetaValue::MetaInlines(self.inlines_of(part)?));
        }
        Ok(MetaValue::MetaList(authors))
    }

    pub(super) fn append_meta(&mut self, name: &str, value: MetaValue) {
        use std::collections::btree_map::Entry;
        match self.meta.0.entry(name.into()) {
            Entry::Vacant(entry) => {
                entry.insert(value);
            }
            Entry::Occupied(mut entry) => match entry.get_mut() {
                MetaValue::MetaList(values) => match value {
                    MetaValue::MetaList(more) => values.extend(more),
                    value => values.push(value),
                },
                current => {
                    let previous = std::mem::replace(current, MetaValue::MetaList(Vec::new()));
                    *current = MetaValue::MetaList(vec![previous, value]);
                }
            },
        }
    }

    fn heading(
        &mut self,
        level: i64,
        section: Option<Sectioning>,
        title: Vec<Inline>,
        blocks: &mut Vec<Block>,
    ) -> R<()> {
        let mut attr = Attr::default();
        if section.is_none_or(|section| section.star) {
            attr.classes.push("unnumbered".into());
        }
        let number = section.and_then(|section| self.sections.count(section));
        self.skip_blank();
        if self
            .peek_raw()
            .is_some_and(|tok| self.is_word(tok, "label"))
        {
            self.bump();
            attr.id = self.argument_text()?;
            self.identifiers.register(&attr.id);
            if let Some(number) = number {
                self.section_numbers.push((attr.id.clone(), number));
            }
        }
        if attr.id.is_empty() && self.extensions.contains(Extension::AutoIdentifiers) {
            let exts = self.extensions;
            attr.id = self.identifiers.unique(&auto_identifier(&title, exts));
        }
        blocks.push(Block::header(level, attr, title));
        Ok(())
    }

    pub(super) fn include_file(&mut self, depth: u32, subfile: bool) -> R<()> {
        let argument = self.argument_text_with(false, |tok| tok.kind() != Kind::Comment)?;
        if self.field.is_some() {
            return Ok(());
        }
        let name = argument.trim();
        let pos = self.position_of_next();
        let path = if std::path::Path::new(name).extension().is_some() {
            Text::new(name)
        } else {
            let mut p = Text::new(name);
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
        )?;
        if subfile
            && let Some(begin) = tokens.iter().enumerate().find_map(|(index, tok)| {
                tok.is_word("begin", &text, &temp_pool)
                    .then(|| after_document(&tokens[index + 1..], &text, &temp_pool))
                    .flatten()
                    .map(|length| index + 1 + length)
            })
        {
            let end = tokens[begin..]
                .iter()
                .rposition(|tok| tok.is_word("end", &text, &temp_pool))
                .filter(|&index| {
                    after_document(&tokens[begin + index + 1..], &text, &temp_pool).is_some()
                })
                .map_or(tokens.len(), |index| begin + index);
            tokens.truncate(end);
            tokens.drain(..begin);
        }
        self.pool
            .commit_source_tokens(&text, &temp_pool, &mut tokens)?;
        if tokens.last().is_some_and(|tok| tok.kind() == Kind::Newline) {
            let merge = {
                let mut look = self.scan().peekable();
                let mut spaces = 0usize;
                while look.peek().is_some_and(|tok| tok.kind() == Kind::Space) {
                    look.next();
                    spaces += 1;
                }
                look.peek()
                    .is_some_and(|tok| tok.kind() == Kind::Newline)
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
        self.push_tokens(&path, depth, tokens)
    }

    /// The preamble after `\documentclass`: definitions and metadata count,
    /// other content does not.
    fn preamble(&mut self, blocks: &mut Vec<Block>) -> R<()> {
        let outer = std::mem::replace(&mut self.in_preamble, true);
        let preamble = self.preamble_items(blocks);
        self.in_preamble = outer;
        preamble
    }

    fn preamble_items(&mut self, blocks: &mut Vec<Block>) -> R<()> {
        let mut rounds = Rounds::default();
        loop {
            self.round(&mut rounds)?;
            let Some(kind) = self.peek_kind()? else {
                if self.group_level > 0 {
                    return self
                        .ends_inside("unexpected end of input\nexpecting \\begin{document}");
                }
                return Ok(());
            };
            if kind == Kind::Word {
                let name = self
                    .peek_raw()
                    .and_then(|tok| self.tok_word_cow(tok))
                    .unwrap_or_default();
                if name == "begin" && self.environment_name_ahead().as_deref() == Some("document") {
                    return Ok(());
                }
                let mut ignored = Vec::new();
                if is_definition(&name) && !self.is_active_definition(&name) {
                    blocks.push(Block::raw_block(
                        Format::new("latex"),
                        self.definition_raw(),
                    ));
                    continue;
                }
                if name == "begin"
                    && let Some(environment) = self.environment_name_ahead()
                    && environment_class(&environment, false, self.native_features).kind
                        == EnvironmentKind::FileContents
                {
                    self.known_environment(
                        &environment,
                        EnvironmentKind::FileContents,
                        &mut ignored,
                        false,
                    )?;
                    continue;
                }
                if self.block_command(&name, &mut ignored)? {
                    continue;
                }
            }
            self.nested(|parser| parser.inline(&mut Inlines::default(), Until::Paragraph))?;
        }
    }

    /// Wraps the rest of the group in an element, for a declaration such as `\bf`.
    pub(super) fn declaration(
        &mut self,
        until: Until,
        out: &mut Inlines,
        wrap: impl FnOnce(Vec<Inline>) -> Inline,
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
    weavon_ast::Text::new(text)
}

impl Cold<'_, '_, '_> {
    /// Pandoc reads the argument after spaces, comments, line ends and blank
    /// lines, as one group or one token. It stops at the end of the input and
    /// at a blank line in the group.
    fn meta_argument_tokens(&mut self) -> R<Vec<Tok>> {
        let mut line_ends = 0;
        while let Some(tok) = self.peek_raw().filter(|tok| {
            matches!(
                tok.kind(),
                Kind::Space | Kind::Newline | Kind::Comment | Kind::Par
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
        let tokens = self.argument_tokens().unwrap_or_default();
        if let Some(blank) = tokens.iter().find(|tok| tok.kind() == Kind::Par) {
            // Pandoc stops at the line after the first blank line.
            let (line, _) = self.tok_position(blank);
            self.stop_at(line + 2, 1, "unexpected ()")?;
        }
        Ok(tokens)
    }
}
