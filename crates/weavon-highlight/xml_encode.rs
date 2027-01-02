//! Build-time compiler from KDE XML syntax trees into the shared compact binary
//! syntax format that `syntax_pack.rs` reads.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::token::TokenType;
use weavon_base::xml::XmlElement;

const STANDARD_DELIMS: &str = " \n\t.():!+,-<=>%&*/;?[]^{|}~\\";

type ContextName = (String, String);

#[derive(Clone, PartialEq, Eq)]
enum Switch {
    Pop,
    Push(ContextName),
}

enum ListItem {
    Item(String),
    IncludeList(String, String),
}

enum Matcher {
    DetectChar(char),
    Detect2Chars(char, char),
    AnyChar(BTreeSet<char>),
    RangeDetect(char, char),
    StringDetect(String),
    WordDetect(String),
    RegExpr { source: String, minimal: bool },
    Keyword { case_sensitive: bool, list: String },
    Int,
    Float,
    HlCOct,
    HlCHex,
    HlCStringChar,
    HlCChar,
    LineContinue(char),
    IncludeRules(ContextName),
    DetectSpaces,
    DetectIdentifier,
}

struct Rule {
    matcher: Matcher,
    attribute: TokenType,
    include_attribute: bool,
    word_delimiters: BTreeSet<char>,
    dynamic: bool,
    case_sensitive: bool,
    children: Vec<Rule>,
    lookahead: bool,
    first_non_space: bool,
    column: Option<usize>,
    context_switch: Vec<Switch>,
}

struct Context {
    name: String,
    rules: Vec<Rule>,
    attribute: TokenType,
    line_empty_context: Vec<Switch>,
    line_end_context: Vec<Switch>,
    fallthrough: bool,
    fallthrough_context: Vec<Switch>,
    dynamic: bool,
}

struct KwAttr {
    case_sensitive: bool,
    delims: BTreeSet<char>,
}

fn standard_delims() -> BTreeSet<char> {
    STANDARD_DELIMS.chars().collect()
}

fn v_bool(default: bool, value: &str) -> bool {
    match value {
        "true" | "yes" | "1" => true,
        "false" | "no" | "0" => false,
        _ => default,
    }
}

fn split_context(t: &str) -> (String, String) {
    let t = t.trim();
    match t.find("##") {
        Some(i) => (t[i + 2..].to_string(), t[..i].to_string()),
        None => (String::new(), t.to_string()),
    }
}

fn to_token_type(t: &str) -> TokenType {
    t.strip_prefix("ds")
        .and_then(|name| match name {
            "Others" => Some(TokenType::Other),
            "Other" => None,
            _ => TokenType::from_name(name),
        })
        .unwrap_or(TokenType::Normal)
}

fn leading_decimal(s: &str) -> Option<usize> {
    let digits: String = s.chars().take_while(char::is_ascii_digit).collect();
    if digits.is_empty() {
        return None;
    }
    Some(digits.parse::<usize>().unwrap_or(usize::MAX))
}

fn read_char(t: &str) -> char {
    let mut it = t.chars();
    match (it.next(), it.next()) {
        (Some(c), None) => c,
        _ => read_haskell_char_escape(t).unwrap_or('\u{ffff}'),
    }
}

fn read_haskell_char_escape(t: &str) -> Option<char> {
    let rest = t.strip_prefix('\\')?;
    let simple = match rest {
        "\\" => Some('\\'),
        "'" => Some('\''),
        "\"" => Some('"'),
        "n" => Some('\n'),
        "t" => Some('\t'),
        "r" => Some('\r'),
        "a" => Some('\u{7}'),
        "b" => Some('\u{8}'),
        "f" => Some('\u{c}'),
        "v" => Some('\u{b}'),
        "0" => Some('\0'),
        _ => None,
    };
    if simple.is_some() {
        return simple;
    }
    let code = if let Some(hex) = rest.strip_prefix('x') {
        u32::from_str_radix(hex, 16).ok()?
    } else if let Some(oct) = rest.strip_prefix('o') {
        u32::from_str_radix(oct, 8).ok()?
    } else if rest.chars().all(|c| c.is_ascii_digit()) {
        rest.parse::<u32>().ok()?
    } else {
        return None;
    };
    char::from_u32(code)
}

