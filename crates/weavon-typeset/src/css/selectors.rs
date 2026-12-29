use super::box_rule::{Combinator, Compound, PseudoClass, SelectorPart};
use super::notes::{Notes, assign, has_var};
use super::page_at_rule::parse_an_plus_b;
use super::*;

/// The largest number of compounds in one selector.
const MAX_SELECTOR_PARTS: usize = 32;

/// Parses a standard CSS selector of the supported subset: compounds joined
/// by descendant (whitespace) or child (`>`) combinators. A compound holds a
/// type selector or `*`, any number of classes, an id, and `:first-child`,
/// `:last-child` or `:nth-child(An+B)`. Attribute selectors, other
/// pseudo-classes and sibling combinators return `None` and the rule is
/// skipped.
pub(super) fn parse_box_selector(selector: &str) -> Option<BoxSelector> {
    let s = selector.trim();
    if s.is_empty() || s.len() > 4096 {
        return None;
    }
    let bytes = s.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut parts: Vec<SelectorPart> = Vec::new();
    let mut next_combinator: Option<Combinator> = None;
    while i < len {
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= len {
            break;
        }
        if bytes[i] == b'>' || bytes[i] == b'+' || bytes[i] == b'~' {
            return None;
        }
        let start = i;
        let mut depth = 0usize;
        while i < len {
            let b = bytes[i];
            match b {
                b'(' => depth += 1,
                b')' => {
                    if depth == 0 {
                        return None;
                    }
                    depth -= 1;
                }
                _ if depth == 0 && (b.is_ascii_whitespace() || b == b'>') => break,
                _ => {}
            }
            i += 1;
        }
        if depth != 0 {
            return None;
        }
        let compound = parse_compound(str_range(s, start, i))?;
        if parts.len() >= MAX_SELECTOR_PARTS {
            return None;
        }
        let combinator = if parts.is_empty() {
            None
        } else {
            Some(next_combinator.unwrap_or(Combinator::Descendant))
        };
        parts.push(SelectorPart {
            compound,
            combinator,
        });
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i < len && bytes[i] == b'>' {
            i += 1;
            while i < len && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i >= len || bytes[i] == b'>' {
                return None;
            }
            next_combinator = Some(Combinator::Child);
        } else if i < len {
            next_combinator = Some(Combinator::Descendant);
        }
    }
    if parts.is_empty() {
        return None;
    }
    Some(BoxSelector { parts })
}

/// Parses one compound selector.
fn parse_compound(compound: &str) -> Option<Compound> {
    let s = compound.trim();
    if s.is_empty() {
        return None;
    }
    let bytes = s.as_bytes();
    let mut i = 0usize;
    let mut out = Compound::default();
    let mut saw_any = false;
    if bytes[i] == b'*' {
        i += 1;
        saw_any = true;
    } else if bytes[i] != b'.' && bytes[i] != b'#' && bytes[i] != b':' {
        let name = scan_ident(s, &mut i)?;
        out.tag = Some(name.to_ascii_lowercase());
        saw_any = true;
    }
    while i < bytes.len() {
        if out.classes.len() + out.pseudos.len() >= 64 {
            return None;
        }
        match bytes[i] {
            b'.' => {
                i += 1;
                let name = scan_ident(s, &mut i)?;
                out.classes.push(name.to_owned());
                saw_any = true;
            }
            b'#' => {
                i += 1;
                if out.id.is_some() {
                    return None;
                }
                let name = scan_ident(s, &mut i)?;
                out.id = Some(name.to_owned());
                saw_any = true;
            }
            b':' => {
                i += 1;
                if bytes.get(i) == Some(&b':') {
                    return None;
                }
                let name = scan_ident(s, &mut i)?;
                let lower = name.to_ascii_lowercase();
                let pseudo = match lower.as_str() {
                    "first-child" => PseudoClass::First,
                    "last-child" => PseudoClass::Last,
                    "nth-child" => {
                        if bytes.get(i) != Some(&b'(') {
                            return None;
                        }
                        let (inner, end) = scan_parens(s, i)?;
                        i = end;
                        let (a, b) = parse_an_plus_b(inner.trim())?;
                        PseudoClass::Nth { a, b }
                    }
                    _ => return None,
                };
                out.pseudos.push(pseudo);
                saw_any = true;
            }
            _ => return None,
        }
    }
    saw_any.then_some(out)
}

/// Scans an identifier at `*i` and advances past it.
fn scan_ident<'a>(s: &'a str, i: &mut usize) -> Option<&'a str> {
    let bytes = s.as_bytes();
    let start = *i;
    while let Some(&b) = bytes.get(*i) {
        if b.is_ascii_alphanumeric() || b == b'-' || b == b'_' {
            *i += 1;
        } else {
            break;
        }
    }
    if *i == start {
        return None;
    }
    let ident = str_range(s, start, *i);
    is_css_ident(ident).then_some(ident)
}

