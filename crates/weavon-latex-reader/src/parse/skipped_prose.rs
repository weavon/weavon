use weavon_core::shared::is_haskell_alpha;
use weavon_core::{Context, SourcePos};

const CONTENT_COMMANDS: &[u8] =
    b"|abstract|keywords|acknowledgments|acknowledgements|summary|epigraph|dedication|";
const STRUCTURAL_INNER: &[u8] =
    b"|section|subsection|subsubsection|chapter|part|paragraph|subparagraph|input|include|";
const NON_PROSE_INNER_ARGS: &[u8] = b"|includegraphics|label|ref|eqref|pageref|autoref|cref|Cref|cite|citep|citet|citenum|citen|onlinecite|nocite|bibcite|url|setlength|addtolength|setcounter|addtocounter|hspace|vspace|";
const NON_PROSE_SKIPPED: &[u8] = b"|bibliographystyle|bibliography|addbibresource|typeout|message|ClassWarning|PackageWarning|hypersetup|geometry|captionsetup|lstset|tikzset|pgfplotsset|usetikzlibrary|index|addcontentsline|markboth|markright|fancyhead|fancyfoot|hyphenation|citenum|citen|onlinecite|pdfbookmark|DeclareMathOperator|newtheorem|newcommand|renewcommand|providecommand|def|edef|gdef|xdef|graphicspath|tikz|draw|node|path|fill|shade|clip|coordinate|pgfdeclarelayer|pgfsetlayers|";
const FILE_EXTS: &[u8] = b"|png|jpg|jpeg|pdf|eps|svg|tex|bib|sty|cls|bst|csv|tsv|dat|gif|webp|bmp|tif|tiff|tikz|pgf|mp4|mov|webm|";

/// The fewest letters of a substantive text. A character of a script without
/// spaces counts as 3 letters, which is the number of its bytes or less.
const LEAST_PROSE_CHARS: usize = 35;

#[cold]
#[inline(never)]
#[cfg_attr(weavon_dist, optimize(speed))]
fn in_pipe_list(list: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() || needle.contains(&b'|') {
        return false;
    }
    let mut pos = 1usize;
    while pos < list.len() {
        let mut end = pos;
        while end < list.len() && list[end] != b'|' {
            end += 1;
        }
        if &list[pos..end] == needle {
            return true;
        }
        pos = end + 1;
    }
    false
}

#[cold]
#[inline(never)]
fn push_u32(out: &mut String, mut value: u32) {
    let mut buf = [0u8; 10];
    let mut idx = buf.len();
    loop {
        idx -= 1;
        buf[idx] = b'0' + (value % 10) as u8;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    if let Ok(digits) = std::str::from_utf8(&buf[idx..]) {
        out.push_str(digits);
    }
}

#[cold]
#[inline(never)]
pub(super) fn warn_substantive_skipped_latex(raw: &str, pos: &SourcePos, context: &mut Context) {
    if let Some(command) = substantive_skipped_latex(raw) {
        emit_substantive_skipped_latex(command, pos, context);
    }
}

#[cold]
#[inline(never)]
pub(super) fn emit_substantive_skipped_latex(
    command: &str,
    pos: &SourcePos,
    context: &mut Context,
) {
    let mut msg = String::with_capacity(64 + command.len() + pos.source.len());
    msg.push_str("Skipped substantive LaTeX content in \\");
    msg.push_str(command);
    msg.push_str(" at ");
    if !pos.source.is_empty() {
        msg.push_str(&pos.source);
        msg.push_str(", ");
    }
    msg.push_str("line ");
    push_u32(&mut msg, pos.line);
    msg.push_str(", column ");
    push_u32(&mut msg, pos.column);
    msg.push('.');
    context.emit_diagnostic(weavon_core::Diagnostic::warning(
        weavon_latex_reader_core::parse::CONTENT_SKIPPED_DIAGNOSTIC_CODE,
        msg,
    ));
}

#[cold]
#[inline(never)]
fn next_char(s: &str) -> Option<char> {
    s.chars().next()
}

#[cold]
#[inline(never)]
#[cfg_attr(weavon_dist, optimize(speed))]
pub(super) fn substantive_skipped_latex(raw: &str) -> Option<&str> {
    let rest = raw.strip_prefix('\\')?;
    let name_len = rest
        .bytes()
        .take_while(|b| b.is_ascii_alphabetic() || *b == b'@')
        .count();
    let command = rest.get(..name_len)?;
    let after_name = &rest[name_len..];
    let bytes = after_name.as_bytes();
    if command.is_empty() || !bytes.contains(&b'{') {
        return None;
    }
    let content_command = in_pipe_list(CONTENT_COMMANDS, command.as_bytes());
    // A shorter text is only substantive with a command or a blank line in it.
    if !content_command
        && bytes.len() < LEAST_PROSE_CHARS
        && !bytes.iter().any(|b| matches!(b, b'\\' | b'\n'))
        || in_pipe_list(NON_PROSE_SKIPPED, command.as_bytes())
    {
        return None;
    }
    let mut brace_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut in_comment = false;
    let mut prose_words = 0usize;
    let mut prose_chars = 0usize;
    let mut non_space_chars = 0usize;
    let mut seen_non_ws_in_group = false;
    let mut blank_line_seen = false;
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
                        if in_pipe_list(STRUCTURAL_INNER, inner.as_bytes()) {
                            return Some(command);
                        }
                        if matches!(inner, "begin" | "end")
                            && after_name[i..].starts_with("{document}")
                        {
                            return Some(command);
                        }
                        if in_pipe_list(NON_PROSE_INNER_ARGS, inner.as_bytes()) {
                            i = skip_non_prose_inner_args(after_name, i);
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
                if let Some(next_i) = try_skip_file_path_token(after_name, ch_start)
                    .or_else(|| try_skip_kv_setting(after_name, ch_start))
                {
                    i = next_i;
                    continue;
                }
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
                let effective_words = prose_words + non_space_chars / 2;
                let effective_chars = prose_chars + non_space_chars * 3;
                if (content_command && (prose_words >= 3 || non_space_chars >= 6))
                    || (effective_words >= 6 && effective_chars >= LEAST_PROSE_CHARS)
                {
                    return Some(command);
                }
            }
        }
    }
    None
}

