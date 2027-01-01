//! The template parser (`Text.DocTemplates.Parser`). It follows the Parsec
//! rules for consumed input, backtracking and error merging, so that an
//! error has the same text as in Pandoc.

use std::sync::Arc;
use weavon_ast::slicing::SliceExt as _;

use weavon_layout::{literal, space};

use crate::categories::is_letter;
use crate::parsec::{Failure, PErr, Pos};
use crate::render::Node;

mod grammar;

/// The largest block width of a pipe. A larger width gives this width.
pub(crate) const MAX_BLOCK_WIDTH: usize = 100_000;

/// The deepest partial nesting before `doctemplates` inserts `(loop)`.
const MAX_PARTIAL_NESTING: usize = 50;

/// The largest total number of partial loads permitted while compiling one
/// template, preventing exponential blowup in branching self-referential partials.
const MAX_PARTIAL_LOADS: usize = 10_000;

const MAX_OPEN_NESTS: usize = 1_000;

const RESERVED: [&str; 8] = [
    "if", "else", "endif", "elseif", "for", "endfor", "sep", "it",
];

/// An error that stops the parse at once.
#[derive(Clone, Copy)]
enum Fatal {
    Load,
    TooDeep,
    UnsafePartial,
}

#[derive(Clone, Copy)]
struct State {
    idx: usize,
    pos: Pos,
    partial_nesting: usize,
    breaking_spaces: bool,
    first_nonspace: Pos,
    nested_col: Option<u32>,
    inside_directive: bool,
}

struct Reply {
    consumed: bool,
    err: PErr,
}

impl Reply {
    fn empty(pos: Pos) -> Self {
        Reply {
            consumed: false,
            err: PErr::unknown(pos),
        }
    }
}

/// Haskell `isSpace`.
fn is_space(c: char) -> bool {
    matches!(
        c,
        '\t'..='\r'
            | ' '
            | '\u{a0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200a}'
            | '\u{202f}'
            | '\u{205f}'
            | '\u{3000}'
    )
}

fn is_spacy(c: char) -> bool {
    matches!(c, ' ' | '\n' | '\r' | '\t')
}

/// `toBreakable`: each run of spaces becomes a breakable space.
fn to_breakable(cs: &[char]) -> Node {
    let mut nodes = Vec::new();
    let mut rest = cs;
    while let Some(&first) = rest.first() {
        let spacy = is_spacy(first);
        let end = rest
            .iter()
            .position(|&c| is_spacy(c) != spacy)
            .unwrap_or(rest.len());
        let (run, tail) = rest.split_at(end);
        nodes.push(Node::Literal(if spacy {
            space()
        } else {
            literal(run.iter().collect::<String>())
        }));
        rest = tail;
    }
    Node::concat(nodes)
}

fn take_extension(path: &str) -> &str {
    let file = path.rsplit('/').next().unwrap_or(path);
    file.rfind('.').map_or("", |i| file.at(i..))
}

fn split_file_name(path: &str) -> (&str, &str) {
    match path.rfind('/') {
        Some(i) => (path.at(..=i), path.at(i + 1..)),
        None => ("", path),
    }
}

fn combine_always(dir: &str, file: &str) -> String {
    if dir.is_empty() {
        file.to_owned()
    } else if file.is_empty() || dir.ends_with('/') {
        weavon_ast::join_text!(dir, file)
    } else {
        weavon_ast::join_text!(dir, "/", file)
    }
}

/// The partial path of `doctemplates`: the partial name in the directory
/// of the template, with the extension of the template when the name has
/// none.
pub(crate) fn partial_path(template_path: &str, name: &str) -> String {
    let (dir, file) = split_file_name(template_path);
    if take_extension(name).is_empty() {
        combine_always(dir, &format!("{name}{}", take_extension(file)))
    } else if name.starts_with('/') {
        name.to_owned()
    } else {
        combine_always(dir, name)
    }
}

#[inline(never)]
pub(crate) fn safe_partial_path(template_path: &str, name: &str) -> Option<String> {
    if name.is_empty()
        || name.contains('\0')
        || name.starts_with(['/', '\\'])
        || name.as_bytes().get(1) == Some(&b':')
    {
        return None;
    }
    for segment in name.split(['/', '\\']) {
        if segment == ".." || segment.is_empty() {
            return None;
        }
    }
    let (dir, file) = split_file_name(template_path);
    let joined = if take_extension(name).is_empty() {
        combine_always(dir, &format!("{name}{}", take_extension(file)))
    } else {
        combine_always(dir, name)
    };
    Some(joined)
}

