use weavon_core::shared::is_haskell_alpha;
use weavon_core::{Context, SourcePos};

pub(super) fn warn_substantive_skipped_latex(raw: &str, pos: &SourcePos, context: &mut Context) {
    if let Some(command) = substantive_skipped_latex(raw) {
        emit_substantive_skipped_latex(command, pos, context);
    }
}

pub(super) fn emit_substantive_skipped_latex(
    command: &str,
    pos: &SourcePos,
    context: &mut Context,
) {
    let sep = if pos.source.is_empty() { "" } else { ", " };
    context.emit_diagnostic(weavon_core::Diagnostic::warning(
        weavon_latex_reader_core::parse::CONTENT_SKIPPED_DIAGNOSTIC_CODE,
        format!(
            "Skipped substantive LaTeX content in \\{command} at {}{sep}line {}, column {}.",
            pos.source, pos.line, pos.column
        ),
    ));
}

#[inline(never)]
fn next_char(s: &str) -> Option<char> {
    s.chars().next()
}

pub(super) fn substantive_skipped_latex(raw: &str) -> Option<&str> {
    let rest = raw.strip_prefix('\\')?;
    let name_len = rest
        .bytes()
        .take_while(|b| b.is_ascii_alphabetic() || *b == b'@')
        .count();
    let command = rest.get(..name_len)?;
    if command.is_empty() || is_non_prose_skipped_command(command) {
        return None;
    }
    let after_name = &rest[name_len..];
    if !after_name.as_bytes().contains(&b'{') {
        return None;
    }
    let content_command = weavon_ast::is_name!(
        command,
        "abstract"
            | "keywords"
            | "acknowledgments"
            | "acknowledgements"
            | "summary"
            | "epigraph"
            | "dedication"
    );
    let mut brace_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut in_comment = false;
    let mut prose_words = 0usize;
    let mut prose_chars = 0usize;
    let mut non_space_chars = 0usize;
    let mut seen_non_ws_in_group = false;
    let mut blank_line_seen = false;
    let bytes = after_name.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if in_comment {
            if b == b'\n' {
                in_comment = false;
            }
            i += 1;
            continue;
        }
        if b == b'%' {
            in_comment = true;
            i += 1;
            continue;
        }
        if b == b'\\' {
            i += 1;
            if i < bytes.len() {
                if bytes[i].is_ascii_alphabetic() || bytes[i] == b'@' {
                    let start = i;
                    while i < bytes.len() && (bytes[i].is_ascii_alphabetic() || bytes[i] == b'@') {
                        i += 1;
                    }
                    if brace_depth > 0 {
                        let inner = &after_name[start..i];
                        if weavon_ast::is_name!(
                            inner,
                            "section"
                                | "subsection"
                                | "subsubsection"
                                | "chapter"
                                | "part"
                                | "paragraph"
                                | "subparagraph"
                                | "input"
                                | "include"
                        ) {
                            return Some(command);
                        }
                        if matches!(inner, "begin" | "end")
                            && after_name[i..].starts_with("{document}")
                        {
                            return Some(command);
                        }
                    }
                } else if let Some(ch) = next_char(&after_name[i..]) {
                    i += ch.len_utf8();
                }
            }
            continue;
        }
        if brace_depth == 0 {
            if b == b'[' {
                bracket_depth += 1;
            } else if b == b']' {
                bracket_depth = bracket_depth.saturating_sub(1);
            } else if b == b'{' && bracket_depth == 0 {
                brace_depth = 1;
                seen_non_ws_in_group = false;
                blank_line_seen = false;
            }
            i += 1;
            continue;
        }
        match b {
            b'{' => {
                brace_depth += 1;
                i += 1;
            }
            b'}' => {
                brace_depth -= 1;
                i += 1;
            }
            b'\n' => {
                let mut j = i + 1;
                while j < bytes.len() && matches!(bytes[j], b' ' | b'\t') {
                    j += 1;
                }
                if seen_non_ws_in_group && j < bytes.len() && bytes[j] == b'\n' {
                    blank_line_seen = true;
                }
                i += 1;
            }
            b' ' | b'\t' | b'\r' => {
                i += 1;
            }
            _ => {
                if blank_line_seen {
                    return Some(command);
                }
                seen_non_ws_in_group = true;
                let ch_start = i;
                let Some(ch) = next_char(&after_name[ch_start..]) else {
                    break;
                };
                if is_non_space_script(ch) {
                    non_space_chars += 1;
                    i = ch_start + ch.len_utf8();
                } else {
                    let (end, word_letters) = scan_prose_word(after_name, ch_start, ch);
                    if word_letters >= 2 {
                        prose_words += 1;
                        prose_chars += word_letters;
                    }
                    i = end;
                }
            }
        }
    }
    let effective_words = prose_words + non_space_chars / 2;
    let effective_chars = prose_chars + non_space_chars * 3;
    if (content_command && (prose_words >= 3 || non_space_chars >= 6))
        || (effective_words >= 6 && effective_chars >= 35)
    {
        Some(command)
    } else {
        None
    }
}

