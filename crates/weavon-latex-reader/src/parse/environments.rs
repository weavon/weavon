use super::enumerate::{Counter, list_label};
use super::*;
use weavon_ast::slicing::EditExt as _;
use weavon_ast::slicing::SliceExt as _;
use weavon_core::shared::{IntoText, text_from};

impl<'a, 'c> Cold<'_, 'a, 'c> {
    /// The tokens up to the `\end{NAME}` that closes the environment, which
    /// it consumes, and false when the input ends before that `\end`.
    pub(super) fn environment_body_tokens(&mut self, name: &str) -> R<(Vec<Tok>, bool)> {
        let (body, end) = self.environment_body_and_end(name)?;
        Ok((body, end.is_some()))
    }

    /// The tokens up to the `\end{NAME}` that closes the environment, which
    /// it consumes, and the origin of that `\end`. No origin when the input
    /// ends before the `\end`.
    pub(super) fn environment_body_and_end(&mut self, name: &str) -> R<(Vec<Tok>, Option<Origin>)> {
        let mut nesting = 0usize;
        let mut body = Vec::new();
        let mut rounds = Rounds::default();
        while let Some(&tok) = self.peek_raw() {
            self.round(&mut rounds)?;
            let begins = self.is_word(&tok, "begin");
            let ends = self.is_word(&tok, "end");
            if begins || ends {
                let ahead = self.environment_name_ahead_cow();
                if ahead.as_deref() == Some(name) {
                    if ends && nesting == 0 {
                        let origin = self.tok_origin(&tok);
                        self.bump();
                        self.skip_argument_tokens();
                        return Ok((body, Some(origin)));
                    }
                    if begins {
                        nesting += 1;
                    } else {
                        nesting -= 1;
                    }
                }
            }
            if let Some(tok) = self.bump() {
                body.push(tok);
            }
        }
        Ok((body, None))
    }

    /// The tokens of a math environment up to its `\end{NAME}`, which it
    /// consumes, and false when the input ends before that `\end`. Macros
    /// expand, also into the `\end`, as in Pandoc. In the compat mode without
    /// `raw_tex`, the first `\end{NAME}` ends the environment, as in Pandoc.
    fn math_body_tokens(&mut self, name: &str) -> R<(Vec<Tok>, bool)> {
        let first_end = !self.native_features && !self.raw_tex();
        let mut nesting = 0usize;
        let mut body = Vec::new();
        let mut rounds = Rounds::default();
        while let Some(kind) = self.peek_kind()? {
            self.round(&mut rounds)?;
            if kind == Kind::Word
                && let Some(word) = self.peek_raw().and_then(|tok| self.tok_word(tok))
                && (word == "begin" || word == "end")
                && self.environment_name_ahead_cow().as_deref() == Some(name)
            {
                if word == "end" && (nesting == 0 || first_end) {
                    self.bump();
                    self.skip_argument_tokens();
                    return Ok((body, true));
                }
                if word == "begin" {
                    nesting += 1;
                } else {
                    nesting -= 1;
                }
            }
            if let Some(tok) = self.bump() {
                body.push(tok);
            }
        }
        Ok((body, false))
    }

    /// An environment. For a list, a table and an environment that Pandoc
    /// does not know, a parse error inside does not stop the document, as
    /// in Pandoc. The reader then uses the next rule of a chain. Without
    /// `raw_tex`, that rule reads a table, or a list in the compat mode, as an
    /// unknown environment. The last rule reads the source text as raw TeX,
    /// which only `raw_tex` keeps.
    pub(super) fn environment(
        &mut self,
        name: &str,
        class: Environment,
        blocks: &mut Vec<Block>,
    ) -> R<()> {
        let raw_tex = self.raw_tex();
        if raw_tex
            && matches!(
                class.policy,
                EnvironmentPolicy::Raw | EnvironmentPolicy::RawRetry
            )
        {
            return self.raw_environment(name, blocks);
        }
        if !matches!(
            class.policy,
            EnvironmentPolicy::Retry | EnvironmentPolicy::RawRetry
        ) {
            let Some(snapshot) = self.snapshot() else {
                return self.known_environment(name, class.kind, blocks);
            };
            let prev_len = blocks.len();
            match self.known_environment_tracked(name, class.kind, blocks) {
                (Err(Stop::Unexpected(message)), true) if message != NO_LIST => {
                    blocks.truncate(prev_len);
                    self.restore(snapshot);
                    return self.raw_fallback(name, blocks);
                }
                (result, _) => return result,
            }
        }
        let mut start = self.snapshot();
        let position = start.as_ref().and_then(|s| s.source_position);
        let has_div_rule = !raw_tex
            && match class.kind {
                EnvironmentKind::Tabular => position.is_some(),
                EnvironmentKind::List => !self.in_list && !self.native_features,
                _ => false,
            }
            && start.is_some();
        self.div_rule.is_next = has_div_rule;
        let has_failed = position.is_some_and(|at| self.div_rule.failed.get(at).is_some());
        if !has_failed || plain_scans() {
            let snapshot = if has_div_rule {
                start.clone()
            } else {
                start.take()
            };
            let Some(snapshot) = snapshot else {
                return self.known_environment(name, class.kind, blocks);
            };
            let prev_len = blocks.len();
            match self.scope(|parser| parser.known_environment(name, class.kind, blocks)) {
                Ok(()) => return Ok(()),
                Err(Stop::Unexpected(_)) => {
                    blocks.truncate(prev_len);
                    self.restore(snapshot);
                }
                Err(other) => {
                    blocks.truncate(prev_len);
                    return Err(other);
                }
            }
            if matches!(class.kind, EnvironmentKind::Tabular | EnvironmentKind::List)
                && let Some(position) = position
            {
                self.div_rule.failed.insert(position, ());
            }
        }
        if has_div_rule && let Some(snapshot) = start {
            let prev_len = blocks.len();
            let outer = self.body.take();
            let result = self.div_environment(name, blocks);
            self.body = outer;
            match result {
                Ok(()) => return Ok(()),
                Err(Stop::Unexpected(_)) => {
                    blocks.truncate(prev_len);
                    self.restore(snapshot);
                }
                Err(other) => {
                    blocks.truncate(prev_len);
                    return Err(other);
                }
            }
        }
        self.raw_fallback(name, blocks)
    }

    /// The source text of an environment as a `RawBlock`.
    pub(super) fn raw_environment(&mut self, name: &str, blocks: &mut Vec<Block>) -> R<()> {
        self.start_record();
        self.bump();
        self.argument_tokens();
        // Pandoc keeps the text after macro expansion.
        let closed = self.math_body_tokens(name);
        let raw = self.stop_record();
        let (_, closed) = closed?;
        if !closed {
            self.unclosed(name)?;
        }
        blocks.push(Block::raw_block(Format::new("latex"), raw));
        Ok(())
    }

    pub(super) fn classify_environment(&self, name: &str) -> Environment {
        let class = environment_class(
            name,
            self.extensions.contains(Extension::LiterateHaskell),
            self.native_features,
        );
        if class.kind != EnvironmentKind::Math && self.theorems.contains(name) {
            Environment::new(EnvironmentKind::Theorem, EnvironmentPolicy::Semantic)
        } else {
            class
        }
    }

    pub(super) fn known_environment(
        &mut self,
        name: &str,
        kind: EnvironmentKind,
        blocks: &mut Vec<Block>,
    ) -> R<()> {
        self.known_environment_tracked(name, kind, blocks).0
    }

    /// An environment, and true when its body failed before its first
    /// element was complete. See [`Body`].
    fn known_environment_tracked(
        &mut self,
        name: &str,
        kind: EnvironmentKind,
        blocks: &mut Vec<Block>,
    ) -> (R<()>, bool) {
        self.bump();
        self.skip_argument_tokens();
        let body = Body {
            bumps: self.bumps,
            depth: self.depth,
            committed: false,
            figure: kind == EnvironmentKind::Figure && name != "subfigure",
        };
        let outer = self.body.replace(body);
        let result = self.environment_content(name, kind, blocks);
        let body = std::mem::replace(&mut self.body, outer);
        let failed_first = result.is_err() && body.is_some_and(|body| !body.committed);
        (result, failed_first)
    }

    fn environment_content(
        &mut self,
        name: &str,
        kind: EnvironmentKind,
        blocks: &mut Vec<Block>,
    ) -> R<()> {
        match kind {
            EnvironmentKind::Theorem => return self.theorem(name, blocks),
            EnvironmentKind::Language(language) => {
                blocks.push(Block::div(
                    language_attr(language),
                    self.blocks(End::Environment(name))?,
                ));
            }
            EnvironmentKind::Direction(dir) => {
                blocks.push(Block::div(
                    dir_attr(dir),
                    self.blocks(End::Environment(name))?,
                ));
            }
            EnvironmentKind::Document => {
                blocks.extend(self.blocks(End::Environment(name))?);
                if self.peek_raw().is_none() {
                    self.unclosed(name)?;
                }
                self.finished = true;
                return Ok(());
            }
            EnvironmentKind::List => return self.list_environment(name, blocks),
            EnvironmentKind::Quote => {
                blocks.push(Block::BlockQuote(self.blocks(End::Environment(name))?));
            }
            EnvironmentKind::FileContents => self.store_file_contents(),
            // Pandoc reads this as an unknown environment when no `]` ends
            // the option.
            EnvironmentKind::Figure
                if name != "subfigure"
                    && self.option_is_closed() == Some(false)
                    && !self.native_features =>
            {
                if self.raw_tex() {
                    return Err(self.unexpected_word());
                }
                return self.unknown_environment(name, blocks);
            }
            EnvironmentKind::Verbatim => {
                if let Some(block) = self.verbatim(name) {
                    blocks.push(block);
                }
            }
            EnvironmentKind::Figure => blocks.push(self.figure(name)?),
            EnvironmentKind::Tikz => {
                let (_, closed) = self.environment_body_tokens(name)?;
                if !closed {
                    self.unclosed(name)?;
                }
                return Ok(());
            }
            EnvironmentKind::Table => blocks.extend(self.table_float(name)?),
            EnvironmentKind::Tabular => return self.tabular_environment(name, blocks),
            EnvironmentKind::Div | EnvironmentKind::Math => return self.div_body(name, blocks),
            EnvironmentKind::ObeyLines => {
                let mut content = self.blocks(End::Environment(name))?;
                walk_inlines_mut(&mut content, |inline| {
                    if *inline == Inline::SoftBreak {
                        *inline = Inline::LineBreak;
                    }
                });
                blocks.extend(content);
            }
            EnvironmentKind::Abstract => {
                let content = MetaValue::MetaBlocks(self.blocks(End::Environment(name))?);
                if self.cell_copies > 0 {
                    self.append_meta("abstract", content.clone());
                }
                self.append_meta("abstract", content);
            }
            EnvironmentKind::Proof => blocks.push(self.proof(name)?),
            EnvironmentKind::Sloppy => blocks.extend(self.blocks(End::Environment(name))?),
            EnvironmentKind::OtherLanguage => {
                // Pandoc reads the language only from an option or a group
                // directly after the name. Otherwise the environment is an
                // unknown one. After an option, a missing group stops the
                // document.
                match self.peek_raw().map(|tok| tok.kind()) {
                    Some(Kind::Open) => {}
                    Some(Kind::Other('[')) if self.option_is_closed() == Some(true) => {
                        self.skip_options()?;
                        self.commit_body();
                        self.skip_blank();
                        if !self
                            .peek_raw()
                            .is_some_and(|tok| tok.tag() == KindTag::Open)
                        {
                            return Err(self.unexpected_word());
                        }
                    }
                    _ if self.raw_tex() => return Err(self.unexpected()),
                    _ => return self.unknown_environment(name, blocks),
                }
                let language = babel_language(&self.argument_text()?, self.native_features);
                let content = self.blocks(End::Environment(name))?;
                if let Some(language) = language {
                    blocks.push(Block::div(language_attr(language), content));
                } else {
                    blocks.extend(content);
                }
            }
            EnvironmentKind::Alltt => {
                let mut content = self.blocks(End::Environment(name))?;
                walk_inlines_mut(&mut content, |inline| {
                    let replacement = match inline {
                        Inline::Str(text) => Inline::code(Attr::default(), std::mem::take(text)),
                        Inline::Space => {
                            Inline::raw_inline(Format::new("latex"), "\\ ".into_text())
                        }
                        Inline::SoftBreak => Inline::LineBreak,
                        _ => return,
                    };
                    *inline = replacement;
                });
                blocks.extend(content);
            }
        }
        self.close_environment(name)
    }

    fn list_environment(&mut self, name: &str, blocks: &mut Vec<Block>) -> R<()> {
        let in_list = std::mem::replace(&mut self.in_list, true);
        let list = self.list(name, in_list, blocks);
        self.in_list = in_list;
        match list {
            Ok(Block::Div(..)) if self.raw_tex() => {
                return Err(Stop::Unexpected(NO_LIST.into_text()));
            }
            Ok(list) => blocks.push(list),
            Err(Stop::NestedDocument) => {
                let (_, closed) = self.environment_body_tokens(name)?;
                if !closed {
                    self.unclosed(name)?;
                }
                return Ok(());
            }
            Err(other) => return Err(other),
        }
        self.close_environment(name)
    }

    /// An environment read as a `Div` with its name as the class, from its
    /// `\begin`.
    fn proof(&mut self, name: &str) -> R<Block> {
        let mut heading = Inlines(
            self.before_group(|parser| parser.bracket_inlines())?
                .unwrap_or_else(|| vec![Inline::Str("Proof".into_text())]),
        );
        heading.push_str(".");
        let mut content = self.blocks(End::Environment(name))?;
        let mut intro = vec![Inline::Emph(heading.0)];
        if let Some(Block::Para(first)) = content.first_mut() {
            if !first.is_empty() {
                intro.push(Inline::Space);
            }
            intro.append(first);
            *first = intro;
        } else {
            content.insert_at(0, Block::Para(intro));
        }
        let qed = Inline::Str("\u{a0}◻".into_text());
        if let Some(Block::Para(last)) = content.last_mut() {
            last.push(qed);
        } else {
            content.push(Block::Para(vec![qed]));
        }
        Ok(Block::div(
            Attr::new("", vec![name.into_text()], vec![]),
            content,
        ))
    }

    fn div_environment(&mut self, name: &str, blocks: &mut Vec<Block>) -> R<()> {
        self.bump();
        self.skip_argument_tokens();
        self.div_body(name, blocks)
    }

    /// An environment of a known name that Pandoc reads as one that it does
    /// not know. A failure in its body then does not stop the document.
    fn unknown_environment(&mut self, name: &str, blocks: &mut Vec<Block>) -> R<()> {
        let result = self.div_body(name, blocks);
        if let Some(body) = &mut self.body {
            body.committed = false;
        }
        result
    }

    pub(super) fn div_body(&mut self, name: &str, blocks: &mut Vec<Block>) -> R<()> {
        if name == "minipage" {
            let comments = self
                .ahead()
                .take_while(|tok| {
                    matches!(
                        tok.tag(),
                        KindTag::Space | KindTag::Comment | KindTag::Newline
                    )
                })
                .filter(|tok| tok.tag() == KindTag::Comment)
                .count();
            if comments < 2 {
                if self.bracket_gap().is_some() {
                    self.skip_options()?;
                    self.skip_blank();
                } else {
                    self.skip_spaces();
                }
                if self
                    .peek_raw()
                    .is_some_and(|tok| tok.tag() == KindTag::Open)
                {
                    self.argument_tokens();
                }
            }
        } else if name != "center" {
            self.skip_options()?;
        }
        let content = self.blocks(End::Environment(name))?;
        blocks.push(Block::div(
            Attr::new("", vec![text_from(name)], vec![]),
            content,
        ));
        self.close_environment(name)
    }

    pub(super) fn close_environment(&mut self, name: &str) -> R<()> {
        if self.peek_raw().is_none() {
            self.unclosed(name)?;
        }
        self.end_environment();
        Ok(())
    }

    /// The error of Pandoc for an environment that the input ends inside.
    /// Pandoc gives it at column 2 of the line after the input. A rule that
    /// reads a copy of tokens, such as a title, has no such error: its
    /// copy ends before the input does.
    pub(super) fn unclosed(&self, name: &str) -> R<()> {
        self.ends_inside(&format!(
            "unexpected end of input\nexpecting \\end{{{name}}}"
        ))
    }

    /// A list. In Pandoc, a description item without a term, content before the
    /// first item of `description`, or an option of `description` makes a `Div`
    /// with the class of the environment, without the terms. In a list, Pandoc
    /// has no `Div` with items, so this rule fails there. In the native
    /// mode, a `description` with items is a `Div` only when no item has a term.
    /// For a definition list, `before` gets the content before the first item. A
    /// list without items is a list only when nothing stands before its end. For
    /// `itemize` and `description`, not even a space can stand there.
    /// `enumerate` permits its option, spaces and a counter command of an `enum`
    /// counter.
    fn list(&mut self, name: &str, in_list: bool, before: &mut Vec<Block>) -> R<Block> {
        let mut attributes = ListAttributes {
            start: 1,
            style: ListNumberStyle::DefaultStyle,
            delim: ListNumberDelim::DefaultDelim,
        };
        let opened = self.bumps;
        self.skip_spaces();
        if name == "enumerate"
            && self
                .ahead()
                .find(|tok| {
                    !matches!(
                        tok.tag(),
                        KindTag::Par | KindTag::Space | KindTag::Newline | KindTag::Comment
                    )
                })
                .is_some_and(|tok| tok.is_other('['))
        {
            self.skip_blank();
        }
        let is_description = name == "description";
        let has_div_rule = self.div_rule.is_next;
        let pandoc_rules = !self.native_features;
        let mut valid = name != "enumerate" || self.option_is_closed() != Some(false);
        let option = self.bracket_tokens()?;
        match &option {
            Some(_) if is_description => valid = !pandoc_rules,
            Some(label) => {
                (attributes.style, attributes.delim) = list_label(&self.tokens_text(label));
            }
            None => {}
        }
        while self.at_item_gap(is_description) {
            self.bump();
        }
        let mut bare = self.bumps == opened;
        if name == "enumerate" {
            match self.counter_start()? {
                Counter::Absent => bare = true,
                Counter::Enum(start) => {
                    bare = true;
                    if let Some(start) = start {
                        attributes.start = start;
                    }
                }
                Counter::Other => bare = false,
            }
        }
        let counted = self.bumps;
        let mut items = Vec::new();
        let mut terms = Vec::new();
        let mut has_term = false;
        let mut lead = Vec::new();
        let mut rounds = Rounds::default();
        loop {
            self.round(&mut rounds)?;
            let keeps_par = is_description && items.is_empty();
            while self.at_item_gap(keeps_par) {
                self.bump();
            }
            let Some(kind) = self.peek_kind()? else {
                break;
            };
            if self.at_item_gap(keeps_par) {
                continue;
            }
            let next_word = if kind == Kind::Word {
                self.peek_raw().and_then(|tok| self.tok_word(tok))
            } else {
                None
            };
            if next_word != Some("item") {
                if next_word == Some("end") {
                    let end = self.environment_name_ahead();
                    if pandoc_rules && end.as_deref() != Some(name) {
                        return Err(Stop::Unexpected(NO_LIST.into_text()));
                    }
                    break;
                }
                valid &= !(pandoc_rules && is_description && items.is_empty());
                self.in_list = valid || in_list;
                let start = self.bumps;
                let blocks = self.blocks(End::Item(name))?;
                if items.is_empty() {
                    lead.extend(blocks);
                }
                if self.bumps == start {
                    self.bump();
                }
                continue;
            }
            self.bump();
            self.skip_overlay(true);
            self.skip_word_spaces();
            let term = if is_description {
                match self.bracket_tokens()? {
                    Some(tokens) => Some(self.option_inlines_of(tokens)?),
                    None => None,
                }
            } else {
                self.scope(|parser| parser.bracket_inlines())?
            };
            has_term |= term.is_some();
            if pandoc_rules {
                let has_list_content = in_list || valid && !items.is_empty() && has_div_rule;
                valid &= !is_description || term.is_some();
                if has_list_content && !valid {
                    return Err(Stop::Unexpected(NO_LIST.into_text()));
                }
            }
            self.in_list = valid;
            if !is_description {
                self.skip_options()?;
            }
            let content = self.blocks(End::Item(name))?;
            if is_description {
                terms.push(term.unwrap_or_default());
            }
            items.push(content);
        }
        if items.is_empty() && bare && self.bumps == counted {
            return Ok(match name {
                "itemize" => Block::BulletList(items),
                "enumerate" => Block::ordered_list(attributes, items),
                _ => Block::DefinitionList(Vec::new()),
            });
        }
        valid &= pandoc_rules || !is_description || has_term;
        if items.is_empty() || !valid {
            if valid && has_div_rule {
                return Err(Stop::Unexpected(NO_LIST.into_text()));
            }
            let mut content = lead;
            content.extend(items.into_iter().flatten());
            return Ok(Block::div(
                Attr::new("", vec![text_from(name)], vec![]),
                content,
            ));
        }
        Ok(match name {
            "itemize" => Block::BulletList(items),
            "enumerate" => Block::ordered_list(attributes, items),
            _ => {
                lead.retain(
                    |block| !matches!(block, Block::RawBlock(raw) if raw.1.trim() == "\\tightlist"),
                );
                before.append(&mut lead);
                Block::DefinitionList(
                    terms
                        .into_iter()
                        .zip(items)
                        .map(|(term, content)| (term, vec![content]))
                        .collect(),
                )
            }
        })
    }

    /// With `keeps_par`, the word `\par` is content, as for Pandoc before the
    /// first item of `description`.
    fn at_item_gap(&self, keeps_par: bool) -> bool {
        self.peek_raw().is_some_and(|tok| match tok.tag() {
            KindTag::Space | KindTag::Newline | KindTag::Comment => true,
            KindTag::Par => !keeps_par || self.tok_text(tok) != "\\par",
            _ => false,
        })
    }

    /// A block environment inside inline content: its paragraphs become inlines.
    pub(super) fn block_environment_in_inlines(
        &mut self,
        source: &str,
        name: &str,
        class: Environment,
        out: &mut Inlines,
    ) -> R<()> {
        let mut begin = vec![self.synthetic(Kind::Word, source)?];
        begin.push(self.synthetic(Kind::Open, "{")?);
        begin.extend(self.tokenize(name, false)?);
        begin.push(self.synthetic(Kind::Close, "}")?);
        self.pending.extend(begin.into_iter().rev());
        let mut blocks = Vec::new();
        self.group(|parser| parser.environment(name, class, &mut blocks))?;
        for block in blocks {
            if let Block::Para(inlines) | Block::Plain(inlines) = block {
                out.push(Inline::Space);
                out.append(Inlines(inlines));
            }
        }
        Ok(())
    }

    pub(super) fn inline_environment(&mut self, name: &str, out: &mut Inlines) -> R<()> {
        let (body, closed) = self.math_body_tokens(name)?;
        if !closed {
            self.unclosed(name)?;
        }
        let text = self.tokens_text_checked(&body)?;
        // Pandoc keeps the leading spaces of a body, except in `displaymath`.
        let text = if name == "displaymath" {
            text.trim()
        } else {
            text.trim_start_matches('\n').trim_end()
        };
        let math = weavon_ast::match_name! { name,
            "math" => Inline::Math(MathType::InlineMath, text_from(text)),
            "displaymath" | "subequations" => Inline::Math(MathType::DisplayMath, text_from(text)),
            _ => {
                let mut content =
                    Text::with_capacity("\\begin{}\n\n\\end{}".len() + name.len() * 2 + text.len());
                content.push_str("\\begin{");
                content.push_str(name);
                content.push_str("}\n");
                content.push_str(text);
                content.push_str("\n\\end{");
                content.push_str(name);
                content.push('}');
                Inline::Math(MathType::DisplayMath, content)
            }
        };
        out.push(math);
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum EnvironmentKind {
    Math,
    Theorem,
    Language(&'static str),
    Direction(&'static str),
    Document,
    List,
    Quote,
    FileContents,
    Verbatim,
    Figure,
    Tikz,
    Table,
    Tabular,
    Div,
    Abstract,
    Proof,
    Sloppy,
    OtherLanguage,
    Alltt,
    ObeyLines,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EnvironmentPolicy {
    Semantic,
    Retry,
    Raw,
    RawRetry,
}

#[derive(Clone, Copy)]
pub(crate) struct Environment {
    pub(crate) kind: EnvironmentKind,
    policy: EnvironmentPolicy,
}

impl Environment {
    const fn new(kind: EnvironmentKind, policy: EnvironmentPolicy) -> Self {
        Self { kind, policy }
    }
}

#[cfg(test)]
pub(crate) const ENVIRONMENTS: &[(&str, Environment)] = {
    use EnvironmentKind::*;
    use EnvironmentPolicy::*;
    &[
        ("LTR", Environment::new(Direction("ltr"), Semantic)),
        ("RTL", Environment::new(Direction("rtl"), Semantic)),
        ("Verbatim", Environment::new(Verbatim, Semantic)),
        ("abstract", Environment::new(Abstract, Semantic)),
        ("align", Environment::new(Math, Retry)),
        ("align*", Environment::new(Math, Retry)),
        ("alignat", Environment::new(Math, Retry)),
        ("alignat*", Environment::new(Math, Retry)),
        ("alltt", Environment::new(Alltt, Semantic)),
        ("center", Environment::new(Div, Semantic)),
        ("comment", Environment::new(Verbatim, Semantic)),
        ("description", Environment::new(List, Retry)),
        ("displaymath", Environment::new(Math, Retry)),
        ("document", Environment::new(Document, Semantic)),
        ("enumerate", Environment::new(List, Retry)),
        ("eqnarray", Environment::new(Math, Retry)),
        ("eqnarray*", Environment::new(Math, Retry)),
        ("equation", Environment::new(Math, Retry)),
        ("equation*", Environment::new(Math, Retry)),
        ("figure", Environment::new(Figure, Semantic)),
        ("figure*", Environment::new(Figure, Semantic)),
        ("filecontents", Environment::new(FileContents, RawRetry)),
        ("filecontents*", Environment::new(FileContents, RawRetry)),
        ("flalign", Environment::new(Math, Retry)),
        ("flalign*", Environment::new(Math, Retry)),
        ("gather", Environment::new(Math, Retry)),
        ("gather*", Environment::new(Math, Retry)),
        ("itemize", Environment::new(List, Retry)),
        ("letter", Environment::new(Div, Raw)),
        ("longtable", Environment::new(Tabular, Retry)),
        ("lstlisting", Environment::new(Verbatim, Semantic)),
        ("math", Environment::new(Math, Retry)),
        ("minipage", Environment::new(Div, Semantic)),
        ("minted", Environment::new(Verbatim, Semantic)),
        ("multline", Environment::new(Math, Retry)),
        ("multline*", Environment::new(Math, Retry)),
        ("obeylines", Environment::new(ObeyLines, Semantic)),
        ("otherlanguage", Environment::new(OtherLanguage, Semantic)),
        ("proof", Environment::new(Proof, Semantic)),
        ("quotation", Environment::new(Quote, Semantic)),
        ("quote", Environment::new(Quote, Semantic)),
        ("sloppypar", Environment::new(Sloppy, Semantic)),
        ("subequations", Environment::new(Math, Retry)),
        ("subfigure", Environment::new(Figure, Semantic)),
        ("table", Environment::new(Table, Semantic)),
        ("tabular", Environment::new(Tabular, Retry)),
        ("tabular*", Environment::new(Tabular, Retry)),
        ("tabularx", Environment::new(Tabular, Retry)),
        ("tikzpicture", Environment::new(Tikz, RawRetry)),
        ("verbatim", Environment::new(Verbatim, Semantic)),
        ("verse", Environment::new(Quote, Semantic)),
    ]
};

pub(crate) fn environment_class(name: &str, literate_haskell: bool, native: bool) -> Environment {
    use EnvironmentKind::*;
    use EnvironmentPolicy::*;
    if name == "code" && literate_haskell {
        return Environment::new(Verbatim, Semantic);
    }
    match name {
        "LTR" if native => return Environment::new(Direction("ltr"), Semantic),
        "RTL" if native => return Environment::new(Direction("rtl"), Semantic),
        "Verbatim" | "comment" | "lstlisting" | "minted" | "verbatim" => {
            return Environment::new(Verbatim, Semantic);
        }
        "abstract" => return Environment::new(Abstract, Semantic),
        "align" | "align*" | "alignat" | "alignat*" | "displaymath" | "eqnarray" | "eqnarray*"
        | "equation" | "equation*" | "flalign" | "flalign*" | "gather" | "gather*" | "math"
        | "multline" | "multline*" | "subequations" => return Environment::new(Math, Retry),
        "alltt" => return Environment::new(Alltt, Semantic),
        "center" | "minipage" => return Environment::new(Div, Semantic),
        "description" | "enumerate" | "itemize" => return Environment::new(List, Retry),
        "document" => return Environment::new(Document, Semantic),
        "figure" | "figure*" | "subfigure" => return Environment::new(Figure, Semantic),
        "filecontents" | "filecontents*" => return Environment::new(FileContents, RawRetry),
        "letter" => return Environment::new(Div, Raw),
        "longtable" | "tabular" | "tabular*" | "tabularx" => {
            return Environment::new(Tabular, Retry);
        }
        "obeylines" => return Environment::new(ObeyLines, Semantic),
        "otherlanguage" => return Environment::new(OtherLanguage, Semantic),
        "proof" => return Environment::new(Proof, Semantic),
        "quotation" | "quote" | "verse" => return Environment::new(Quote, Semantic),
        "sloppypar" => return Environment::new(Sloppy, Semantic),
        "table" => return Environment::new(Table, Semantic),
        "tikzpicture" => return Environment::new(Tikz, RawRetry),
        _ => {}
    }
    if let Some(language) = babel_language(name, native) {
        return Environment::new(Language(language), Retry);
    }
    Environment::new(Div, RawRetry)
}

pub(crate) fn is_inline_environment(name: &str) -> bool {
    environment_class(name, false, false).kind == EnvironmentKind::Math
}

impl<'a, 'c> ColdRef<'_, 'a, 'c> {
    /// True when the group that the next token opens holds a paragraph
    /// break or a block at any depth. Pandoc reads such a group as blocks.
    /// For the input, two indexes give the answer without a scan: the end
    /// of each group and the next block token. So deep groups are linear.
    pub(super) fn group_holds_block(&self) -> bool {
        if self.group_word_unclosed_in_input() && self.group_close_in_expansion().is_some() {
            return false;
        }
        if !self.finished && self.pending.is_empty() && self.skips.is_empty() && !plain_scans() {
            let base = self.position;
            if self
                .tokens
                .get(base)
                .is_some_and(|tok| tok.tag() == KindTag::Open)
            {
                let next_block = self
                    .next_block_tokens
                    .get_or_init(|| self.next_block_tokens())
                    .get(base)
                    .copied()
                    .unwrap_or(u32::MAX);
                let ends = self.group_ends();
                return match ends.of(base) {
                    Some(end) => (next_block as usize) < end,
                    None if self.native_features => self.tokens_hold_block(self.ahead()),
                    None => next_block != u32::MAX,
                };
            }
        }
        self.tokens_hold_block(self.ahead())
    }

    /// For each input token, the index of the first token at or after it
    /// that is a block for [`Self::group_holds_block`], or `u32::MAX`.
    fn next_block_tokens(&self) -> Vec<u32> {
        let mut next = vec![u32::MAX; self.tokens.len()];
        let mut after = u32::MAX;
        let mut at = next.len();
        for part in self.tokens.rchunks(DEADLINE_STEPS) {
            if self.is_late() {
                break;
            }
            for tok in part.iter().rev() {
                at -= 1;
                if self.is_block_token(tok, self.tokens.get(at + 1..).unwrap_or_default().iter()) {
                    after = u32::try_from(at).unwrap_or(u32::MAX);
                }
                *next.at_mut(at) = after;
            }
        }
        next
    }

    /// True when TOK is a paragraph break or starts a block. REST are the
    /// tokens after it.
    fn is_block_token<'t>(&self, tok: &Tok, rest: impl Iterator<Item = &'t Tok>) -> bool {
        match tok.kind() {
            Kind::Par => true,
            Kind::Word => self.tok_word(tok).is_some_and(|name| {
                if name == "begin" {
                    name_in(rest.take(64), self.input, &self.pool)
                        .is_some_and(|name| !is_inline_environment(&name))
                } else {
                    SectionUnit::from_name(name).is_some()
                        || is_meta_command(name)
                        || name == "rule"
                }
            }),
            _ => false,
        }
    }

    fn tokens_hold_block<'t>(&self, mut tokens: impl Iterator<Item = &'t Tok> + Clone) -> bool {
        let mut nesting = 0usize;
        while let Some(tok) = tokens.next() {
            match self.group_kind(tok) {
                Kind::Open => nesting += 1,
                Kind::Close => {
                    nesting = nesting.saturating_sub(1);
                    if nesting == 0 {
                        return false;
                    }
                }
                _ if self.is_block_token(tok, tokens.clone()) => return true,
                // In native mode, `\end` ends a group that is still open.
                Kind::Word if self.native_features && self.tok_word(tok) == Some("end") => {
                    return false;
                }
                _ => {}
            }
        }
        false
    }

    pub(super) fn color_holds_block(&self) -> bool {
        let mut tokens = self.ahead_from(1);
        skip_option_gap(&mut tokens, usize::MAX);
        while tokens.next_if(|tok| tok.is_other('[')).is_some() {
            let Some(end) = self.option_end_of(&tokens) else {
                return false;
            };
            tokens.nth(end);
            skip_option_gap(&mut tokens, usize::MAX);
        }
        if tokens.peek().is_none_or(|tok| tok.tag() != KindTag::Open) {
            return false;
        }
        read_token_group(&mut tokens, |_| {});
        skip_option_gap(&mut tokens, usize::MAX);
        tokens.peek().is_some_and(|tok| tok.tag() == KindTag::Open)
            && self.tokens_hold_block(tokens)
    }
}