#[cold]
#[inline(never)]
fn scan_prose_word(text: &str, ch_start: usize, first: char) -> (usize, usize) {
    let mut end = ch_start + first.len_utf8();
    if !is_haskell_alpha(first) {
        return (end, 0);
    }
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
    let count = if !non_prose_token && hyphens <= 1 {
        letter_count
    } else {
        0
    };
    (end, count)
}

#[cold]
#[inline(never)]
fn skip_non_prose_inner_args(text: &str, mut i: usize) -> usize {
    let bytes = text.as_bytes();
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'\r' | b'\n') {
        i += 1;
    }
    if i < bytes.len() && bytes[i] == b'*' {
        i += 1;
    }
    loop {
        while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'\r' | b'\n') {
            i += 1;
        }
        if i < bytes.len() && bytes[i] == b'[' {
            i = skip_balanced_delim(text, i, b'[', b']');
        } else {
            break;
        }
    }
    if i < bytes.len() && bytes[i] == b'{' {
        i = skip_balanced_delim(text, i, b'{', b'}');
    }
    i
}

#[cold]
#[inline(never)]
fn skip_balanced_delim(text: &str, mut i: usize, open: u8, close: u8) -> usize {
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' {
            i += 1;
            if let Some(ch) = next_char(&text[i..]) {
                i += ch.len_utf8();
            }
            continue;
        }
        if b == open {
            depth += 1;
        } else if b == close {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return i + 1;
            }
        }
        i += 1;
    }
    i
}

#[cold]
#[inline(never)]
#[cfg_attr(weavon_dist, optimize(speed))]
fn try_skip_file_path_token(text: &str, start: usize) -> Option<usize> {
    let mut end = start;
    while let Some(ch) = next_char(&text[end..]) {
        if ch.is_ascii_whitespace()
            || matches!(
                ch,
                '{' | '}' | '[' | ']' | ',' | ';' | '%' | '\\' | '“' | '”'
            )
            || ('\u{3000}'..='\u{303F}').contains(&ch)
            || ('\u{FF00}'..='\u{FFEF}').contains(&ch)
        {
            break;
        }
        end += ch.len_utf8();
    }
    let token = text.get(start..end)?;
    let (stem, ext) = token.rsplit_once('.')?;
    if stem.is_empty() || ext.len() < 2 || ext.len() > 5 || !ext.is_ascii() {
        return None;
    }
    let mut lower = [0u8; 5];
    for (dst, &src) in lower.iter_mut().zip(ext.as_bytes()) {
        *dst = src.to_ascii_lowercase();
    }
    in_pipe_list(FILE_EXTS, &lower[..ext.len()]).then_some(end)
}

#[cold]
#[inline(never)]
fn try_skip_kv_setting(text: &str, start: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    if !bytes.get(start).is_some_and(u8::is_ascii_alphabetic) {
        return None;
    }
    let mut i = start + 1;
    while i < bytes.len()
        && (bytes[i].is_ascii_alphanumeric()
            || matches!(bytes[i], b'_' | b'-' | b'.' | b'/' | b':'))
    {
        i += 1;
    }
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t') {
        i += 1;
    }
    if bytes.get(i) != Some(&b'=') {
        return None;
    }
    i += 1;
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t') {
        i += 1;
    }
    let val_start = i;
    if val_start >= bytes.len()
        || matches!(
            bytes[val_start],
            b'{' | b'}' | b']' | b',' | b';' | b'\n' | b'\r' | b'%'
        )
    {
        return Some(val_start);
    }
    let mut val_end = val_start;
    while let Some(ch) = next_char(&text[val_end..]) {
        if ch.is_ascii_whitespace() || matches!(ch, '{' | '}' | ']' | ',' | ';' | '%') {
            break;
        }
        val_end += ch.len_utf8();
    }
    let mut after = val_end;
    while after < bytes.len() && matches!(bytes[after], b' ' | b'\t') {
        after += 1;
    }
    if after == bytes.len()
        || matches!(
            bytes[after],
            b',' | b'}' | b']' | b';' | b'\n' | b'\r' | b'%'
        )
    {
        Some(val_end)
    } else {
        Some(val_start)
    }
}

#[cold]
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