fn parse_context_switches(syntax_name: &str, t: &str) -> Vec<Switch> {
    let mut out = Vec::new();
    let mut rest = t;
    loop {
        if rest.is_empty() || rest == "#stay" {
            return out;
        }
        match rest.strip_prefix("#pop") {
            Some(r) => {
                out.push(Switch::Pop);
                rest = r;
            }
            None => {
                for part in rest.split('!').filter(|s| !s.is_empty()) {
                    let (other, context) = split_context(part);
                    let syntax = if other.is_empty() {
                        syntax_name.to_string()
                    } else {
                        other
                    };
                    out.push(Switch::Push((syntax, context)));
                }
                return out;
            }
        }
    }
}

fn get_list(el: &XmlElement) -> Result<(String, Vec<ListItem>), String> {
    let name = el
        .attributes
        .iter()
        .find(|(k, _)| k == "name")
        .map(|(_, v)| v.clone())
        .ok_or_else(|| "No name attribute on list".to_string())?;
    let mut items = Vec::new();
    for child in el.elements() {
        match child.name.as_str() {
            "item" => items.push(ListItem::Item(child.text().trim().to_string())),
            "include" => {
                let (syntax, list) = split_context(&child.text());
                items.push(ListItem::IncludeList(syntax, list));
            }
            other => return Err(format!("Unknown element {other:?} in list")),
        }
    }
    Ok((name, items))
}

fn get_item_data(highlighting: &XmlElement) -> HashMap<String, TokenType> {
    let mut table = HashMap::new();
    for item_datas in highlighting.children_named("itemDatas") {
        for item in item_datas.children_named("itemData") {
            table.insert(
                item.attr_or_empty("name").to_string(),
                to_token_type(item.attr_or_empty("defStyleNum")),
            );
        }
    }
    table
}

fn get_keyword_attrs(case_sensitive: bool, root: &XmlElement) -> KwAttr {
    let keywords = root
        .children_named("general")
        .flat_map(|g| g.children_named("keywords"))
        .next();
    match keywords {
        None => KwAttr {
            case_sensitive,
            delims: standard_delims(),
        },
        Some(x) => {
            let mut delims = standard_delims();
            delims.extend(x.attr_or_empty("additionalDeliminator").chars());
            for c in x.attr_or_empty("weakDeliminator").chars() {
                delims.remove(&c);
            }
            KwAttr {
                case_sensitive: v_bool(case_sensitive, x.attr_or_empty("casesensitive")),
                delims,
            }
        }
    }
}

fn get_rule(
    syntax_name: &str,
    item_datas: &HashMap<String, TokenType>,
    kwattr: &KwAttr,
    context_attribute: &str,
    el: &XmlElement,
) -> Result<Rule, String> {
    let name = el.name.as_str();
    let attribute = el.attr_or_empty("attribute");
    let char0 = read_char(el.attr_or_empty("char"));
    let char1 = read_char(el.attr_or_empty("char1"));
    let string_attr = el.attr_or_empty("String");
    let insensitive = v_bool(false, el.attr_or_empty("insensitive"));
    let mut rule_delims = kwattr.delims.clone();
    rule_delims.extend(el.attr_or_empty("additionalDeliminator").chars());
    for c in el.attr_or_empty("weakDeliminator").chars() {
        rule_delims.remove(&c);
    }
    let children = el
        .elements()
        .map(|e| get_rule(syntax_name, item_datas, kwattr, attribute, e))
        .collect::<Result<Vec<_>, _>>()?;
    let tilde_regex = name == "RegExpr" && string_attr.starts_with('^');
    let string = if tilde_regex {
        &string_attr[1..]
    } else {
        string_attr
    };
    let column = if tilde_regex {
        Some(0)
    } else {
        leading_decimal(el.attr_or_empty("column"))
    };
    let context_switches = parse_context_switches(syntax_name, el.attr_or_empty("context"));
    let matcher = match name {
        "DetectChar" => Matcher::DetectChar(char0),
        "Detect2Chars" => Matcher::Detect2Chars(char0, char1),
        "AnyChar" => Matcher::AnyChar(string.chars().collect()),
        "RangeDetect" => Matcher::RangeDetect(char0, char1),
        "StringDetect" => Matcher::StringDetect(string.to_string()),
        "WordDetect" => Matcher::WordDetect(string.to_string()),
        "RegExpr" => Matcher::RegExpr {
            source: string.to_string(),
            minimal: v_bool(false, el.attr_or_empty("minimal")),
        },
        "keyword" => {
            let case_sensitive = if el.attr("insensitive").is_some() {
                !insensitive
            } else {
                kwattr.case_sensitive
            };
            Matcher::Keyword {
                case_sensitive,
                list: string.to_string(),
            }
        }
        "Int" => Matcher::Int,
        "Float" => Matcher::Float,
        "HlCOct" => Matcher::HlCOct,
        "HlCHex" => Matcher::HlCHex,
        "HlCStringChar" => Matcher::HlCStringChar,
        "HlCChar" => Matcher::HlCChar,
        "LineContinue" => {
            Matcher::LineContinue(el.attr_or_empty("char").chars().next().unwrap_or('\\'))
        }
        "IncludeRules" => match context_switches.first() {
            Some(Switch::Push(target)) => Matcher::IncludeRules(target.clone()),
            _ => return Err("IncludeRules doesn't specify a syntax and context".to_string()),
        },
        "DetectSpaces" => Matcher::DetectSpaces,
        "DetectIdentifier" => Matcher::DetectIdentifier,
        other => return Err(format!("Unknown element {other}")),
    };
    let attr_name = if attribute.is_empty() {
        context_attribute
    } else {
        attribute
    };
    Ok(Rule {
        matcher,
        attribute: item_datas
            .get(attr_name)
            .copied()
            .unwrap_or(TokenType::Normal),
        include_attribute: v_bool(false, el.attr_or_empty("includeAttrib")),
        word_delimiters: rule_delims,
        dynamic: v_bool(false, el.attr_or_empty("dynamic")),
        case_sensitive: !insensitive,
        children,
        lookahead: v_bool(false, el.attr_or_empty("lookAhead")),
        first_non_space: v_bool(false, el.attr_or_empty("firstNonSpace")),
        column,
        context_switch: if name == "IncludeRules" {
            Vec::new()
        } else {
            context_switches
        },
    })
}

