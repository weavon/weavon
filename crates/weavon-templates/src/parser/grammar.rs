use std::sync::Arc;

use weavon_layout::{literal, space};

use super::{
    Fatal, MAX_BLOCK_WIDTH, MAX_OPEN_NESTS, MAX_PARTIAL_LOADS, MAX_PARTIAL_NESTING, Parser,
    PartialKey, RESERVED, Reply, State, is_space, partial_path, safe_partial_path, to_breakable,
};
use crate::categories::is_alphanumeric;
use crate::parsec::{Failure, PErr, Pos};
use crate::render::{Align, Node, Pipe, Variable};

struct Body {
    before: Reply,
    items: Vec<Node>,
    last_err: Option<PErr>,
}

/// An open `$^$`. It takes the rest of the template.
struct Nest {
    outer: Body,
    start: State,
    reply: Reply,
    old_col: Option<u32>,
    first: Option<Node>,
    rest: Vec<Node>,
    tail: Option<Tail>,
}

struct Tail {
    start: State,
    before: Reply,
    blanks: Vec<Node>,
}

enum Step {
    Body(Body),
    Nest(Box<Nest>),
    Done(Option<Node>),
}

impl Parser<'_> {
    /// Runs a parser one nesting level deeper.
    /// The depth check comes before the recursive call, so that excess
    /// nesting gives `TooDeep` before it uses more stack.
    fn deeper(&mut self, parse: fn(&mut Self) -> Option<Node>) -> Option<Node> {
        if self.depth >= self.max_depth {
            return self.stop(Fatal::TooDeep);
        }
        self.depth += 1;
        let node = parse(self);
        self.depth -= 1;
        node
    }

    pub(super) fn p_template(&mut self) -> Option<Node> {
        self.deeper(Self::p_template_body)
    }

    fn p_template_body(&mut self) -> Option<Node> {
        let before = self.take_reply();
        let mut stack: Vec<Box<Nest>> = Vec::new();
        let mut step = self.start_template();
        let node = loop {
            step = match step {
                Step::Body(body) => self.piece(body),
                Step::Nest(nest) => {
                    stack.push(nest);
                    self.open_nests += 1;
                    if self.open_nests > MAX_OPEN_NESTS {
                        Step::Done(self.stop(Fatal::TooDeep))
                    } else {
                        self.start_template()
                    }
                }
                Step::Done(node) => match stack.pop() {
                    None => break node,
                    Some(nest) => {
                        self.open_nests -= 1;
                        self.resume(nest, node)
                    }
                },
            };
        };
        self.merge_after(before);
        node
    }

    fn start_template(&mut self) -> Step {
        if self.p_comments().is_none() {
            return Step::Done(None);
        }
        Step::Body(Body {
            before: self.take_reply(),
            items: Vec::new(),
            last_err: None,
        })
    }

    fn piece(&mut self, body: Body) -> Step {
        let start = self.save();
        self.take_reply();
        if self.peek() == Some('$') {
            if self.p_enclosed(&mut |s| s.char_('^')).is_some() {
                return Step::Nest(Box::new(Nest {
                    outer: body,
                    start,
                    reply: self.take_reply(),
                    old_col: self.state.nested_col.replace(start.pos.column()),
                    first: None,
                    rest: Vec::new(),
                    tail: None,
                }));
            }
            self.state = start;
            self.take_reply();
        }
        let node = self.p_piece();
        self.take_piece(body, start, node)
    }

    fn take_piece(&mut self, mut body: Body, start: State, node: Option<Node>) -> Step {
        let done = match node {
            Some(node) if self.reply.consumed => {
                body.items.push(node);
                body.last_err = Some(self.take_reply().err);
                return Step::Body(body);
            }
            Some(_) => true,
            None => self.end_repeat(start, body.last_err),
        };
        self.reply.consumed |= !body.items.is_empty();
        self.merge_after(body.before);
        Step::Done(done.then(|| Node::concat(body.items)))
    }

    fn end_repeat(&mut self, start: State, last_err: Option<PErr>) -> bool {
        let caught = self.catchable();
        if caught {
            self.state = start;
            if let Some(last) = last_err {
                let err = self.take_err().merge(PErr::unknown(start.pos));
                self.reply.err = last.merge_bind(err);
            }
        }
        caught
    }

    fn add_to(&mut self, sum: &mut Reply) {
        let before = std::mem::replace(sum, Reply::empty(self.state.pos));
        self.merge_after(before);
        *sum = self.take_reply();
    }

    fn resume(&mut self, mut nest: Box<Nest>, node: Option<Node>) -> Step {
        if let Some(tail) = nest.tail.take() {
            self.merge_after(tail.before);
            let node = node.map(|next| Node::concat(tail.blanks).append(next));
            return self.end_tail(nest, tail.start, node);
        }
        if node.is_none() {
            return self.end_nest(nest, None);
        }
        nest.first = node;
        self.add_to(&mut nest.reply);
        self.next_tail(nest)
    }

    fn next_tail(&mut self, mut nest: Box<Nest>) -> Step {
        let start = self.save();
        self.take_reply();
        let Some(blanks) = self.p_blank_lines() else {
            return self.end_tail(nest, start, None);
        };
        nest.tail = Some(Tail {
            start,
            before: self.take_reply(),
            blanks,
        });
        Step::Nest(nest)
    }

    fn p_blank_lines(&mut self) -> Option<Vec<Node>> {
        let mut blanks = vec![self.p_blank_line()?];
        loop {
            let before = self.take_reply();
            let start = self.save();
            let blank = self.p_blank_line();
            let done = blank.is_none();
            if done && !self.end_repeat(start, None) {
                return None;
            }
            self.reply.consumed |= blanks.len() > 1;
            self.merge_after(before);
            blanks.extend(blank);
            if done {
                return Some(blanks);
            }
        }
    }

    fn end_tail(&mut self, mut nest: Box<Nest>, start: State, node: Option<Node>) -> Step {
        if let Some(node) = node {
            nest.rest.push(node);
            self.reply.consumed = true;
            self.add_to(&mut nest.reply);
            return self.next_tail(nest);
        }
        self.reply.consumed &= self.fatal.is_some();
        let done = self.end_repeat(start, None);
        self.reply.consumed |= !nest.rest.is_empty();
        let node = done.then(|| {
            self.state.nested_col = nest.old_col;
            let first = nest.first.take().unwrap_or_default();
            Node::Nested(Box::new(
                first.append(Node::concat(std::mem::take(&mut nest.rest))),
            ))
        });
        self.end_nest(nest, node)
    }

    fn end_nest(&mut self, nest: Box<Nest>, node: Option<Node>) -> Step {
        let nest = *nest;
        self.merge_after(nest.reply);
        let node = node.filter(|_| self.p_comments().is_some());
        self.take_piece(nest.outer, nest.start, node)
    }

    /// `pLit <|> pNewline <|> pDirective <|> pEscape`, then comments.
    fn p_piece(&mut self) -> Option<Node> {
        let node = self.choice(&[
            Self::p_lit,
            Self::p_newline,
            Self::p_conditional,
            Self::p_for_loop,
            Self::p_reflow_toggle,
            Self::p_nested_opening,
            Self::p_interpolate,
            Self::p_bare_partial,
            Self::p_escape,
        ])?;
        self.p_comments()?;
        Some(node)
    }

    fn p_comments(&mut self) -> Option<()> {
        self.many(Self::p_comment)
    }

    fn p_comment(&mut self) -> Option<()> {
        let column = self.state.pos.column();
        self.attempt(|s| s.string("$--"))?;
        self.many(|s| s.satisfy("", |c| c != '\n'))?;
        if column == 1 {
            self.p_newline_or_eof()?;
        }
        Some(())
    }

    fn p_line_ending(&mut self) -> Option<()> {
        self.choice(&[
            |s| s.string("\n"),
            |s| s.attempt(|s| s.string("\r\n")),
            |s| s.string("\r"),
        ])
    }

    fn p_newline_or_eof(&mut self) -> Option<()> {
        self.choice(&[Self::p_line_ending, Self::eof])
    }

    fn p_endline(&mut self) -> Option<usize> {
        self.attempt(|s| {
            s.p_line_ending()?;
            let end = s.state.idx;
            if let Some(col) = s.state.nested_col {
                s.many(Self::p_indent_char)?;
                s.guard(s.state.inside_directive || s.state.pos.column() >= col)?;
            }
            Some(end)
        })
    }

    fn p_indent_char(&mut self) -> Option<()> {
        let column = self.state.pos.column();
        self.guard(self.state.nested_col.is_some_and(|col| column < col))?;
        self.space_or_tab_char()
    }

    fn p_blank_line(&mut self) -> Option<Node> {
        self.attempt(|s| {
            let start = s.state.idx;
            s.p_line_ending()?;
            s.look_ahead(&mut Self::p_newline_or_eof)?;
            Some(Node::Literal(literal(s.text_since(start))))
        })
    }

    fn p_newline(&mut self) -> Option<Node> {
        self.attempt(|s| {
            let start = s.state.idx;
            let end = s.p_endline()?;
            let indent = s.state.idx;
            s.many(Self::space_or_tab_char)?;
            s.state.first_nonspace = s.state.pos;
            Some(Node::Literal(if s.state.breaking_spaces {
                space()
            } else {
                let mut text: String = s.since(start).iter().take(end - start).collect();
                text.extend(s.since(indent));
                literal(text)
            }))
        })
    }

    fn p_lit(&mut self) -> Option<Node> {
        let start = self.state.idx;
        self.many1(|s| s.satisfy("", |c| !matches!(c, '$' | '\n' | '\r')))?;
        let text = self.since(start);
        let blank = text.iter().all(|&c| c == ' ' || c == '\t');
        let node = if self.state.breaking_spaces {
            to_breakable(text)
        } else {
            Node::Literal(literal(text.iter().collect::<String>()))
        };
        if blank && self.state.pos.line() == 1 {
            self.state.first_nonspace = self.state.pos;
        }
        Some(node)
    }

    fn p_escape(&mut self) -> Option<Node> {
        self.attempt(|s| s.string("$$"))?;
        self.state.pos.retreat_column();
        Some(Node::Literal(literal("$")))
    }

    fn p_open(&mut self) -> Option<char> {
        self.choice(&[
            |s| {
                s.attempt(|s| {
                    s.char_('$')?;
                    s.not_followed_by(|s| s.choice(&[|s| s.char_('$'), |s| s.char_('{')]))?;
                    Some('$')
                })
            },
            |s| {
                s.attempt(|s| {
                    s.string("${")?;
                    s.not_followed_by(|s| s.char_('}'))?;
                    Some('}')
                })
            },
        ])
    }

    fn skip_spaces(&mut self) -> Option<()> {
        self.many(Self::space_or_tab)
    }

    fn p_close(&mut self, closer: char) -> Option<()> {
        self.skip_spaces()?;
        self.char_(closer)
    }

    fn p_enclosed(&mut self, parse: &mut dyn FnMut(&mut Self) -> Option<()>) -> Option<()> {
        self.attempt(|s| {
            let closer = s.p_open()?;
            s.skip_spaces()?;
            parse(s)?;
            s.p_close(closer)
        })
    }

    fn p_keyword_var(&mut self, keyword: &str) -> Option<Variable> {
        let mut var = None;
        self.p_enclosed(&mut |s| {
            s.attempt(|s| {
                s.string(keyword)?;
                s.char_('(')?;
                var = Some(s.p_var()?);
                s.char_(')')
            })
        })?;
        var
    }

    fn p_keyword(&mut self, keyword: &str) -> Option<()> {
        self.p_enclosed(&mut |s| s.string(keyword))
    }

    fn p_multiline(&mut self) -> Option<bool> {
        self.optional(&mut Self::skip_endline)
    }

    fn p_optional_endline(&mut self, multiline: bool) -> Option<()> {
        if multiline {
            self.p_multiline()?;
        }
        Some(())
    }

    fn inside_directive(
        &mut self,
        parse: fn(&mut Self, Variable) -> Option<Node>,
        var: Variable,
    ) -> Option<Node> {
        let old = std::mem::replace(&mut self.state.inside_directive, true);
        let node = parse(self, var);
        self.state.inside_directive = old;
        node
    }

    fn p_conditional(&mut self) -> Option<Node> {
        let var = self.p_keyword_var("if")?;
        self.inside_directive(Self::p_conditional_rest, var)
    }

    fn p_conditional_rest(&mut self, var: Variable) -> Option<Node> {
        let multiline = self.p_multiline()?;
        let then = self.p_template()?;
        let other = self.p_else_part(multiline)?;
        self.p_keyword("endif")?;
        self.p_optional_endline(multiline)?;
        Some(Node::conditional(var, then, other))
    }

    /// `option mempty (pElse multiline <|> pElseIf)`, written out so that
    /// the recursion through it needs no closure frames.
    fn p_else_part(&mut self, multiline: bool) -> Option<Node> {
        let before = self.take_reply();
        let start = self.save();
        let mut node = self.p_last_part("else", multiline);
        if node.is_none() && self.catchable() {
            self.state = start;
            let failed = self.take_reply();
            node = self.deeper(Self::p_else_if);
            if !self.reply.consumed {
                self.reply.err = failed.err.merge(self.take_err());
            }
            if node.is_none() && self.recover(start) {
                node = Some(Node::Empty);
            }
        }
        self.merge_after(before);
        node
    }

    /// `option mempty (pEnclosed (string "sep") *> ... *> pTemplate)`.
    fn p_sep_part(&mut self, multiline: bool) -> Option<Node> {
        let before = self.take_reply();
        let start = self.save();
        let mut node = self.p_last_part("sep", multiline);
        if node.is_none() && self.recover(start) {
            node = Some(Node::Empty);
        }
        self.merge_after(before);
        node
    }

    fn p_last_part(&mut self, keyword: &str, multiline: bool) -> Option<Node> {
        self.p_keyword(keyword)?;
        self.p_optional_endline(multiline)?;
        self.p_template()
    }

    fn p_else_if(&mut self) -> Option<Node> {
        let var = self.p_keyword_var("elseif")?;
        let multiline = self.p_multiline()?;
        let then = self.p_template()?;
        let other = self.p_else_part(multiline)?;
        Some(Node::conditional(var, then, other))
    }

    fn skip_endline(&mut self) -> Option<()> {
        self.p_endline()?;
        let mut pos = self.state.pos;
        self.look_ahead(&mut |s| {
            s.many(Self::space_or_tab_char)?;
            pos = s.state.pos;
            Some(())
        })?;
        self.state.first_nonspace = pos;
        Some(())
    }

    fn p_reflow_toggle(&mut self) -> Option<Node> {
        self.p_enclosed(&mut |s| s.char_('~'))?;
        self.state.breaking_spaces = !self.state.breaking_spaces;
        Some(Node::Empty)
    }

    fn p_nested_opening(&mut self) -> Option<Node> {
        self.p_enclosed(&mut |s| s.char_('^'))?;
        Some(Node::Empty)
    }

    fn p_for_loop(&mut self) -> Option<Node> {
        let var = self.p_keyword_var("for")?;
        self.inside_directive(Self::p_for_loop_rest, var)
    }

    fn p_for_loop_rest(&mut self, var: Variable) -> Option<Node> {
        let multiline = self.p_multiline()?;
        let prev_pairs = self.pairs_depth;
        self.pairs_depth = prev_pairs.saturating_add(count_pairs(&var.pipes));
        let body = self.p_template();
        self.pairs_depth = prev_pairs;
        let body = body?;
        let sep = self.p_sep_part(multiline)?;
        self.p_keyword("endfor")?;
        self.p_optional_endline(multiline)?;
        Some(Node::iterate(var, body, sep))
    }

    fn p_interpolate(&mut self) -> Option<Node> {
        let pos = self.state.pos;
        let (closer, var) = self.attempt(|s| {
            let closer = s.p_open()?;
            s.skip_spaces()?;
            let var = s.p_var()?;
            s.not_followed_by(|s| s.char_('('))?;
            Some((closer, var))
        })?;
        let node = self.p_interpolated(var)?;
        self.p_close(closer)?;
        self.handle_nesting(false, pos, node)
    }

    fn p_interpolated(&mut self, var: Variable) -> Option<Node> {
        let before = self.take_reply();
        let start = self.save();
        let mut node = self.p_applied_partial(&var);
        if node.is_none() && self.catchable() {
            self.state = start;
            let failed = self.take_reply();
            let sep = self.p_optional_sep();
            node = match sep {
                None => None,
                Some(None) => {
                    self.reply.err = failed.err.merge(self.take_err());
                    Some(Node::interpolate(var))
                }
                Some(Some(sep)) => {
                    let it = Node::interpolate(Variable {
                        parts: vec!["it".to_owned()],
                        pipes: Vec::new(),
                    });
                    Some(Node::iterate(var, it, sep))
                }
            };
        }
        self.merge_after(before);
        node
    }

    fn p_applied_partial(&mut self, var: &Variable) -> Option<Node> {
        self.char_(':')?;
        let name = self.p_partial_name()?;
        let prev_pairs = self.pairs_depth;
        self.pairs_depth = prev_pairs.saturating_add(count_pairs(&var.pipes));
        let node = self.p_partial(Some(var.clone()), &name);
        self.pairs_depth = prev_pairs;
        node
    }

    fn handle_nesting(&mut self, eat_endline: bool, pos: Pos, node: Node) -> Option<Node> {
        let begin_line = self.state.first_nonspace == pos;
        let end_of_line = self.optional(&mut |s| s.look_ahead(&mut Self::p_newline_or_eof))?;
        if eat_endline && begin_line {
            self.p_multiline()?;
        }
        let nested_col = self.state.nested_col;
        let keep = !begin_line
            || !end_of_line
            || matches!(node, Node::Nested(_))
            || pos.column() == 1
            || Some(pos.column()) == nested_col;
        Some(if keep {
            node
        } else {
            Node::Nested(Box::new(node))
        })
    }

    fn p_bare_partial(&mut self) -> Option<Node> {
        let pos = self.state.pos;
        let (closer, name) = self.attempt(|s| {
            let closer = s.p_open()?;
            s.skip_spaces()?;
            Some((closer, s.p_partial_name()?))
        })?;
        let node = self.p_partial(None, &name)?;
        self.p_close(closer)?;
        self.handle_nesting(true, pos, node)
    }

    fn p_partial_name(&mut self) -> Option<String> {
        self.attempt(|s| {
            let start = s.state.idx;
            s.many1(|s| {
                s.choice(&[
                    |s| s.satisfy("letter or digit", is_alphanumeric),
                    |s| s.satisfy("", |c| matches!(c, '_' | '-' | '.' | '/' | '\\')),
                ])
            })?;
            let name = s.text_since(start);
            s.string("()")?;
            Some(name)
        })
    }

    fn p_partial(&mut self, var: Option<Variable>, name: &str) -> Option<Node> {
        let old = self.state;
        let sep = self.p_optional_sep()?.unwrap_or_default();
        let path = if self.allow_unsafe_partial_paths {
            partial_path(self.template_path, name)
        } else {
            let Some(path) = safe_partial_path(self.template_path, name) else {
                return self.stop(Fatal::UnsafePartial);
            };
            path
        };
        self.partial_loads += 1;
        if self.state.partial_nesting > 0 && self.partial_loads > MAX_PARTIAL_LOADS {
            return self.stop(Fatal::TooDeep);
        }
        let Some(text) = (self.load)(&path) else {
            return self.stop(Fatal::Load);
        };
        let key = PartialKey {
            path,
            text,
            nesting: self.state.partial_nesting,
            depth: self.depth,
            pairs_depth: self.pairs_depth,
            open_nests: self.open_nests,
            breaking_spaces: self.state.breaking_spaces,
            inside_directive: self.state.inside_directive,
        };
        let known = self.partials.iter().find(|(k, _)| k == &key);
        let body = if let Some((_, (body, consumed, err))) = known {
            let (body, consumed, err) = (body.clone(), *consumed, err.clone());
            self.add(consumed, err);
            body
        } else {
            self.p_partial_body(key)?
        };
        self.state = State {
            idx: self.state.idx,
            pos: self.state.pos,
            ..old
        };
        let pipes = self.p_pipes(true)?;
        let partial = Node::Partial(pipes, body);
        Some(match var {
            Some(var) => Node::iterate(var, partial, sep),
            None => partial,
        })
    }

    /// Parses a partial. A cache hit must not hide a nested load.
    fn p_partial_body(&mut self, key: PartialKey) -> Option<Arc<Node>> {
        let loads = self.partial_loads;
        let before = self.take_reply();
        let node = if key.nesting > MAX_PARTIAL_NESTING {
            Some(Node::Literal(literal("(loop)")))
        } else {
            let text = key.text.strip_suffix('\n').unwrap_or(&key.text);
            let input = std::mem::replace(&mut self.input, text.chars().collect());
            let name_idx = self.intern_name(&key.path);
            let old = self.state;
            self.state = State {
                idx: 0,
                pos: Pos::initial(name_idx),
                partial_nesting: key.nesting + 1,
                nested_col: None,
                ..old
            };
            self.take_reply();
            let node = self.template_then_eof();
            self.input = input;
            self.state = old;
            node
        };
        let node = node.map(Arc::new);
        if self.partial_loads == loads
            && let Some(node) = &node
        {
            let reply = (node.clone(), self.reply.consumed, self.reply.err.clone());
            self.partials.push((key, reply));
        }
        self.merge_after(before);
        node
    }

    fn p_optional_sep(&mut self) -> Option<Option<Node>> {
        let mut sep = None;
        self.optional(&mut |s| {
            s.char_('[')?;
            let start = s.state.idx;
            s.many(|s| s.satisfy("", |c| c != ']'))?;
            sep = Some(Node::Literal(literal(s.text_since(start))));
            s.char_(']')
        })?;
        Some(sep)
    }

    fn p_var(&mut self) -> Option<Variable> {
        let mut start = self.state.idx;
        self.choice(&[Self::p_ident_part, |s| s.attempt(|s| s.string("it"))])?;
        let mut parts = vec![self.text_since(start)];
        let before = self.take_reply();
        loop {
            let state = self.save();
            self.take_reply();
            if self.char_('.').is_none() {
                self.state = state;
                self.reply.consumed = parts.len() > 1;
                self.merge_after(before);
                break;
            }
            start = self.state.idx;
            self.p_ident_part()?;
            parts.push(self.text_since(start));
        }
        let pipes = self.p_pipes(false)?;
        if self.pairs_depth.saturating_add(count_pairs(&pipes)) > self.max_depth {
            return self.stop(Fatal::TooDeep);
        }
        Some(Variable { parts, pipes })
    }

    fn p_pipes(&mut self, merge_last: bool) -> Option<Vec<Pipe>> {
        let before = self.take_reply();
        let mut pipes = Vec::new();
        let mut last = None;
        loop {
            let start = self.save();
            self.take_reply();
            if let Some(pipe) = self.p_pipe() {
                pipes.push(pipe);
                last = merge_last.then(|| self.take_err());
                continue;
            }
            let done = self.end_repeat(start, last);
            self.reply.consumed |= !pipes.is_empty();
            self.merge_after(before);
            return done.then_some(pipes);
        }
    }

    fn p_ident_part(&mut self) -> Option<()> {
        self.attempt(|s| {
            let start = s.state.idx;
            s.letter()?;
            s.many(|s| s.satisfy("", |c| is_alphanumeric(c) || c == '_' || c == '-'))?;
            let part = s.text_since(start);
            s.guard(!RESERVED.contains(&part.as_str()))
        })
    }

    fn p_pipe(&mut self) -> Option<Pipe> {
        self.char_('/')?;
        let start = self.state.idx;
        self.many1(Self::letter)?;
        let name = self.text_since(start);
        self.not_followed_by(Self::letter)?;
        Some(weavon_ast::match_name! { name.as_str(),
            "uppercase" => Pipe::Uppercase,
            "lowercase" => Pipe::Lowercase,
            "pairs" => Pipe::Pairs,
            "length" => Pipe::Length,
            "alpha" => Pipe::Alpha,
            "roman" => Pipe::Roman,
            "reverse" => Pipe::Reverse,
            "first" => Pipe::First,
            "rest" => Pipe::Rest,
            "last" => Pipe::Last,
            "allbutlast" => Pipe::AllButLast,
            "chomp" => Pipe::Chomp,
            "nowrap" => Pipe::NoWrap,
            "left" | "right" | "center" => {
                let align = match name.as_str() {
                    "left" => Align::Left,
                    "right" => Align::Right,
                    _ => Align::Center,
                };
                let width = self.p_block_width()?;
                self.many(Self::p_space)?;
                let left = self.p_border()?;
                let right = self.p_border()?;
                Pipe::Block(align, width, left, right)
            },
            _ => {
                self.fail(None, Failure::UnknownPipe(&name));
                return None;
            }
        })
    }

    fn p_space(&mut self) -> Option<()> {
        self.satisfy("space", is_space)
    }

    fn p_block_width(&mut self) -> Option<usize> {
        let before = self.take_reply();
        let width = self.attempt(|s| {
            s.many1(Self::p_space)?;
            let start = s.state.idx;
            s.many1(|s| s.satisfy("digit", |c| c.is_ascii_digit()))?;
            let value = s.since(start).iter().fold(0i64, |value, digit| {
                value
                    .wrapping_mul(10)
                    .wrapping_add(i64::from(digit.to_digit(10).unwrap_or(0)))
            });
            Some(usize::try_from(value).unwrap_or(0).min(MAX_BLOCK_WIDTH))
        });
        if width.is_none() && self.record_messages {
            self.reply.err = self.take_err().set_expect("integer parameter for pipe");
        }
        self.merge_after(before);
        width
    }

    /// One optional border of a block pipe, with the spaces after it.
    fn p_border(&mut self) -> Option<String> {
        let mut border = String::new();
        self.optional(&mut |s| {
            s.char_('"')?;
            let start = s.state.idx;
            s.many(|s| {
                s.choice(&[
                    |s| s.satisfy("", |c| c != '"' && c != '\\'),
                    |s| {
                        s.char_('\\')?;
                        s.satisfy("", |_| true)
                    },
                ])
            })?;
            let mut chars = s.since(start).iter();
            while let Some(&c) = chars.next() {
                border.extend(if c == '\\' { chars.next() } else { Some(&c) });
            }
            s.char_('"')?;
            s.many(Self::p_space)
        })?;
        Some(border)
    }
}

fn count_pairs(pipes: &[Pipe]) -> usize {
    pipes.iter().filter(|p| matches!(p, Pipe::Pairs)).count()
}
