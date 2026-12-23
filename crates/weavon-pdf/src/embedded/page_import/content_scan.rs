use super::*;
use weavon_ast::slicing::SliceExt as _;

pub(super) fn strip_bare_pagination_footer(
    content: &mut Vec<u8>,
    resources: &Obj,
    fonts: &mut FooterFonts<'_>,
) {
    const MARKER: &[u8] = b"/Artifact <</Type /Pagination /Subtype /Footer>> BDC";
    let mut out = Vec::with_capacity(content.len());
    let mut pos = 0usize;
    let mut changed = false;
    while let Some(rel) = find(content, MARKER, pos) {
        let end_rel = find(content, b"EMC", rel + MARKER.len());
        let Some(emc_pos) = end_rel else {
            break;
        };
        let block = content.at(rel + MARKER.len()..emc_pos);
        let nested = find(block, b"BDC", 0).is_some() || find(block, b"BMC", 0).is_some();
        if !nested && is_bare_page_number_block(block, resources, fonts) {
            out.extend_from_slice(content.at(pos..rel));
            pos = emc_pos + 3;
            while matches!(content.get(pos), Some(b'\n' | b'\r')) {
                pos += 1;
            }
            changed = true;
        } else {
            out.extend_from_slice(content.at(pos..emc_pos + 3));
            pos = emc_pos + 3;
        }
    }
    if changed {
        out.extend_from_slice(content.at(pos..));
        *content = out;
    }
}

pub(super) fn is_bare_page_number_block(
    block: &[u8],
    resources: &Obj,
    fonts: &mut FooterFonts<'_>,
) -> bool {
    let mut i = 0usize;
    let mut iterations = 0usize;
    let max_iterations = block.len();
    let mut saw_digits = false;
    let mut active_font: Option<Vec<u8>> = None;
    let mut last_name: Option<Vec<u8>> = None;
    let mut dict_depth = 0usize;
    while i < block.len() {
        iterations += 1;
        if iterations > max_iterations {
            return false;
        }
        let prev_i = i;
        match block[i] {
            b'%' => {
                while i < block.len() && !matches!(block[i], b'\n' | b'\r') {
                    i += 1;
                }
            }
            b'<' if block.get(i + 1) == Some(&b'<') => {
                dict_depth += 1;
                i += 2;
            }
            b'>' if block.get(i + 1) == Some(&b'>') => {
                dict_depth = dict_depth.saturating_sub(1);
                i += 2;
            }
            b'/' => {
                let start = i + 1;
                i = start;
                while i < block.len()
                    && !block[i].is_ascii_whitespace()
                    && !matches!(
                        block[i],
                        b'/' | b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'%'
                    )
                {
                    i += 1;
                }
                if dict_depth == 0 {
                    last_name = Some(block.at(start..i).to_vec());
                }
            }
            b'(' => {
                i += 1;
                let mut depth = 1usize;
                let mut text = Vec::new();
                while i < block.len() && depth > 0 {
                    match block[i] {
                        b'\\' if i + 1 < block.len() => {
                            text.push(block[i + 1]);
                            i += 2;
                        }
                        b'(' => {
                            depth += 1;
                            text.push(b'(');
                            i += 1;
                        }
                        b')' => {
                            depth -= 1;
                            if depth > 0 {
                                text.push(b')');
                            }
                            i += 1;
                        }
                        b => {
                            text.push(b);
                            i += 1;
                        }
                    }
                }
                if dict_depth == 0 {
                    let trimmed: Vec<u8> = text
                        .into_iter()
                        .filter(|b| !b.is_ascii_whitespace())
                        .collect();
                    if trimmed.is_empty() || !trimmed.iter().all(u8::is_ascii_digit) {
                        return false;
                    }
                    saw_digits = true;
                }
            }
            b'<' => {
                let start = i + 1;
                let Some(end_rel) = block.at(start..).iter().position(|&b| b == b'>') else {
                    return false;
                };
                let hex = block.at(start..start + end_rel);
                i = start + end_rel + 1;
                if dict_depth == 0 {
                    let Some(raw_bytes) = decode_hex_bytes(hex) else {
                        return false;
                    };
                    let Some(font_name) = active_font.as_deref() else {
                        return false;
                    };
                    let Some(cmap) = fonts.cmap(font_name, resources) else {
                        return false;
                    };
                    let Some(decoded) = cmap.decode_bytes(&raw_bytes) else {
                        return false;
                    };
                    let trimmed = decoded.trim();
                    if trimmed.is_empty() || !trimmed.chars().all(|c| c.is_ascii_digit()) {
                        return false;
                    }
                    saw_digits = true;
                }
            }
            b if b.is_ascii_whitespace() || matches!(b, b'[' | b']') => {
                i += 1;
            }
            _ => {
                let start = i;
                while i < block.len()
                    && !block[i].is_ascii_whitespace()
                    && !matches!(
                        block[i],
                        b'/' | b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'%'
                    )
                {
                    i += 1;
                }
                if i == start {
                    // Fail closed on a stray delimiter such as an unmatched parenthesis or angle bracket.
                    return false;
                }
                if dict_depth == 0 {
                    let tok = block.at(start..i);
                    if tok == b"Tf" {
                        if let Some(name) = last_name.take() {
                            active_font = Some(name);
                        }
                    } else if matches!(
                        tok,
                        b"m" | b"l"
                            | b"c"
                            | b"v"
                            | b"y"
                            | b"h"
                            | b"re"
                            | b"S"
                            | b"s"
                            | b"f"
                            | b"F"
                            | b"f*"
                            | b"B"
                            | b"B*"
                            | b"b"
                            | b"b*"
                            | b"Do"
                            | b"BI"
                            | b"sh"
                    ) {
                        // Preserve footer blocks that also draw rules, borders, images, or forms.
                        return false;
                    }
                }
            }
        }
        if i <= prev_i {
            i = prev_i + 1;
        }
    }
    saw_digits
}