fn get_context(
    syntax_name: &str,
    item_datas: &HashMap<String, TokenType>,
    kwattr: &KwAttr,
    el: &XmlElement,
) -> Result<Context, String> {
    let attribute = el.attr_or_empty("attribute");
    let rules = el
        .elements()
        .map(|e| get_rule(syntax_name, item_datas, kwattr, attribute, e))
        .collect::<Result<Vec<_>, _>>()?;
    let line_end_context = parse_context_switches(syntax_name, el.attr_or_empty("lineEndContext"));
    let line_empty_context =
        match parse_context_switches(syntax_name, el.attr_or_empty("lineEmptyContext")) {
            cs if cs.is_empty() => line_end_context.clone(),
            cs => cs,
        };
    Ok(Context {
        name: el.attr_or_empty("name").to_string(),
        rules,
        attribute: item_datas
            .get(attribute)
            .copied()
            .unwrap_or(TokenType::Normal),
        line_empty_context,
        line_end_context,
        fallthrough: v_bool(false, el.attr_or_empty("fallthrough")),
        fallthrough_context: parse_context_switches(
            syntax_name,
            el.attr_or_empty("fallthroughContext"),
        ),
        dynamic: v_bool(false, el.attr_or_empty("dynamic")),
    })
}

/// Compiles a parsed `<language>` XML element into the shared binary syntax
/// format that `syntax_pack.rs` reads.
pub(crate) fn encode_xml_language(root: &XmlElement) -> Result<Vec<u8>, String> {
    if root.name != "language" {
        return Err("Root element is not language".to_string());
    }
    let case_sensitive = v_bool(true, root.attr_or_empty("casesensitive"));
    let highlighting = root
        .children_named("highlighting")
        .next()
        .ok_or_else(|| "No highlighting element".to_string())?;
    let mut lists = BTreeMap::new();
    for list in highlighting.children_named("list") {
        let (name, items) = get_list(list)?;
        lists.insert(name, items);
    }
    let item_datas = get_item_data(highlighting);
    let kwattr = get_keyword_attrs(case_sensitive, root);
    let syntax_name = root.attr_or_empty("name");
    let mut contexts = BTreeMap::new();
    let mut starting_context = None;
    for contexts_el in highlighting.children_named("contexts") {
        for el in contexts_el.children_named("context") {
            let context = get_context(syntax_name, &item_datas, &kwattr, el)?;
            if starting_context.is_none() {
                starting_context = Some(context.name.clone());
            }
            contexts.insert(context.name.clone(), context);
        }
    }
    let starting_context = starting_context.ok_or_else(|| "No contexts".to_string())?;

    let mut out = Vec::with_capacity(1024);
    // Header flags: bit 0 = XML metadata present (author, version, license).
    out.push(1);
    put_str(&mut out, root.attr_or_empty("author"));
    put_str(&mut out, root.attr_or_empty("version"));
    put_str(&mut out, root.attr_or_empty("license"));

    let standard = standard_delims();
    let added_delims: String = kwattr.delims.difference(&standard).copied().collect();
    let removed_delims: String = standard.difference(&kwattr.delims).copied().collect();
    put_str(&mut out, &added_delims);
    put_str(&mut out, &removed_delims);

    put_varint(&mut out, lists.len() as u64);
    for (name, items) in &lists {
        put_str(&mut out, name);
        let simple_only = items
            .iter()
            .all(|item| matches!(item, ListItem::Item(word) if !word.contains('\0')));
        if simple_only {
            out.push(0);
            let mut joined = String::new();
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    joined.push('\0');
                }
                if let ListItem::Item(word) = item {
                    joined.push_str(word);
                }
            }
            put_str(&mut out, &joined);
        } else {
            out.push(1);
            put_varint(&mut out, items.len() as u64);
            for item in items {
                match item {
                    ListItem::Item(word) => {
                        out.push(0);
                        put_str(&mut out, word);
                    }
                    ListItem::IncludeList(syn, list) => {
                        out.push(1);
                        put_str(&mut out, syn);
                        put_str(&mut out, list);
                    }
                }
            }
        }
    }

    put_varint(&mut out, contexts.len() as u64);
    if let Some(first) = contexts.get(&starting_context) {
        encode_context(&mut out, first, syntax_name, &kwattr.delims);
    }
    for (name, ctx) in &contexts {
        if name != &starting_context {
            encode_context(&mut out, ctx, syntax_name, &kwattr.delims);
        }
    }
    Ok(out)
}

