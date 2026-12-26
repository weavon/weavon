use super::*;
use weavon_core::shared::{IntoText, text_from};

impl<'a, 'c> Cold<'_, 'a, 'c> {
    /// The blocks of a required argument, read in place.
    pub(super) fn argument_blocks(&mut self) -> R<Vec<Block>> {
        let mut blocks = Vec::new();
        self.argument_blocks_into(&mut blocks)?;
        #[cfg(test)]
        RETURNED_BLOCKS.set(RETURNED_BLOCKS.get() + blocks.len());
        Ok(blocks)
    }

    /// Adds the blocks of a required argument to `blocks`. A command that
    /// passes them on uses this rule, so that commands in commands do not
    /// move the inner blocks once for each level.
    pub(super) fn argument_blocks_into(&mut self, blocks: &mut Vec<Block>) -> R<()> {
        add_blocks(blocks, |blocks| {
            self.skip_spaces();
            if self
                .peek_raw()
                .is_some_and(|tok| tok.tag() == KindTag::Open)
            {
                self.bump();
                self.skip_stream_noops();
                if self.whole_group_after(0) {
                    self.group(|parser| parser.argument_blocks_into(blocks))?;
                } else {
                    self.group(|parser| parser.blocks_into(blocks, End::Close))?;
                }
                if self.peek_raw().is_none() {
                    self.ends_inside("unexpected end of input")?;
                }
                return self.close_group();
            }
            let tokens = self
                .unrecorded(|parser| parser.argument_tokens())
                .unwrap_or_default();
            self.scope(|parser| {
                parser.with_tokens(tokens, |parser| parser.blocks_into(blocks, End::Input))
            })
        })
    }
}

impl<'p, 'a, 'c> ColdRef<'p, 'a, 'c> {
    /// True for the line end at the end of the input.
    fn ends_input(&self, tok: &Tok) -> bool {
        tok.tag() == KindTag::Par && self.tok_text(tok) == "\n"
    }