/// A parser adds to the reply of the parsers before it, as Parsec's bind does,
/// so a sequence of parsers needs no other work.
struct Parser<'a> {
    template_path: &'a str,
    input: Vec<char>,
    state: State,
    reply: Reply,
    load: &'a mut dyn FnMut(&str) -> Option<String>,
    record_messages: bool,
    allow_unsafe_partial_paths: bool,
    fatal: Option<Fatal>,
    depth: usize,
    pairs_depth: usize,
    max_depth: usize,
    open_nests: usize,
    /// Parsed partials that did not load another partial.
    partials: Vec<PartialEntry>,
    partial_loads: usize,
    names: Vec<String>,
}

type PartialEntry = (PartialKey, (Arc<Node>, bool, PErr));

/// The path, text and parser state that determine a partial parse.
#[derive(PartialEq, Eq)]
struct PartialKey {
    path: String,
    text: String,
    nesting: usize,
    depth: usize,
    pairs_depth: usize,
    open_nests: usize,
    breaking_spaces: bool,
    inside_directive: bool,
}

pub(crate) enum Error {
    Syntax(String),
    Load,
    TooDeep,
}

/// Only a syntax error needs the messages, so a second parse makes them. It
/// replays the partial texts, because a call of `load` can have effects.
#[cfg(test)]
pub(crate) fn compile(
    path: &str,
    source: &str,
    max_depth: usize,
    load: &mut dyn FnMut(&str) -> Option<String>,
) -> Result<Node, Error> {
    compile_with_mode(path, source, max_depth, false, load)
}

pub(crate) fn compile_with_mode(
    path: &str,
    source: &str,
    max_depth: usize,
    allow_unsafe_partial_paths: bool,
    load: &mut dyn FnMut(&str) -> Option<String>,
) -> Result<Node, Error> {
    let mut texts: Vec<String> = Vec::new();
    let mut loads = Vec::new();
    let result = parse(
        path,
        source,
        max_depth,
        false,
        allow_unsafe_partial_paths,
        &mut |path| {
            let text = load(path)?;
            let known = texts.iter().position(|known| *known == text);
            loads.push(known.unwrap_or(texts.len()));
            if known.is_none() {
                texts.push(text.clone());
            }
            Some(text)
        },
    );
    if !matches!(result, Err(Error::Syntax(_))) {
        return result;
    }
    let mut loads = loads.into_iter();
    parse(
        path,
        source,
        max_depth,
        true,
        allow_unsafe_partial_paths,
        &mut |_| texts.get(loads.next()?).cloned(),
    )
}

fn parse(
    path: &str,
    source: &str,
    max_depth: usize,
    record_messages: bool,
    allow_unsafe_partial_paths: bool,
    load: &mut dyn FnMut(&str) -> Option<String>,
) -> Result<Node, Error> {
    let pos = Pos::initial(0);
    let mut parser = Parser {
        template_path: path,
        input: source.chars().collect(),
        state: State {
            idx: 0,
            pos,
            partial_nesting: 1,
            breaking_spaces: false,
            first_nonspace: pos,
            nested_col: None,
            inside_directive: false,
        },
        reply: Reply::empty(pos),
        load,
        record_messages,
        allow_unsafe_partial_paths,
        fatal: None,
        depth: 0,
        pairs_depth: 0,
        max_depth,
        open_nests: 0,
        partials: Vec::new(),
        partial_loads: 0,
        names: vec![path.to_owned()],
    };
    let node = parser.template_then_eof();
    match (node, parser.fatal) {
        (_, Some(Fatal::Load)) => Err(Error::Load),
        (_, Some(Fatal::TooDeep)) => Err(Error::TooDeep),
        (_, Some(Fatal::UnsafePartial)) => Err(Error::Syntax(
            "unsafe partial path: path traversal and absolute paths are not permitted".to_owned(),
        )),
        (Some(node), None) => Ok(node),
        (None, None) => Err(Error::Syntax(parser.reply.err.format(&parser.names))),
    }
}

