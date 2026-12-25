//! Decodes the built-in syntax definitions that `syntax_pack.rs` packs, and
//! tests the clean-room definitions (`MIT OR Apache-2.0`).

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, OnceLock};

use crate::syntax::{
    CharSet, Context, ContextName, ContextSwitch, KeywordAttr, KeywordList, ListItem, Matcher,
    NameMap, Re, Rule, RuleIndex, Syntax, WordSet, standard_delims,
};
use crate::token::TokenType;

pub(crate) struct LazyListCache {
    case_sensitive: OnceLock<Arc<WordSet>>,
    folded: OnceLock<Arc<WordSet>>,
}

impl LazyListCache {
    pub(crate) fn new() -> Self {
        Self {
            case_sensitive: OnceLock::new(),
            folded: OnceLock::new(),
        }
    }

    pub(crate) fn slot(&self, case_sensitive: bool) -> &OnceLock<Arc<WordSet>> {
        if case_sensitive {
            &self.case_sensitive
        } else {
            &self.folded
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct LazyContextStreams {
    pub(crate) text: &'static str,
    pub(crate) code: &'static str,
    pub(crate) chars: &'static str,
    pub(crate) targets: &'static str,
}

pub(crate) struct LazyContexts {
    pub(crate) names: Box<[&'static str]>,
    pub(crate) streams: Box<[LazyContextStreams]>,
    pub(crate) slots: Box<[OnceLock<Option<Box<Context>>>]>,
}

impl LazyContexts {
    #[inline]
    pub(crate) fn find(&self, name: &str) -> Option<usize> {
        let &first = self.names.first()?;
        if name.is_empty() || name == first {
            return Some(0);
        }
        self.names
            .get(1..)?
            .binary_search(&name)
            .ok()
            .map(|i| i + 1)
    }
}

pub(crate) struct LazySyntax {
    pub(crate) delims: CharSet,
    pub(crate) list_names: Box<[&'static str]>,
    pub(crate) list_raws: Box<[&'static str]>,
    pub(crate) list_flags: Box<[u8]>,
    pub(crate) list_cache: Box<[LazyListCache]>,
    pub(crate) list_budget: Mutex<(usize, usize, usize)>,
    pub(crate) contexts: Option<LazyContexts>,
}

impl LazySyntax {
    #[inline]
    pub(crate) fn find_list(&self, name: &str) -> Option<usize> {
        self.list_names.binary_search(&name).ok()
    }
}

impl std::fmt::Debug for LazySyntax {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LazySyntax")
            .field("lists", &self.list_names.len())
            .field(
                "contexts",
                &self.contexts.as_ref().map_or(0, |c| c.names.len()),
            )
            .finish()
    }
}

/// The licence of each clean-room syntax.
const LICENSE: &str = "MIT OR Apache-2.0";

/// The author of each clean-room syntax.
const AUTHOR: &str = "Weavon contributors (clean-room)";

pub(crate) const STREAMS: usize = 5;

const INCLUDED_LIST: usize = 31;

/// The most pops of one switch in a definition that is not damaged. A document
/// writer has no deeper context stack.
const MAX_POPS: usize = 128;

#[inline(never)]
pub(crate) fn decode_lazy<'a>(
    name: &str,
    short_name: &str,
    path: &str,
    extensions: impl Iterator<Item = &'a str>,
    [mut words, mut text, mut code, mut chars, mut targets]: [&'static str; STREAMS],
) -> Option<(Syntax, LazySyntax)> {
    let header_flags = take_number(&mut code)?;
    let has_metadata = header_flags & 1 != 0;
    let has_ctx_lens = header_flags & 2 != 0;
    let (author, version, license, filename) = if has_metadata {
        let author = take_text(&mut text)?.to_owned();
        let version = take_text(&mut text)?.to_owned();
        let license = take_text(&mut text)?.to_owned();
        let filename = path.rsplit(['/', '\\']).next().unwrap_or(path).to_owned();
        (author, version, license, filename)
    } else {
        (
            AUTHOR.to_owned(),
            "1".to_owned(),
            LICENSE.to_owned(),
            weavon_ast::join_text!(short_name.to_lowercase(), ".rs"),
        )
    };
    let mut delims = standard_delims();
    delims.extend(take_text(&mut text)?.chars());
    for c in take_text(&mut text)?.chars() {
        delims.remove(c);
    }

    let list_count = take_number(&mut code)?;
    if list_count > words.len() {
        return None;
    }
    let mut list_names = Vec::with_capacity(list_count);
    let mut list_raws = Vec::with_capacity(list_count);
    let mut list_flags = Vec::with_capacity(list_count);
    for _ in 0..list_count {
        list_names.push(take_text(&mut text)?);
        list_flags.push(u8::try_from(take_number(&mut code)?).ok()?);
        list_raws.push(take_text(&mut words)?);
    }

    let ctx_count = take_number(&mut code)?;
    if ctx_count == 0 || ctx_count > text.len() {
        return None;
    }
    let mut ctx_names = Vec::with_capacity(ctx_count);
    for _ in 0..ctx_count {
        ctx_names.push(take_text(&mut text)?);
    }
    let starting_context = (*ctx_names.first()?).to_owned();
    let list_cache = (0..list_count).map(|_| LazyListCache::new()).collect();
    let mut contexts = NameMap::default();
    let lazy_contexts = if ctx_count == 1 || has_ctx_lens {
        let mut streams = Vec::with_capacity(ctx_count);
        if ctx_count == 1 {
            streams.push(LazyContextStreams {
                text,
                code,
                chars,
                targets,
            });
        } else {
            let n = ctx_count - 1;
            let mut lens = vec![[0usize; 4]; n];
            for kind in 0..4 {
                for slot in &mut lens {
                    slot[kind] = take_number(&mut code)?;
                }
            }
            for [t_len, c_len, ch_len, tgt_len] in lens {
                let (ct, rest_t) = text.split_at_checked(t_len)?;
                let (cc, rest_c) = code.split_at_checked(c_len)?;
                let (cch, rest_ch) = chars.split_at_checked(ch_len)?;
                let (ctgt, rest_tgt) = targets.split_at_checked(tgt_len)?;
                text = rest_t;
                code = rest_c;
                chars = rest_ch;
                targets = rest_tgt;
                streams.push(LazyContextStreams {
                    text: ct,
                    code: cc,
                    chars: cch,
                    targets: ctgt,
                });
            }
            streams.push(LazyContextStreams {
                text,
                code,
                chars,
                targets,
            });
        }
        let slots = (0..ctx_count).map(|_| OnceLock::new()).collect();
        Some(LazyContexts {
            names: ctx_names.into_boxed_slice(),
            streams: streams.into_boxed_slice(),
            slots,
        })
    } else {
        let mut r = ContextReader {
            text,
            code,
            chars,
            targets,
            syntax: name,
            delims: &delims,
            lists: &list_names,
            contexts: &ctx_names,
            rules: Vec::new(),
            resolve_list: None,
        };
        for &ctx_name in &ctx_names {
            contexts.insert(ctx_name.to_owned(), r.context(ctx_name)?);
        }
        None
    };

    Some((
        Syntax {
            name: name.to_owned(),
            filename,
            short_name: short_name.to_owned(),
            lists: BTreeMap::new(),
            contexts,
            author,
            version,
            license,
            extensions: extensions.map(str::to_owned).collect(),
            starting_context,
        },
        LazySyntax {
            delims,
            list_names: list_names.into_boxed_slice(),
            list_raws: list_raws.into_boxed_slice(),
            list_flags: list_flags.into_boxed_slice(),
            list_cache,
            list_budget: Mutex::new((
                crate::syntax::MAX_RESOLVED_WORDS,
                crate::syntax::MAX_RESOLVED_BYTES,
                crate::registry::MAX_TOTAL_DEFINITION_BYTES,
            )),
            contexts: lazy_contexts,
        },
    ))
}

pub(crate) fn find_packed_list(
    [mut words, mut text, mut code, _, _]: [&'static str; STREAMS],
    target: &str,
) -> Option<&'static str> {
    let header_flags = take_number(&mut code)?;
    if header_flags & 1 != 0 {
        take_text(&mut text)?;
        take_text(&mut text)?;
        take_text(&mut text)?;
    }
    take_text(&mut text)?;
    take_text(&mut text)?;
    let list_count = take_number(&mut code)?;
    if list_count > words.len() {
        return None;
    }
    for _ in 0..list_count {
        let name = take_text(&mut text)?;
        let _flags = take_number(&mut code)?;
        let raw = take_text(&mut words)?;
        if name == target {
            return Some(raw);
        }
    }
    None
}

#[inline(never)]
pub(crate) fn decode_lazy_context(
    syntax_name: &str,
    lazy: &LazySyntax,
    lazy_ctxs: &LazyContexts,
    idx: usize,
    resolve_list: &mut dyn FnMut(usize, bool) -> Option<Arc<WordSet>>,
) -> Option<Context> {
    let streams = *lazy_ctxs.streams.get(idx)?;
    let name = *lazy_ctxs.names.get(idx)?;
    let mut r = ContextReader {
        text: streams.text,
        code: streams.code,
        chars: streams.chars,
        targets: streams.targets,
        syntax: syntax_name,
        delims: &lazy.delims,
        lists: &lazy.list_names,
        contexts: &lazy_ctxs.names,
        rules: Vec::new(),
        resolve_list: Some(resolve_list),
    };
    r.context(name)
}

pub(crate) enum PackedListEntry<'a> {
    Word(&'a str),
    Include(&'a str, &'a str),
}

pub(crate) fn for_each_packed_list_item(
    mut rest: &str,
    mut on_entry: impl FnMut(PackedListEntry<'_>) -> bool,
) {
    let mut last = String::new();
    while let Some(mark) = take_number(&mut rest) {
        let end = rest.bytes().position(|b| b < b' ').unwrap_or(rest.len());
        let Some((text, tail)) = rest.split_at_checked(end) else {
            return;
        };
        rest = tail;
        if mark == INCLUDED_LIST {
            let (syn, lst) = split_target_ref(text, "");
            if !on_entry(PackedListEntry::Include(syn, lst)) {
                return;
            }
            last.clear();
        } else {
            let shared = mark - 1;
            if shared > last.len() || !last.is_char_boundary(shared) {
                return;
            }
            last.truncate(shared);
            last.push_str(text);
            if !on_entry(PackedListEntry::Word(&last)) {
                return;
            }
        }
    }
}

pub(crate) fn single_included_list(raw: &str) -> Option<(&str, &str)> {
    let bytes = raw.as_bytes();
    if bytes.first() != Some(&(INCLUDED_LIST as u8)) {
        return None;
    }
    let tail = raw.get(1..)?;
    if tail.bytes().any(|b| b < b' ') {
        return None;
    }
    Some(split_target_ref(tail, ""))
}

pub(crate) fn decode_list_items(mut rest: &str) -> Option<Vec<ListItem>> {
    let mut items = Vec::with_capacity(rest.bytes().filter(|b| *b < b' ').count());
    while let Some(mark) = take_number(&mut rest) {
        let end = rest.bytes().position(|b| b < b' ').unwrap_or(rest.len());
        let (text, tail) = rest.split_at_checked(end)?;
        rest = tail;
        items.push(if mark == INCLUDED_LIST {
            let (syntax, list) = split_target(text, "");
            ListItem::IncludeList(syntax, list)
        } else {
            let shared = match items.last() {
                Some(ListItem::Item(last)) => last.get(..mark - 1)?,
                _ => "",
            };
            ListItem::Item([shared, text].concat())
        });
    }
    Some(items)
}

#[cfg(test)]
pub(crate) fn decode<'a>(
    name: &str,
    short_name: &str,
    path: &str,
    extensions: impl Iterator<Item = &'a str>,
    [mut words, mut text, mut code, mut chars, mut targets]: [&str; STREAMS],
) -> Option<Syntax> {
    let header_flags = take_number(&mut code)?;
    let has_metadata = header_flags & 1 != 0;
    let has_ctx_lens = header_flags & 2 != 0;
    let (author, version, license, filename) = if has_metadata {
        let author = take_text(&mut text)?.to_owned();
        let version = take_text(&mut text)?.to_owned();
        let license = take_text(&mut text)?.to_owned();
        let filename = path.rsplit(['/', '\\']).next().unwrap_or(path).to_owned();
        (author, version, license, filename)
    } else {
        (
            AUTHOR.to_owned(),
            "1".to_owned(),
            LICENSE.to_owned(),
            weavon_ast::join_text!(short_name.to_lowercase(), ".rs"),
        )
    };
    let mut delims = standard_delims();
    delims.extend(take_text(&mut text)?.chars());
    for c in take_text(&mut text)?.chars() {
        delims.remove(c);
    }

    let list_count = take_number(&mut code)?;
    if list_count > words.len() {
        return None;
    }
    let mut list_names = Vec::with_capacity(list_count);
    let mut lists = BTreeMap::new();
    for _ in 0..list_count {
        let list = take_text(&mut text)?;
        let _flags = take_number(&mut code)?;
        list_names.push(list);
        lists.insert(list.to_owned(), decode_list_items(take_text(&mut words)?)?);
    }

    let ctx_count = take_number(&mut code)?;
    if ctx_count == 0 || ctx_count > text.len() {
        return None;
    }
    let mut ctx_names = Vec::with_capacity(ctx_count);
    for _ in 0..ctx_count {
        ctx_names.push(take_text(&mut text)?);
    }
    let mut contexts = NameMap::default();
    if ctx_count == 1 || has_ctx_lens {
        let mut ctx_streams = Vec::with_capacity(ctx_count);
        if ctx_count == 1 {
            ctx_streams.push([text, code, chars, targets]);
        } else {
            let n = ctx_count - 1;
            let mut lens = vec![[0usize; 4]; n];
            for kind in 0..4 {
                for slot in &mut lens {
                    slot[kind] = take_number(&mut code)?;
                }
            }
            for [t_len, c_len, ch_len, tgt_len] in lens {
                let (ct, rest_t) = text.split_at_checked(t_len)?;
                let (cc, rest_c) = code.split_at_checked(c_len)?;
                let (cch, rest_ch) = chars.split_at_checked(ch_len)?;
                let (ctgt, rest_tgt) = targets.split_at_checked(tgt_len)?;
                text = rest_t;
                code = rest_c;
                chars = rest_ch;
                targets = rest_tgt;
                ctx_streams.push([ct, cc, cch, ctgt]);
            }
            ctx_streams.push([text, code, chars, targets]);
        }
        for (idx, [ct, cc, cch, ctgt]) in ctx_streams.into_iter().enumerate() {
            let ctx_name = *ctx_names.get(idx)?;
            let mut r = ContextReader {
                text: ct,
                code: cc,
                chars: cch,
                targets: ctgt,
                syntax: name,
                delims: &delims,
                lists: &list_names,
                contexts: &ctx_names,
                rules: Vec::new(),
                resolve_list: None,
            };
            contexts.insert(ctx_name.to_owned(), r.context(ctx_name)?);
        }
    } else {
        let mut r = ContextReader {
            text,
            code,
            chars,
            targets,
            syntax: name,
            delims: &delims,
            lists: &list_names,
            contexts: &ctx_names,
            rules: Vec::new(),
            resolve_list: None,
        };
        for &ctx_name in &ctx_names {
            contexts.insert(ctx_name.to_owned(), r.context(ctx_name)?);
        }
    }

    Some(Syntax {
        name: name.to_owned(),
        filename,
        short_name: short_name.to_owned(),
        lists,
        contexts,
        author,
        version,
        license,
        extensions: extensions.map(str::to_owned).collect(),
        starting_context: (*ctx_names.first()?).to_owned(),
    })
}

pub(crate) fn take_number(stream: &mut &str) -> Option<usize> {
    take_char(stream).map(|c| c as usize)
}

pub(crate) fn take_text<'a>(stream: &mut &'a str) -> Option<&'a str> {
    let (text, rest) = stream.split_once('\0')?;
    *stream = rest;
    Some(text)
}

fn take_char(stream: &mut &str) -> Option<char> {
    let mut chars = stream.chars();
    let c = chars.next()?;
    *stream = chars.as_str();
    Some(c)
}

struct ContextReader<'a, 'b> {
    text: &'a str,
    code: &'a str,
    chars: &'a str,
    targets: &'a str,
    syntax: &'b str,
    delims: &'b CharSet,
    lists: &'b [&'a str],
    contexts: &'b [&'a str],
    rules: Vec<Rule>,
    resolve_list: Option<&'b mut dyn FnMut(usize, bool) -> Option<Arc<WordSet>>>,
}

impl<'a> ContextReader<'a, '_> {
    fn number(&mut self) -> Option<usize> {
        take_number(&mut self.code)
    }

