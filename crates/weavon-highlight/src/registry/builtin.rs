//! The built-in definitions. `build.rs` packs them into `syntaxes.bin`, which
//! has the index of the definitions in its first group.

use std::sync::OnceLock;

use super::{BUILTIN_COUNT, CSS_GROUP, GROUPS, ZLIB_GROUPS};
use crate::clean::{self, LazySyntax, STREAMS, take_number, take_text};
use crate::syntax::Syntax;
#[cfg(test)]
use crate::syntax::{Matcher, Rule};

static SYNTAXES: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/syntaxes.bin"));

static GROUP_TEXTS: [OnceLock<String>; GROUPS.len()] = [const { OnceLock::new() }; GROUPS.len()];

/// Each group is an independent compressed stream, so the first use of a
/// language decodes only the groups that it needs.
fn group_text(group: usize) -> &'static str {
    GROUP_TEXTS.get(group).map_or("", |text| {
        text.get_or_init(|| decode_group(group).unwrap_or_default())
    })
}

#[inline(never)]
fn decode_group(group: usize) -> Option<String> {
    let start = match group.checked_sub(1) {
        Some(before) => GROUPS.get(before)?.0,
        None => 0,
    };
    let &(end, len) = GROUPS.get(group)?;
    let bytes = SYNTAXES.get(start as usize..end as usize)?;
    if group < ZLIB_GROUPS || group == CSS_GROUP {
        Some(weavon_core::inflate_text(bytes, len as usize))
    } else {
        String::from_utf8(weavon_core::lzma_decompress_prefix(bytes, len as usize)?).ok()
    }
}

pub(crate) fn style_css_parts() -> (&'static str, &'static str) {
    let text = group_text(CSS_GROUP);
    text.split_once('\0').unwrap_or((text, ""))
}

/// The streams of the syntax at `position` of a group. The group starts with
/// the number of syntaxes and the stream lengths of each syntax. The first
/// streams of all syntaxes follow, then the second streams, and so on.
fn streams(mut rest: &str, position: usize) -> Option<[&str; STREAMS]> {
    let count = take_number(&mut rest)?;
    if count > rest.len() / STREAMS {
        return None;
    }
    let mut lens = Vec::with_capacity(count);
    for _ in 0..count {
        let mut syntax = [0; STREAMS];
        for len in &mut syntax {
            *len = take_number(&mut rest)?;
        }
        lens.push(syntax);
    }
    let mut streams = [""; STREAMS];
    for (kind, stream) in streams.iter_mut().enumerate() {
        for (at, syntax) in lens.iter().enumerate() {
            let (text, tail) = rest.split_at_checked(*syntax.get(kind)?)?;
            rest = tail;
            if at == position {
                *stream = text;
            }
        }
    }
    Some(streams)
}

#[derive(Debug)]
pub(super) struct BuiltinMeta {
    name: &'static str,
    short_name: &'static str,
    extensions: &'static str,
    /// An empty path identifies a clean-room definition.
    path: &'static str,
    group: usize,
    position: usize,
}

impl BuiltinMeta {
    pub(super) fn name(&self) -> &'static str {
        self.name
    }

    pub(super) fn short_name(&self) -> &'static str {
        self.short_name
    }

    pub(super) fn extensions(&self) -> impl Iterator<Item = &'static str> {
        self.extensions.split_terminator(';')
    }

    pub(super) fn path(&self) -> &'static str {
        self.path
    }
}

#[derive(Default)]
pub(super) struct BuiltinIndex {
    pub(super) metas: Vec<BuiltinMeta>,
    pub(super) by_name: Vec<usize>,
    pub(super) by_short_name: Vec<usize>,
    pub(super) starts: Vec<ContextStarts>,
}

/// The first characters of the matches of a context that other syntaxes
/// include. U+0080 stands for all characters that are not ASCII.
#[derive(Debug)]
pub(super) struct ContextStarts {
    pub(super) syntax: usize,
    pub(super) context: &'static str,
    chars: &'static str,
}

#[inline(never)]
fn decode_index(mut text: &'static str) -> Option<BuiltinIndex> {
    let mut index = BuiltinIndex::default();
    for _ in 0..BUILTIN_COUNT {
        index.metas.push(BuiltinMeta {
            name: take_text(&mut text)?,
            short_name: take_text(&mut text)?,
            extensions: take_text(&mut text)?,
            path: take_text(&mut text)?,
            group: take_number(&mut text)?,
            position: take_number(&mut text)?,
        });
    }
    for order in [&mut index.by_name, &mut index.by_short_name] {
        for _ in 0..BUILTIN_COUNT {
            order.push(take_number(&mut text)?);
        }
    }
    while !text.is_empty() {
        index.starts.push(ContextStarts {
            syntax: take_number(&mut text)?,
            context: take_text(&mut text)?,
            chars: take_text(&mut text)?,
        });
    }
    Some(index)
}

