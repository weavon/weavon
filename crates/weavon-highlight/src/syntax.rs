//! Cold KDE XML syntax parser and keyword list resolver compiled at `opt-level = "z"`.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use weavon_ast::slicing::SliceExt as _;

pub use weavon_highlight_core::syntax::*;

use crate::registry::MAX_TOTAL_DEFINITION_BYTES;
use crate::token::TokenType;
use weavon_base::xml::XmlElement;

fn v_bool(default: bool, value: &str) -> bool {
    weavon_ast::match_name! { value,
        "true" | "yes" | "1" => true,
        "false" | "no" | "0" => false,
        _ => default,
    }
}

/// Converts the root element of a definition file into a syntax. The
/// keyword lists stay unresolved; see [`resolve_syntax_keywords`].
#[inline(never)]
pub(crate) fn document_to_syntax(path: &str, root: &XmlElement) -> Result<Syntax, String> {
    if root.name != "language" {
        return Err("Root element is not language".to_string());
    }
    let filename = path.rsplit(['/', '\\']).next().unwrap_or(path).to_string();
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
    let syntax_name = root.attr_or_empty("name").to_string();
    let mut contexts = NameMap::default();
    let mut starting_context = None;
    for contexts_el in highlighting.children_named("contexts") {
        for el in contexts_el.children_named("context") {
            let context = get_context(&syntax_name, &item_datas, &kwattr, el)?;
            if starting_context.is_none() {
                starting_context = Some(context.name.clone());
            }
            contexts.insert(context.name.clone(), context);
        }
    }
    let starting_context = starting_context.ok_or_else(|| "No contexts".to_string())?;
    Ok(Syntax {
        name: syntax_name,
        short_name: short_name(&filename),
        filename,
        author: root.attr_or_empty("author").to_string(),
        version: root.attr_or_empty("version").to_string(),
        license: root.attr_or_empty("license").to_string(),
        extensions: extensions(root.attr_or_empty("extensions")),
        lists,
        contexts,
        starting_context,
    })
}

pub(crate) fn extensions(patterns: &str) -> Vec<String> {
    patterns
        .split(|c: char| c == ';' || c.is_whitespace())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

/// The short name of a syntax from the path of its definition file.
pub(crate) fn short_name(path: &str) -> String {
    let filename = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let stem = filename.rsplit_once('.').map_or(filename, |(stem, _)| stem);
    path_to_lang_name(stem)
}

fn path_to_lang_name(stem: &str) -> String {
    let chars: Vec<char> = stem.chars().collect();
    let mut camel = String::new();
    let mut i = 0;
    while let Some(&d) = chars.get(i) {
        match chars.get(i + 1) {
            Some(&c) if !d.is_alphanumeric() => {
                camel.extend(c.to_uppercase());
                i += 2;
            }
            _ => {
                camel.push(d);
                i += 1;
            }
        }
    }
    let mut it = camel.chars();
    match it.next() {
        Some(first) => first.to_uppercase().chain(it).collect(),
        None => String::new(),
    }
}

fn get_list(el: &XmlElement) -> Result<(String, Vec<ListItem>), String> {
    let name = el
        .attr("name")
        .ok_or_else(|| "No name attribute on list".to_string())?
        .to_string();
    let [mut words, mut includes] = [BTreeSet::new(), BTreeSet::new()];
    let mut items = Vec::new();
    for child in el.elements() {
        let text = child.text().trim().to_string();
        match child.name.as_str() {
            "item" => {
                if words.insert(text.clone()) {
                    items.push(ListItem::Item(text));
                }
            }
            "include" => {
                let (syntax, list) = split_context(&text);
                if includes.insert(text) {
                    items.push(ListItem::IncludeList(syntax, list));
                }
            }
            other => return Err(format!("Unknown element {other:?} in list")),
        }
    }
    Ok((name, items))
}

/// Splits `context##Syntax` into the syntax name and the context name.
fn split_context(t: &str) -> (String, String) {
    let t = t.trim();
    match t.find("##") {
        Some(i) => (t.at(i + 2..).to_string(), t.at(..i).to_string()),
        None => (String::new(), t.to_string()),
    }
}

fn get_item_data(highlighting: &XmlElement) -> HashMap<&str, TokenType> {
    let mut table = HashMap::new();
    for item_datas in highlighting.children_named("itemDatas") {
        for item in item_datas.children_named("itemData") {
            table.insert(
                item.attr_or_empty("name"),
                to_token_type(item.attr_or_empty("defStyleNum")),
            );
        }
    }
    table
}

fn item_data_of(table: &HashMap<&str, TokenType>, name: &str) -> TokenType {
    table.get(name).copied().unwrap_or(TokenType::Normal)
}

fn get_keyword_attrs(case_sensitive: bool, root: &XmlElement) -> KeywordAttr {
    let keywords = root
        .children_named("general")
        .flat_map(|g| g.children_named("keywords"))
        .next();
    match keywords {
        None => KeywordAttr {
            case_sensitive,
            delims: standard_delims(),
        },
        Some(x) => {
            let mut delims = standard_delims();
            delims.extend(x.attr_or_empty("additionalDeliminator").chars());
            for c in x.attr_or_empty("weakDeliminator").chars() {
                delims.remove(c);
            }
            KeywordAttr {
                case_sensitive: v_bool(case_sensitive, x.attr_or_empty("casesensitive")),
                delims,
            }
        }
    }
}

#[inline(never)]
fn get_context(
    syntax_name: &str,
    item_datas: &HashMap<&str, TokenType>,
    kwattr: &KeywordAttr,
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
        syntax: syntax_name.to_string(),
        rules,
        attribute: item_data_of(item_datas, attribute),
        line_empty_context,
        line_end_context,
        fallthrough: v_bool(false, el.attr_or_empty("fallthrough")),
        fallthrough_context: parse_context_switches(
            syntax_name,
            el.attr_or_empty("fallthroughContext"),
        ),
        dynamic: v_bool(false, el.attr_or_empty("dynamic")),
        index: RuleIndex::default(),
    })
}