    fn text(&mut self) -> Option<&'a str> {
        take_text(&mut self.text)
    }

    fn char(&mut self) -> Option<char> {
        take_char(&mut self.chars)
    }

    fn attribute(&mut self) -> Option<TokenType> {
        TokenType::ALL.get(self.number()?).copied()
    }

    fn delimiters(&mut self) -> Option<CharSet> {
        let mut delims = self.delims.clone();
        delims.extend(self.text()?.chars());
        for c in self.text()?.chars() {
            delims.remove(c);
        }
        Some(delims)
    }

    fn context(&mut self, name: &str) -> Option<Context> {
        let flags = self.number()?;
        let attribute = self.attribute()?;
        let line_end_context = self.switch()?;
        let line_empty_context = if flags & 4 != 0 {
            self.switch()?
        } else {
            line_end_context.clone()
        };
        let fallthrough_context = if flags & 8 != 0 {
            self.switch()?
        } else {
            Vec::new()
        };
        Some(Context {
            name: name.to_owned(),
            syntax: self.syntax.to_owned(),
            rules: self.rules(attribute, 0)?,
            attribute,
            line_empty_context,
            line_end_context,
            fallthrough: flags & 1 != 0,
            fallthrough_context,
            dynamic: flags & 2 != 0,
            index: RuleIndex::default(),
        })
    }

    fn rules(&mut self, attribute: TokenType, depth: usize) -> Option<Vec<Rule>> {
        let start = self.rules.len();
        loop {
            let tag = self.number()?;
            if tag == 0 {
                return Some(self.rules.drain(start..).collect());
            }
            let rule = self.rule(tag - 1, attribute, depth)?;
            self.rules.push(rule);
        }
    }

    fn rule(&mut self, tag: usize, parent_attribute: TokenType, depth: usize) -> Option<Rule> {
        if tag == 13 {
            return Some(Rule {
                matcher: Matcher::IncludeRules(self.target()?),
                attribute: parent_attribute,
                include_attribute: false,
                word_delimiters: self.delims.clone(),
                dynamic: false,
                case_sensitive: true,
                children: Vec::new(),
                lookahead: false,
                first_non_space: false,
                column: None,
                context_switch: Vec::new(),
            });
        }
        let context_switch = self.switch()?;
        let flags = self.number()?;
        let attribute = self.attribute()?;
        let case_sensitive = flags & 4 == 0;
        let word_delimiters = if flags & 128 != 0 {
            self.delimiters()?
        } else {
            self.delims.clone()
        };
        let matcher = match tag {
            0 => Matcher::DetectChar(self.char()?),
            1 => Matcher::Detect2Chars(self.char()?, self.char()?),
            2 => Matcher::AnyChar(self.text()?.chars().collect()),
            3 => Matcher::StringDetect(self.text()?.to_owned()),
            4 => Matcher::WordDetect(self.text()?.to_owned()),
            5 | 19 => {
                let pattern = self.text()?.to_owned();
                Matcher::RegExpr(Box::new(Re::new(pattern, case_sensitive, tag == 19)))
            }
            6 | 7 => {
                let kw_cs = tag == 6;
                let kw_list = match self.number()? {
                    0 => KeywordList::Unresolved(self.text()?.to_owned()),
                    position => {
                        let list_idx = position - 1;
                        let list_name = *self.lists.get(list_idx)?;
                        if depth == 0
                            && let Some(resolve) = self.resolve_list.as_deref_mut()
                            && let Some(resolved) = resolve(list_idx, kw_cs)
                        {
                            KeywordList::Resolved(resolved)
                        } else {
                            KeywordList::Unresolved(list_name.to_owned())
                        }
                    }
                };
                Matcher::Keyword(
                    KeywordAttr {
                        case_sensitive: kw_cs,
                        delims: word_delimiters.clone(),
                    },
                    kw_list,
                )
            }
            8 => Matcher::LineContinue(self.char()?),
            9 => Matcher::DetectSpaces,
            10 => Matcher::DetectIdentifier,
            11 => Matcher::Int,
            12 => Matcher::Float,
            14 => Matcher::RangeDetect(self.char()?, self.char()?),
            15 => Matcher::HlCOct,
            16 => Matcher::HlCHex,
            17 => Matcher::HlCStringChar,
            18 => Matcher::HlCChar,
            20 => Matcher::IncludeRules(self.target()?),
            _ => return None,
        };
        let column = if flags & 16 != 0 {
            Some(self.number()?)
        } else {
            None
        };
        let children = if flags & 64 != 0 {
            self.rules(attribute, depth + 1)?
        } else {
            Vec::new()
        };
        Some(Rule {
            matcher,
            attribute,
            include_attribute: flags & 32 != 0,
            word_delimiters,
            dynamic: flags & 2 != 0,
            case_sensitive,
            children,
            lookahead: flags & 8 != 0,
            first_non_space: flags & 1 != 0,
            column,
            context_switch,
        })
    }

    fn switch(&mut self) -> Option<Vec<ContextSwitch>> {
        let number = self.number()?;
        let (pops, pushes) = (number / 8, number % 8);
        if pops > MAX_POPS {
            return None;
        }
        let mut out = Vec::with_capacity(pops + pushes);
        out.resize(pops, ContextSwitch::Pop);
        for _ in 0..pushes {
            out.push(ContextSwitch::Push(self.target()?));
        }
        Some(out)
    }

    fn target(&mut self) -> Option<ContextName> {
        Some(match take_number(&mut self.targets)? {
            0 => split_target(self.text()?, self.syntax),
            position => (
                self.syntax.to_owned(),
                (*self.contexts.get(position - 1)?).to_owned(),
            ),
        })
    }
}

