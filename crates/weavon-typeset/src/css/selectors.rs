use super::box_rule::{Combinator, Compound, PseudoClass, SelectorPart};
use super::page_at_rule::parse_an_plus_b;
use super::*;

/// The largest number of compounds in one selector.
const MAX_SELECTOR_PARTS: usize = u32::BITS as usize;

/// Parses a standard CSS selector of the supported subset: compounds joined
/// by descendant (whitespace) or child (`>`) combinators. A compound holds a
/// type selector or `*`, any number of classes, an id, and `:first-child`,
/// `:last-child` or `:nth-child(An+B)`. Attribute selectors, other
/// pseudo-classes and sibling combinators return `None` and the rule is
/// skipped.
#[inline(never)]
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
#[inline(never)]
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
                let pseudo = weavon_ast::match_name! { lower.as_str(),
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
                    },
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
        if !b.is_ascii() || b.is_ascii_alphanumeric() || b == b'-' || b == b'_' {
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