fn encode_context(
    out: &mut Vec<u8>,
    ctx: &Context,
    syntax_name: &str,
    base_delims: &BTreeSet<char>,
) {
    put_str(out, &ctx.name);
    out.push(token_byte(ctx.attribute));
    let has_line_empty = ctx.line_empty_context != ctx.line_end_context;
    let has_fallthrough_ctx = !ctx.fallthrough_context.is_empty();
    let ctx_flags = u8::from(ctx.fallthrough)
        | (u8::from(ctx.dynamic) << 1)
        | (u8::from(has_line_empty) << 2)
        | (u8::from(has_fallthrough_ctx) << 3);
    out.push(ctx_flags);
    put_switches(out, &ctx.line_end_context, syntax_name);
    if has_line_empty {
        put_switches(out, &ctx.line_empty_context, syntax_name);
    }
    if has_fallthrough_ctx {
        put_switches(out, &ctx.fallthrough_context, syntax_name);
    }
    put_varint(out, ctx.rules.len() as u64);
    for rule in &ctx.rules {
        encode_rule(out, rule, syntax_name, ctx.attribute, base_delims);
    }
}

fn encode_rule(
    out: &mut Vec<u8>,
    rule: &Rule,
    syntax_name: &str,
    ctx_attr: TokenType,
    base_delims: &BTreeSet<char>,
) {
    if let Matcher::IncludeRules((syn, ctx)) = &rule.matcher
        && !ctx.contains("##")
        && !syn.contains("##")
        && rule.attribute == ctx_attr
        && !rule.include_attribute
        && rule.word_delimiters == *base_delims
        && !rule.dynamic
        && rule.case_sensitive
        && rule.children.is_empty()
        && !rule.lookahead
        && !rule.first_non_space
        && rule.column.is_none()
        && rule.context_switch.is_empty()
    {
        out.push(13);
        if syn == syntax_name {
            put_str(out, ctx);
        } else {
            put_str(out, &format!("{ctx}##{syn}"));
        }
        return;
    }

    match &rule.matcher {
        Matcher::DetectChar(c) => {
            out.push(0);
            put_varint(out, u64::from(*c as u32));
        }
        Matcher::Detect2Chars(c, d) => {
            out.push(1);
            put_varint(out, u64::from(*c as u32));
            put_varint(out, u64::from(*d as u32));
        }
        Matcher::AnyChar(set) => {
            out.push(2);
            let s: String = set.iter().copied().collect();
            put_str(out, &s);
        }
        Matcher::StringDetect(s) => {
            out.push(3);
            put_str(out, s);
        }
        Matcher::WordDetect(s) => {
            out.push(4);
            put_str(out, s);
        }
        Matcher::RegExpr { source, minimal } => {
            out.push(if *minimal { 19 } else { 5 });
            put_str(out, source);
        }
        Matcher::Keyword {
            case_sensitive,
            list,
        } => {
            out.push(if *case_sensitive { 6 } else { 7 });
            put_str(out, list);
        }
        Matcher::LineContinue(c) => {
            out.push(8);
            put_varint(out, u64::from(*c as u32));
        }
        Matcher::DetectSpaces => out.push(9),
        Matcher::DetectIdentifier => out.push(10),
        Matcher::Int => out.push(11),
        Matcher::Float => out.push(12),
        Matcher::RangeDetect(c, d) => {
            out.push(14);
            put_varint(out, u64::from(*c as u32));
            put_varint(out, u64::from(*d as u32));
        }
        Matcher::HlCOct => out.push(15),
        Matcher::HlCHex => out.push(16),
        Matcher::HlCStringChar => out.push(17),
        Matcher::HlCChar => out.push(18),
        Matcher::IncludeRules((syn, ctx)) => {
            out.push(20);
            put_str(out, if syn == syntax_name { "" } else { syn.as_str() });
            put_str(out, ctx);
        }
    }

    out.push(token_byte(rule.attribute));
    let custom_delims = rule.word_delimiters != *base_delims;
    let flags = u8::from(rule.first_non_space)
        | (u8::from(rule.dynamic) << 1)
        | (u8::from(!rule.case_sensitive) << 2)
        | (u8::from(rule.lookahead) << 3)
        | (u8::from(rule.column.is_some()) << 4)
        | (u8::from(rule.include_attribute) << 5)
        | (u8::from(!rule.children.is_empty()) << 6)
        | (u8::from(custom_delims) << 7);
    out.push(flags);
    if let Some(col) = rule.column {
        put_varint(out, col as u64);
    }
    if custom_delims {
        let added: String = rule
            .word_delimiters
            .difference(base_delims)
            .copied()
            .collect();
        let removed: String = base_delims
            .difference(&rule.word_delimiters)
            .copied()
            .collect();
        put_str(out, &added);
        put_str(out, &removed);
    }
    put_switches(out, &rule.context_switch, syntax_name);
    if !rule.children.is_empty() {
        put_varint(out, rule.children.len() as u64);
        for child in &rule.children {
            encode_rule(out, child, syntax_name, rule.attribute, base_delims);
        }
    }
}