fn get_rule(
    syntax_name: &str,
    item_datas: &HashMap<&str, TokenType>,
    kwattr: &KeywordAttr,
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
        rule_delims.remove(c);
    }
    let children = el
        .elements()
        .map(|e| get_rule(syntax_name, item_datas, kwattr, attribute, e))
        .collect::<Result<Vec<_>, _>>()?;
    let tilde_regex = name == "RegExpr" && string_attr.starts_with('^');
    let string = if tilde_regex {
        string_attr.at(1..)
    } else {
        string_attr
    };
    let column = if tilde_regex {
        Some(0)
    } else {
        leading_decimal(el.attr_or_empty("column"))
    };
    let context_switches = parse_context_switches(syntax_name, el.attr_or_empty("context"));
    let matcher = weavon_ast::match_name! { name,
        "DetectChar" => Matcher::DetectChar(char0),
        "Detect2Chars" => Matcher::Detect2Chars(char0, char1),
        "AnyChar" => Matcher::AnyChar(string.chars().collect()),
        "RangeDetect" => Matcher::RangeDetect(char0, char1),
        "StringDetect" => Matcher::StringDetect(string.to_string()),
        "WordDetect" => Matcher::WordDetect(string.to_string()),
        "RegExpr" => Matcher::RegExpr(Box::new(Re::new(
            string.to_string(),
            !insensitive,
            v_bool(false, el.attr_or_empty("minimal")),
        ))),
        "keyword" => {
            let case_sensitive = if el.attr("insensitive").is_some() {
                !insensitive
            } else {
                kwattr.case_sensitive
            };
            Matcher::Keyword(
                KeywordAttr {
                    case_sensitive,
                    delims: rule_delims.clone(),
                },
                KeywordList::Unresolved(string.to_string()),
            )
        },
        "Int" => Matcher::Int,
        "Float" => Matcher::Float,
        "HlCOct" => Matcher::HlCOct,
        "HlCHex" => Matcher::HlCHex,
        "HlCStringChar" => Matcher::HlCStringChar,
        "HlCChar" => Matcher::HlCChar,
        "LineContinue" => Matcher::LineContinue(el.attr_or_empty("char").chars().next().unwrap_or('\\')),
        "IncludeRules" => match context_switches.first() {
            Some(ContextSwitch::Push(target)) => Matcher::IncludeRules(target.clone()),
            _ => return Err("IncludeRules doesn't specify a syntax and context".to_string()),
        },
        "DetectSpaces" => Matcher::DetectSpaces,
        "DetectIdentifier" => Matcher::DetectIdentifier,
        other => return Err(weavon_ast::join_text!("Unknown element ", other)),
    };
    let attr_name = if attribute.is_empty() {
        context_attribute
    } else {
        attribute
    };
    Ok(Rule {
        matcher,
        attribute: item_data_of(item_datas, attr_name),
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

/// The leading decimal number of a text, as `Data.Text.Read.decimal` reads it.
fn leading_decimal(s: &str) -> Option<usize> {
    let digits: String = s.chars().take_while(char::is_ascii_digit).collect();
    if digits.is_empty() {
        return None;
    }
    // Columns larger than any line never match; saturate instead of wrapping.
    Some(digits.parse::<usize>().unwrap_or(usize::MAX))
}

/// Reads the `char` attribute: one character, or a Haskell character
/// literal such as `\\` or `\t`. Other values give U+FFFF.
fn read_char(t: &str) -> char {
    let mut it = t.chars();
    match (it.next(), it.next()) {
        (Some(c), None) => c,
        _ => read_haskell_char_escape(t).unwrap_or('\u{ffff}'),
    }
}

fn read_haskell_char_escape(t: &str) -> Option<char> {
    let rest = t.strip_prefix('\\')?;
    let simple = weavon_ast::match_name! { rest,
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

/// Parses a context switch attribute such as `#pop#pop!Name` or
/// `Name##Syntax`.
pub(crate) fn parse_context_switches(syntax_name: &str, t: &str) -> Vec<ContextSwitch> {
    let mut out = Vec::new();
    let mut rest = t;
    loop {
        if rest.is_empty() || rest == "#stay" {
            return out;
        }
        match rest.strip_prefix("#pop") {
            Some(r) => {
                out.push(ContextSwitch::Pop);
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
                    out.push(ContextSwitch::Push((syntax, context)));
                }
                return out;
            }
        }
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

/// Resolves the keyword lists of each syntax in `syntaxes`, with the
/// `include` items of the lists, as `resolveKeywords` does. The rules that
/// name one list with one case mode share one word set.
#[cfg(test)]
pub(crate) fn resolve_keywords(syntaxes: &mut [Syntax]) {
    resolve_keywords_within(syntaxes, KeywordBudget::new());
}

#[cfg(test)]
fn resolve_keywords_within(syntaxes: &mut [Syntax], mut budget: KeywordBudget) {
    let lists: HashMap<String, BTreeMap<String, Vec<ListItem>>> = syntaxes
        .iter()
        .map(|s| (s.name.clone(), s.lists.clone()))
        .collect();
    for syntax in syntaxes {
        let lookup = |syntax: &str, list: &str| {
            lists
                .get(syntax)?
                .get(list)
                .map(|v| ListSource::Items(v.as_slice()))
        };
        resolve_syntax_keywords(syntax, &lookup, &mut budget);
    }
}

#[derive(Clone, Copy)]
pub(crate) enum ListSource<'a> {
    Items(&'a [ListItem]),
    Packed(&'a str),
}

fn table_size(len: usize) -> usize {
    (len * 2).next_power_of_two()
}

fn word_at(text: &str, (start, end): (u32, u32)) -> Option<&str> {
    text.get(start as usize..end as usize)
}

fn find_slot<'s>(
    text: &str,
    slots: &'s mut [(u32, u32)],
    word: &str,
) -> Option<&'s mut (u32, u32)> {
    let mask = slots.len() - 1;
    let mut at = word_hash(word.as_bytes()) as usize & mask;
    for _ in 0..MAX_WORD_PROBES {
        let slot = *slots.get(at)?;
        if slot == EMPTY_SLOT || word_at(text, slot) == Some(word) {
            return slots.get_mut(at);
        }
        at = (at + 1) & mask;
    }
    None
}

fn push_word(text: &mut String, word: &str) -> Option<(u32, u32)> {
    let start = u32::try_from(text.len()).ok()?;
    let end = u32::try_from(text.len() + word.len()).ok()?;
    text.push_str(word);
    Some((start, end))
}

#[cold]
#[inline(never)]
fn finish_owned_word_set(
    text: String,
    ranges: Vec<(u32, u32)>,
    lengths: u64,
    firsts: u128,
    folded: bool,
    already_sorted: bool,
) -> OwnedWordSet {
    let size = table_size(ranges.len());
    let mut slots = vec![EMPTY_SLOT; size];
    let mut hashed = true;
    for &range in &ranges {
        let Some(word) = word_at(&text, range) else {
            continue;
        };
        if let Some(slot) = find_slot(&text, &mut slots, word) {
            *slot = range;
        } else {
            hashed = false;
            break;
        }
    }
    if !hashed {
        slots = ranges;
        if !already_sorted {
            weavon_ast::SortCold::sort_cold_by(slots.as_mut_slice(), |a, b| {
                word_at(&text, *a).cmp(&word_at(&text, *b))
            });
        }
    }
    OwnedWordSet::from_parts(
        text.into_boxed_str(),
        slots.into_boxed_slice(),
        hashed,
        folded,
        lengths,
        firsts,
    )
}

#[cold]
#[inline(never)]
pub(crate) fn promote_packed_words(raw: &'static str, folded: bool) -> OwnedWordSet {
    let mut text = String::with_capacity(raw.len());
    let mut ranges = Vec::new();
    let (mut lengths, mut firsts) = (0u64, 0u128);
    for_each_packed_word(raw, |word| {
        if let Some(range) = push_word(&mut text, word) {
            lengths |= length_bit(word);
            firsts |= first_bit(word);
            ranges.push(range);
        }
    });
    finish_owned_word_set(text, ranges, lengths, firsts, folded, true)
}

#[cold]
#[inline(never)]
pub(crate) fn build_word_set_within_budget<S: AsRef<str>>(
    words: &[S],
    folded: bool,
    word_budget: &mut usize,
    byte_budget: &mut usize,
) -> WordSet {
    let bytes: usize = words.iter().map(|w| w.as_ref().len()).sum();
    let mut text = String::with_capacity(bytes.min(*byte_budget));
    let (mut slots, mut ranges) = (Vec::new(), Vec::new());
    let (mut lengths, mut firsts) = (0u64, 0u128);
    let mut without_slot = HashSet::new();
    let mut full = false;
    let mut size = table_size(words.len().min(*word_budget));
    while without_slot.is_empty() && slots.len() != size {
        text.clear();
        ranges.clear();
        lengths = 0;
        firsts = 0;
        slots = vec![EMPTY_SLOT; size];
        for word in words.iter().map(AsRef::as_ref) {
            let slot = find_slot(&text, &mut slots, word);
            let is_new = match &slot {
                Some(slot) => **slot == EMPTY_SLOT,
                None => without_slot.insert(word),
            };
            if !is_new {
                continue;
            }
            if ranges.len() == *word_budget || word.len() > *byte_budget - text.len() {
                full = true;
                break;
            }
            let Some(range) = push_word(&mut text, word) else {
                full = true;
                break;
            };
            lengths |= length_bit(word);
            firsts |= first_bit(word);
            ranges.push(range);
            if let Some(slot) = slot {
                *slot = range;
            }
        }
        size = table_size(ranges.len());
    }
    let len = ranges.len();
    let hashed = without_slot.is_empty();
    if !hashed {
        slots = ranges;
        weavon_ast::SortCold::sort_cold_by(slots.as_mut_slice(), |a, b| {
            word_at(&text, *a).cmp(&word_at(&text, *b))
        });
    }
    *word_budget -= len;
    *byte_budget = if full { 0 } else { *byte_budget - text.len() };
    WordSet::Owned(OwnedWordSet::from_parts(
        text.into_boxed_str(),
        slots.into_boxed_slice(),
        hashed,
        folded,
        lengths,
        firsts,
    ))
}

#[cfg(test)]
pub(crate) fn word_set_case_sensitive<S: AsRef<str>>(words: &[S]) -> WordSet {
    let (mut wb, mut bb) = (usize::MAX, usize::MAX);
    build_word_set_within_budget(words, false, &mut wb, &mut bb)
}

#[cfg(test)]
pub(crate) fn word_set_case_insensitive<S: AsRef<str>>(words: &[S]) -> WordSet {
    let (mut wb, mut bb) = (usize::MAX, usize::MAX);
    build_word_set_within_budget(words, true, &mut wb, &mut bb)
}

#[cold]
#[inline(never)]
pub(crate) fn build_keyword_group(
    start_rule: usize,
    rules: &[Rule],
    delims_ascii: u128,
) -> Option<KeywordGroup> {
    let mut word_count = 0usize;
    let mut text_bytes = 0usize;
    for rule in rules {
        let Matcher::Keyword(_, KeywordList::Resolved(words)) = &rule.matcher else {
            return None;
        };
        words.for_each_word(|w| {
            word_count += 1;
            text_bytes += w.len();
        });
    }
    if word_count == 0 {
        return None;
    }
    let cap = table_size(word_count).max(4);
    let mask = cap - 1;
    let mut slots = vec![EMPTY_KW_SLOT; cap];
    let mut text = String::with_capacity(text_bytes);
    let mut lengths = 0u64;
    let mut firsts = 0u128;
    let mut overflow = false;
    for (rel, rule) in rules.iter().enumerate() {
        let Matcher::Keyword(_, KeywordList::Resolved(words)) = &rule.matcher else {
            return None;
        };
        let tt = rule.attribute;
        let rel_u8 = u8::try_from(rel).ok()?;
        words.for_each_word(|w| {
            if overflow || w.is_empty() {
                return;
            }
            let mut i = word_hash(w.as_bytes()) as usize & mask;
            let mut probes = 0usize;
            while slots[i].0 != u32::MAX {
                let (s, e, _, _) = slots[i];
                if text.get(s as usize..e as usize) == Some(w) {
                    return;
                }
                probes += 1;
                if probes >= MAX_WORD_PROBES {
                    overflow = true;
                    return;
                }
                i = (i + 1) & mask;
            }
            let Some((start, end)) = push_word(&mut text, w) else {
                overflow = true;
                return;
            };
            lengths |= length_bit(w);
            firsts |= first_bit(w);
            slots[i] = (start, end, tt, rel_u8);
        });
        if overflow {
            return None;
        }
    }
    Some(KeywordGroup::from_parts(
        u8::try_from(start_rule).ok()?,
        u8::try_from(rules.len()).ok()?,
        delims_ascii,
        lengths,
        firsts,
        text.into_boxed_str(),
        slots.into_boxed_slice(),
    ))
}

#[inline(never)]
pub(crate) fn resolve_syntax_keywords<'a>(
    syntax: &mut Syntax,
    lookup: &dyn Fn(&str, &str) -> Option<ListSource<'a>>,
    budget: &mut KeywordBudget,
) {
    resolve_syntax_keywords_parts(
        &syntax.name,
        &syntax.lists,
        &mut syntax.contexts,
        lookup,
        budget,
    );
}

pub(crate) fn contexts_by_name(
    contexts: &mut NameMap<Context>,
) -> impl Iterator<Item = &mut Context> {
    use weavon_ast::SortCold as _;
    let mut ordered: Vec<_> = contexts.iter_mut().collect();
    ordered.sort_cold_by(|a, b| a.0.cmp(b.0));
    ordered.into_iter().map(|(_, context)| context)
}

#[inline(never)]
pub(crate) fn resolve_syntax_keywords_parts<'a>(
    syntax_name: &str,
    own_lists: &BTreeMap<String, Vec<ListItem>>,
    contexts: &mut NameMap<Context>,
    lookup: &dyn Fn(&str, &str) -> Option<ListSource<'a>>,
    budget: &mut KeywordBudget,
) {
    let combined = |target: &str, list: &str| {
        if target == syntax_name {
            own_lists.get(list).map(|v| ListSource::Items(v.as_slice()))
        } else {
            lookup(target, list)
        }
    };
    let mut resolved: HashMap<(String, bool), Arc<WordSet>> = HashMap::new();
    let mut word_budget = MAX_RESOLVED_WORDS;
    for context in contexts_by_name(contexts) {
        for rule in &mut context.rules {
            let Matcher::Keyword(attr, list) = &mut rule.matcher else {
                continue;
            };
            let KeywordList::Unresolved(name) = list else {
                continue;
            };
            if !own_lists.contains_key(name.as_str()) {
                continue;
            }
            let key = (std::mem::take(name), attr.case_sensitive);
            let words = resolved
                .entry(key)
                .or_insert_with_key(|(name, case_sensitive)| {
                    build_resolved_word_set(
                        syntax_name,
                        name,
                        &combined,
                        *case_sensitive,
                        &mut word_budget,
                        budget,
                    )
                });
            *list = KeywordList::Resolved(Arc::clone(words));
        }
    }
}

#[inline(never)]
pub(crate) fn build_resolved_word_set<'a>(
    syntax_name: &str,
    list_name: &str,
    lookup: &dyn Fn(&str, &str) -> Option<ListSource<'a>>,
    case_sensitive: bool,
    word_budget: &mut usize,
    budget: &mut KeywordBudget,
) -> Arc<WordSet> {
    let words = if *word_budget == 0 || budget.words == 0 || budget.read == 0 {
        Vec::new()
    } else {
        collect_words(
            syntax_name,
            list_name,
            lookup,
            case_sensitive,
            &mut budget.read,
        )
    };
    Arc::new(build_word_set_within_budget(
        &words,
        !case_sensitive,
        word_budget,
        &mut budget.words,
    ))
}

/// The largest number of different words that the resolver collects for all
/// keyword lists of one syntax. A definition file of a few megabytes can
/// otherwise include one large list from very many lists.
pub(crate) const MAX_RESOLVED_WORDS: usize = 1_000_000;

/// The bytes that the resolver can still use. Each embedded definition has its
/// own budget when it resolves on demand. The definitions that a caller adds
/// share one budget, because they are not trusted.
pub(crate) struct KeywordBudget {
    /// For the words of the resolved sets.
    words: usize,
    /// For the items that the resolver reads. An item that adds no word uses
    /// only this budget, also when many lists include it.
    read: usize,
}

impl KeywordBudget {
    pub(crate) fn new() -> Self {
        Self {
            words: MAX_RESOLVED_BYTES,
            read: MAX_TOTAL_DEFINITION_BYTES,
        }
    }

    pub(crate) fn from_parts(words: usize, read: usize) -> Self {
        Self { words, read }
    }

    pub(crate) fn into_parts(self) -> (usize, usize) {
        (self.words, self.read)
    }
}

/// The largest byte length of resolved keyword strings (32 MiB). It stops
/// byte amplification when many lists include a list with huge words.
pub(crate) const MAX_RESOLVED_BYTES: usize = 32 * 1024 * 1024;

/// What a word costs in addition to its text: the length of its tags.
const WORD_COST: usize = "<item></item>".len();

/// What an `include` item costs in addition to its names. The resolver looks up a
/// list for it, which takes about four times the work of a word.
const INCLUDE_COST: usize = 4 * WORD_COST;

/// The words of the list `list` of `syntax` and of each list that its `include`
/// items reach. Each list is expanded once, so a cycle ends. A word can occur
/// more than once. Each item costs its text and a constant of `read_budget`.
#[inline(never)]
fn collect_words<'a, 'b>(
    syntax: &'b str,
    list: &'b str,
    lookup: &dyn Fn(&str, &str) -> Option<ListSource<'a>>,
    case_sensitive: bool,
    read_budget: &mut usize,
) -> Vec<Cow<'a, str>>
where
    'a: 'b,
{
    let mut words = Vec::new();
    let mut expanded: HashSet<(String, String)> = HashSet::new();
    let mut pending: Vec<(String, String)> = vec![(syntax.to_owned(), list.to_owned())];
    while let Some((syntax, list)) = pending.pop() {
        if !expanded.insert((syntax.clone(), list.clone())) {
            continue;
        }
        let Some(source) = lookup(&syntax, &list) else {
            continue;
        };
        let reserve_cap = *read_budget / WORD_COST;
        let mut charge_and_keep = |cost: usize| -> bool {
            *read_budget = read_budget.saturating_sub(cost);
            *read_budget != 0
        };
        match source {
            ListSource::Items(items) => {
                words.reserve(items.len().min(reserve_cap));
                for item in items {
                    let cost = match item {
                        ListItem::Item(word) => {
                            let w = if case_sensitive {
                                Cow::Borrowed(word.as_str())
                            } else {
                                Cow::Owned(fold_case(word))
                            };
                            let cost = WORD_COST + w.len();
                            words.push(w);
                            cost
                        }
                        ListItem::IncludeList(syn, lst) => {
                            pending.push((syn.clone(), lst.clone()));
                            INCLUDE_COST + syn.len() + lst.len()
                        }
                    };
                    if !charge_and_keep(cost) {
                        return words;
                    }
                }
            }
            ListSource::Packed(raw) => {
                crate::clean::for_each_packed_list_item(raw, |entry| {
                    let cost = match entry {
                        crate::clean::PackedListEntry::Word(word) => {
                            let owned = if case_sensitive {
                                word.to_owned()
                            } else {
                                fold_case(word)
                            };
                            let cost = WORD_COST + owned.len();
                            words.push(Cow::Owned(owned));
                            cost
                        }
                        crate::clean::PackedListEntry::Include(syn, lst) => {
                            pending.push((syn.to_owned(), lst.to_owned()));
                            INCLUDE_COST + syn.len() + lst.len()
                        }
                    };
                    charge_and_keep(cost)
                });
                if *read_budget == 0 {
                    return words;
                }
            }
        }
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;
    use weavon_base::xml::parse_document;

    fn definition(contexts: &str, extra: &str) -> String {
        format!(
            "<language name=\"T\" extensions=\"*.t;*.tt\" casesensitive=\"0\"><highlighting>{extra}\
             <contexts>{contexts}</contexts><itemDatas>\
             <itemData name=\"N\" defStyleNum=\"dsNormal\"/>\
             <itemData name=\"K\" defStyleNum=\"dsKeyword\"/>\
             <itemData name=\"O\" defStyleNum=\"dsOthers\"/>\
             </itemDatas></highlighting>\
             <general><keywords casesensitive=\"1\" weakDeliminator=\".\" additionalDeliminator=\"@\"/></general>\
             </language>"
        )
    }

    fn parse(text: &str) -> Result<Syntax, String> {
        let root = parse_document(text, 256, str::to_owned)?;
        document_to_syntax("dir/my-lang.xml", &root)
    }

    #[test]
    fn reads_the_definition_attributes() {
        let text = definition(
            "<context name=\"A\" attribute=\"K\" lineEndContext=\"#pop#pop!B\" fallthroughContext=\"C##Other\">\
             <DetectChar char=\"\\\\\" attribute=\"O\" context=\"#stay\" lookAhead=\"true\" column=\"3x\"/>\
             <RegExpr String=\"^ab\" insensitive=\"yes\" minimal=\"1\"/>\
             <keyword String=\"kw\" insensitive=\"true\" weakDeliminator=\"@\"/>\
             <LineContinue/><IncludeRules context=\"##Other\" includeAttrib=\"1\"/>\
             </context><context name=\"B\" lineEmptyContext=\"#stay\" lineEndContext=\"A\"/>",
            "<list name=\"kw\"><item> a </item><include>x##Other</include></list>",
        );
        let s = parse(&text);
        let Ok(s) = s else {
            panic!("{s:?}");
        };
        assert_eq!(s.short_name(), "MyLang");
        assert_eq!(s.filename, "my-lang.xml");
        assert_eq!(s.extensions(), ["*.t", "*.tt"]);
        assert_eq!(s.starting_context, "A");
        let a = &s.contexts["A"];
        assert_eq!(a.attribute, TokenType::Keyword);
        assert_eq!(
            a.line_end_context,
            vec![
                ContextSwitch::Pop,
                ContextSwitch::Pop,
                ContextSwitch::Push(("T".into(), "B".into()))
            ]
        );
        assert_eq!(
            a.fallthrough_context,
            vec![ContextSwitch::Push(("Other".into(), "C".into()))]
        );
        let r = &a.rules;
        assert_eq!(r[0].matcher, Matcher::DetectChar('\\'));
        assert_eq!(r[0].attribute, TokenType::Other);
        assert!(r[0].lookahead);
        assert_eq!(r[0].column, Some(3));
        assert_eq!(r[1].column, Some(0));
        assert_eq!(r[1].attribute, TokenType::Keyword);
        assert!(!r[1].case_sensitive);
        let Matcher::RegExpr(re) = &r[1].matcher else {
            panic!("not a regex")
        };
        assert_eq!(re.source, "ab");
        let Matcher::Keyword(attr, _) = &r[2].matcher else {
            panic!("not a keyword rule")
        };
        assert!(!attr.case_sensitive);
        assert!(!attr.delims.contains('.'));
        assert!(!attr.delims.contains('@'));
        assert_eq!(r[3].matcher, Matcher::LineContinue('\\'));
        assert_eq!(
            r[4].matcher,
            Matcher::IncludeRules(("Other".into(), String::new()))
        );
        assert!(r[4].include_attribute);
        assert!(r[4].context_switch.is_empty());
        assert_eq!(
            s.contexts["B"].line_empty_context,
            vec![ContextSwitch::Push(("T".into(), "A".into()))]
        );
        assert_eq!(
            s.lists["kw"],
            vec![
                ListItem::Item("a".into()),
                ListItem::IncludeList("Other".into(), "x".into())
            ]
        );
    }

    #[test]
    fn short_names_ignore_the_directory() {
        assert_eq!(short_name("my-lang.xml"), "MyLang");
        assert_eq!(short_name("defs/my-lang.xml"), "MyLang");
        assert_eq!(short_name("C:\\defs\\my-lang.xml"), "MyLang");
    }

    #[test]
    fn reports_bad_definitions() {
        let cases = [
            ("<x/>", "Root element is not language"),
            ("<language/>", "No highlighting element"),
            ("<language><highlighting/></language>", "No contexts"),
            (
                "<language><highlighting><list/></highlighting></language>",
                "No name attribute on list",
            ),
            (
                "<language><highlighting><list name='a'><b/></list></highlighting></language>",
                "Unknown element \"b\" in list",
            ),
            (
                "<language><highlighting><contexts><context name='a'><Foo/></context></contexts></highlighting></language>",
                "Unknown element Foo",
            ),
            (
                "<language><highlighting><contexts><context name='a'><IncludeRules context='#pop'/></context></contexts></highlighting></language>",
                "IncludeRules doesn't specify a syntax and context",
            ),
        ];
        for (text, error) in cases {
            assert_eq!(parse(text).err().as_deref(), Some(error), "{text}");
        }
    }

    #[test]
    fn reads_characters_and_names() {
        assert_eq!(read_char("a"), 'a');
        assert_eq!(read_char("\\t"), '\t');
        assert_eq!(read_char("\\\\"), '\\');
        assert_eq!(read_char("\\x41"), 'A');
        assert_eq!(read_char("\\o101"), 'A');
        assert_eq!(read_char("\\65"), 'A');
        assert_eq!(read_char(""), '\u{ffff}');
        assert_eq!(read_char("ab"), '\u{ffff}');
        assert_eq!(path_to_lang_name("fortran-free"), "FortranFree");
        assert_eq!(path_to_lang_name("a-"), "A-");
        assert_eq!(path_to_lang_name(""), "");
        assert_eq!(to_token_type("dsOthers"), TokenType::Other);
        assert_eq!(to_token_type("dsOther"), TokenType::Normal);
        assert_eq!(to_token_type("dsAlert"), TokenType::Alert);
        assert_eq!(to_token_type("Alert"), TokenType::Normal);
        assert_eq!(leading_decimal("12ab"), Some(12));
        assert_eq!(leading_decimal("x"), None);
        assert_eq!(leading_decimal("99999999999999999999999"), Some(usize::MAX));
        assert!(v_bool(true, "maybe"));
        assert!(!v_bool(true, "no"));
        assert_eq!(fold_case("ÄßΣς"), "ässσσ");
    }

    #[test]
    fn resolves_keyword_lists_with_includes() {
        let a = definition(
            "<context name=\"A\"><keyword String=\"kw\" attribute=\"K\"/><keyword String=\"none\"/></context>",
            "<list name=\"kw\"><item>Foo</item><include>more##U</include><include>kw##T</include></list>",
        );
        let u = "<language name=\"U\"><highlighting><list name=\"more\"><item>bar</item></list>\
                 <contexts><context name=\"x\"/></contexts></highlighting></language>";
        let (Ok(a), Ok(u)) = (
            parse(&a),
            parse_document(u, 64, str::to_owned).and_then(|r| document_to_syntax("u.xml", &r)),
        ) else {
            panic!("parse failed");
        };
        let mut all = vec![a, u];
        resolve_keywords(&mut all);
        let rules = &all[0].contexts["A"].rules;
        let Matcher::Keyword(_, KeywordList::Resolved(words)) = &rules[0].matcher else {
            panic!("not resolved")
        };
        assert!(words.contains("Foo"));
        assert!(words.contains("bar"));
        assert!(!words.contains("foo"));
        assert!(matches!(
            &rules[1].matcher,
            Matcher::Keyword(_, KeywordList::Unresolved(_))
        ));
        let insensitive = word_set_case_insensitive(&[fold_case("Straße")]);
        assert!(insensitive.contains("STRASSE"));
    }

    /// The hash table holds each word of the set and no other word, also
    /// when many words share a slot or a prefix.
    #[test]
    fn word_sets_hold_exactly_their_words() {
        let mut words: Vec<String> = (0..500).map(|i| format!("w{i}")).collect();
        words.extend(["", "a", "abcdefgh", "abcdefghi", "é", "ünïcode-word"].map(str::to_owned));
        let count = words.len();
        words.extend_from_within(..200);
        let set = word_set_case_sensitive(&words);
        assert_eq!(set.len(), count);
        for word in &words {
            assert!(set.holds(word), "{word:?}");
        }
        for other in [
            "w500",
            "w-1",
            "abcdefg",
            "abcdefghij",
            "A",
            "e",
            "W1",
            "ünïcode",
        ] {
            assert!(!set.holds(other), "{other:?}");
        }
        let empty = word_set_case_sensitive::<&str>(&[]);
        assert!(!empty.holds("") && !empty.holds("x"));
        let folded = word_set_case_insensitive(&["if", "ß"].map(fold_case));
        assert!(folded.contains("IF") && folded.contains("SS") && !folded.contains("i"));
    }

    #[test]
    fn a_word_set_holds_words_that_share_one_slot() {
        let mut words: Vec<String> = (0..)
            .map(|i| format!("w{i}"))
            .filter(|word| word_hash(word.as_bytes()) & 63 == 0)
            .take(20)
            .collect();
        words.push(words[0].clone());
        let set = word_set_case_sensitive(&words);
        assert_eq!(set.len(), 20);
        assert!(words.iter().all(|word| set.contains(word)));
        assert!(!set.contains("w") && !set.contains("x0"));
    }

    #[test]
    fn a_word_set_of_one_repeated_word_has_a_small_table() {
        let set = word_set_case_sensitive(&vec!["a"; 1_000_000]);
        assert_eq!(set.len(), 1);
        assert!(set.contains("a") && !set.contains("b"));
        let WordSet::Owned(owned) = &set else {
            unreachable!();
        };
        assert!(owned.slot_count() <= 4, "{} slots", owned.slot_count());
    }

    #[test]
    fn a_sorted_word_set_holds_the_words_after_the_first_long_probe() {
        let mut words: Vec<String> = (0..)
            .map(|i| format!("w{i}"))
            .filter(|word| word_hash(word.as_bytes()) & 127 == 0)
            .take(MAX_WORD_PROBES + 1)
            .collect();
        words.extend(["zebra-crossing", "w", "zebra-crossing"].map(str::to_owned));
        let set = word_set_case_sensitive(&words);
        let WordSet::Owned(owned) = &set else {
            unreachable!();
        };
        assert!(!owned.is_hashed());
        assert_eq!(set.len(), words.len() - 1);
        assert!(words.iter().all(|word| set.contains(word)));
        assert!(!set.contains("zebra"));
    }

    #[test]
    fn a_word_set_with_repeated_words_has_a_table_of_its_own_size() {
        let mut words: Vec<String> = (0..65).map(|i| format!("w{i}")).collect();
        words.resize(256, "w0".to_owned());
        let set = word_set_case_sensitive(&words);
        assert_eq!(set.len(), 65);
        assert!(words.iter().all(|word| set.contains(word)));
        let WordSet::Owned(owned) = &set else {
            unreachable!();
        };
        assert!(owned.slot_count() <= 4 * 65, "{} slots", owned.slot_count());
    }

    fn long_probe_words(mut has_slot: impl FnMut(u64) -> bool) -> Vec<String> {
        (0..)
            .map(|i| format!("w{i}"))
            .filter(|word| has_slot(word_hash(word.as_bytes())))
            .take(MAX_WORD_PROBES + 1)
            .collect()
    }

    #[test]
    fn a_sorted_word_set_holds_the_first_words_that_fit() {
        let mut used = std::collections::BTreeSet::new();
        for (table, first) in [
            (1, long_probe_words(|hash| hash & 2047 == 0)),
            (
                2,
                long_probe_words(|hash| hash & 63 == 0 && used.insert(hash & 2047)),
            ),
        ] {
            let mut words = first.clone();
            words.resize(1_000, first[0].clone());
            words.extend(["b".repeat(100), "0".to_owned()]);
            let mut byte_budget = first.concat().len() + 50;
            let mut word_budget = 1_000;
            let set =
                build_word_set_within_budget(&words, false, &mut word_budget, &mut byte_budget);
            let WordSet::Owned(owned) = &set else {
                unreachable!();
            };
            assert!(!owned.is_hashed());
            let mut count = 0;
            set.for_each_word(|_| count += 1);
            assert_eq!(count, first.len(), "table {table}");
            assert!(first.iter().all(|word| set.contains(word)), "table {table}");
            assert!(!set.contains("0"));
            assert_eq!((word_budget, byte_budget), (1_000 - first.len(), 0));
        }
    }

    /// Each list is expanded once, so many lists that include one large
    /// list, and a cycle of includes, resolve fast; the word budget stops
    /// the rest.
    #[test]
    fn included_lists_are_expanded_once_and_have_a_budget() {
        let words: String = (0..20_000).map(|i| format!("<item>w{i}</item>")).collect();
        let lists: String = (0..2_000)
            .map(|i| format!("<list name=\"l{i}\"><include>big##T</include><include>l{i}##T</include><include>big##T</include></list>"))
            .collect();
        let rules: String = (0..2_000)
            .map(|i| format!("<keyword String=\"l{i}\" attribute=\"K\"/>"))
            .collect();
        let text = definition(
            &format!("<context name=\"A\" attribute=\"N\">{rules}</context>"),
            &format!("<list name=\"big\">{words}</list>{lists}"),
        );
        let Ok(syntax) = parse(&text) else {
            panic!("parse failed")
        };
        let mut all = vec![syntax];
        resolve_keywords(&mut all);
        let rules = &all[0].contexts["A"].rules;
        let sizes: Vec<usize> = rules
            .iter()
            .map(|rule| match &rule.matcher {
                Matcher::Keyword(_, KeywordList::Resolved(words)) => words.len(),
                _ => 0,
            })
            .collect();
        // 1,000,000 words in all: the first 50 lists get the 20,000 words.
        assert_eq!(sizes[..50], [20_000; 50]);
        assert!(sizes[50..].iter().all(|&size| size == 0));
    }

    #[test]
    fn deep_rule_nesting_is_safe_on_a_small_stack() {
        let done = std::thread::Builder::new()
            .stack_size(2 * 1024 * 1024)
            .spawn(|| {
                for n in [200, 10_000, 100_000] {
                    let rules = format!(
                        "{}{}",
                        "<DetectChar char=\"a\">".repeat(n),
                        "</DetectChar>".repeat(n)
                    );
                    let text = definition(&format!("<context name=\"A\">{rules}</context>"), "");
                    let result = parse(&text);
                    assert_eq!(result.is_ok(), n == 200);
                }
            })
            .map(|h| h.join().is_ok());
        assert_eq!(done.ok(), Some(true));
    }

    #[test]
    fn deterministic_keyword_budgets_visit_contexts_in_name_order() {
        use crate::clean::{LazyListCache, LazySyntax};
        use crate::registry::Registry;

        let text = definition(
            r#"<context name="Z" attribute="N"><keyword String="z" attribute="K"/></context>
               <context name="B" attribute="N"><keyword String="b" attribute="K"/></context>
               <context name="A" attribute="N"><keyword String="a" attribute="K"/></context>"#,
            r#"<list name="a"><item>alpha</item></list>
               <list name="b"><item>bravo</item></list>
               <list name="z"><item>zebra</item></list>"#,
        );
        let parsed = parse(&text).unwrap();
        for capacity in 0..64 {
            let mut custom = parsed.clone();
            custom.contexts.reserve(capacity);
            let mut builtin = custom.clone();
            resolve_syntax_keywords(
                &mut custom,
                &|_, _| None,
                &mut KeywordBudget::from_parts(5, 100),
            );
            let lists = LazySyntax {
                delims: standard_delims(),
                list_names: Box::new(["a", "b", "z"]),
                list_raws: Box::new(["\x01alpha", "\x01bravo", "\x01zebra"]),
                list_flags: Box::new([0; 3]),
                list_cache: Box::new(std::array::from_fn::<_, 3, _>(|_| LazyListCache::new())),
                list_budget: std::sync::Mutex::new((0, 0, 0)),
                contexts: None,
            };
            Registry::new().resolve_builtin_keywords(&mut builtin, &lists, &mut [0; 4], 1);
            for syntax in [&custom, &builtin] {
                for (name, word) in [("A", "alpha"), ("B", "bravo"), ("Z", "zebra")] {
                    assert!(
                        matches!(
                            &syntax.contexts[name].rules[0].matcher,
                            Matcher::Keyword(_, KeywordList::Resolved(words)) if words.contains(word) == (name == "A")
                        ),
                        "{name} at capacity {capacity}"
                    );
                }
            }
        }
    }

    #[test]
    fn syntax_definitions_share_one_resolved_keyword_byte_budget() {
        let text = definition(
            r#"<context name="A" attribute="N"><keyword String="words" attribute="K"/></context>"#,
            r#"<list name="words"><item>first</item></list>"#,
        );
        let mut registry = [
            parse(&text).unwrap(),
            parse(
                &text
                    .replace("name=\"T\"", "name=\"U\"")
                    .replace("first", "other"),
            )
            .unwrap(),
        ];
        let budget = KeywordBudget {
            words: 5,
            ..KeywordBudget::new()
        };
        resolve_keywords_within(&mut registry, budget);
        for (syntax, word, expected) in [
            (&registry[0], "first", true),
            (&registry[1], "other", false),
        ] {
            assert!(matches!(
                &syntax.contexts["A"].rules[0].matcher,
                Matcher::Keyword(_, KeywordList::Resolved(words)) if words.contains(word) == expected
            ));
        }
    }

    #[test]
    fn keyword_includes_enforce_resolved_byte_budget() {
        // 64 distinct lists each including a 1 MiB word must stop at MAX_RESOLVED_BYTES (32 MiB).
        let huge = "a".repeat(1024 * 1024);
        let lists: String = (0..64)
            .map(|i| format!("<list name=\"l{i}\"><include>big##T</include></list>"))
            .collect();
        let rules: String = (0..64)
            .map(|i| format!("<keyword String=\"l{i}\" attribute=\"K\"/>"))
            .collect();
        let text = definition(
            &format!("<context name=\"A\" attribute=\"N\">{rules}</context>"),
            &format!("<list name=\"big\"><item>{huge}</item></list>{lists}"),
        );
        let Ok(syntax) = parse(&text) else {
            panic!("parse failed")
        };
        let mut all = vec![syntax];
        resolve_keywords(&mut all);
        let rules = &all[0].contexts["A"].rules;
        let populated = rules
            .iter()
            .filter(|rule| match &rule.matcher {
                Matcher::Keyword(_, KeywordList::Resolved(words)) => !words.is_empty(),
                _ => false,
            })
            .count();
        assert_eq!(populated, 32);
    }

    /// Resolves one keyword rule for each list of `names` in a syntax with
    /// `lists`, and gives the word sets in the order of the rules.
    fn resolve_lists(names: &[&str], lists: Vec<(&str, Vec<ListItem>)>) -> Vec<Arc<WordSet>> {
        let rules: String = names
            .iter()
            .map(|name| format!("<keyword String=\"{name}\" attribute=\"K\"/>"))
            .collect();
        let context = format!("<context name=\"A\" attribute=\"N\">{rules}</context>");
        let mut syntax = parse(&definition(&context, "")).unwrap();
        syntax.lists = lists
            .into_iter()
            .map(|(name, items)| (name.to_owned(), items))
            .collect();
        let mut all = [syntax];
        resolve_keywords(&mut all);
        all[0].contexts["A"]
            .rules
            .iter()
            .map(|rule| match &rule.matcher {
                Matcher::Keyword(_, KeywordList::Resolved(words)) => Arc::clone(words),
                other => panic!("not resolved: {other:?}"),
            })
            .collect()
    }

    fn word(text: &str) -> ListItem {
        ListItem::Item(text.to_owned())
    }

    fn include(list: &str) -> ListItem {
        ListItem::IncludeList("T".to_owned(), list.to_owned())
    }

    #[test]
    fn repeated_keywords_do_not_use_the_budgets() {
        let long = "a".repeat(MAX_RESOLVED_BYTES / 4);
        for (repeated, count) in [("a", MAX_RESOLVED_WORDS), (&long, 5)] {
            let mut items = vec![word(repeated); count];
            items.push(word("last"));
            let sets = resolve_lists(&["kw"], vec![("kw", items)]);
            assert_eq!(sets[0].len(), 2);
            assert!(sets[0].contains(repeated) && sets[0].contains("last"));
        }
    }

    #[test]
    fn keywords_repeated_in_included_lists_do_not_use_the_word_budget() {
        let half = vec![word("a"); MAX_RESOLVED_WORDS / 2];
        let sets = resolve_lists(
            &["kw", "next"],
            vec![
                ("kw", vec![include("last"), include("b"), include("c")]),
                ("next", vec![word("next")]),
                ("b", half.clone()),
                ("c", half),
                ("last", vec![word("last")]),
            ],
        );
        assert_eq!(sets[0].len(), 2);
        assert!(sets[0].contains("a") && sets[0].contains("last"));
        assert!(sets[1].contains("next"));
    }

    /// Each rule reads the same long repeated word again, so the resolver stops
    /// after a limited number of lists.
    #[test]
    fn included_lists_have_a_read_budget() {
        let size = 64 * 1024;
        let names: Vec<String> = (0..1_000).map(|i| format!("l{i}")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut lists: Vec<_> = names
            .iter()
            .map(|&name| (name, vec![include("big")]))
            .collect();
        lists.push(("big", vec![word(&"a".repeat(size)); 100]));
        let sets = resolve_lists(&names, lists);
        let full = MAX_TOTAL_DEFINITION_BYTES.div_ceil(100 * size);
        assert_eq!(sets.iter().filter(|set| set.len() == 1).count(), full);
        assert!(sets[full..].iter().all(|set| set.is_empty()));
    }

    #[test]
    fn a_list_keeps_one_of_its_equal_items() {
        let list = "<list name=\"kw\">\n<item>a</item>\n<include>x##U</include>\n<item>a</item>\n\
                    <item>b</item><include>x##U</include><item>x##U</item><item>a</item>\
                    <item><![CDATA[c]]></item><item><![CDATA[c]]></item></list>";
        let syntax = parse(&definition("<context name=\"A\"/>", list)).unwrap();
        let included = ListItem::IncludeList("U".to_owned(), "x".to_owned());
        assert_eq!(
            syntax.lists["kw"],
            [word("a"), included, word("b"), word("x##U"), word("c")]
        );
    }

    #[test]
    fn repeated_keywords_do_not_use_the_read_budget() {
        let rules: String = (0..1_000)
            .map(|i| format!("<keyword String=\"l{i}\" insensitive=\"1\"/>"))
            .collect();
        let lists: String = (0..1_000)
            .map(|i| {
                format!("<list name=\"l{i}\"><item>W{i}</item><include>big##T</include></list>")
            })
            .collect();
        let big = "<item>a</item>".repeat(100_000);
        let text = definition(
            &format!("<context name=\"A\">{rules}</context>"),
            &format!("{lists}<list name=\"big\">{big}</list>"),
        );
        let mut all = [parse(&text).unwrap()];
        resolve_keywords(&mut all);
        for (i, rule) in all[0].contexts["A"].rules.iter().enumerate() {
            let Matcher::Keyword(_, KeywordList::Resolved(words)) = &rule.matcher else {
                panic!("not resolved")
            };
            assert!(
                words.contains("A") && words.contains(&format!("w{i}")),
                "{i}"
            );
        }
    }

    /// Each added definition reads the four words of one list again. The words
    /// are equal without case, so the budget for the resolved words is sufficient.
    #[test]
    fn added_definitions_share_one_read_budget() {
        for (lower, upper, count) in [("a", "A", 1024 * 1024), ("i\u{307}", "İ", 512 * 1024)] {
            let tail = upper.repeat(count - 2);
            let big: String = [lower, upper]
                .iter()
                .flat_map(|a| [lower, upper].map(|b| format!("<item>{a}{b}{tail}</item>")))
                .collect();
            let context =
                "<context name=\"A\"><keyword String=\"kw\" insensitive=\"1\"/></context>";
            let named = |name: &str, list: &str| {
                definition(context, &format!("<list name=\"kw\">{list}</list>"))
                    .replace("name=\"T\"", &format!("name=\"{name}\""))
            };
            let mut files = vec![("big.xml", named("Z", &big))];
            let names: Vec<String> = (0..20).map(|i| format!("U{i:02}")).collect();
            files.extend(
                names
                    .iter()
                    .map(|name| (name.as_str(), named(name, "<include>kw##Z</include>"))),
            );
            let mut registry = crate::Registry::new();
            let added = registry.add_definitions(files.iter().map(|(p, t)| (*p, t.as_bytes())));
            assert_eq!(added, Ok(()));
            let read = 4 * fold_case(&upper.repeat(count)).len();
            let full = MAX_TOTAL_DEFINITION_BYTES.div_ceil(read);
            for (i, name) in names.iter().enumerate() {
                let syntax = registry.get(name).unwrap();
                let Matcher::Keyword(_, KeywordList::Resolved(words)) =
                    &syntax.contexts["A"].rules[0].matcher
                else {
                    panic!("not resolved")
                };
                assert_eq!(words.len(), usize::from(i < full), "{upper} {name}");
            }
        }
    }

    #[test]
    fn included_lists_without_words_have_a_read_budget() {
        let names: Vec<String> = (0..200).map(|i| format!("l{i}")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut lists: Vec<_> = names
            .iter()
            .map(|&name| (name, vec![word(name), include("big")]))
            .collect();
        let missing = (0..100_000).map(|i| include(&format!("missing{i}")));
        lists.push(("big", missing.collect()));
        let sets = resolve_lists(&names, lists);
        assert!(sets[0].contains("l0"));
        assert!(sets[199].is_empty());
    }

    #[test]
    fn many_item_data_and_non_ascii_any_char_parse_and_round_trip() {
        let items: String = (0..20_000)
            .map(|i| {
                let style = if i % 2 == 0 { "dsKeyword" } else { "dsString" };
                format!("<itemData name=\"i{i:05}\" defStyleNum=\"{style}\"/>")
            })
            .collect();
        let non_ascii: String = (0..50_000u32)
            .rev()
            .filter_map(|i| char::from_u32(0x100 + i))
            .collect();
        let text = format!(
            "<language name=\"T\" extensions=\"*.t\"><highlighting>\
             <contexts><context name=\"N\" attribute=\"i00000\">\
             <AnyChar String=\"{non_ascii}\" attribute=\"i19999\"/>\
             </context></contexts><itemDatas>{items}</itemDatas></highlighting></language>"
        );
        let syntax = parse(&text).expect("large itemData and AnyChar syntax parses");
        let ctx = &syntax.contexts["N"];
        assert_eq!(ctx.attribute, TokenType::Keyword);
        assert_eq!(ctx.rules[0].attribute, TokenType::String);
        let Matcher::AnyChar(set) = &ctx.rules[0].matcher else {
            panic!("expected AnyChar");
        };
        assert!(set.has_non_ascii());
        assert!(set.contains('\u{100}'));
        assert!(set.contains('\u{c44f}'));
        assert!(!set.contains('a'));
        let collected: Vec<char> = set.iter().collect();
        assert_eq!(collected.len(), 50_000);
        assert!(collected.windows(2).all(|w| w[0] < w[1]));
    }
}
