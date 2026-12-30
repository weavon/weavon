use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Class {
    Ordinary,
    Prefix,
    Postfix,
    Binary,
    Relation,
    Open,
    Close,
    Fence,
    Punctuation,
    Large,
    Integral,
}

use Class::{
    Binary, Close, Fence, Integral, Large, Open, Ordinary, Postfix, Prefix, Punctuation, Relation,
};

pub(crate) struct Symbol {
    pub(crate) ch: char,
    pub(crate) class: Class,
    pub(crate) spoken: &'static str,
    tex: &'static str,
}

pub(crate) struct Accent {
    pub(crate) mark: char,
    /// The combining character that OMML has.
    lookalike: char,
    pub(crate) spoken: &'static str,
    tex: &'static str,
}

pub(crate) struct Function {
    pub(crate) name: &'static str,
    pub(crate) spoken: &'static str,
    pub(crate) limits_below: bool,
    tex: &'static str,
}

struct Tables {
    names: &'static str,
    symbols: &'static [Symbol],
    commands: Vec<(&'static str, char)>,
    accents: &'static [Accent],
    functions: &'static [Function],
    entities: Vec<(&'static str, &'static str)>,
}

const COMPRESSED: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/tables.lzma"));

fn parse_char(hex: &str) -> Option<char> {
    u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
}

fn parse_class(tag: &str) -> Option<Class> {
    Some(match tag {
        "O" => Ordinary,
        "P" => Prefix,
        "X" => Postfix,
        "B" => Binary,
        "R" => Relation,
        "L" => Open,
        "C" => Close,
        "F" => Fence,
        "U" => Punctuation,
        "G" => Large,
        "I" => Integral,
        _ => return None,
    })
}

#[inline(never)]
fn load_tables() -> Tables {
    let raw = weavon_data::lzma_decompress_prefix(COMPRESSED, usize::MAX).unwrap_or_default();
    let text: &'static str = Box::leak(String::from_utf8(raw).unwrap_or_default().into_boxed_str());
    let mut sections = text.split('\x1e');
    let names = sections.next().unwrap_or_default();
    let sym_sec = sections.next().unwrap_or_default();
    let acc_sec = sections.next().unwrap_or_default();
    let fn_sec = sections.next().unwrap_or_default();
    let ent_sec = sections.next().unwrap_or_default();

    let mut sym_vec = Vec::new();
    for line in sym_sec.lines() {
        let mut cols = line.split('\t');
        let (Some(ch), Some(cls), Some(spoken)) = (
            cols.next().and_then(parse_char),
            cols.next().and_then(parse_class),
            cols.next(),
        ) else {
            continue;
        };
        sym_vec.push(Symbol {
            ch,
            class: cls,
            spoken,
            tex: cols.next().unwrap_or_default(),
        });
    }
    weavon_base::sort::sort_unstable_by(&mut sym_vec, |a, b| a.ch.cmp(&b.ch));
    let symbols: &'static [Symbol] = Box::leak(sym_vec.into_boxed_slice());

    let mut commands: Vec<(&'static str, char)> = Vec::new();
    for s in symbols {
        for name in s.tex.split_whitespace() {
            commands.push((name, s.ch));
        }
    }
    weavon_base::sort::sort_by(&mut commands, |a, b| a.0.cmp(b.0));

    let mut acc_vec = Vec::new();
    for line in acc_sec.lines() {
        let mut cols = line.split('\t');
        let (Some(mark), Some(lookalike), Some(spoken)) = (
            cols.next().and_then(parse_char),
            cols.next().and_then(parse_char),
            cols.next(),
        ) else {
            continue;
        };
        acc_vec.push(Accent {
            mark,
            lookalike,
            spoken,
            tex: cols.next().unwrap_or_default(),
        });
    }
    let accents: &'static [Accent] = Box::leak(acc_vec.into_boxed_slice());

    let mut fn_vec = Vec::new();
    for line in fn_sec.lines() {
        let mut cols = line.split('\t');
        let (Some(name), Some(spoken), Some(lb)) = (cols.next(), cols.next(), cols.next()) else {
            continue;
        };
        fn_vec.push(Function {
            name,
            spoken,
            limits_below: lb == "1",
            tex: cols.next().unwrap_or_default(),
        });
    }
    let functions: &'static [Function] = Box::leak(fn_vec.into_boxed_slice());

    let mut entity_chars = String::new();
    let mut entity_spans: Vec<(&'static str, usize, usize)> = Vec::new();
    for line in ent_sec.lines() {
        let Some((hex, names_str)) = line.split_once('\t') else {
            continue;
        };
        let Some(ch) = parse_char(hex) else {
            continue;
        };
        let start = entity_chars.len();
        entity_chars.push(ch);
        let end = entity_chars.len();
        for name in names_str.split_whitespace() {
            entity_spans.push((name, start, end));
        }
    }
    let entity_buf: &'static str = Box::leak(entity_chars.into_boxed_str());
    let mut entities: Vec<(&'static str, &'static str)> = entity_spans
        .into_iter()
        .map(|(name, start, end)| (name, &entity_buf[start..end]))
        .collect();
    weavon_base::sort::sort_by(&mut entities, |a, b| a.0.cmp(b.0));

    Tables {
        names,
        symbols,
        commands,
        accents,
        functions,
        entities,
    }
}

fn tables() -> &'static Tables {
    static TABLES: OnceLock<Tables> = OnceLock::new();
    TABLES.get_or_init(load_tables)
}

fn lookup_str(pairs: &[(&'static str, char)], name: &str) -> Option<char> {
    let idx = pairs.partition_point(|&(k, _)| k <= name).checked_sub(1)?;
    (pairs[idx].0 == name).then_some(pairs[idx].1)
}

pub(crate) fn symbol(ch: char) -> Option<&'static Symbol> {
    let syms = tables().symbols;
    let idx = syms.binary_search_by_key(&ch, |s| s.ch).ok()?;
    syms.get(idx)
}

pub(crate) fn class(ch: char) -> Option<Class> {
    symbol(ch).map(|symbol| symbol.class)
}

pub(crate) fn command(name: &str) -> Option<char> {
    lookup_str(&tables().commands, name)
}

pub(crate) fn entity_str(name: &str) -> Option<&'static str> {
    let pairs = &tables().entities;
    let idx = pairs.partition_point(|&(k, _)| k <= name).checked_sub(1)?;
    (pairs[idx].0 == name).then_some(pairs[idx].1)
}

pub(crate) fn accent_command(name: &str) -> Option<char> {
    tables()
        .accents
        .iter()
        .find(|accent| accent.tex.split_whitespace().any(|tex| tex == name))
        .map(|accent| accent.mark)
}

pub(crate) fn accent_mark(ch: char) -> Option<&'static Accent> {
    let ch = match ch {
        'ˆ' => '^',
        '˜' | '∼' => '~',
        '‾' | 'ˉ' | '―' | '−' | '_' | '\u{304}' | '\u{332}' => '¯',
        '.' | '⋅' => '˙',
        _ => ch,
    };
    tables()
        .accents
        .iter()
        .find(|accent| accent.mark == ch || accent.lookalike == ch)
}

pub(crate) fn function_named(name: &str) -> Option<&'static Function> {
    tables()
        .functions
        .iter()
        .find(|function| function.name == name)
}

pub(crate) fn function_command(name: &str) -> Option<&'static Function> {
    tables()
        .functions
        .iter()
        .find(|function| function.tex == name && !name.is_empty())
}

pub(crate) fn unicode_name(ch: char) -> Option<&'static str> {
    let code = u32::from(ch);
    let lines = tables().names.lines();
    let (first, names) = lines
        .filter_map(|line| {
            let (first, names) = line.split_once(':')?;
            Some((u32::from_str_radix(first, 16).ok()?, names))
        })
        .take_while(|(first, _)| *first <= code)
        .last()?;
    let index = usize::try_from(code - first).ok()?;
    names.split(',').nth(index).filter(|name| !name.is_empty())
}