fn put_switches(out: &mut Vec<u8>, switches: &[Switch], syntax_name: &str) {
    if switches.is_empty() {
        out.push(0);
        return;
    }
    let pops = switches
        .iter()
        .take_while(|s| matches!(s, Switch::Pop))
        .count();
    if pops == switches.len() && pops <= usize::from(u8::MAX) {
        out.push(1);
        out.push(pops as u8);
        return;
    }
    if pops + 1 == switches.len()
        && pops <= usize::from(u8::MAX)
        && let Switch::Push((syn, ctx)) = &switches[pops]
        && !ctx.contains("##")
        && !syn.contains("##")
    {
        let encoded = if syn == syntax_name {
            ctx.clone()
        } else {
            format!("{ctx}##{syn}")
        };
        if pops == 0 {
            out.push(2);
            put_str(out, &encoded);
        } else {
            out.push(3);
            out.push(pops as u8);
            put_str(out, &encoded);
        }
        return;
    }
    out.push(4);
    put_varint(out, switches.len() as u64);
    for sw in switches {
        match sw {
            Switch::Pop => out.push(0),
            Switch::Push((syn, ctx)) if syn == syntax_name => {
                out.push(1);
                put_str(out, ctx);
            }
            Switch::Push((syn, ctx)) => {
                out.push(2);
                put_str(out, syn);
                put_str(out, ctx);
            }
        }
    }
}

pub(crate) fn token_byte(token: TokenType) -> u8 {
    TokenType::ALL
        .iter()
        .position(|&item| item == token)
        .and_then(|index| u8::try_from(index).ok())
        .unwrap_or(0)
}

pub(crate) fn put_str(out: &mut Vec<u8>, s: &str) {
    put_varint(out, s.len() as u64);
    out.extend_from_slice(s.as_bytes());
}

pub(crate) fn put_varint(out: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        out.push(((value as u8) & 0x7f) | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}