pub(super) fn obj_references_device_cmyk(obj: &Obj, depth: usize) -> bool {
    if depth > MAX_DEPTH {
        return false;
    }
    match obj {
        Obj::Name(name) => name == b"DeviceCMYK",
        Obj::Array(items) => items
            .iter()
            .any(|item| obj_references_device_cmyk(item, depth + 1)),
        Obj::Dict(entries) => entries.iter().any(|(key, val)| {
            if matches!(key.as_slice(), b"ColorSpace" | b"CS") {
                obj_references_device_cmyk(val, depth + 1)
            } else {
                matches!(val, Obj::Dict(_) | Obj::Array(_))
                    && obj_references_device_cmyk(val, depth + 1)
            }
        }),
        _ => false,
    }
}

pub(super) fn decode_form_stream_bounded(dict: &Obj, raw: &[u8], limit: usize) -> Option<Vec<u8>> {
    let filters: Vec<&Obj> = match dict.get("Filter") {
        None | Some(Obj::Null) => Vec::new(),
        Some(Obj::Array(items)) => items.iter().collect(),
        Some(other) => vec![other],
    };
    if filters.is_empty() {
        return (raw.len() <= limit).then(|| raw.to_vec());
    }
    let mut data = raw.to_vec();
    for filter in filters {
        if !(filter.is_name("FlateDecode") || filter.is_name("Fl")) {
            return None;
        }
        let mut out = Vec::new();
        ZlibDecoder::new(data.as_slice())
            .take(limit as u64 + 1)
            .read_to_end(&mut out)
            .ok()?;
        if out.len() > limit {
            return None;
        }
        data = out;
    }
    Some(data)
}

/// Scans a decoded PDF content stream for `k`/`K` (DeviceCMYK color operators),
/// `/DeviceCMYK`, or inline-image `/CS /CMYK` / `/CS /DeviceCMYK`.
pub(super) fn content_stream_uses_device_cmyk(data: &[u8]) -> bool {
    let mut lexer = lexer(data, 0);
    let mut after_cs = false;
    let mut in_inline_dict = false;
    while let Ok(Some(token)) = lexer.next_token() {
        let is_cs = matches!(&token, Token::Name(name) if name.as_bytes() == b"CS");
        match token {
            Token::Name(name)
                if name.as_bytes() == b"DeviceCMYK"
                    || (in_inline_dict && after_cs && name.as_bytes() == b"CMYK") =>
            {
                return true;
            }
            Token::Int(_) | Token::Real(_) => skip_word(&mut lexer),
            Token::Keyword(b"k" | b"K") if !in_inline_dict => return true,
            Token::Keyword(b"BI") => in_inline_dict = true,
            Token::Keyword(b"ID") if in_inline_dict => {
                in_inline_dict = false;
                let Some(end) = inline_image_end(data, lexer.pos) else {
                    break;
                };
                lexer.pos = end;
            }
            _ => {}
        }
        after_cs = is_cs;
    }
    false
}

fn inline_image_end(data: &[u8], from: usize) -> Option<usize> {
    let mut at = from;
    loop {
        at = find(data, b"EI", at + 1)?;
        if data.get(at - 1).is_some_and(|&byte| is_white(byte))
            && data
                .get(at + 2)
                .is_none_or(|&byte| is_white(byte) || is_delimiter(byte))
        {
            return Some(at + 2);
        }
    }
}
