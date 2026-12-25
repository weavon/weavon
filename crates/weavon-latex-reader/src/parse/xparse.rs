//! LaTeX document command and environment signatures.

use super::*;
use weavon_ast::slicing::SliceExt as _;
use weavon_core::shared::text_from;

const MAX_ARGUMENTS: usize = 9;

trait TokenPatternExt {
    fn from_tok(tok: &Tok, input: &str, pool: &TextPool) -> Self;
    fn matches(&self, tok: &Tok, input: &str, pool: &TextPool) -> bool;
    fn matches_marker(&self, tok: &Tok, input: &str, pool: &TextPool) -> bool;
}

impl TokenPatternExt for TokenPattern {
    fn from_tok(tok: &Tok, input: &str, pool: &TextPool) -> Self {
        match tok.kind() {
            Kind::Word => Self::Word(text_from(tok.word(input, pool).unwrap_or_default())),
            Kind::Letters => Self::Letters(text_from(tok.text(input, pool))),
            other => Self::Kind(other),
        }
    }

    fn matches(&self, tok: &Tok, input: &str, pool: &TextPool) -> bool {
        match self {
            Self::Kind(k) => tok.kind() == *k,
            Self::Word(word) => tok.is_word(word, input, pool),
            Self::Letters(letters) => {
                tok.kind() == Kind::Letters && tok.text(input, pool) == letters.as_str()
            }
        }
    }