    fn check_graphics_option<'t>(&self, tokens: impl Iterator<Item = &'t Tok> + Clone) -> R<()> {
        match graphics_option_misfit(tokens, |tok| self.ends_input(tok)) {
            Some(Misfit::Token(tok)) => {
                let shown = self.tok_first_text(tok);
                Err(self.error_at(tok, &weavon_ast::join_text!("unexpected ", shown)))
            }
            Some(Misfit::KeyStart(tok)) => {
                let (line, column) = self.tok_position(tok);
                let message = weavon_ast::join_text!(
                    "unexpected Tok (line ",
                    line,
                    ", column ",
                    column,
                    ") Symbol \"=\""
                );
                self.stop_at(line, column + 1, &message)
            }
            Some(Misfit::BlankLine(tok)) => {
                let (line, _) = self.tok_position(tok);
                self.stop_at(line + 2, 1, "unexpected ()")
            }
            Some(Misfit::End(message)) => self.ends_inside(message),
            None => Ok(()),
        }
    }

    /// As in Pandoc, the first line end after an option is a blank. With
    /// `comment_lines`, a line end after a comment is one too (I-LTXR-78).
    pub(super) fn skip_gap_after_option(
        &self,
        tokens: &mut Ahead<'p, 'a, 'c>,
        options: &Ahead<'p, 'a, 'c>,
        comment_lines: bool,
    ) -> bool {
        let inputs = self.tokens.len();
        let end = tokens.place;
        let mut chosen = None;
        let (mut after_line_end, mut after_comment) = (false, false);
        loop {
            while let Some(tok) = tokens.next_if(|tok| match tok.tag() {
                KindTag::Space | KindTag::Comment => true,
                KindTag::Newline => !after_line_end || after_comment && comment_lines,
                _ => false,
            }) {
                after_line_end |= tok.tag() == KindTag::Newline;
                after_comment = tok.tag() == KindTag::Comment;
            }
            let ends_branch = |tok: &Tok| matches!(self.tok_word(tok), Some("else" | "fi"));
            if !tokens.peek().is_some_and(ends_branch) {
                return after_line_end && !after_comment;
            }
            let index = inputs.checked_sub(tokens.place);
            if let Some(next) = index.and_then(|index| self.after_conditional_word(index)) {
                tokens.place = inputs - self.live_position(next);
            } else {
                if !self.may_rescan() {
                    return false;
                }
                let scanned = self.scanned.get();
                let passes = chosen
                    .get_or_insert_with(|| self.0.chosen_after(options, end))
                    .pass_branch_end(tokens);
                self.charge_rescan(scanned);
                if !passes {
                    return false;
                }
            }
            after_comment = false;
        }
    }

    pub(super) fn check_argument_slow(&self, name: &str, skip: usize) -> R<()> {
        let raw_without_argument = weavon_ast::is_name!(
            name,
            "expandableinput" | "include" | "input" | "label" | "subfile" | "usepackage" | "vref"
        );
        if self.native_features || raw_without_argument && self.raw_tex() {
            return Ok(());
        }
        let Some(grammar) = argument_grammar(name) else {
            return Ok(());
        };
        if self.in_preamble && grammar.required == ArgumentRule::Group {
            return Ok(());
        }
        let mut tokens = self.ahead_from(skip);
        let blank = |tok: &&Tok| {
            matches!(tok.tag(), KindTag::Space)
                || (!grammar.spaces_only
                    && matches!(tok.tag(), KindTag::Newline | KindTag::Comment))
        };
        if grammar.star {
            // Pandoc reads the star of `\label` also after spaces.
            let mut after_star = tokens.clone();
            if name == "label" {
                while after_star
                    .next_if(|tok| tok.tag() == KindTag::Space)
                    .is_some()
                {}
            }
            if after_star.next_if(|tok| tok.is_other('*')).is_some() {
                tokens = after_star;
            }
        }
        // Pandoc reads an option or braced argument after one line end only,
        // also when a comment line follows it (matrix `errors/optcomment-*`).
        if !grammar.spaces_only {
            skip_option_gap(&mut tokens, 1);
        } else {
            while tokens.next_if(blank).is_some() {}
        }
        if grammar.options == ArgumentOptions::MultiCitation
            && tokens.peek().is_some_and(|tok| tok.is_other('('))
        {
            // The rule of the command checks the arguments after its notes.
            return Ok(());
        }
        if grammar.options == ArgumentOptions::Citation
            && tokens.peek().is_some_and(|tok| tok.is_other('<'))
        {
            let mut look = tokens.clone();
            look.next();
            let mut depth = 0usize;
            let mut found = false;
            for (i, next) in look.by_ref().enumerate() {
                if i & (DEADLINE_STEPS - 1) == DEADLINE_STEPS - 1 && self.is_late() {
                    return Err(Stop::Late);
                }
                match next.literal_kind() {
                    Kind::Open => depth += 1,
                    Kind::Close => depth = depth.saturating_sub(1),
                    Kind::Other('>') if depth == 0 => {
                        found = true;
                        break;
                    }
                    Kind::Par => break,
                    _ => {}
                }
            }
            if found {
                tokens = look;
                skip_option_gap(&mut tokens, 1);
            }
        }
        let mut options = 0;
        let mut after_line_end = false;
        if grammar.options != ArgumentOptions::None {
            if grammar.options == ArgumentOptions::Hyperref
                && tokens.peek().is_some_and(|tok| tok.is_other('['))
            {
                tokens.next();
                return if self.option_end_of(&tokens).is_some() {
                    Ok(())
                } else {
                    self.ends_inside(grammar.in_option)
                };
            }
            let start = tokens.clone();
            while let Some(open) = tokens.next_if(|tok| tok.is_other('[')) {
                options += 1;
                if grammar.options == ArgumentOptions::Graphics && options > 1 {
                    if let Some((call, origin, with_note)) = &self.expansion_call {
                        return Err(self.macro_not_found(call, *origin, false, *with_note));
                    }
                    return Err(self.error_at(open, "unexpected ["));
                }
                if grammar.options == ArgumentOptions::Graphics && self.expansion_call.is_none() {
                    let option = self.chosen(&tokens, usize::MAX, Conditionals::Evaluated);
                    self.check_graphics_option(option.map(|(_, tok)| tok))?;
                }
                let Some(end) = self.option_end_of(&tokens) else {
                    return self.ends_inside(grammar.in_option);
                };
                tokens.nth(end);
                after_line_end =
                    self.skip_gap_after_option(&mut tokens, &start, !grammar.spaces_only);
            }
        }
        let Some(mut tok) = tokens.next() else {
            if let Some((call, origin, with_note)) = &self.expansion_call {
                return Err(self.macro_not_found(call, *origin, false, *with_note));
            }
            let at_end = if self.package_end.is_some() && grammar.required != ArgumentRule::Group {
                "unexpected end of input"
            } else {
                grammar.at_end
            };
            return self.ends_inside(at_end);
        };
        if tok.tag() == KindTag::Newline && after_line_end
            || tok.tag() == KindTag::Par
                && (!grammar.spaces_only
                    || (grammar.options == ArgumentOptions::Graphics && options > 0))
        {
            if !self.tok_text(tok).contains("\n\n") && tokens.next().is_none() {
                return self.ends_inside(grammar.at_end);
            }
            if let Some((call, origin, with_note)) = &self.expansion_call {
                return Err(self.macro_not_found(call, *origin, true, *with_note));
            }
            // Pandoc stops at the line after the first blank line.
            let (line, _) = self.tok_position(tok);
            let blank_line = line + u32::from(!after_line_end);
            return self.stop_at(blank_line + 1, 1, "unexpected ()");
        }
        if self.matches_required_argument(&mut tok, &mut tokens, grammar)? {
            return Ok(());
        }
        if self.expands(tok) || (matches!(tok.tag(), KindTag::Par) && !grammar.spaces_only) {
            return Ok(());
        }
        let wrap_macro = !matches!(
            grammar.required,
            ArgumentRule::DefTarget | ArgumentRule::LetTarget | ArgumentRule::NameOrGroup
        );
        Err(self.unexpected_arg_token(tok, tokens.next(), grammar.braced, wrap_macro))
    }

    fn matches_required_argument(
        &self,
        tok: &mut &'p Tok,
        tokens: &mut Ahead<'p, 'a, 'c>,
        grammar: ArgumentGrammar,
    ) -> R<bool> {
        let is_name = |tok: &Tok| matches!(tok.kind(), Kind::Word | Kind::Symbol(_));
        let kind = |tok: &Tok| {
            if grammar.braced {
                tok.literal_kind()
            } else {
                tok.kind()
            }
        };
        match grammar.required {
            ArgumentRule::Group if kind(tok) == Kind::Open => {
                if grammar.options == ArgumentOptions::Graphics
                    && self.expansion_call.is_none()
                    && group_ends_open(tokens.clone())
                {
                    self.ends_inside("unexpected end of input")?;
                }
                return Ok(true);
            }
            ArgumentRule::Name if is_name(tok) => return Ok(true),
            ArgumentRule::DefTarget if is_name(tok) => return Ok(true),
            ArgumentRule::DefTarget if is_active_char(tok) => {
                for (i, next) in tokens.clone().enumerate() {
                    if i & (DEADLINE_STEPS - 1) == DEADLINE_STEPS - 1 && self.is_late() {
                        return Err(Stop::Late);
                    }
                    match next.literal_tag() {
                        KindTag::Open => return Ok(true),
                        KindTag::Close | KindTag::Par => break,
                        _ => {}
                    }
                }
            }
            ArgumentRule::LetTarget if is_name(tok) => return Ok(true),
            ArgumentRule::LetTarget if is_active_char(tok) => {
                let mut look = tokens.clone();
                if let Some(next) = look.next()
                    && (is_name(next) || (next.is_other('=') && look.next().is_some_and(is_name)))
                {
                    return Ok(true);
                }
            }
            ArgumentRule::NameOrGroup if is_name(tok) => return Ok(true),
            ArgumentRule::NameOrGroup if tok.tag() == KindTag::Open => {
                let blank = |tok: &&Tok| {
                    matches!(
                        tok.tag(),
                        KindTag::Space | KindTag::Newline | KindTag::Comment
                    ) || self.ends_input(tok)
                };
                let mut depth = 1usize;
                loop {
                    while tokens.next_if(blank).is_some() {}
                    let Some(inner) = tokens.next() else {
                        return Ok(true);
                    };
                    if inner.tag() == KindTag::Open {
                        depth += 1;
                        continue;
                    }
                    *tok = inner;
                    break;
                }
                if is_name(tok) {
                    let mut remaining = depth;
                    let mut trailing = false;
                    let mut outer_close = None;
                    while remaining > 0 {
                        while !trailing && tokens.next_if(blank).is_some() {}
                        let Some(next_tok) = tokens.next() else {
                            return Ok(true);
                        };
                        match next_tok.literal_tag() {
                            KindTag::Open => {
                                trailing = true;
                                remaining += 1;
                            }
                            KindTag::Close => {
                                remaining -= 1;
                                if remaining == 0 {
                                    outer_close = Some(next_tok);
                                }
                            }
                            _ => {
                                trailing = true;
                            }
                        }
                    }
                    if !trailing {
                        return Ok(true);
                    }
                    if let Some(close_tok) = outer_close {
                        return Err(self.unknown_parse_error_after(close_tok));
                    }
                }
            }
            _ => {}
        }
        Ok(false)
    }

    fn unexpected_arg_token(
        &self,
        tok: &Tok,
        next: Option<&Tok>,
        literal: bool,
        wrap_macro: bool,
    ) -> Stop {
        if wrap_macro && let Some((call, origin, with_note)) = &self.expansion_call {
            return self.macro_not_found(call, *origin, false, *with_note);
        }
        let tok_text = self.tok_first_text(tok);
        let mut shown = match tok.kind() {
            Kind::Newline | Kind::Par => text_from("\n"),
            Kind::Comment => tok_text.trim_end_matches('\n').into_text(),
            _ => text_from(tok_text),
        };
        let is_word = if literal {
            tok.literal_kind() == Kind::Word
        } else {
            tok.tag() == KindTag::Word
        };
        if is_word && let Some(space) = next.filter(|next| next.tag() == KindTag::Space) {
            shown.push_str(self.tok_text(space));
        }
        self.error_at(tok, &weavon_ast::join_text!("unexpected ", shown))
    }

    /// Checks that a subsequent required `{...}` group argument follows.
    pub(super) fn require_group_arg(&self, spaces_only: bool, allow_gap: bool) -> R<()> {
        if self.in_preamble {
            return Ok(());
        }
        let mut tokens = self.ahead();
        if allow_gap {
            let blank = |tok: &&Tok| {
                matches!(tok.tag(), KindTag::Space)
                    || (!spaces_only && matches!(tok.tag(), KindTag::Newline | KindTag::Comment))
            };
            while tokens.next_if(blank).is_some() {}
        }
        let Some(tok) = tokens.next() else {
            if let Some((call, origin, with_note)) = &self.expansion_call {
                return Err(self.macro_not_found(call, *origin, false, *with_note));
            }
            return self.ends_inside("unexpected ()");
        };
        if tok.tag() == KindTag::Open || self.expands(tok) {
            return Ok(());
        }
        if tok.tag() == KindTag::Par && allow_gap && !spaces_only {
            if !self.tok_text(tok).contains("\n\n") && tokens.next().is_none() {
                return self.ends_inside("unexpected ()");
            }
            if let Some((call, origin, with_note)) = &self.expansion_call {
                return Err(self.macro_not_found(call, *origin, true, *with_note));
            }
            let (line, _) = self.tok_position(tok);
            return self.stop_at(line + 2, 1, "unexpected ()");
        }
        Err(self.unexpected_arg_token(tok, tokens.next(), false, true))
    }

    /// True when `tok` is a macro or a conditional that the parser expands.
    pub(super) fn expands(&self, tok: &Tok) -> bool {
        let Some(word) = self.tok_word(tok) else {
            return false;
        };
        let macros = self.extensions.contains(Extension::LatexMacros);
        if macros && !self.macros.is_empty() && self.macros.contains_key(word) {
            return true;
        }
        let bytes = word.as_bytes();
        if bytes.len() < 2 {
            return false;
        }
        match (bytes[0], bytes[1]) {
            (b'e', b'x') => word == "expandafter",
            (b'n', b'e') => macros && word == "newif",
            (b'i', b'f') => self.condition_value(word, macros).is_some(),
            _ => false,
        }
    }

    pub(super) fn expands_raw_token(&self, tok: &Tok) -> bool {
        match tok.kind() {
            Kind::Symbol(c) => {
                if self.macros.is_empty() {
                    return false;
                }
                let mut buf = [0u8; 4];
                self.macros.contains_key(c.encode_utf8(&mut buf))
            }
            Kind::Word => self.expands(tok) || self.tok_word(tok).is_some_and(is_stream_noop),
            _ => false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum ArgumentRule {
    Group,
    Name,
    DefTarget,
    LetTarget,
    NameOrGroup,
}

fn is_active_char(tok: &Tok) -> bool {
    matches!(
        tok.kind(),
        Kind::Tilde
            | Kind::Other(_)
            | Kind::Dollar
            | Kind::Sup
            | Kind::Sub
            | Kind::Tab
            | Kind::Param(_)
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ArgumentOptions {
    None,
    Brackets,
    Citation,
    Hyperref,
    Graphics,
    MultiCitation,
}

#[derive(Clone, Copy)]
struct ArgumentGrammar {
    required: ArgumentRule,
    spaces_only: bool,
    pub(super) star: bool,
    pub(super) options: ArgumentOptions,
    /// The error when the input ends before the argument.
    at_end: &'static str,
    in_option: &'static str,
    /// True when Pandoc reads the argument as text. Then only a `{` opens
    /// it, and a group word such as `\begingroup` is an error.
    braced: bool,
}

#[inline(never)]
fn argument_grammar(name: &str) -> Option<ArgumentGrammar> {
    let bytes = name.as_bytes();
    let &b0 = bytes.first()?;
    if (b0.is_ascii_uppercase() && !matches!(b0, b'A' | b'C' | b'D' | b'G' | b'P' | b'S' | b'T'))
        || is_unknown_to_pandoc(name)
    {
        return None;
    }
    use ArgumentOptions as Options;
    let group = ArgumentGrammar {
        required: ArgumentRule::Group,
        spaces_only: false,
        star: true,
        options: Options::Brackets,
        at_end: "unexpected ()",
        in_option: "unexpected end of input",
        braced: false,
    };
    let text = ArgumentGrammar {
        braced: true,
        ..group
    };
    let no_options = ArgumentGrammar {
        options: Options::None,
        ..group
    };
    let definition = ArgumentGrammar {
        required: ArgumentRule::NameOrGroup,
        spaces_only: false,
        at_end: "unexpected ()",
        ..no_options
    };
    Some(weavon_ast::match_name! { name,
        "def" | "gdef" | "edef" | "xdef" => ArgumentGrammar {
            required: ArgumentRule::DefTarget,
            star: false,
            ..definition
        },
        "let" => ArgumentGrammar {
            required: ArgumentRule::LetTarget,
            star: false,
            ..definition
        },
        "newcommand"
        | "renewcommand"
        | "providecommand"
        | "algnewcommand"
        | "algrenewcommand"
        | "DeclareMathOperator"
        | "DeclareRobustCommand" => definition,
        "newenvironment" | "renewenvironment" | "provideenvironment" => ArgumentGrammar {
            required: ArgumentRule::Group,
            spaces_only: false,
            braced: true,
            ..definition
        },
        "begin" => ArgumentGrammar {
            star: false,
            braced: true,
            ..no_options
        },
        "includegraphics" | "lstinputlisting" => ArgumentGrammar {
            options: Options::Graphics,
            ..text
        },
        "SIlist" | "qtylist" => ArgumentGrammar {
            options: Options::Graphics,
            ..text
        },
        "blockquote" => ArgumentGrammar {
            in_option: "unexpected ()",
            ..text
        },
        "ShowCommand" => ArgumentGrammar {
            required: ArgumentRule::Name,
            spaces_only: false,
            star: false,
            ..definition
        },
        "hyperref" => ArgumentGrammar {
            options: Options::Hyperref,
            ..text
        },
        "label" => text,
        "ref"
        | "eqref"
        | "autoref"
        | "cref"
        | "Cref"
        | "url"
        | "href"
        | "nolinkurl"
        | "path"
        | "hyperlink"
        | "hypertarget"
        | "foreignquote"
        | "ensuremath"
        | "gls"
        | "Gls"
        | "glspl"
        | "Glspl"
        | "glsdesc"
        | "Glsdesc"
        | "ac"
        | "acp"
        | "acrshort"
        | "Acrshort"
        | "acrlong"
        | "Acrlong"
        | "acrfull"
        | "Acrfull"
        | "vref"
        | "foreignlanguage"
        | "foreignblockquote"
        | "hyphenquote"
        | "newtoggle"
        | "toggletrue"
        | "togglefalse"
        | "iftoggle"
        | "write"
        | "titleformat"
        | "pandocfootnotemark"
        | "pandocfootnotetext"
        | "DeclareTitlecaseExclusions" => ArgumentGrammar {
            braced: true,
            ..no_options
        },
        "newtheorem" | "theoremstyle" | "addtocounter" | "epigraph" => ArgumentGrammar {
            braced: true,
            ..no_options
        },
        "graphicspath" => no_options,
        "usepackage" | "documentclass" | "bibliography" | "addbibresource" | "input"
        | "include" | "textcolor" | "colorbox" | "SI" | "SIrange" | "qtyrange" | "num"
        | "numlist" | "numrange" | "qty" | "ang" | "parbox" | "setmainlanguage"
        | "setdefaultlanguage" | "subfile" | "expandableinput" | "blockcquote" => text,
        "nocite" | "footnote" | "footnotetext" | "title" | "author" | "institute" | "thanks"
        | "footcite" | "minisec" | "part" | "chapter" | "section" | "subsection"
        | "subsubsection" | "paragraph" | "subparagraph" => group,
        _ => {
            if multi_citation_mode(name).is_some() {
                ArgumentGrammar {
                    options: Options::MultiCitation,
                    ..group
                }
            } else if citation_mode(name).is_some() {
                ArgumentGrammar {
                    options: Options::Citation,
                    ..group
                }
            } else {
                return None;
            }
        }
    })
}

/// Where the options of `\includegraphics` stop to fit the list of
/// `key=value` items that Pandoc reads.
enum Misfit<'t> {
    /// A token that cannot be there.
    Token(&'t Tok),
    /// A `=` where a key starts. Pandoc shows the token itself.
    KeyStart(&'t Tok),
    /// A blank line where a key, or the end of a braced value, must be.
    BlankLine(&'t Tok),
    /// The end of the input, with the message of Pandoc.
    End(&'static str),
}

/// The first misfit in the options of `\includegraphics`. A key holds
/// letters, digits, `-` and `_`. A value is not empty, and it ends at `,`
/// or `]`. A value that starts with a group holds no other group. Blanks
/// before the first item make the item required. `ends_input` is true for
/// the line end at the end of the input.
fn graphics_option_misfit<'t>(
    tokens: impl Iterator<Item = &'t Tok> + Clone,
    ends_input: impl Fn(&Tok) -> bool,
) -> Option<Misfit<'t>> {
    let end = |message| {
        let input_ends = tokens.clone().nth(MAX_OPTION_TOKENS).is_none();
        input_ends.then_some(Misfit::End(message))
    };
    let blank = |tok: &&Tok| {
        matches!(
            tok.tag(),
            KindTag::Space | KindTag::Newline | KindTag::Comment
        )
    };
    let is_key = |tok: &&Tok| matches!(tok.kind(), Kind::Letters | Kind::Other('-') | Kind::Sub);
    let mut tokens = tokens.clone().take(MAX_OPTION_TOKENS).peekable();
    let at_end = |rest: &std::iter::Peekable<_>| {
        rest.clone().all(|tok: &Tok| blank(&tok) || ends_input(tok))
    };
    let mut key_needed = tokens.peek().is_some_and(blank);
    loop {
        while tokens.next_if(blank).is_some() {}
        if at_end(&tokens) {
            return end("unexpected ()");
        }
        let tok = tokens.next()?;
        match tok.kind() {
            Kind::Other(']') if !key_needed => return None,
            Kind::Other(',') => {
                key_needed = false;
                continue;
            }
            Kind::Other('=') => return Some(Misfit::KeyStart(tok)),
            Kind::Par => return Some(Misfit::BlankLine(tok)),
            _ if !is_key(&tok) => return Some(Misfit::Token(tok)),
            _ => {}
        }
        while tokens.next_if(is_key).is_some() {}
        while tokens.next_if(blank).is_some() {}
        if tokens.next_if(|tok| tok.is_other('=')).is_some() {
            while tokens.next_if(blank).is_some() {}
            let braced = tokens.peek().is_some_and(|tok| tok.tag() == KindTag::Open);
            let mut empty = true;
            loop {
                if at_end(&tokens) {
                    return end(if braced && !empty {
                        "unexpected ()"
                    } else {
                        "unexpected end of input"
                    });
                }
                match tokens.peek()?.kind() {
                    Kind::Other(',' | ']') => break,
                    Kind::Close => return tokens.next().map(Misfit::Token),
                    Kind::Par if braced && !empty => return tokens.next().map(Misfit::BlankLine),
                    Kind::Open if braced && !empty => return tokens.next().map(Misfit::Token),
                    Kind::Open => {
                        let mut depth = 0usize;
                        for tok in tokens.by_ref() {
                            match tok.kind() {
                                Kind::Open => depth += 1,
                                Kind::Close => depth -= 1,
                                _ => {}
                            }
                            if depth == 0 {
                                break;
                            }
                        }
                        if depth > 0 {
                            return end("unexpected end of input");
                        }
                    }
                    _ => {
                        tokens.next();
                    }
                }
                empty = false;
            }
        }
        key_needed = false;
        if tokens.next_if(|tok| tok.is_other(',')).is_some() {
            while tokens.next_if(blank).is_some() {}
        }
    }
}

/// True when the input ends inside the group that the `{` before `tokens`
/// opens.
fn group_ends_open<'t>(tokens: impl Iterator<Item = &'t Tok> + Clone) -> bool {
    if tokens.clone().nth(MAX_OPTION_TOKENS).is_some() {
        return false;
    }
    let mut depth = 1usize;
    for tok in tokens {
        match tok.literal_kind() {
            Kind::Open => depth += 1,
            Kind::Close => {
                depth -= 1;
                if depth == 0 {
                    return false;
                }
            }
            _ => {}
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use weavon_ast::{
        Attr, Block, Format, Inline, ListAttributes, ListNumberDelim, ListNumberStyle, Target,
    };
    use weavon_core::{Context, Extension, ReaderOptions, Sources};

    fn read_blocks(input: &str, raw_tex: bool) -> Result<Vec<Block>, String> {
        let mut options = ReaderOptions::default();
        options.extensions.enable(Extension::LatexMacros);
        if raw_tex {
            options.extensions.enable(Extension::RawTex);
        }
        let mut ctx = Context::pure();
        crate::read(&Sources::from_text(input), &options, &mut ctx)
            .map(|doc| doc.blocks)
            .map_err(|err| err.to_string())
    }

    #[test]
    fn short_newif_conditionals_expand_in_lookahead() {
        let mut options = ReaderOptions::default();
        options.extensions.enable(Extension::LatexMacros);
        let mut ctx = Context::pure();
        let doc = crate::read(
            &Sources::from_text(r"\newif\ifa\atrue\def\foo{X\xspace}\foo\ifa A\else B\fi"),
            &options,
            &mut ctx,
        )
        .expect("short \\newif with \\xspace should parse");
        assert_eq!(
            doc.blocks,
            vec![Block::Para(vec![
                Inline::Str("X".into()),
                Inline::Space,
                Inline::Str("A".into()),
            ])]
        );

        let mut ctx = Context::pure();
        let short_heading = crate::read(
            &Sources::from_text(r"\newif\ifa\atrue\section\ifa{Title}\else{Other}\fi"),
            &options,
            &mut ctx,
        )
        .expect("short \\newif before section argument should expand");
        let mut ctx = Context::pure();
        let long_heading = crate::read(
            &Sources::from_text(r"\newif\ifabc\abctrue\section\ifabc{Title}\else{Other}\fi"),
            &options,
            &mut ctx,
        )
        .expect("long \\newif before section argument should expand");
        assert_eq!(short_heading.blocks, long_heading.blocks);
    }

    #[test]
    fn text_run_argument_error_reports_first_word_only() {
        let err = read_blocks(r"a \section x y", false).expect_err("unbraced section should error");
        assert!(
            err.contains("Error at (line 1, column 12):\nunexpected x\n"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn hyperlink_requires_braced_argument_without_options() {
        let opt_err = read_blocks(r"\hyperlink[opt]{lab}{word}", false)
            .expect_err("optional argument on \\hyperlink should error");
        assert!(
            opt_err.contains("Error at (line 1, column 11):\nunexpected [\n"),
            "unexpected error: {opt_err}"
        );
        let word_err = read_blocks(r"a \hyperlink x y", false)
            .expect_err("unbraced \\hyperlink argument should error");
        assert!(
            word_err.contains("Error at (line 1, column 14):\nunexpected x\n"),
            "unexpected error: {word_err}"
        );
    }

    #[test]
    fn tex_length_handles_coalesced_text_run() {
        let para = read_blocks(r"Before \hskip 1cm after.", false)
            .expect("\\hskip followed by ASCII prose should parse");
        assert_eq!(
            para,
            vec![Block::Para(vec![
                Inline::Str("Before".into()),
                Inline::Space,
                Inline::Str("after.".into()),
            ])]
        );
        let raw = read_blocks(r"Before \hskip 1cm after.", true)
            .expect("\\hskip+raw_tex followed by ASCII prose should parse");
        assert_eq!(
            raw,
            vec![Block::Para(vec![
                Inline::Str("Before".into()),
                Inline::Space,
                Inline::raw_inline(Format::new("latex"), "\\hskip 1cm".into()),
                Inline::Space,
                Inline::Str("after.".into()),
            ])]
        );
        let spaced = read_blocks(r"Before \vskip 1 cm after.", false)
            .expect("\\vskip with space before unit should parse");
        assert_eq!(
            spaced,
            vec![Block::Para(vec![
                Inline::Str("Before".into()),
                Inline::Space,
                Inline::Str("cm".into()),
                Inline::Space,
                Inline::Str("after.".into()),
            ])]
        );
        let kern = read_blocks(r"Before \kern 1pt after.", false)
            .expect("\\kern followed by ASCII prose should parse");
        assert_eq!(kern, para);
    }

    #[test]
    fn url_and_href_fast_paths_preserve_macro_expansion_and_gaps() {
        let url_blocks = read_blocks(r"\newcommand{\x}{k1,k2}\url{\x}", false)
            .expect("\\url with macro should expand");
        assert_eq!(
            url_blocks,
            vec![Block::Para(vec![Inline::link(
                Attr::new("", vec!["uri".into()], vec![]),
                vec![Inline::Str("k1,k2".into())],
                Target::new("k1,k2", ""),
            )])]
        );

        let href_blocks = read_blocks(r"\newcommand{\x}{k1,k2}\href{\x}{y}", false)
            .expect("\\href with macro URL should expand");
        assert_eq!(
            href_blocks,
            vec![Block::Para(vec![Inline::link(
                Attr::default(),
                vec![Inline::Str("y".into())],
                Target::new("k1,k2", ""),
            )])]
        );

        let gapped = read_blocks("\\href{u}%c\n\n{t}", false)
            .expect("\\href with comment and blank line before text should parse");
        assert_eq!(
            gapped,
            vec![Block::Para(vec![Inline::link(
                Attr::default(),
                vec![Inline::Str("t".into())],
                Target::new("u", ""),
            )])]
        );

        let eof_err =
            read_blocks("\\href{u}\n", false).expect_err("\\href missing text should error");
        assert!(
            eof_err.contains("Error at (line 2, column 2):\nunexpected ()\n"),
            "unexpected error: {eof_err}"
        );
    }

    #[test]
    fn enumerate_fast_list_expands_leading_counter_macro() {
        let blocks = read_blocks(
            r"\def\s{\setcounter{enumi}{4}}\begin{enumerate}\s\item y\end{enumerate}",
            false,
        )
        .expect("enumerate with macro expanding to \\setcounter should parse");
        assert_eq!(
            blocks,
            vec![Block::ordered_list(
                ListAttributes {
                    start: 5,
                    style: ListNumberStyle::DefaultStyle,
                    delim: ListNumberDelim::DefaultDelim,
                },
                vec![vec![Block::Para(vec![Inline::Str("y".into())])]],
            )]
        );
    }
}