/// Parses a selector of one compound with at most one class and no pseudo,
/// for the link pseudo-element selector subset.
pub(super) fn parse_compound_selector(
    compound: &str,
) -> Option<(Option<String>, Option<String>, Option<String>)> {
    let c = parse_compound(compound)?;
    if !c.pseudos.is_empty() || c.classes.len() > 1 {
        return None;
    }
    if c.tag.is_none() && c.classes.is_empty() && c.id.is_none() {
        return None;
    }
    Some((c.tag, c.classes.into_iter().next(), c.id))
}

/// Splits a link pseudo-element selector on combinators (`>` or whitespace)
/// into the ancestor, if there is one, and the target. More than two parts
/// give `None`.
fn split_descendant(selector: &str) -> Option<(Option<&str>, &str)> {
    let mut parts = selector
        .split(|c: char| c.is_ascii_whitespace() || c == '>')
        .filter(|part| !part.is_empty());
    let first = parts.next()?;
    let second = parts.next();
    if parts.next().is_some() {
        return None;
    }
    Some(match second {
        Some(target) => (Some(first), target),
        None => (None, first),
    })
}

/// Parses link pseudo-element selectors like:
/// `a::after`, `a.toc-link::after`, `.toc a::after`, `a[href^="#"]::after`,
/// `.toc a[href^="#"]::after`, `#toc a::after`, `.toc-link::after`.
pub(super) fn parse_link_pseudo_selector(selector: &str) -> Option<LinkPseudoTarget> {
    let s = selector.trim();
    let (head, pos) = if let Some(h) = s
        .strip_suffix("::after")
        .or_else(|| s.strip_suffix(":after"))
    {
        (h.trim(), LinkPseudoPos::After)
    } else {
        let h = s
            .strip_suffix("::before")
            .or_else(|| s.strip_suffix(":before"))?;
        (h.trim(), LinkPseudoPos::Before)
    };
    if head.is_empty() {
        return None;
    }
    let (ancestor, target) = split_descendant(head)?;
    let mut ancestor_class = None;
    let mut ancestor_id = None;
    if let Some(anc) = ancestor {
        let (_, cls, id) = parse_compound_selector(anc)?;
        if cls.is_none() && id.is_none() {
            return None;
        }
        ancestor_class = cls;
        ancestor_id = id;
    }
    // Check optional `[href^="#"]` or `[href^='#']` attribute matcher on target.
    let (target_base, internal_only) = if let Some((before, attr_part)) = target.split_once('[') {
        let inside = attr_part.strip_suffix(']')?.trim();
        let compact: String = inside.chars().filter(|c| !c.is_whitespace()).collect();
        let internal = compact.eq_ignore_ascii_case("href^=\"#\"")
            || compact.eq_ignore_ascii_case("href^='#'")
            || compact.eq_ignore_ascii_case("href^=#");
        if !internal {
            return None;
        }
        (before, true)
    } else {
        (target, false)
    };
    let (tag, link_class, link_id) = parse_compound_selector(target_base)?;
    if link_id.is_some() {
        return None;
    }
    if let Some(t) = &tag
        && !t.eq_ignore_ascii_case("a")
    {
        return None;
    }
    // Either explicitly targets `a` or targets a class (e.g. `.toc-link::after`).
    if tag.is_none() && link_class.is_none() {
        return None;
    }
    Some(LinkPseudoTarget {
        pos,
        ancestor_class,
        ancestor_id,
        link_class,
        internal_only,
    })
}

pub(super) struct LinkPseudoBody {
    pub(super) content: Vec<ContentItem>,
    pub(super) color: Option<Rgb>,
    pub(super) bold: Option<bool>,
    pub(super) italic: Option<bool>,
    pub(super) font_size: Option<Size>,
}

pub(super) fn parse_link_pseudo_body(
    decls: &[(String, String)],
    notes: &mut Notes,
    label: &str,
) -> Option<LinkPseudoBody> {
    let mut content: Option<Vec<ContentItem>> = None;
    let mut color = None;
    let mut bold = None;
    let mut italic = None;
    let mut font_size = None;
    for (name, value) in decls {
        let lower = value.to_ascii_lowercase();
        if notes.capturing() && has_var(value) {
            notes.value(label, name, value);
        }
        weavon_ast::match_name! { name.as_str(),
            "content" => {
                match parse_content_with(value,notes,label) {
                    Some(Some(items)) => content = Some(items),
                    Some(None) => content = None,
                    None => notes.value(label, name, value),
                }
            },
            "color" => assign(notes, label, name, value, &mut color, parse_color(value)),
            "font-weight" => assign(notes, label, name, value, &mut bold, is_bold(&lower)),
            "font-style" => assign(notes, label, name, value, &mut italic, is_slanted(&lower)),
            "font-size" => assign(notes, label, name, value, &mut font_size, size(value)),
            _ => notes.property(label, name, value),
        }
    }
    let content = content.filter(|items| !items.is_empty())?;
    Some(LinkPseudoBody {
        content,
        color,
        bold,
        italic,
        font_size,
    })
}