fn scan_prose_word(text: &str, ch_start: usize, first: char) -> (usize, usize) {
    let mut end = ch_start + first.len_utf8();
    if !is_haskell_alpha(first) {
        return (end, 0);
    }
    let bytes = text.as_bytes();
    let mut letter_count = 1usize;
    let mut hyphens = 0usize;
    let mut non_prose_token = false;
    while let Some(next_ch) = next_char(&text[end..]) {
        if is_non_space_script(next_ch) {
            break;
        }
        if is_haskell_alpha(next_ch) {
            end += next_ch.len_utf8();
            letter_count += 1;
        } else if next_ch.is_ascii_digit() || matches!(next_ch, '/' | '_') {
            non_prose_token = true;
            end += next_ch.len_utf8();
        } else if next_ch == '-' || next_ch == '.' {
            let after = end + 1;
            if next_char(&text[after..]).is_some_and(|c| is_haskell_alpha(c) || c.is_ascii_digit())
            {
                if next_ch == '-' {
                    hyphens += 1;
                } else {
                    non_prose_token = true;
                }
                end = after;
            } else {
                break;
            }
        } else {
            break;
        }
    }
    let mut after_word = end;
    while after_word < bytes.len() && matches!(bytes[after_word], b' ' | b'\t') {
        after_word += 1;
    }
    let is_kv_key = after_word < bytes.len() && bytes[after_word] == b'=';
    let count = if !non_prose_token && hyphens <= 1 && !is_kv_key {
        letter_count
    } else {
        0
    };
    (end, count)
}

#[inline(never)]
fn is_non_space_script(ch: char) -> bool {
    matches!(
        ch,
        '\u{0E00}'..='\u{109F}'
            | '\u{1100}'..='\u{11FF}'
            | '\u{1780}'..='\u{17FF}'
            | '\u{3040}'..='\u{9FFF}'
            | '\u{AC00}'..='\u{D7AF}'
            | '\u{F900}'..='\u{FAFF}'
            | '\u{20000}'..='\u{3FFFF}'
    )
}

fn is_non_prose_skipped_command(name: &str) -> bool {
    weavon_ast::is_name!(
        name,
        "bibliographystyle"
            | "bibliography"
            | "addbibresource"
            | "typeout"
            | "message"
            | "ClassWarning"
            | "PackageWarning"
            | "hypersetup"
            | "geometry"
            | "captionsetup"
            | "lstset"
            | "tikzset"
            | "pgfplotsset"
            | "usetikzlibrary"
            | "index"
            | "addcontentsline"
            | "markboth"
            | "markright"
            | "fancyhead"
            | "fancyfoot"
            | "hyphenation"
            | "citenum"
            | "citen"
            | "onlinecite"
            | "pdfbookmark"
            | "DeclareMathOperator"
            | "newtheorem"
            | "newcommand"
            | "renewcommand"
            | "providecommand"
            | "def"
            | "edef"
            | "gdef"
            | "xdef"
            | "graphicspath"
            | "tikz"
            | "draw"
            | "node"
            | "path"
            | "fill"
            | "shade"
            | "clip"
            | "coordinate"
            | "pgfdeclarelayer"
            | "pgfsetlayers"
    )
}