fn split_target_ref<'a>(target: &'a str, current: &'a str) -> (&'a str, &'a str) {
    let (name, syntax) = target.split_once("##").unwrap_or((target, current));
    (syntax, name)
}

fn split_target(target: &str, current: &str) -> ContextName {
    let (syntax, name) = split_target_ref(target, current);
    (syntax.to_owned(), name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::regex::Regex;
    use crate::registry::Registry;
    use crate::token::TokenType::{DecVal, Normal, Operator};
    use crate::tokenizer::{REGEX_STEPS_PER_BYTE, tokenize, worst_regex_steps_per_byte};

    /// Each rule of a syntax, with the child rules.
    fn rules(syntax: &Syntax) -> Vec<(&Context, &Rule)> {
        let mut out = Vec::new();
        for context in syntax.contexts.values() {
            let mut stack: Vec<&Rule> = context.rules.iter().collect();
            while let Some(rule) = stack.pop() {
                out.push((context, rule));
                stack.extend(rule.children.iter());
            }
        }
        out
    }

    /// The context targets of a syntax that the registry does not have:
    /// `IncludeRules`, pushes of rules, line ends and fallthroughs.
    fn dangling(registry: &Registry, syntax: &Syntax) -> Vec<String> {
        let resolves = |(syn, name): &ContextName| {
            registry
                .get(syn)
                .and_then(|s| registry.resolve_context(s, name))
                .is_some()
        };
        let mut targets: Vec<(&str, &ContextName)> = Vec::new();
        for context in syntax.contexts.values() {
            for switch in context
                .line_end_context
                .iter()
                .chain(&context.line_empty_context)
                .chain(&context.fallthrough_context)
            {
                if let ContextSwitch::Push(target) = switch {
                    targets.push((&context.name, target));
                }
            }
        }
        for (context, rule) in rules(syntax) {
            if let Matcher::IncludeRules(target) = &rule.matcher {
                targets.push((&context.name, target));
            }
            for switch in &rule.context_switch {
                if let ContextSwitch::Push(target) = switch {
                    targets.push((&context.name, target));
                }
            }
        }
        let mut out: Vec<String> = targets
            .into_iter()
            .filter(|(_, target)| !resolves(target))
            .map(|(from, (syn, name))| format!("{} {from} -> {name}##{syn}", syntax.name))
            .collect();
        let list_exists = |syn: &str, list: &str| {
            registry
                .get_full(syn)
                .is_some_and(|s| s.lists.contains_key(list))
        };
        for (name, items) in &syntax.lists {
            for item in items {
                if let ListItem::IncludeList(syn, list) = item
                    && !list_exists(syn, list)
                {
                    out.push(format!("{} list {name} -> {list}##{syn}", syntax.name));
                }
            }
        }
        out.sort();
        out.dedup();
        out
    }

    fn all_clean_syntaxes() -> Vec<Syntax> {
        crate::registry::clean_definitions().collect()
    }

    fn words_of(syntax: &Syntax, list: &str) -> Vec<String> {
        let Some(items) = syntax.lists.get(list) else {
            unreachable!("missing list {list}");
        };
        items
            .iter()
            .filter_map(|item| match item {
                ListItem::Item(word) => Some(word.clone()),
                ListItem::IncludeList(_, _) => None,
            })
            .collect()
    }

    #[test]
    fn stylesheet_keyword_order_matches_the_original_lists() {
        let registry = Registry::embedded();
        let Some(css) = registry.lookup("CSS") else {
            unreachable!("missing CSS syntax");
        };
        let Some(scss) = registry.lookup("SCSS") else {
            unreachable!("missing SCSS syntax");
        };
        for (words, expected) in [
            (words_of(scss, "colors"), 0xbcb897b2d891019e),
            (words_of(css, "values"), 0xd5984f20b96c16d4),
            (words_of(scss, "values"), 0xab972bfbc127f9d0),
            (words_of(css, "properties"), 0x7d9f4d71cb48910d),
            (words_of(scss, "properties"), 0xd9a975cc6ac341eb),
        ] {
            let bytes = words.iter().flat_map(|word| word.bytes().chain([0]));
            let hash = bytes.fold(0xcbf29ce484222325u64, |hash, byte| {
                (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
            });
            assert_eq!(hash, expected);
        }
    }

    #[test]
    fn clean_syntaxes_have_the_clean_room_licence() {
        for syntax in all_clean_syntaxes() {
            assert_eq!(syntax.license(), "MIT OR Apache-2.0", "{}", syntax.name);
            assert_eq!(syntax.author, "Weavon contributors (clean-room)");
            assert!(syntax.context(&syntax.starting_context).is_some());
        }
    }

    /// The tokenizer reports a missing context only when it reaches the
    /// rule. This check finds each one before that.
    #[test]
    fn clean_targets_and_keyword_lists_resolve() {
        let registry = Registry::embedded();
        let mut missing = Vec::new();
        for syntax in all_clean_syntaxes() {
            missing.extend(dangling(registry, &syntax));
            for (context, rule) in rules(&syntax) {
                if let Matcher::Keyword(_, KeywordList::Unresolved(list)) = &rule.matcher
                    && !syntax.lists.contains_key(list)
                {
                    missing.push(format!("{} {}: list {list}", syntax.name, context.name));
                }
            }
        }
        assert_eq!(missing, Vec::<String>::new());
    }

    /// The contexts that the embedded definitions need from definitions
    /// that the crate does not have yet. Remove a row when a clean-room
    /// language adds the context.
    #[test]
    fn embedded_targets_that_do_not_resolve() {
        let registry = Registry::embedded();
        let missing: Vec<String> = registry
            .syntaxes()
            .flat_map(|s| dangling(registry, s))
            .collect();
        let syntaxes: std::collections::BTreeSet<&str> = missing
            .iter()
            .filter_map(|m| m.rsplit("##").next())
            .collect();
        assert_eq!(
            syntaxes.into_iter().collect::<Vec<_>>(),
            [""],
            "{missing:#?}"
        );
    }

    /// True when a repetition holds a repetition without a bound: such a
    /// pattern can take exponential time on a line that does not match.
    fn nested_repetition(re: &Regex, inside: bool) -> bool {
        match re {
            Regex::MatchSome(inner) => inside || nested_repetition(inner, true),
            Regex::MatchAlt(a, b) => nested_repetition(a, inside) || nested_repetition(b, inside),
            Regex::MatchConcat(parts) => parts.iter().any(|p| nested_repetition(p, inside)),
            Regex::AssertPositive(_, inner) | Regex::AssertNegative(_, inner) => {
                nested_repetition(inner, false)
            }
            Regex::MatchCapture(_, inner) | Regex::Possessive(inner) | Regex::Lazy(inner) => {
                nested_repetition(inner, inside)
            }
            _ => false,
        }
    }

    #[test]
    fn clean_regexes_compile_without_nested_repetition() {
        let mut bad = Vec::new();
        for syntax in all_clean_syntaxes() {
            for (context, rule) in rules(&syntax) {
                let Matcher::RegExpr(re) = &rule.matcher else {
                    continue;
                };
                match re.compiled_with(crate::regex::compile) {
                    Err(e) => bad.push(format!(
                        "{} {}: {}: {e}",
                        syntax.name, context.name, re.source
                    )),
                    Ok(compiled) if nested_repetition(&compiled.expression, false) => {
                        bad.push(format!(
                            "{} {}: {}: nested",
                            syntax.name, context.name, re.source
                        ));
                    }
                    Ok(_) => {}
                }
            }
        }
        assert_eq!(bad, Vec::<String>::new());
        assert!(nested("(a+)*b"));
    }

    fn nested(pattern: &str) -> bool {
        crate::regex::compile_expression(pattern, true, false)
            .is_ok_and(|re| nested_repetition(&re, false))
    }

    #[test]
    fn a_look_around_starts_a_new_repetition_scope() {
        assert!(!nested("(?:a|b(?!c*d))*"));
        assert!(nested("(?=(a+)*b)"));
    }

    /// A named fence opens its language only at the start of a line.
    #[test]
    fn named_fences_start_at_column_zero() {
        let registry = Registry::embedded();
        let second_line = |text: &str| -> Vec<TokenType> {
            let lines = registry
                .get("Markdown")
                .and_then(|syntax| tokenize(registry, syntax, text, 128).ok())
                .unwrap_or_default();
            lines
                .get(1)
                .map(|line| line.iter().map(|t| t.0).collect())
                .unwrap_or_default()
        };
        assert_eq!(
            second_line("```python\nx = 1\n```\n"),
            [Normal, Operator, Normal, DecVal]
        );
        assert_eq!(second_line("a ```python\nx = 1\n"), [Normal]);
    }

    /// Representative sample snippets for all 58 newly added clean-room languages.
    const NEW_LANGUAGE_SAMPLES: &[(&str, &str)] = &[
        ("abc", "X:1\nT:Scale\nK:C\n% comment\n|C D E F|G A B c|\n"),
        (
            "actionscript",
            "package { public class A { var x:int = 42; } }\n",
        ),
        (
            "ada",
            "-- comment\nprocedure Main is\n  X : Integer := 16#FF#;\nbegin\n  null;\nend Main;\n",
        ),
        (
            "agda",
            "module Main where\ndata Nat : Set where\n  zero : Nat\n",
        ),
        (
            "asn1",
            "Example DEFINITIONS ::= BEGIN\n  Item ::= SEQUENCE { id INTEGER }\nEND\n",
        ),
        (
            "asp",
            "<html><% Dim x : x = 1 : If x > 0 Then Response.Write(\"ok\") End If %></html>\n",
        ),
        (
            "ats",
            "fun fact (n: int): int = if n <= 1 then 1 else n * fact(n - 1)\n",
        ),
        (
            "boo",
            "# comment\ndef greet(name as string):\n    print \"hello\"\n",
        ),
        (
            "coldfusion",
            "<!--- comment ---><cfset x = 1><cfoutput>#x#</cfoutput>\n",
        ),
        (
            "context",
            "% comment\n\\starttext\nHello $x^2$.\n\\stoptext\n",
        ),
        (
            "crystal",
            "class Point\n  def initialize(@x : Int32)\n  end\nend\n",
        ),
        (
            "curry",
            "module Main where\nmain :: IO ()\nmain = putStrLn \"hi\"\n",
        ),
        (
            "debiancontrol",
            "Source: demo\nDepends: libc6 (>= 2.31), ${shlibs:Depends}\n",
        ),
        (
            "desktop",
            "[Desktop Entry]\nType=Application\nName=Demo\nExec=demo %F\n",
        ),
        (
            "djangotemplate",
            "{# note #}{% if user %}<p>{{ user.name|upper }}</p>{% endif %}\n",
        ),
        (
            "eiffel",
            "class HELLO\nfeature\n  make do print (\"hi\") end\nend\n",
        ),
        ("gap", "# comment\nf := function(x) return x + 1; end;\n"),
        (
            "gdscript",
            "@export var speed: float = 10.0\nfunc _ready() -> void:\n    pass\n",
        ),
        (
            "idl",
            "module Demo { interface Echo { string ping(in long n); }; };\n",
        ),
        (
            "idris",
            "module Main\nmain : IO ()\nmain = putStrLn \"hi\"\n",
        ),
        (
            "j",
            "NB. factorial\nf =: 3 : 'if. y <: 1 do. 1 else. y * f y - 1 end.'\n",
        ),
        (
            "jira",
            "h1. Title\n* item with {{code}} and [link|https://example.com]\n",
        ),
        ("jsp", "<%-- note --%><% String s = \"hi\"; %><p>${s}</p>\n"),
        ("k", "/ comment\nf:{if[x>0; x+1; 0]}\ns:`sym\n"),
        (
            "lex",
            "%{\n#include <stdio.h>\n%}\n%%\n[0-9]+ { return 1; }\n",
        ),
        (
            "lilypond",
            "\\version \"2.24.0\"\n\\relative c' { c4 d e f }\n",
        ),
        (
            "literatecurry",
            "Prose line\n> module Demo where\n> x :: Int\n> x = 1\n",
        ),
        (
            "mandoc",
            ".Dd December 1, 2026\n.Sh NAME\n.Nm demo\n.Nd example tool\n",
        ),
        (
            "mathematica",
            "(* comment *)\nf[x_] := Module[{y = 1}, Simplify[x + y]]\n",
        ),
        (
            "maxima",
            "/* comment */\nf(x) := if x > 0 then integrate(x^2, x) else %pi;\n",
        ),
        (
            "mediawiki",
            "== Heading ==\n[[Link|text]] {{Template|arg}} <!-- note -->\n",
        ),
        (
            "meson",
            "project('demo', 'c')\nexecutable('demo', 'main.c')\n",
        ),
        (
            "metafont",
            "% comment\nbeginchar(65, 10pt#, 10pt#, 0);\nnumeric x; x := 1;\nend;\n",
        ),
        (
            "modula3",
            "MODULE Main;\nVAR x: INTEGER := 42;\nBEGIN\nEND Main.\n",
        ),
        (
            "monobasic",
            "' comment\nModule Main\n  Sub Main()\n    Dim x As Integer = 1\n  End Sub\nEnd Module\n",
        ),
        ("noweb", "Prose [[x]]\n<<main>>=\nint x = 1;\n@\n"),
        (
            "ocamllex",
            "(* lex *)\nrule token = parse\n  | ['0'-'9']+ { 1 }\n  | eof { 0 }\n",
        ),
        (
            "ocamlyacc",
            "%token INT\n%start main\n%%\nmain: INT { $1 }\n",
        ),
        (
            "pascal",
            "program Demo;\nvar x: Integer;\nbegin\n  x := $10;\nend.\n",
        ),
        ("pike", "int main() { string s = \"hi\"; return 0; }\n"),
        (
            "postscript",
            "%%Title: Demo\n/inch { 72 mul } def\n1 inch 2 inch moveto showpage\n",
        ),
        (
            "povray",
            "#declare R = 1.5;\nsphere { <0, 1, 2>, R pigment { color rgb <1, 0, 0> } }\n",
        ),
        (
            "pure",
            "// comment\nlet x = 42;\nfact n = if n <= 1 then 1 else n * fact (n - 1);\n",
        ),
        (
            "purebasic",
            "; comment\nProcedure.i Add(a, b)\n  ProcedureReturn a + b\nEndProcedure\n",
        ),
        (
            "q",
            "/ comment\nt:([]a:1 2; b:`x`y)\nselect sum a by b from t\n",
        ),
        (
            "relaxng",
            "<!-- schema --><grammar><start><element name=\"doc\"><text/></element></start></grammar>\n",
        ),
        ("relaxngcompact", "# schema\nstart = element doc { text }\n"),
        (
            "roff",
            ".\\\" comment\n.TH DEMO 1\n.SH NAME\n\\fBdemo\\fR \\- tool\n",
        ),
        ("rtf", "{\\rtf1\\ansi{\\b Hello} \\'e9}\n"),
        (
            "sci",
            "// comment\nfunction y = f(x)\n  y = x' + %pi;\nendfunction\n",
        ),
        (
            "sgml",
            "<!DOCTYPE doc><!-- note --><doc id=\"1\">hi &amp; bye</doc>\n",
        ),
        (
            "stata",
            "* comment\nlocal n = 10\ngenerate double y = `n' + 1\n",
        ),
        (
            "texinfo",
            "@c comment\n@node Top\n@chapter Intro\nUse @code{weavon}.\n",
        ),
        ("textile", "h1. Heading\n* item with @code@ and [1]\n"),
        (
            "tlaplus",
            "---- MODULE Demo ----\nVARIABLE x\nInit == x = 0 /\\ TRUE\n====\n",
        ),
        (
            "xorg",
            "# config\nSection \"Device\"\n  Identifier \"GPU0\"\n  Option \"DRI\" \"true\"\nEndSection\n",
        ),
        (
            "xul",
            "<!-- ui --><window title=\"Demo\"><button label=\"OK\"/></window>\n",
        ),
        (
            "yacc",
            "%{\nint yylex(void);\n%}\n%token NUM\n%%\nexpr: NUM { $$ = $1; };\n",
        ),
    ];

    #[test]
    fn all_new_languages_resolve_and_tokenize_cleanly() {
        let registry = Registry::embedded();
        assert_eq!(NEW_LANGUAGE_SAMPLES.len(), 58);
        assert_eq!(registry.language_names().len(), 194);
        for &(lang, sample) in NEW_LANGUAGE_SAMPLES {
            let syntax = registry
                .lookup(lang)
                .unwrap_or_else(|| unreachable!("missing language: {lang}"));
            assert_eq!(syntax.short_name().to_lowercase(), lang);
            let lines = tokenize(registry, syntax, sample, 128)
                .unwrap_or_else(|e| unreachable!("tokenize failed for {lang}: {e}"));
            assert!(!lines.is_empty(), "{lang}: produced no lines");
            let has_styled = lines
                .iter()
                .flatten()
                .any(|(kind, text)| *kind != Normal && !text.is_empty());
            assert!(
                has_styled,
                "{lang}: tokenized only Normal tokens: {lines:?}"
            );
        }
    }

    /// The units of the adversarial lines. They open the constructs of the
    /// languages: strings, comments, templates, nesting.
    const ADVERSARIAL: &[&str] = &[
        "a",
        "1",
        " ",
        "\t",
        "\"",
        "'",
        "`",
        "/",
        "*",
        "\\",
        "(",
        "{",
        "[",
        "<",
        "$",
        "#",
        "-",
        ".",
        "=",
        "_",
        "@",
        "%",
        "!",
        "|",
        "a1",
        "0x",
        "1e",
        "\"a",
        "'a",
        "/*",
        "//",
        "{-",
        "--",
        "${",
        "f\"",
        "r'",
        "<a",
        "\\\"",
        "a.",
        "1.",
        "#{",
        "/a",
        "a(",
        "``",
        ")",
        "01",
        "0_",
        "[[",
        "[=[",
        "--[[",
        "$$",
        "$a$",
        "<<<",
        "<<'",
        "<<\"",
        "q{",
        "qq{",
        "m/",
        "s/",
        "@\"",
        "$\"",
        "\"\"\"",
        "#[",
        "@@",
        "::",
        "<?php",
        "?>",
        "__attribute__((",
        "AS $$",
        "DO $a$",
        "(*",
        "/+",
        "%{",
        "16#",
        "8'h",
        "#|",
    ];

    /// Each clean syntax runs over a line of 16 KiB of each unit and over a
    /// line of 128 KiB of all units. The regular expression work of each
    /// line stays far below the line budget, so the budget never changes a
    /// token. Work that grows faster than the line shows as many steps per
    /// byte already at 16 KiB. Deep nesting ends with the context stack
    /// error, and the writer then gives plain code.
    #[test]
    fn adversarial_lines_stay_within_the_budget() {
        let registry = Registry::embedded();
        let mixed = ADVERSARIAL
            .concat()
            .repeat((1 << 17) / ADVERSARIAL.concat().len());
        let mut lines: Vec<(String, String)> = ADVERSARIAL
            .iter()
            .map(|unit| (format!("{unit:?}"), unit.repeat((1 << 14) / unit.len())))
            .collect();
        lines.push(("all units".to_string(), mixed));
        let names: Vec<String> = crate::registry::clean_definitions()
            .map(|syntax| syntax.name)
            .collect();
        // Each syntax runs in its own thread.
        let bad: Vec<String> = std::thread::scope(|scope| {
            let handles: Vec<_> = names
                .iter()
                .map(|name| {
                    let lines = &lines;
                    scope.spawn(move || {
                        let Some(syntax) = registry.get(name) else {
                            return vec![format!("{name} is not in the registry")];
                        };
                        let mut bad = Vec::new();
                        for (unit, line) in lines {
                            match worst_regex_steps_per_byte(registry, syntax, line) {
                                Ok(steps) if steps <= REGEX_STEPS_PER_BYTE / 4 => {}
                                Err(e) if e.starts_with("Context stack deeper than 128") => {}
                                other => bad.push(format!("{name} {unit}: {other:?}")),
                            }
                        }
                        bad
                    })
                })
                .collect();
            handles
                .into_iter()
                .flat_map(|h| {
                    h.join()
                        .unwrap_or_else(|_| vec!["a thread failed".to_string()])
                })
                .collect()
        });
        assert_eq!(bad, Vec::<String>::new());
    }

    #[test]
    fn damaged_streams_give_no_definition() {
        // One context with the name `a` and no rule.
        let code = "\0\0\u{1}\0\0\0\0";
        let decode = |code: &str| {
            let streams = ["", "\0\0a\0", code, "", ""];
            super::decode("Damaged", "damaged", "", std::iter::empty(), streams)
        };
        assert!(decode(code).is_some_and(|syntax| syntax.contexts.len() == 1));
        for end in 0..code.len() {
            assert!(decode(&code[..end]).is_none(), "{end}");
        }
        // The last text has a switch of 139,263 pops and no push.
        for damaged in [
            "\0\u{10ffff}",
            "\0\0\u{10ffff}\0\0\0\0",
            "\0\0\u{1}\0\0\u{10fff8}\0",
        ] {
            assert!(decode(damaged).is_none(), "{damaged:?}");
        }
    }

    #[test]
    fn haskell_functions_and_js_ts_builtins_match_pandoc() {
        use crate::token::TokenType::{BuiltIn, Constant, Function, Preprocessor};

        let registry = Registry::embedded();

        // Haskell standard library functions highlight as Function (`fu`).
        let hs = registry.lookup("haskell").expect("haskell syntax");
        for name in [
            "approxRational",
            "inRange",
            "isAlphaNum",
            "isAscii",
            "isControl",
            "isHexDigit",
            "isOctDigit",
            "isPrint",
            "lexDigits",
            "lexLitChar",
            "rangeSize",
            "readDec",
            "readFloat",
            "readHex",
            "readInt",
            "readLitChar",
            "readOct",
            "readSigned",
            "showInt",
            "showLitChar",
            "showSigned",
        ] {
            let lines = tokenize(registry, hs, name, 128).expect("tokenize haskell");
            assert_eq!(lines, vec![vec![(Function, name.to_owned())]], "{name}");
        }

        // JavaScript builtins, constant-vs-call disambiguation, and uneval().
        let js = registry.lookup("javascript").expect("javascript syntax");
        for builtin in ["InternalError", "SIMD", "EventEmitter", "Stream", "Socket"] {
            let lines = tokenize(registry, js, builtin, 128).expect("tokenize js");
            assert_eq!(
                lines,
                vec![vec![(BuiltIn, builtin.to_owned())]],
                "{builtin}"
            );
        }
        let pi_const = tokenize(registry, js, "PI", 128).expect("tokenize js PI");
        assert_eq!(pi_const, vec![vec![(Constant, "PI".to_owned())]]);
        let pi_call = tokenize(registry, js, "PI()", 128).expect("tokenize js PI()");
        assert_eq!(
            pi_call,
            vec![vec![(Function, "PI".to_owned()), (Normal, "()".to_owned()),]]
        );
        let uneval_call = tokenize(registry, js, "uneval(x)", 128).expect("tokenize js uneval");
        assert_eq!(uneval_call[0][0], (Preprocessor, "uneval".to_owned()));

        // TypeScript inherits `functions##JavaScript` and Node/ES builtins.
        let ts = registry.lookup("typescript").expect("typescript syntax");
        for func in ["parseInt", "setTimeout", "eval", "require", "uneval"] {
            let code = format!("{func}(x)");
            let lines = tokenize(registry, ts, &code, 128).expect("tokenize ts");
            assert_eq!(
                lines[0][0],
                (Preprocessor, func.to_owned()),
                "typescript {func}"
            );
        }
        for builtin in ["EventEmitter", "InternalError", "Stream"] {
            let lines = tokenize(registry, ts, builtin, 128).expect("tokenize ts");
            assert_eq!(
                lines,
                vec![vec![(BuiltIn, builtin.to_owned())]],
                "typescript {builtin}"
            );
        }
    }
}
