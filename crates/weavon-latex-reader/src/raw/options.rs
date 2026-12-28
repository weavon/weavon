//! The options and the brace groups after a raw TeX command.

use super::{CommandClass, command_class};

/// Tells whether the option of the command can hold a blank line in Markdown.
/// Each list is the behaviour of the oracle. For example, `\cite` reads on to
/// a `]` in a later paragraph, and `\includegraphics` and `\strut` do not.
pub(super) fn option_can_span_blank_lines(name: &str) -> bool {
    match command_class(name) {
        CommandClass::Inline => weavon_ast::is_name!(
            name,
            "Autocite"
                | "Autocites"
                | "Cite"
                | "Cites"
                | "Cref"
                | "NeedsTeXFormat"
                | "Parencite"
                | "Parencites"
                | "SI"
                | "SIrange"
                | "Textcite"
                | "Textcites"
                | "adjustbox"
                | "ang"
                | "autocite"
                | "autocites"
                | "autoref"
                | "char"
                | "cite"
                | "citealp"
                | "citealt"
                | "citeauthor"
                | "citep"
                | "cites"
                | "citet"
                | "citeyear"
                | "citeyearpar"
                | "colorbox"
                | "cref"
                | "enquote"
                | "eqref"
                | "footcite"
                | "footcites"
                | "footnote"
                | "footnotemark"
                | "footnotetext"
                | "hbox"
                | "hyperref"
                | "input"
                | "kern"
                | "label"
                | "mbox"
                | "mintinline"
                | "nocite"
                | "num"
                | "numlist"
                | "numrange"
                | "pageref"
                | "parencite"
                | "parencites"
                | "qty"
                | "qtyrange"
                | "ref"
                | "resizebox"
                | "rotatebox"
                | "scalebox"
                | "si"
                | "supercites"
                | "textarabic"
                | "textcite"
                | "textcites"
                | "textcolor"
                | "thanks"
                | "unit"
                | "vbox"
                | "vref"
        ),
        _ => !weavon_ast::is_name!(
            name,
            "BooleanFalse"
                | "BooleanTrue"
                | "NoValue"
                | "clearpage"
                | "faCheck"
                | "faClose"
                | "newpage"
                | "ps"
                | "strut"
                | "vdots"
        ),
    }
}

/// Tells whether a `[` after the command is its argument and not an option.
pub(super) fn takes_no_option(name: &str) -> bool {
    weavon_ast::is_name!(
        name,
        "H" | "NoCaseChange"
            | "b"
            | "c"
            | "d"
            | "emph"
            | "hl"
            | "k"
            | "nhttfamily"
            | "nohyphens"
            | "r"
            | "sout"
            | "st"
            | "t"
            | "texorpdfstring"
            | "textbf"
            | "textit"
            | "textmd"
            | "textnhtt"
            | "textnormal"
            | "textrm"
            | "textsc"
            | "textsf"
            | "textsl"
            | "textsubscript"
            | "textsuperscript"
            | "texttt"
            | "textup"
            | "u"
            | "ul"
            | "uline"
            | "underline"
            | "v"
    )
}

/// The length of the option at the start of `text`, with its brackets. The
/// first `]` that is not escaped, in a comment or in a brace group ends it.
/// Returns `None` when the option has no end, when it has a blank line in it
/// and `blank_lines` is false, or when `can_read` returns `false`.
pub(super) fn option_len(
    text: &str,
    blank_lines: bool,
    can_read: &mut dyn FnMut() -> bool,
) -> Option<usize> {
    let mut chars = text.char_indices();
    chars.next().filter(|(_, c)| *c == '[')?;
    let mut next_look = 0;
    let mut comment = false;
    let mut blank_line = false;
    // The end of the first `]` in each open brace group. A brace without its
    // partner is text, so the `]` after it can end the option.
    let mut groups: Vec<Option<usize>> = Vec::new();
    while let Some((i, c)) = chars.next() {
        if i >= next_look {
            if !can_read() {
                return None;
            }
            next_look = i + 64;
        }
        if c == '\n' {
            if blank_line && !blank_lines {
                return None;
            }
            blank_line = true;
            comment = false;
            continue;
        }
        blank_line &= c.is_whitespace();
        match c {
            _ if comment => {}
            '\\' => {
                chars.next();
            }
            '%' => comment = true,
            '{' => groups.push(None),
            '}' => {
                groups.pop();
            }
            ']' => match groups.last_mut() {
                Some(first) => {
                    first.get_or_insert(i + 1);
                }
                None => return Some(i + 1),
            },
            _ => {}
        }
    }
    groups.into_iter().flatten().min()
}

/// The length of the brace group at the start of `text`, with its braces,
/// its escapes and the groups in it. Returns `None` when the group has no
/// end, or when `can_read` returns `false`.
pub(super) fn group_len(text: &str, can_read: &mut dyn FnMut() -> bool) -> Option<usize> {
    if !text.starts_with('{') {
        return None;
    }
    let mut next_look = 0;
    let mut depth = 0usize;
    let mut chars = text.char_indices();
    while let Some((i, c)) = chars.next() {
        if i >= next_look {
            if !can_read() {
                return None;
            }
            next_look = i + 64;
        }
        match c {
            '\\' => {
                chars.next();
            }
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i + 1);
                }
            }
            _ => {}
        }
    }
    None
}
