//! Class member text, return types and modifiers.

#[derive(Debug, Clone)]
pub(super) struct ClassMember {
    pub(super) text: String,
    pub(super) italic: bool,
    pub(super) underline: bool,
}

/// Formats one class member the way Mermaid 12.4.1 prints it.
///
/// A method keeps its parameter list and separates a return type with ` : `.
/// The `*` and `$` modifiers mark italic and underline text and are removed
/// from the printed text.
pub(super) fn format_member(raw: &str) -> ClassMember {
    let mut text = format_generics(raw.trim());
    let mut italic = false;
    let mut underline = false;
    loop {
        let trimmed = text.trim_end();
        if let Some(rest) = trimmed.strip_suffix('*') {
            italic = true;
            text = rest.to_owned();
        } else if let Some(rest) = trimmed.strip_suffix('$') {
            underline = true;
            text = rest.to_owned();
        } else {
            text = trimmed.to_owned();
            break;
        }
    }
    if let Some(open) = text.find('(')
        && let Some(close) = text[open..].find(')').map(|idx| open + idx)
    {
        let head = text.get(..=close).unwrap_or(&text).to_owned();
        let mut rest = text.get(close + 1..).unwrap_or("").trim_start();
        loop {
            if let Some(after) = rest.strip_prefix('*') {
                italic = true;
                rest = after.trim_start();
            } else if let Some(after) = rest.strip_prefix('$') {
                underline = true;
                rest = after.trim_start();
            } else {
                break;
            }
        }
        if !rest.is_empty() {
            text = weavon_ast::join_text!(head, " : ", rest);
        } else {
            text = head;
        }
    }
    ClassMember {
        text,
        italic,
        underline,
    }
}

/// Converts Mermaid generic syntax `List~T~` to `List<T>`.
pub(super) fn format_generics(text: &str) -> String {
    if !text.contains('~') {
        return text.to_owned();
    }
    // Preserve leading visibility `~` (package-private).
    let (prefix, rest) = if let Some(after) = text.strip_prefix('~') {
        ("~", after)
    } else {
        ("", text)
    };
    let mut out = String::with_capacity(text.len());
    out.push_str(prefix);
    let mut open = false;
    for ch in rest.chars() {
        if ch == '~' {
            out.push(if open { '>' } else { '<' });
            open = !open;
        } else {
            out.push(ch);
        }
    }
    out
}
