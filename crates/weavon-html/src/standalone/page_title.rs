//! The fallback page title of standalone output.

use weavon_ast::{Block, Inline, Meta, MetaValue};
use weavon_templates::{Context as TemplateContext, Val};

/// Returns the page title that Pandoc sets when the template `source` names
/// `pagetitle` and the page has no usable title: the base name of the first
/// `sourcefile` when it is text, else `Untitled`. `titled` tells that the
/// field `title` gives the page title.
///
/// The variable `pagetitle` comes first, then the field `pagetitle`, then
/// the field `title`. A variable needs text, and a list is not usable. The
/// field `pagetitle` needs more than white space.
pub(super) fn fallback(
    source: &str,
    variables: &TemplateContext,
    meta: &Meta,
    titled: bool,
) -> Option<String> {
    let usable = match (variables.get("pagetitle"), meta.get("pagetitle")) {
        (Some(Val::Simple(variable)), _) => !variable.render(None).is_empty(),
        (Some(_), _) => false,
        (None, Some(field)) => renders_text(field),
        (None, None) => titled,
    };
    if usable || !names_page_title(source) {
        return None;
    }
    let file = match variables.get("sourcefile") {
        Some(Val::List(items)) => items.first(),
        other => other,
    };
    Some(match file {
        Some(Val::Simple(file)) => base_name(&file.render(None)),
        _ => "Untitled".to_owned(),
    })
}

/// The file name of a path without its extension, as Haskell's `takeBaseName`.
fn base_name(path: &str) -> String {
    let file = path.rsplit('/').next().unwrap_or(path);
    file.rfind('.').map_or(file, |dot| &file[..dot]).to_owned()
}

/// Returns `true` when the HTML of a field has more than white space: an
/// empty `Str`, a space and a soft line break give none.
fn renders_text(value: &MetaValue) -> bool {
    let inline_text = |inlines: &[Inline]| {
        inlines.iter().any(|inline| {
            !matches!(inline, Inline::Space | Inline::SoftBreak)
                && !matches!(inline, Inline::Str(text) if text.is_empty())
        })
    };
    match value {
        MetaValue::MetaString(text) => !text.trim().is_empty(),
        MetaValue::MetaInlines(inlines) => inline_text(inlines),
        MetaValue::MetaBlocks(blocks) => blocks.iter().any(|block| match block {
            Block::Plain(inlines) | Block::Para(inlines) => inline_text(inlines),
            _ => true,
        }),
        MetaValue::MetaBool(_) | MetaValue::MetaMap(_) | MetaValue::MetaList(_) => false,
    }
}

/// Returns `true` when a template source names the top-level variable
/// `pagetitle`, also in a branch that does not render. A comment (`$--`),
/// an escaped `$$` and a field such as `pagetitle.x` do not count.
fn names_page_title(source: &str) -> bool {
    let bytes = source.as_bytes();
    let mut i = 0;
    while let Some(offset) = source.get(i..).and_then(|rest| rest.find('$')) {
        let next = i + offset + 1;
        let Some(&byte) = bytes.get(next) else {
            return false;
        };
        if byte == b'$' {
            i = next + 1;
            continue;
        }
        if bytes.get(next..next + 2) == Some(b"--") {
            i = source[next..]
                .find('\n')
                .map_or(bytes.len(), |end| next + end + 1);
            continue;
        }
        let directive = if byte == b'{' {
            source[next + 1..]
                .find('}')
                .map(|end| (&source[next + 1..next + 1 + end], next + end + 2))
        } else if byte.is_ascii_alphabetic() || matches!(byte, b' ' | b'\t') {
            let rest = &source[next..];
            let line = &rest[..rest.find('\n').unwrap_or(rest.len())];
            line.trim_start_matches([' ', '\t'])
                .starts_with(|c: char| c.is_ascii_alphabetic())
                .then(|| line.find('$'))
                .flatten()
                .map(|end| (&rest[..end], next + end + 1))
        } else {
            None
        };
        let Some((directive, after)) = directive else {
            i = next;
            continue;
        };
        if variable_of(directive.trim()) == Some("pagetitle") {
            return true;
        }
        i = after;
    }
    false
}

/// The variable of a directive: the argument of `if`, `elseif` and `for`,
/// the value of an applied partial, or a variable with its pipes.
fn variable_of(directive: &str) -> Option<&str> {
    let argument = ["if(", "elseif(", "for("]
        .iter()
        .find_map(|keyword| directive.strip_prefix(keyword));
    if let Some(inner) = argument {
        return Some(inner.strip_suffix(')').unwrap_or(inner).trim());
    }
    if directive.contains('(') {
        return directive.split_once(':').map(|(value, _)| value.trim());
    }
    directive.split(['/', '[']).next().map(str::trim)
}
