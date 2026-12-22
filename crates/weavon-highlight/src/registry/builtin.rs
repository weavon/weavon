use std::sync::OnceLock;

use super::{BUILTIN_COUNT, HOT_PREFIX_LEN, INDEX_RAW_LEN};
use crate::clean;
use crate::syntax::{Matcher, Rule, Syntax};
use weavon_core::lzma_decompress_prefix;

/// The solid LZMA1 stream of compact binary syntax definitions, ordered with
/// common languages first so early-stop prefix decoding stays sub-millisecond.
static SYNTAX_BLOB: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/syntaxes.lzma"));

type Span = (u16, u16);

#[derive(Debug)]
pub(super) struct BuiltinMeta {
    name: Span,
    short_name: Span,
    extensions: Span,
    /// An empty path identifies a clean-room definition.
    path: Span,
    start: u32,
    len: u16,
}

struct CReader<'a>(&'a [u8]);

impl<'a> CReader<'a> {
    fn u8(&mut self) -> Option<u8> {
        let (&first, rest) = self.0.split_first()?;
        self.0 = rest;
        Some(first)
    }
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, tail) = self.0.split_at_checked(n)?;
        self.0 = tail;
        Some(head)
    }
    fn varint(&mut self) -> Option<u64> {
        let mut value = 0u64;
        let mut shift = 0u32;
        loop {
            let b = self.u8()?;
            if shift >= 64 {
                return None;
            }
            value |= u64::from(b & 0x7f) << shift;
            if b & 0x80 == 0 {
                return Some(value);
            }
            shift += 7;
        }
    }
    fn vu32(&mut self) -> Option<u32> {
        u32::try_from(self.varint()?).ok()
    }
    fn usize(&mut self) -> Option<usize> {
        usize::try_from(self.varint()?).ok()
    }
    fn nul_bytes(&mut self) -> Option<&'a [u8]> {
        let pos = self.0.iter().position(|&b| b == 0)?;
        let (head, tail) = self.0.split_at(pos);
        self.0 = tail.get(1..)?;
        Some(head)
    }
    fn resolve_ref(&mut self, table: &[&'a [u8]]) -> Option<&'a [u8]> {
        let id = self.usize()?;
        if id == 0 {
            self.nul_bytes()
        } else {
            table.get(id - 1).copied()
        }
    }
}

pub(super) struct BuiltinIndex {
    text: Box<str>,
    pub(super) metas: Box<[BuiltinMeta]>,
    pub(super) by_name: Box<[u8]>,
    pub(super) by_short_name: Box<[u8]>,
    hot_prefix: Box<[u8]>,
}

static BUILTIN_INDEX_CELL: OnceLock<Box<BuiltinIndex>> = OnceLock::new();

#[inline(never)]
fn load_builtin_index() -> Box<BuiltinIndex> {
    let raw = lzma_decompress_prefix(SYNTAX_BLOB, HOT_PREFIX_LEN).unwrap_or_default();
    let Some(mut index) = decode_builtin_index(raw.get(..INDEX_RAW_LEN).unwrap_or_default()) else {
        return Box::new(BuiltinIndex {
            text: Box::from(""),
            metas: Box::from([]),
            by_name: Box::from([]),
            by_short_name: Box::from([]),
            hot_prefix: Box::from([]),
        });
    };
    index.hot_prefix = raw.into_boxed_slice();
    Box::new(index)
}

fn decode_builtin_index(raw: &[u8]) -> Option<BuiltinIndex> {
    let mut r = CReader(raw);
    let text_len = r.vu32()? as usize;
    let text = std::str::from_utf8(r.take(text_len)?).ok()?.into();
    let mut metas = Vec::with_capacity(BUILTIN_COUNT);
    for _ in 0..BUILTIN_COUNT {
        let mut span = || -> Option<Span> {
            let s = u16::try_from(r.vu32()?).ok()?;
            let len = u16::try_from(r.vu32()?).ok()?;
            Some((s, s.checked_add(len)?))
        };
        let name = span()?;
        let short_name = span()?;
        let extensions = span()?;
        let path = span()?;
        let start = r.vu32()?;
        let len = u16::try_from(r.vu32()?).ok()?;
        metas.push(BuiltinMeta {
            name,
            short_name,
            extensions,
            path,
            start,
            len,
        });
    }
    let by_name = Box::from(r.take(BUILTIN_COUNT)?);
    let by_short_name = Box::from(r.take(BUILTIN_COUNT)?);
    Some(BuiltinIndex {
        text,
        metas: metas.into_boxed_slice(),
        by_name,
        by_short_name,
        hot_prefix: Box::from([]),
    })
}

pub(super) fn builtin_index() -> &'static BuiltinIndex {
    BUILTIN_INDEX_CELL.get_or_init(load_builtin_index)
}

pub(super) fn builtins() -> &'static [BuiltinMeta] {
    &builtin_index().metas
}