pub(super) fn builtin_index() -> &'static BuiltinIndex {
    static INDEX: OnceLock<BuiltinIndex> = OnceLock::new();
    INDEX.get_or_init(|| decode_index(group_text(0)).unwrap_or_default())
}

pub(super) fn builtins() -> &'static [BuiltinMeta] {
    &builtin_index().metas
}

pub(super) fn parse_builtin_lazy(meta: &BuiltinMeta) -> Option<(Syntax, LazySyntax)> {
    clean::decode_lazy(
        meta.name(),
        meta.short_name(),
        meta.path(),
        meta.extensions(),
        streams(group_text(meta.group), meta.position)?,
    )
}

pub(super) fn builtin_list_raw(meta: &BuiltinMeta, list: &str) -> Option<&'static str> {
    clean::find_packed_list(streams(group_text(meta.group), meta.position)?, list)
}

pub(super) fn cross_include_mask(syntax: &str, context: &str) -> Option<(u128, bool)> {
    let index = builtin_index();
    let syntax = index
        .metas
        .binary_search_by_key(&syntax, |m| m.name())
        .ok()?;
    let starts = index
        .starts
        .iter()
        .find(|starts| starts.syntax == syntax && starts.context == context)?;
    let mask = starts.chars.chars().fold((0, false), |(ascii, other), c| {
        if c.is_ascii() {
            (ascii | 1 << u32::from(c), other)
        } else {
            (ascii, true)
        }
    });
    Some(mask)
}

#[cfg(test)]
pub(super) fn parse_builtin(meta: &BuiltinMeta) -> Option<Syntax> {
    clean::decode(
        meta.name(),
        meta.short_name(),
        meta.path(),
        meta.extensions(),
        streams(group_text(meta.group), meta.position)?,
    )
}

#[cfg(test)]
const MAX_INDEXED_RULES: usize = 64;

#[cfg(test)]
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

#[cfg(test)]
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Registry;

    #[test]
    fn a_damaged_group_gives_no_streams() {
        let group = "\u{1}\u{1}\u{1}\u{1}\u{1}\u{1}\u{1}\u{1}abcdefg";
        assert_eq!(streams(group, 0), Some(["a", "b", "c", "d", "e", "f", "g"]));
        for end in 0..group.len() {
            assert_eq!(streams(&group[..end], 0), None, "{end}");
        }
        for damaged in [
            "\u{10ffff}",
            "\u{10ffff}\u{1}\u{1}\u{1}\u{1}\u{1}\u{1}\u{1}abcdefg",
        ] {
            assert_eq!(streams(damaged, 0), None, "{damaged:?}");
        }
    }

    #[test]
    fn common_languages_need_no_lzma_group() {
        fn add_includes<'a>(rules: &'a [Rule], names: &mut Vec<&'a str>) {
            for rule in rules {
                if let Matcher::IncludeRules((syntax, _)) = &rule.matcher {
                    names.push(syntax);
                }
                add_includes(&rule.children, names);
            }
        }
        let registry = Registry::embedded();
        let languages = [
            "c",
            "cpp",
            "python",
            "rust",
            "json",
            "yaml",
            "bash",
            "go",
            "sql",
            "toml",
            "xml",
            "diff",
            "javascript",
            "typescript",
            "css",
            "html",
            "scss",
            "java",
            "cs",
            "kotlin",
            "swift",
            "scala",
            "php",
            "ruby",
            "haskell",
            "makefile",
            "dockerfile",
            "ini",
            "zsh",
            "perl",
            "lua",
            "r",
            "powershell",
        ];
        for direct in ["markdown", "latex", "jsx", "sass"] {
            let name = registry.lookup(direct).map_or(direct, |s| s.name());
            let group = builtins()
                .iter()
                .find(|meta| meta.name() == name)
                .map(|meta| meta.group);
            assert!(group.is_some_and(|group| group < ZLIB_GROUPS), "{name}");
        }
        let mut names: Vec<&str> = languages
            .iter()
            .map(|language| registry.lookup(language).map_or(*language, |s| s.name()))
            .collect();
        let mut next = 0;
        while let Some(&name) = names.get(next) {
            next += 1;
            let meta = builtins().iter().find(|meta| meta.name() == name);
            let group = meta.map(|meta| meta.group);
            assert!(group.is_some_and(|group| group < ZLIB_GROUPS), "{name}");
            let Some(syntax) = registry.get(name) else {
                unreachable!("{name} decodes");
            };
            let mut included = Vec::new();
            for context in registry.all_contexts(syntax) {
                add_includes(&context.rules, &mut included);
            }
            included.retain(|name| !names.contains(name));
            names.extend(included);
        }
    }
}