    fn matches_marker(&self, tok: &Tok, input: &str, pool: &TextPool) -> bool {
        match self {
            Self::Letters(letter) => {
                tok.kind() == Kind::Letters && tok.text(input, pool).starts_with(letter.as_str())
            }
            _ => self.matches(tok, input, pool),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Definition {
    Command(Redefinition),
    Environment(Redefinition),
    CopyCommand,
    CopyEnvironment,
}

#[derive(Clone, Copy)]
pub(super) enum Redefinition {
    New,
    Provide,
    Replace,
}

pub(super) fn definition_kind(name: &str) -> Option<Definition> {
    use Definition::*;
    use Redefinition::*;
    Some(weavon_ast::match_name! { name,
        "NewDocumentCommand" | "NewExpandableDocumentCommand" => Command(New),
        "ProvideDocumentCommand" | "ProvideExpandableDocumentCommand" => Command(Provide),
        "RenewDocumentCommand"
        | "DeclareDocumentCommand"
        | "RenewExpandableDocumentCommand"
        | "DeclareExpandableDocumentCommand" => Command(Replace),
        "NewDocumentEnvironment" => Environment(New),
        "ProvideDocumentEnvironment" => Environment(Provide),
        "RenewDocumentEnvironment" | "DeclareDocumentEnvironment" => Environment(Replace),
        "NewCommandCopy" | "RenewCommandCopy" | "DeclareCommandCopy" => CopyCommand,
        "NewEnvironmentCopy" | "RenewEnvironmentCopy" | "DeclareEnvironmentCopy" => CopyEnvironment,
        _ => return None,
    })
}

pub(super) trait SignatureExt: Sized {
    fn intern_tokens(&mut self, input: &str, pool: &mut TextPool) -> Result<(), SpanLimit>;
    fn remap_tokens(&mut self, arena_delta: u32, code_delta: u32) -> Result<(), SpanLimit>;
    fn read(tokens: Vec<Tok>, input: &str, pool: &TextPool, context: &Context) -> R<Option<Self>>;
}

impl SignatureExt for Signature {
    fn intern_tokens(&mut self, input: &str, pool: &mut TextPool) -> Result<(), SpanLimit> {
        for parameter in &mut self.0 {
            match &mut parameter.kind {
                ParameterKind::Delimited(_, _, Some(default)) => {
                    for tok in default {
                        pool.intern_tok(input, tok)?;
                    }
                }
                ParameterKind::Embellishments(entries) => {
                    for (_, default) in entries {
                        if let Some(tokens) = default {
                            for tok in tokens {
                                pool.intern_tok(input, tok)?;
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn remap_tokens(&mut self, arena_delta: u32, code_delta: u32) -> Result<(), SpanLimit> {
        for parameter in &mut self.0 {
            match &mut parameter.kind {
                ParameterKind::Delimited(_, _, Some(default)) => {
                    for tok in default {
                        TextPool::remap_tok(tok, arena_delta, code_delta)?;
                    }
                }
                ParameterKind::Embellishments(entries) => {
                    for (_, default) in entries {
                        if let Some(tokens) = default {
                            for tok in tokens {
                                TextPool::remap_tok(tok, arena_delta, code_delta)?;
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn read(tokens: Vec<Tok>, input: &str, pool: &TextPool, context: &Context) -> R<Option<Self>> {
        let mut tokens = spec_tokens(tokens, input, pool, context)?
            .into_iter()
            .peekable();
        let mut signature = Vec::new();
        let mut count = 0;
        let mut long = false;
        let mut adjacent = false;
        let mut processors = Vec::new();
        let mut steps = 0usize;
        while let Some(token) = tokens.next() {
            steps += 1;
            if steps & (DEADLINE_STEPS - 1) == 0 && context.check_deadline().is_err() {
                return Err(Stop::Late);
            }
            if blank(&token) {
                continue;
            }
            let text = token.text(input, pool);
            let kind = weavon_ast::match_name! { text,
                "+" => {
                    long = true;
                    continue;
                },
                "!" => {
                    adjacent = true;
                    continue;
                },
                "=" => {
                    if spec_argument(&mut tokens).is_none() {
                        return Ok(None);
                    }
                    continue;
                },
                ">" => {
                    let Some(arg) = spec_argument(&mut tokens) else { return Ok(None); };
                    if let Some(p) = Processor::read(arg, input, pool) {
                        if processors.len() == MAX_OPTION_TOKENS { return Ok(None); }
                        processors.push(p);
                    }
                    continue;
                },
                "m" => ParameterKind::Mandatory,
                "o" | "O" => {
                    let def = if text == "O" {
                        let Some(arg) = spec_argument(&mut tokens) else { return Ok(None); };
                        Some(arg)
                    } else { None };
                    ParameterKind::Delimited(
                        TokenPattern::Kind(Kind::Other('[')),
                        TokenPattern::Kind(Kind::Other(']')),
                        def,
                    )
                },
                "s" => ParameterKind::Test(TokenPattern::Kind(Kind::Other('*'))),
                "t" => {
                    let Some(next) = tokens.next() else { return Ok(None); };
                    ParameterKind::Test(TokenPattern::from_tok(&next, input, pool))
                },
                "d" | "D" | "r" | "R" => {
                    let (Some(a), Some(b)) = (tokens.next(), tokens.next()) else { return Ok(None); };
                    let def = if matches!(text, "D" | "R") {
                        let Some(arg) = spec_argument(&mut tokens) else { return Ok(None); };
                        Some(arg)
                    } else { None };
                    ParameterKind::Delimited(
                        TokenPattern::from_tok(&a, input, pool),
                        TokenPattern::from_tok(&b, input, pool),
                        def,
                    )
                },
                "v" => ParameterKind::Verbatim,
                "b" | "c" => ParameterKind::Body(text == "c"),
                "e" | "E" => {
                    let Some(m_arg) = spec_argument(&mut tokens) else { return Ok(None); };
                    let markers = spec_tokens(m_arg, input, pool, context)?;
                    let mut defaults = if text == "E" {
                        let Some(d_arg) = spec_argument(&mut tokens) else { return Ok(None); };
                        d_arg
                    } else { Vec::new() }.into_iter();
                    let entries = markers
                        .into_iter()
                        .filter(|token| !blank(token))
                        .take(MAX_ARGUMENTS + 1)
                        .map(|token| (TokenPattern::from_tok(&token, input, pool), spec_argument(&mut defaults)))
                        .collect::<Vec<_>>();
                    count += entries.len().saturating_sub(1);
                    ParameterKind::Embellishments(entries)
                },
                _ => return Ok(None),
            };
            count += 1;
            if count > MAX_ARGUMENTS {
                return Ok(None);
            }
            signature.push(Parameter {
                kind,
                long: std::mem::take(&mut long),
                adjacent: std::mem::take(&mut adjacent),
                processors: std::mem::take(&mut processors),
            });
        }
        Ok(Some(Self(signature)))
    }
}

/// Split letter runs between specifiers. Keep tokens inside groups intact.
fn spec_tokens(tokens: Vec<Tok>, input: &str, pool: &TextPool, context: &Context) -> R<Vec<Tok>> {
    let mut level = 0usize;
    let mut out = Vec::new();
    for (i, token) in tokens.into_iter().enumerate() {
        if i & (DEADLINE_STEPS - 1) == DEADLINE_STEPS - 1 && context.check_deadline().is_err() {
            return Err(Stop::Late);
        }
        match token.kind() {
            Kind::Open => level += 1,
            Kind::Close => level = level.saturating_sub(1),
            Kind::Letters if level == 0 => {
                // A parameter uses at most three letters. Keep one extra
                // letter so the parser can reject a longer run.
                let text = token.text(input, pool);
                out.extend(
                    text.char_indices()
                        .take(3 * MAX_ARGUMENTS + 1)
                        .map(|(offset, ch)| {
                            Tok::with_meta(
                                Kind::Letters,
                                token.span.slice(offset, ch.len_utf8()),
                                token.depth,
                                token.frozen,
                            )
                        }),
                );
                continue;
            }
            _ => {}
        }
        out.push(token);
    }
    Ok(out)
}

fn spec_argument(tokens: &mut impl Iterator<Item = Tok>) -> Option<Vec<Tok>> {
    let token = tokens.find(|tok| !blank(tok))?;
    if token.tag() != KindTag::Open {
        return Some(vec![token]);
    }
    let mut level = 0usize;
    let mut out = Vec::new();
    for token in tokens {
        match token.kind() {
            Kind::Open => level += 1,
            Kind::Close if level == 0 => return Some(out),
            Kind::Close => level -= 1,
            _ => {}
        }
        out.push(token);
    }
    None
}

trait ProcessorExt: Sized {
    fn read(tokens: Vec<Tok>, input: &str, pool: &TextPool) -> Option<Self>;
}

impl ProcessorExt for Processor {
    fn read(tokens: Vec<Tok>, input: &str, pool: &TextPool) -> Option<Self> {
        let mut tokens = tokens.into_iter().filter(|tok| !blank(tok));
        let first = tokens.next()?;
        let word = first.word(input, pool)?;
        weavon_ast::match_name! { word,
            "TrimSpaces" => Some(Self::Trim),
            "ReverseBoolean" => Some(Self::Reverse),
            "SplitList" | "SplitArgument" => {
                let count = if word == "SplitArgument" {
                    Some(
                        tokens_text_in(&spec_argument(&mut tokens)?, input, pool)
                            .parse::<usize>()
                            .ok()?
                            .checked_add(1)?
                            .min(MAX_OPTION_TOKENS),
                    )
                } else {
                    None
                };
                let delimiter = spec_argument(&mut tokens)?;
                let [token] = delimiter.as_slice() else {
                    return None;
                };
                Some(Self::Split(
                    TokenPattern::from_tok(token, input, pool),
                    count,
                ))
            },
            _ => None,
        }
    }
}

fn blank(tok: &Tok) -> bool {
    matches!(
        tok.tag(),
        KindTag::Space | KindTag::Newline | KindTag::Comment | KindTag::Par
    )
}

fn trim(tokens: &mut Vec<Tok>) {
    let end = tokens
        .iter()
        .rposition(|tok| !blank(tok))
        .map_or(0, |p| p + 1);
    tokens.truncate(end);
    let start = tokens.iter().take_while(|tok| blank(tok)).count();
    tokens.drain(..start);
}

enum Argument {
    Value(Vec<Tok>),
    Default(Vec<Tok>),
}

impl Argument {
    fn or_default(
        value: Option<Vec<Tok>>,
        default: &Option<Vec<Tok>>,
        parser: &mut Cold<'_, '_, '_>,
    ) -> R<Self> {
        Ok(match (value, default) {
            (Some(value), _) => Self::Value(value),
            (None, Some(default)) => Self::Default(default.clone()),
            (None, None) => Self::Value(parser.no_value()?),
        })
    }
}

impl<'a, 'c> Cold<'_, 'a, 'c> {
    /// Pandoc reads a definition without its arguments as an unknown command.
    fn definition_arguments_ahead(&self, definition: Definition) -> R<bool> {
        let arguments = match definition {
            Definition::Command(_) => 3,
            Definition::Environment(_) => 4,
            Definition::CopyCommand | Definition::CopyEnvironment => 2,
        };
        let is_name = |tok: &Tok| matches!(tok.kind(), Kind::Open | Kind::Word | Kind::Symbol(_));
        let ok = self.ahead().find(|tok| !blank(tok)).is_some_and(is_name)
            && self.count_arguments(0, arguments).0;
        if self.late.get() {
            return Err(Stop::Late);
        }
        Ok(ok)
    }

    fn skip_groups(&mut self) -> R<()> {
        let mut rounds = Rounds::default();
        while self
            .peek_raw()
            .is_some_and(|tok| tok.tag() == KindTag::Open)
        {
            self.round(&mut rounds)?;
            self.closed_argument()?;
        }
        Ok(())
    }

    pub(super) fn document_definition(&mut self, definition: Definition, origin: Origin) -> R<()> {
        if !self.definition_arguments_ahead(definition)? {
            return self.skip_groups();
        }
        let level = self.group_level;
        match definition {
            Definition::Command(mode) => {
                let name = self.defined_name()?;
                let spec = self.closed_argument()?;
                let body = self.closed_argument()?;
                if self.field.is_some() || name.is_empty() {
                    return Ok(());
                }
                if self.macros.contains_key(&name) && !matches!(mode, Redefinition::Replace) {
                    if matches!(mode, Redefinition::New) {
                        let mut msg = Text::with_capacity(1 + name.len());
                        msg.push('\\');
                        msg.push_str(&name);
                        let pos = self.origin_pos(origin);
                        self.context
                            .report(LogMessage::MacroAlreadyDefined(msg, pos));
                    }
                    return Ok(());
                }
                if !definitions::is_ignored_macro_def(&name)
                    && let Some(signature) =
                        Signature::read(spec, self.input, &self.pool, self.context)?
                {
                    let from_package = self.package_end.is_some();
                    self.define_macro(
                        name,
                        Macro {
                            parameters: 0,
                            default: None,
                            signature: Some(Arc::new(signature)),
                            body: body.into(),
                            delimiters: None,
                            from_package,
                            facts: BodyFacts::default(),
                        },
                        level,
                        false,
                    )?;
                }
            }
            Definition::Environment(mode) => {
                let name = self.defined_environment_name()?;
                let spec = self.closed_argument()?;
                let begin = self.closed_argument()?;
                let end = self.closed_argument()?;
                if self.field.is_some()
                    || name.is_empty()
                    || (self.environments.contains_key(&name)
                        && !matches!(mode, Redefinition::Replace))
                {
                    return Ok(());
                }
                if !definitions::is_ignored_macro_def(&name)
                    && let Some(signature) =
                        Signature::read(spec, self.input, &self.pool, self.context)?
                {
                    self.environments.define(
                        name,
                        EnvironmentMacro {
                            parameters: 0,
                            default: None,
                            signature: Some(Arc::new(signature)),
                            begin,
                            end,
                        },
                        level,
                        false,
                    );
                }
            }
            Definition::CopyCommand => {
                let name = self.defined_name()?;
                let target = self.defined_name()?;
                if self.field.is_none() && !name.is_empty() && !target.is_empty() {
                    let definition = match self.macros.get(&target).cloned() {
                        Some(existing) => existing,
                        None => Macro {
                            parameters: 0,
                            default: None,
                            signature: None,
                            body: vec![self.word_token(&target)?].into(),
                            delimiters: None,
                            from_package: self.package_end.is_some(),
                            facts: BodyFacts::default(),
                        },
                    };
                    if !definitions::is_ignored_macro_def(&name) {
                        self.define_macro(name, definition, level, false)?;
                    }
                }
            }
            Definition::CopyEnvironment => {
                let name = self.defined_environment_name()?;
                let target = self.defined_environment_name()?;
                if self.field.is_none() && !name.is_empty() && !target.is_empty() {
                    let definition = match self.environments.get(&target).cloned() {
                        Some(existing) => existing,
                        None => {
                            let target_tok = self.synthetic(Kind::Letters, &target)?;
                            let mut begin = vec![self.word_token("begin")?];
                            let braced = self.braced(vec![target_tok])?;
                            begin.extend(braced);
                            let mut end = vec![self.word_token("end")?];
                            end.extend_from_slice(begin.at(1..));
                            EnvironmentMacro {
                                parameters: 0,
                                default: None,
                                signature: None,
                                begin,
                                end,
                            }
                        }
                    };
                    self.environments.define(name, definition, level, false);
                }
            }
        }
        Ok(())
    }

    pub(super) fn expand_document_command(
        &mut self,
        name: &str,
        depth: u32,
        definition: &Macro,
        signature: &Signature,
    ) -> R<()> {
        let recorded = self.recorders.mark();
        let call = self.take_call_origin();
        self.bump();
        self.skip_word_spaces();
        let arguments = self.document_arguments(signature, None)?;
        self.recorders.truncate(recorded);
        if let Some(arguments) = arguments {
            self.push_macro(name, depth, definition, &arguments, call)?;
        }
        Ok(())
    }

    pub(super) fn document_environment_arguments(
        &mut self,
        signature: &Signature,
        name: &str,
    ) -> R<(Vec<Vec<Tok>>, Vec<Tok>, bool)> {
        let arguments = self
            .document_arguments(signature, Some(name))?
            .unwrap_or_default();
        let (body, closed) = if signature
            .0
            .iter()
            .any(|parameter| matches!(parameter.kind, ParameterKind::Body(_)))
        {
            (Vec::new(), true)
        } else {
            self.environment_body_tokens(name)?
        };
        Ok((arguments, body, closed))
    }

    fn document_arguments(
        &mut self,
        signature: &Signature,
        environment: Option<&str>,
    ) -> R<Option<Vec<Vec<Tok>>>> {
        self.split_text_runs();
        let mut entries = Vec::new();
        for parameter in &signature.0 {
            let argument = match &parameter.kind {
                ParameterKind::Mandatory => {
                    if parameter.long {
                        self.skip_blank();
                    }
                    let Some(tokens) = self.argument_tokens() else {
                        return Ok(None);
                    };
                    if !parameter.long && tokens.iter().any(|tok| tok.tag() == KindTag::Par) {
                        return Ok(None);
                    }
                    Argument::Value(tokens)
                }
                ParameterKind::Delimited(open, close, default) => {
                    let value = if self.take_marker(open, parameter.adjacent) {
                        self.document_delimited(open, close, parameter.long)
                    } else {
                        None
                    };
                    Argument::or_default(value, default, self)?
                }
                ParameterKind::Test(marker) => {
                    let yes = self.take_marker(marker, parameter.adjacent);
                    Argument::Value(self.boolean(yes)?)
                }
                ParameterKind::Verbatim => Argument::Value(self.document_verbatim()?),
                ParameterKind::Body(verbatim) => {
                    let Some(name) = environment else {
                        return Ok(None);
                    };
                    let (mut body, _) = self.environment_body_tokens(name)?;
                    if *verbatim {
                        let text = self.tokens_text_checked(&body)?;
                        body = self.verbatim_body(&text)?;
                    } else {
                        trim(&mut body);
                    }
                    Argument::Value(body)
                }
                ParameterKind::Embellishments(markers) => {
                    let mut values = vec![None; markers.len()];
                    loop {
                        let next = markers.iter().enumerate().position(|(index, (kind, _))| {
                            values.at(index).is_none()
                                && self.marker_gap(kind, parameter.adjacent).is_some()
                        });
                        let Some(index) = next else {
                            break;
                        };
                        self.take_marker(&markers[index].0, parameter.adjacent);
                        *values.at_mut(index) = Some(self.argument_tokens().unwrap_or_default());
                    }
                    for (value, (_, default)) in values.into_iter().zip(markers) {
                        let arg = Argument::or_default(value, default, self)?;
                        entries.push((arg, &parameter.processors));
                    }
                    continue;
                }
            };
            entries.push((argument, &parameter.processors));
        }
        // A default can refer to another argument. Resolve each default once
        // against the arguments supplied by the caller.
        let mut arguments: Vec<_> = entries
            .iter_mut()
            .map(|(entry, _)| match entry {
                Argument::Value(value) => std::mem::take(value),
                Argument::Default(_) => Vec::new(),
            })
            .collect();
        for (index, (entry, processors)) in entries.into_iter().enumerate() {
            if let Argument::Default(default) = entry {
                *arguments.at_mut(index) =
                    substitute(&default, &arguments, self.expansion_limit(), self.context)?
                        .ok_or_else(|| self.budget_spent("document argument"))?
                        .0;
            }
            for processor in processors.iter().rev() {
                self.process_argument(processor, arguments.at_mut(index))?;
            }
        }
        Ok(Some(arguments))
    }

    fn marker_gap(&self, marker: &TokenPattern, adjacent: bool) -> Option<usize> {
        let max = if adjacent { 1 } else { MAX_OPTION_TOKENS };
        self.ahead()
            .take(max)
            .enumerate()
            .find(|(_, tok)| {
                !matches!(
                    tok.tag(),
                    KindTag::Space | KindTag::Comment | KindTag::Newline
                )
            })
            .filter(|(_, tok)| marker.matches_marker(tok, self.input, &self.pool))
            .map(|(gap, _)| gap)
    }

    fn take_marker(&mut self, marker: &TokenPattern, adjacent: bool) -> bool {
        let Some(gap) = self.marker_gap(marker, adjacent) else {
            return false;
        };
        for _ in 0..gap {
            self.bump();
        }
        if matches!(marker, TokenPattern::Letters(_)) {
            self.argument_tokens();
        } else {
            self.bump();
        }
        true
    }

    fn document_delimited(
        &mut self,
        open: &TokenPattern,
        close: &TokenPattern,
        long: bool,
    ) -> Option<Vec<Tok>> {
        let mut braces = 0usize;
        let mut delimiters = 0usize;
        let mut out = Vec::new();
        while let Some(&token) = self.peek_raw() {
            match token.kind() {
                Kind::Par if !long => return None,
                Kind::Open => braces += 1,
                Kind::Close if braces == 0 => return None,
                Kind::Close => braces -= 1,
                _ if braces == 0 && close.matches(&token, self.input, &self.pool) => {
                    if delimiters == 0 {
                        self.bump();
                        return Some(out);
                    }
                    delimiters -= 1;
                }
                _ if braces == 0 && open.matches(&token, self.input, &self.pool) => {
                    delimiters += 1;
                }
                _ => {}
            }
            out.extend(self.bump());
        }
        None
    }

    fn document_verbatim(&mut self) -> R<Vec<Tok>> {
        self.skip_spaces();
        let Some(&start) = self.peek_raw() else {
            return Ok(Vec::new());
        };
        let text = if start.tag() == KindTag::Open {
            self.argument_source_text()
        } else {
            let start_text = self.tok_text(&start);
            let Some(delimiter) = start_text.chars().next() else {
                return Ok(Vec::new());
            };
            let mut part = start_text.at(delimiter.len_utf8()..).to_owned();
            let mut text = Text::default();
            // The closing character can be inside a token, for example a
            // comment. Tokenize only the suffix that follows it.
            self.bump();
            loop {
                if let Some((body, tail)) = part.split_once(delimiter) {
                    text.push_str(body);
                    let lhs = self.extensions.contains(Extension::LiterateHaskell);
                    let rest = self.tokenize(tail, lhs)?;
                    self.pending.extend(rest.into_iter().rev());
                    break;
                }
                text.push_str(&part);
                if self
                    .peek_raw()
                    .is_none_or(|tok| matches!(tok.tag(), KindTag::Newline | KindTag::Par))
                {
                    break;
                }
                let Some(token) = self.bump() else { break };
                part = self.tok_text(&token).to_owned();
            }
            text
        };
        Ok(vec![self.synthetic(Kind::Letters, &text)?])
    }

    fn verbatim_body(&mut self, body: &str) -> R<Vec<Tok>> {
        let mut tokens = Vec::new();
        for line in body.trim_matches(['\n', '\r']).lines() {
            if !tokens.is_empty() {
                tokens.push(self.synthetic(Kind::Symbol('\\'), "\\\\")?);
            }
            let text = line.replace(' ', "␣");
            tokens.push(self.synthetic(
                Kind::Verb {
                    trim_start: 0,
                    trim_end: 0,
                },
                &text,
            )?);
        }
        Ok(tokens)
    }

    fn process_argument(&mut self, processor: &Processor, argument: &mut Vec<Tok>) -> R<()> {
        match processor {
            Processor::Trim => trim(argument),
            Processor::Reverse => {
                if let Some(value) = boolean_value(argument, self.input, &self.pool) {
                    *argument = self.boolean(!value)?;
                }
            }
            Processor::Split(delimiter, count) => {
                let mut parts = vec![Vec::new()];
                let mut remaining = count.unwrap_or(usize::MAX).saturating_sub(1);
                let mut level = 0usize;
                for tok in std::mem::take(argument) {
                    match tok.kind() {
                        Kind::Open => level += 1,
                        Kind::Close => level = level.saturating_sub(1),
                        _ => {}
                    }
                    if level == 0
                        && delimiter.matches(&tok, self.input, &self.pool)
                        && remaining > 0
                    {
                        parts.push(Vec::new());
                        remaining -= 1;
                    } else if let Some(part) = parts.last_mut() {
                        part.push(tok);
                    }
                }
                for part in &mut parts {
                    trim(part);
                }
                if let Some(count) = count {
                    while parts.len() < *count {
                        parts.push(self.no_value()?);
                    }
                }
                let mut total_cost = 0usize;
                for part in &parts {
                    total_cost += token_cost_checked(part, self.context)? + 2;
                    if total_cost > self.expansion_limit() {
                        return Err(self.budget_spent("document argument"));
                    }
                }
                for part in parts {
                    let braced = self.braced(part)?;
                    argument.extend(braced);
                }
            }
        }
        Ok(())
    }

    fn word_token(&mut self, word: &str) -> R<Tok> {
        self.synthetic(Kind::Word, &weavon_ast::join_text!("\\", word))
    }

    fn boolean(&mut self, value: bool) -> R<Vec<Tok>> {
        Ok(vec![self.word_token(if value {
            "BooleanTrue"
        } else {
            "BooleanFalse"
        })?])
    }

    fn no_value(&mut self) -> R<Vec<Tok>> {
        Ok(vec![self.synthetic(Kind::Letters, "-NoValue-")?])
    }

    fn braced(&mut self, mut body: Vec<Tok>) -> R<Vec<Tok>> {
        let open = self.synthetic(Kind::Open, "{")?;
        let close = self.synthetic(Kind::Close, "}")?;
        body.insert(0, open);
        body.push(close);
        Ok(body)
    }

    pub(super) fn expand_document_helper(&mut self, name: &str, depth: u32) -> R<bool> {
        let (condition, true_branch, false_branch) = weavon_ast::match_name! { name,
            "IfNoValueTF" => ("NoValue", true, true),
            "IfNoValueT" => ("NoValue", true, false),
            "IfNoValueF" => ("NoValue", false, true),
            "IfValueTF" => ("Value", true, true),
            "IfValueT" => ("Value", true, false),
            "IfValueF" => ("Value", false, true),
            "IfBooleanTF" => ("Boolean", true, true),
            "IfBooleanT" => ("Boolean", true, false),
            "IfBooleanF" => ("Boolean", false, true),
            "IfBlankTF" => ("Blank", true, true),
            "IfBlankT" => ("Blank", true, false),
            "IfBlankF" => ("Blank", false, true),
            _ => return self.expand_document_utility(name, depth),
        };
        let branches = usize::from(true_branch) + usize::from(false_branch);
        if !self.arguments_ahead(1 + branches) {
            return Ok(false);
        }
        self.bump();
        let test = self.argument_tokens().unwrap_or_default();
        let answer = match condition {
            "Boolean" => boolean_value(&test, self.input, &self.pool).unwrap_or(false),
            "Blank" => test.iter().all(blank),
            _ => (self.tokens_text(&test).trim() == "-NoValue-") == (condition == "NoValue"),
        };
        let yes = true_branch.then(|| self.argument_tokens().unwrap_or_default());
        let no = false_branch.then(|| self.argument_tokens().unwrap_or_default());
        let out = if answer { yes } else { no }.unwrap_or_default();
        self.push_tokens(name, depth, out)?;
        Ok(true)
    }

    fn expand_document_utility(&mut self, name: &str, depth: u32) -> R<bool> {
        if matches!(name, "UseName" | "ExpandArgs")
            && !self
                .ahead_from(1)
                .find(|tok| !blank(tok))
                .is_some_and(|tok| tok.tag() == KindTag::Open)
        {
            return Ok(false);
        }
        if matches!(name, "ShowCommand" | "expandableinput") {
            self.as_ref().check_argument_slow(name, 1)?;
        }
        match name {
            "ShowCommand" => {
                self.bump();
                self.argument_tokens();
            }
            "ifstrequal" => {
                self.bump();
                let left = self.argument_source_text();
                let right = self.argument_source_text();
                let yes = self.argument_tokens().unwrap_or_default();
                let no = self.argument_tokens().unwrap_or_default();
                self.push_tokens(name, depth, if left == right { yes } else { no })?;
            }
            "BooleanTrue" | "BooleanFalse" => {
                self.bump();
                self.skip_word_spaces();
            }
            "UseName" => {
                self.bump();
                let target = self.nested(|p| p.argument_text())?;
                let tok = self.word_token(target.trim())?;
                self.push_tokens(name, depth, vec![tok])?;
            }
            "ExpandArgs" => {
                self.bump();
                let spec = self.argument_source_text();
                let mut out = self.argument_tokens().unwrap_or_default();
                for kind in spec.chars().take(MAX_ARGUMENTS) {
                    match kind {
                        'c' => {
                            let target = self.nested(|p| p.argument_text())?;
                            out.push(self.word_token(target.trim())?);
                        }
                        'N' => out.extend(self.argument_tokens().unwrap_or_default()),
                        _ => break,
                    }
                }
                self.push_tokens(name, depth, out)?;
            }
            "ProcessList" => {
                self.bump();
                let list = self.argument_tokens().unwrap_or_default();
                let command = self.argument_tokens().unwrap_or_default();
                let mut items = list.into_iter();
                let limit = self.expansion_limit();
                let mut out = Vec::new();
                let mut cost = 0;
                let command_cost = token_cost_checked(&command, self.context)?;
                let mut steps = 0usize;
                while let Some(item) = spec_argument(&mut items) {
                    steps += 1;
                    if steps & (DEADLINE_STEPS - 1) == 0 && self.context.check_deadline().is_err() {
                        return Err(Stop::Late);
                    }
                    cost += command_cost + token_cost_checked(&item, self.context)? + 2;
                    if cost > limit {
                        return Err(self.budget_spent(name));
                    }
                    out.extend_from_slice(&command);
                    let braced = self.braced(item)?;
                    out.extend(braced);
                }
                self.push_tokens(name, depth, out)?;
            }
            "inteval" | "fpeval" => {
                self.bump();
                let input = self.nested(|p| p.argument_text())?;
                let result = super::eval::evaluate(input.trim(), name == "inteval");
                let out = if let Some(result) = result {
                    vec![self.synthetic(Kind::Letters, &result)?]
                } else {
                    let lhs = self.extensions.contains(Extension::LiterateHaskell);
                    self.tokenize(&input, lhs)?
                };
                self.push_tokens(name, depth, out)?;
            }
            "dimeval" | "skipeval" => {
                self.bump();
                let out = self.argument_tokens().unwrap_or_default();
                self.push_tokens(name, depth, out)?;
            }
            "expandableinput" if !self.raw_tex() => {
                self.bump();
                self.star();
                self.skip_options()?;
                self.nested(|parser| parser.include_file(depth, false))?;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
}

fn boolean_value(tokens: &[Tok], input: &str, pool: &TextPool) -> Option<bool> {
    let mut tokens = tokens.iter().filter(|tok| !blank(tok));
    let token = tokens.next()?;
    if tokens.next().is_some() {
        return None;
    }
    match token.word(input, pool) {
        Some("BooleanTrue") => Some(true),
        Some("BooleanFalse") => Some(false),
        _ => None,
    }
}