fn index_text((start, end): Span) -> &'static str {
    builtin_index()
        .text
        .get(usize::from(start)..usize::from(end))
        .unwrap_or_default()
}

impl BuiltinMeta {
    pub(super) fn name(&self) -> &'static str {
        index_text(self.name)
    }

    pub(super) fn short_name(&self) -> &'static str {
        index_text(self.short_name)
    }

    pub(super) fn extensions(&self) -> impl Iterator<Item = &'static str> {
        index_text(self.extensions).split_terminator('\0')
    }

    pub(super) fn path(&self) -> &'static str {
        index_text(self.path)
    }
}

/// Expands a compact syntax payload written by `build.rs` back into the
/// varint-length-prefixed binary format consumed by [`clean::decode`].
#[inline(never)]
fn expand_syntax(compact: &[u8]) -> Option<Vec<u8>> {
    fn put_varint(out: &mut Vec<u8>, mut value: u64) {
        while value >= 0x80 {
            out.push(((value as u8) & 0x7f) | 0x80);
            value >>= 7;
        }
        out.push(value as u8);
    }

    fn put_bytes(out: &mut Vec<u8>, s: &[u8]) {
        put_varint(out, s.len() as u64);
        out.extend_from_slice(s);
    }

    fn expand_switch<'a>(r: &mut CReader<'a>, out: &mut Vec<u8>, ctxs: &[&'a [u8]]) -> Option<()> {
        let tag = r.u8()?;
        out.push(tag);
        match tag {
            0 => {}
            1 => out.push(r.u8()?),
            2 => put_bytes(out, r.resolve_ref(ctxs)?),
            3 => {
                out.push(r.u8()?);
                put_bytes(out, r.resolve_ref(ctxs)?);
            }
            4 => {
                let count = r.usize()?;
                put_varint(out, count as u64);
                for _ in 0..count {
                    let st = r.u8()?;
                    out.push(st);
                    match st {
                        0 => {}
                        1 => put_bytes(out, r.resolve_ref(ctxs)?),
                        2 => {
                            put_bytes(out, r.nul_bytes()?);
                            put_bytes(out, r.nul_bytes()?);
                        }
                        _ => return None,
                    }
                }
            }
            _ => return None,
        }
        Some(())
    }

    fn expand_rule<'a>(
        r: &mut CReader<'a>,
        out: &mut Vec<u8>,
        ctxs: &[&'a [u8]],
        lists: &[&'a [u8]],
    ) -> Option<()> {
        let tag = r.u8()?;
        out.push(tag);
        if tag == 13 {
            put_bytes(out, r.resolve_ref(ctxs)?);
            return Some(());
        }
        match tag {
            0 | 8 => put_varint(out, r.varint()?),
            1 | 14 => {
                put_varint(out, r.varint()?);
                put_varint(out, r.varint()?);
            }
            2 | 3 | 4 | 5 | 19 => put_bytes(out, r.nul_bytes()?),
            6 | 7 => put_bytes(out, r.resolve_ref(lists)?),
            9..=12 | 15..=18 => {}
            20 => {
                let syn = r.nul_bytes()?;
                put_bytes(out, syn);
                let ctx = if syn.is_empty() {
                    r.resolve_ref(ctxs)?
                } else {
                    r.nul_bytes()?
                };
                put_bytes(out, ctx);
            }
            _ => return None,
        }
        out.push(r.u8()?); // attribute
        let flags = r.u8()?;
        out.push(flags);
        if flags & 16 != 0 {
            put_varint(out, r.varint()?);
        }
        if flags & 128 != 0 {
            put_bytes(out, r.nul_bytes()?);
            put_bytes(out, r.nul_bytes()?);
        }
        expand_switch(r, out, ctxs)?;
        if flags & 64 != 0 {
            let count = r.usize()?;
            put_varint(out, count as u64);
            for _ in 0..count {
                expand_rule(r, out, ctxs, lists)?;
            }
        }
        Some(())
    }

    let mut r = CReader(compact);
    let mut out = Vec::with_capacity(compact.len() + compact.len() / 2);

    let hf = r.u8()?;
    out.push(hf);
    if hf & 1 != 0 {
        for _ in 0..3 {
            put_bytes(&mut out, r.nul_bytes()?);
        }
    }
    put_bytes(&mut out, r.nul_bytes()?);
    put_bytes(&mut out, r.nul_bytes()?);

    let list_count = r.usize()?;
    put_varint(&mut out, list_count as u64);
    let mut list_names = Vec::with_capacity(list_count);
    let mut joined = Vec::new();
    let mut prev_word = Vec::new();
    for _ in 0..list_count {
        let name = r.nul_bytes()?;
        list_names.push(name);
        put_bytes(&mut out, name);
        let kind = r.u8()?;
        out.push(kind);
        match kind {
            0 => {
                let word_count = r.usize()?;
                joined.clear();
                prev_word.clear();
                for i in 0..word_count {
                    let lcp = usize::from(r.u8()?);
                    let suffix = r.nul_bytes()?;
                    if lcp > prev_word.len() {
                        return None;
                    }
                    prev_word.truncate(lcp);
                    prev_word.extend_from_slice(suffix);
                    if i > 0 {
                        joined.push(0);
                    }
                    joined.extend_from_slice(&prev_word);
                }
                put_bytes(&mut out, &joined);
            }
            1 => {
                let item_count = r.usize()?;
                put_varint(&mut out, item_count as u64);
                for _ in 0..item_count {
                    let it = r.u8()?;
                    out.push(it);
                    match it {
                        0 => put_bytes(&mut out, r.nul_bytes()?),
                        1 => {
                            put_bytes(&mut out, r.nul_bytes()?);
                            put_bytes(&mut out, r.nul_bytes()?);
                        }
                        _ => return None,
                    }
                }
            }
            _ => return None,
        }
    }

    let ctx_count = r.usize()?;
    put_varint(&mut out, ctx_count as u64);
    let mut ctx_names = Vec::with_capacity(ctx_count);
    for _ in 0..ctx_count {
        ctx_names.push(r.nul_bytes()?);
    }

    for &ctx_name in &ctx_names {
        put_bytes(&mut out, ctx_name);
        out.push(r.u8()?); // attribute
        let cf = r.u8()?;
        out.push(cf);
        expand_switch(&mut r, &mut out, &ctx_names)?;
        if cf & 4 != 0 {
            expand_switch(&mut r, &mut out, &ctx_names)?;
        }
        if cf & 8 != 0 {
            expand_switch(&mut r, &mut out, &ctx_names)?;
        }
        let rule_count = r.usize()?;
        put_varint(&mut out, rule_count as u64);
        for _ in 0..rule_count {
            expand_rule(&mut r, &mut out, &ctx_names, &list_names)?;
        }
    }
    if !r.0.is_empty() {
        return None;
    }
    Some(out)
}

pub(super) fn parse_builtin(meta: &BuiltinMeta) -> Option<Syntax> {
    let start = INDEX_RAW_LEN.checked_add(meta.start as usize)?;
    let end = start.checked_add(usize::from(meta.len))?;
    let index = builtin_index();
    let bytes = if let Some(cached) = index.hot_prefix.get(start..end) {
        expand_syntax(cached)?
    } else {
        let prefix = lzma_decompress_prefix(SYNTAX_BLOB, end)?;
        expand_syntax(prefix.get(start..end)?)?
    };
    let mut syntax = clean::decode(
        meta.name(),
        meta.short_name(),
        meta.path(),
        meta.extensions(),
        &bytes,
    )?;
    inline_nested_includes(&mut syntax);
    Some(syntax)
}

/// The most rules that the index of one context covers.
const MAX_INDEXED_RULES: usize = 64;

/// Replaces the `IncludeRules` in the contexts that other contexts include.
/// The tokenizer tests the rules of an included context with one lookup of
/// the next character when that context has no includes. Each rule already
/// has the attribute of its own context, so the tokens stay the same.
pub(super) fn inline_nested_includes(syntax: &mut Syntax) {
    let plain_target = |rule: &Rule| match &rule.matcher {
        Matcher::IncludeRules((name, target))
            if *name == syntax.name && !rule.include_attribute =>
        {
            Some(target.clone())
        }
        _ => None,
    };
    let mut pending: Vec<String> = syntax
        .contexts
        .values()
        .flat_map(|context| context.rules.iter().filter_map(plain_target))
        .collect();
    weavon_ast::SortCold::sort_cold(pending.as_mut_slice());
    pending.dedup();
    // Each pass handles the contexts whose includes have no includes left. A
    // cycle never gets there and keeps its includes.
    loop {
        let before = pending.len();
        pending.retain(|name| {
            let Some(rules) = without_includes(syntax, name) else {
                return true;
            };
            if rules.len() <= MAX_INDEXED_RULES
                && let Some(context) = syntax.contexts.get_mut(name)
            {
                context.rules = rules;
            }
            false
        });
        if pending.len() == before {
            return;
        }
    }
}

/// The rules of a context with the rules of each included context in place.
/// `None` when an included context has includes or is in another syntax.
fn without_includes(syntax: &Syntax, name: &str) -> Option<Vec<Rule>> {
    let is_include = |rule: &Rule| matches!(rule.matcher, Matcher::IncludeRules(_));
    let mut rules = Vec::new();
    for rule in &syntax.contexts.get(name)?.rules {
        let Matcher::IncludeRules((other, target)) = &rule.matcher else {
            rules.push(rule.clone());
            continue;
        };
        let included = &syntax.contexts.get(target)?.rules;
        if *other != syntax.name || rule.include_attribute || included.iter().any(is_include) {
            return None;
        }
        rules.extend_from_slice(included);
    }
    Some(rules)
}