impl Parser<'_> {
    #[inline(never)]
    fn intern_name(&mut self, name: &str) -> u16 {
        if let Some(i) = self.names.iter().position(|n| n == name) {
            return i as u16;
        }
        let idx = self.names.len().min(u16::MAX as usize) as u16;
        if (idx as usize) == self.names.len() {
            self.names.push(name.to_owned());
        }
        idx
    }

    fn save(&self) -> State {
        #[cfg(test)]
        crate::steps::step();
        self.state
    }

    fn peek(&self) -> Option<char> {
        self.input.get(self.state.idx).copied()
    }

    fn since(&self, start: usize) -> &[char] {
        self.input.get(start..self.state.idx).unwrap_or_default()
    }

    fn text_since(&self, start: usize) -> String {
        self.since(start).iter().collect()
    }

    fn take_err(&mut self) -> PErr {
        let unknown = PErr::unknown(self.state.pos);
        std::mem::replace(&mut self.reply.err, unknown)
    }

    #[inline(never)]
    fn take_reply(&mut self) -> Reply {
        std::mem::replace(&mut self.reply, Reply::empty(self.state.pos))
    }

    #[inline(never)]
    fn merge_after(&mut self, before: Reply) {
        if !self.reply.consumed {
            let err = self.take_err();
            self.reply = Reply {
                consumed: before.consumed,
                err: before.err.merge_bind(err),
            };
        }
    }

    #[inline(never)]
    fn add(&mut self, consumed: bool, err: PErr) {
        let before = self.take_reply();
        self.reply = Reply { consumed, err };
        self.merge_after(before);
    }

    #[inline(never)]
    fn fail(&mut self, next: Option<char>, failure: Failure) {
        let pos = self.state.pos;
        let err = if self.record_messages {
            failure.explain(pos, next)
        } else {
            PErr::unknown(pos)
        };
        self.add(false, err);
    }

    fn guard(&mut self, ok: bool) -> Option<()> {
        self.add(false, PErr::unknown(self.state.pos));
        ok.then_some(())
    }

    fn stop<T>(&mut self, fatal: Fatal) -> Option<T> {
        self.fatal = Some(fatal);
        None
    }

    fn catchable(&self) -> bool {
        !self.reply.consumed && self.fatal.is_none()
    }

    /// Takes back a failure that used no input, as `<|> return` does.
    fn recover(&mut self, start: State) -> bool {
        let caught = self.catchable();
        if caught {
            self.state = start;
            self.reply.err = self.take_err().merge(PErr::unknown(start.pos));
        }
        caught
    }

    fn accept(&mut self, c: char) {
        self.state.idx += 1;
        self.state.pos.advance(c);
        self.reply = Reply {
            consumed: true,
            err: PErr::unknown(self.state.pos),
        };
    }

    fn satisfy(&mut self, label: &str, matches: fn(char) -> bool) -> Option<()> {
        #[cfg(test)]
        crate::steps::step();
        let next = self.peek();
        if let Some(c) = next
            && matches(c)
        {
            self.accept(c);
            return Some(());
        }
        self.fail(next, Failure::Satisfy(label));
        None
    }

    fn char_(&mut self, c: char) -> Option<()> {
        self.string(c.encode_utf8(&mut [0; 4]))
    }

    fn letter(&mut self) -> Option<()> {
        self.satisfy("letter", is_letter)
    }

    /// Parsec `string`: the error is at the start, and a mismatch after the
    /// first character is a consumed error.
    fn string(&mut self, s: &str) -> Option<()> {
        #[cfg(test)]
        crate::steps::step();
        let start = self.state;
        for expected in s.chars() {
            let next = self.peek();
            if next != Some(expected) {
                self.state = start;
                self.fail(next, Failure::Literal(s));
                return None;
            }
            self.accept(expected);
        }
        Some(())
    }

    /// Parsec `try`: a failure uses no input.
    fn attempt<T>(&mut self, parse: impl FnOnce(&mut Self) -> Option<T>) -> Option<T> {
        let before = self.take_reply();
        let found = parse(self);
        self.reply.consumed &= found.is_some() || self.fatal.is_some();
        self.merge_after(before);
        found
    }

    fn optional(&mut self, parse: &mut dyn FnMut(&mut Self) -> Option<()>) -> Option<bool> {
        let before = self.take_reply();
        let start = self.save();
        let found = parse(self).is_some();
        let done = found || self.recover(start);
        self.merge_after(before);
        done.then_some(found)
    }

    /// Repeats `item`. The error is only the error of the last try.
    fn many(&mut self, item: fn(&mut Self) -> Option<()>) -> Option<()> {
        let before = self.take_reply();
        let mut consumed = false;
        let done = loop {
            let start = self.save();
            self.take_reply();
            let found = item(self).is_some();
            if found && self.reply.consumed {
                consumed = true;
                continue;
            }
            let caught = !found && self.catchable();
            if caught {
                self.state = start;
            }
            break found || caught;
        };
        self.reply.consumed |= consumed;
        self.merge_after(before);
        done.then_some(())
    }

    fn many1(&mut self, item: fn(&mut Self) -> Option<()>) -> Option<()> {
        let start = self.state.idx;
        self.many(item)?;
        (self.state.idx > start).then_some(())
    }

    /// `<|>` over a list of parsers, in one stack frame.
    fn choice<T>(&mut self, alternatives: &[fn(&mut Self) -> Option<T>]) -> Option<T> {
        let before = self.take_reply();
        let start = self.save();
        let mut found = None;
        for alternative in alternatives {
            let failed = self.take_reply();
            found = alternative(self);
            if !self.reply.consumed {
                self.reply.err = failed.err.merge(self.take_err());
            }
            if found.is_some() || !self.catchable() {
                break;
            }
            self.state = start;
        }
        self.merge_after(before);
        found
    }

    fn look_ahead(&mut self, parse: &mut dyn FnMut(&mut Self) -> Option<()>) -> Option<()> {
        let before = self.take_reply();
        let start = self.save();
        let found = parse(self);
        if found.is_some() {
            self.state = start;
            self.take_reply();
        }
        self.merge_after(before);
        found
    }

    fn not_followed_by(&mut self, parse: fn(&mut Self) -> Option<()>) -> Option<()> {
        let before = self.take_reply();
        let start = self.save();
        let next = self.peek();
        let followed = parse(self).is_some();
        self.reply.consumed &= self.fatal.is_some();
        if followed {
            self.take_reply();
            self.fail(next, Failure::NotFollowedBy);
            self.state = start;
        }
        let done = !followed && self.recover(start);
        self.merge_after(before);
        done.then_some(())
    }

    fn eof(&mut self) -> Option<()> {
        let next = self.peek();
        self.fail(next, Failure::Eof);
        next.is_none().then_some(())
    }

    fn space_or_tab(&mut self) -> Option<()> {
        self.satisfy("", |c| c == ' ' || c == '\t')
    }

    fn space_or_tab_char(&mut self) -> Option<()> {
        self.choice(&[|s| s.char_(' '), |s| s.char_('\t')])
    }

    fn template_then_eof(&mut self) -> Option<Node> {
        let node = self.p_template()?;
        self.eof()?;
        Some(node)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_loads_each_time_and_shares_the_parse_for_identical_text() {
        let mut loads = Vec::new();
        let mut load = |path: &str| {
            loads.push(path.to_owned());
            Some("partial".into())
        };
        let Ok(node) = compile("main.txt", "$p()$$p()$", 128, &mut load) else {
            panic!("expected the template to compile");
        };
        assert_eq!(loads, ["p.txt", "p.txt"]);
        let Node::Concat(nodes) = node else {
            panic!("expected two partials");
        };
        let [Node::Partial(_, first), Node::Partial(_, second)] = nodes.as_slice() else {
            panic!("expected two partials");
        };
        assert!(Arc::ptr_eq(first, second));
    }

    #[test]
    fn partial_paths() {
        assert_eq!(partial_path("test/foobar.txt", "bad"), "test/bad.txt");
        assert_eq!(partial_path("", "bad"), "bad");
        assert_eq!(partial_path("dir/x.txt", "a.tex"), "dir/a.tex");
        assert_eq!(partial_path("x.txt", "sub/p"), "sub/p.txt");
        assert_eq!(partial_path("dir/x", "p"), "dir/p");
        assert_eq!(partial_path("dir/x.txt", "/abs.tex"), "/abs.tex");
    }

    #[test]
    fn breakable_runs() {
        let chars: Vec<char> = "a  b ".chars().collect();
        let Node::Concat(items) = to_breakable(&chars) else {
            unreachable!("four runs give a concatenation")
        };
        assert_eq!(items.len(), 4);
        assert_eq!(to_breakable(&[]), Node::Empty);
    }

    #[test]
    fn haskell_spaces() {
        assert!(is_space('\u{b}') && is_space('\u{3000}') && is_space('\u{a0}'));
        assert!(!is_space('\u{85}') && !is_space('\u{2028}') && !is_space('a'));
    }
}
