use super::Payload;
use crate::{
    Limit, Result, ShrinkError, Tree, Unsafe,
    tree::Piece::{Array, Field, Object, Pair},
};
use weavon_base::{BoundedBuf, BoundedVec, Fuel};

const PANDOC_KEYS: &[(&str, &str)] = &[
    ("pandoc-api-version", "\"pandoc-api-version\""),
    ("meta", "\"meta\""),
    ("blocks", "\"blocks\""),
    ("t", "\"t\""),
    ("c", "\"c\""),
    ("citationId", "\"citationId\""),
    ("citationPrefix", "\"citationPrefix\""),
    ("citationSuffix", "\"citationSuffix\""),
    ("citationMode", "\"citationMode\""),
    ("citationNoteNum", "\"citationNoteNum\""),
    ("citationHash", "\"citationHash\""),
    ("unMeta", "\"unMeta\""),
];

const PANDOC_TAGS: &[(&str, &str)] = &[
    ("Plain", "\"Plain\""),
    ("Para", "\"Para\""),
    ("LineBlock", "\"LineBlock\""),
    ("CodeBlock", "\"CodeBlock\""),
    ("RawBlock", "\"RawBlock\""),
    ("BlockQuote", "\"BlockQuote\""),
    ("OrderedList", "\"OrderedList\""),
    ("BulletList", "\"BulletList\""),
    ("DefinitionList", "\"DefinitionList\""),
    ("Header", "\"Header\""),
    ("HorizontalRule", "\"HorizontalRule\""),
    ("Table", "\"Table\""),
    ("Figure", "\"Figure\""),
    ("Div", "\"Div\""),
    ("Null", "\"Null\""),
    ("Str", "\"Str\""),
    ("Emph", "\"Emph\""),
    ("Underline", "\"Underline\""),
    ("Strong", "\"Strong\""),
    ("Strikeout", "\"Strikeout\""),
    ("Superscript", "\"Superscript\""),
    ("Subscript", "\"Subscript\""),
    ("SmallCaps", "\"SmallCaps\""),
    ("Quoted", "\"Quoted\""),
    ("Cite", "\"Cite\""),
    ("Code", "\"Code\""),
    ("Space", "\"Space\""),
    ("SoftBreak", "\"SoftBreak\""),
    ("LineBreak", "\"LineBreak\""),
    ("Math", "\"Math\""),
    ("RawInline", "\"RawInline\""),
    ("Link", "\"Link\""),
    ("Image", "\"Image\""),
    ("Note", "\"Note\""),
    ("Span", "\"Span\""),
    ("MetaMap", "\"MetaMap\""),
    ("MetaList", "\"MetaList\""),
    ("MetaBool", "\"MetaBool\""),
    ("MetaString", "\"MetaString\""),
    ("MetaInlines", "\"MetaInlines\""),
    ("MetaBlocks", "\"MetaBlocks\""),
    ("DefaultStyle", "\"DefaultStyle\""),
    ("Example", "\"Example\""),
    ("Decimal", "\"Decimal\""),
    ("LowerRoman", "\"LowerRoman\""),
    ("UpperRoman", "\"UpperRoman\""),
    ("LowerAlpha", "\"LowerAlpha\""),
    ("UpperAlpha", "\"UpperAlpha\""),
    ("DefaultDelim", "\"DefaultDelim\""),
    ("Period", "\"Period\""),
    ("OneParen", "\"OneParen\""),
    ("TwoParens", "\"TwoParens\""),
    ("SingleQuote", "\"SingleQuote\""),
    ("DoubleQuote", "\"DoubleQuote\""),
    ("DisplayMath", "\"DisplayMath\""),
    ("InlineMath", "\"InlineMath\""),
    ("AuthorInText", "\"AuthorInText\""),
    ("SuppressAuthor", "\"SuppressAuthor\""),
    ("NormalCitation", "\"NormalCitation\""),
    ("AlignLeft", "\"AlignLeft\""),
    ("AlignRight", "\"AlignRight\""),
    ("AlignCenter", "\"AlignCenter\""),
    ("AlignDefault", "\"AlignDefault\""),
    ("ColWidth", "\"ColWidth\""),
    ("ColWidthDefault", "\"ColWidthDefault\""),
];

enum ScanError {
    Syntax,
    Shrink(ShrinkError),
}

impl From<ShrinkError> for ScanError {
    fn from(err: ShrinkError) -> Self {
        Self::Shrink(err)
    }
}

impl From<weavon_base::BudgetError> for ScanError {
    fn from(_: weavon_base::BudgetError) -> Self {
        Self::Shrink(Limit)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum VersionSlot {
    Off,
    Major,
    Minor,
    Rest,
}

impl VersionSlot {
    fn from_key(key: Option<&str>) -> Self {
        if key == Some("pandoc-api-version") {
            Self::Major
        } else {
            Self::Off
        }
    }

    fn stop(&mut self) {
        if *self != Self::Off {
            *self = Self::Rest;
        }
    }

    fn take(&mut self, raw: &str) -> Option<&'static str> {
        match *self {
            Self::Major if raw == "1" => {
                *self = Self::Minor;
                Some("1")
            }
            Self::Minor if matches!(raw, "23" | "24") => {
                *self = Self::Rest;
                Some("24")
            }
            Self::Off => None,
            _ => {
                *self = Self::Rest;
                None
            }
        }
    }
}

enum Frame {
    Object {
        node: usize,
    },
    Field {
        node: usize,
        key: Option<&'static str>,
    },
    Array {
        node: usize,
        first: bool,
        version: VersionSlot,
    },
}

enum Need {
    Value,
    KeyOrEnd,
    Key,
    AfterValue,
}

fn lookup(table: &[(&'static str, &'static str)], s: &str) -> Option<(&'static str, &'static str)> {
    table.iter().copied().find(|(k, _)| *k == s)
}

fn clear_buf(buf: &mut BoundedBuf) {
    while buf.pop().is_some() {}
}

fn skip_ws(bytes: &[u8], pos: &mut usize) {
    while *pos < bytes.len() && matches!(bytes[*pos], b' ' | b'\t' | b'\n' | b'\r') {
        *pos += 1;
    }
}

fn hex_val(b: u8) -> Option<u32> {
    match b {
        b'0'..=b'9' => Some(u32::from(b - b'0')),
        b'a'..=b'f' => Some(u32::from(b - b'a') + 10),
        b'A'..=b'F' => Some(u32::from(b - b'A') + 10),
        _ => None,
    }
}

fn read_hex4(bytes: &[u8], pos: usize) -> Option<u32> {
    if pos + 4 > bytes.len() {
        return None;
    }
    let a = hex_val(bytes[pos])?;
    let b = hex_val(bytes[pos + 1])?;
    let c = hex_val(bytes[pos + 2])?;
    let d = hex_val(bytes[pos + 3])?;
    Some((a << 12) | (b << 8) | (c << 4) | d)
}

fn push_char(buf: &mut BoundedBuf, c: char, f: &mut Fuel) -> Result<()> {
    let mut enc = [0u8; 4];
    buf.extend_from_slice(c.encode_utf8(&mut enc).as_bytes(), f)?;
    Ok(())
}

fn decode_string(
    bytes: &[u8],
    pos: &mut usize,
    buf: &mut BoundedBuf,
    f: &mut Fuel,
) -> core::result::Result<(), ScanError> {
    clear_buf(buf);
    if bytes.get(*pos) != Some(&b'"') {
        return Err(ScanError::Syntax);
    }
    *pos += 1;
    let mut chunk_start = *pos;
    while *pos < bytes.len() {
        let b = bytes[*pos];
        if b < 0x20 {
            return Err(ScanError::Syntax);
        }
        if b == b'"' {
            if *pos > chunk_start {
                buf.extend_from_slice(&bytes[chunk_start..*pos], f)?;
            }
            *pos += 1;
            return Ok(());
        }
        if b == b'\\' {
            if *pos > chunk_start {
                buf.extend_from_slice(&bytes[chunk_start..*pos], f)?;
            }
            *pos += 1;
            let esc = *bytes.get(*pos).ok_or(ScanError::Syntax)?;
            *pos += 1;
            match esc {
                b'"' => buf.push(b'"', f)?,
                b'\\' => buf.push(b'\\', f)?,
                b'/' => buf.push(b'/', f)?,
                b'b' => buf.push(0x08, f)?,
                b'f' => buf.push(0x0c, f)?,
                b'n' => buf.push(b'\n', f)?,
                b'r' => buf.push(b'\r', f)?,
                b't' => buf.push(b'\t', f)?,
                b'u' => {
                    let first = read_hex4(bytes, *pos).ok_or(ScanError::Syntax)?;
                    *pos += 4;
                    let code = if (0xD800..=0xDBFF).contains(&first) {
                        if bytes.get(*pos..*pos + 2) != Some(b"\\u") {
                            return Err(ScanError::Syntax);
                        }
                        *pos += 2;
                        let second = read_hex4(bytes, *pos).ok_or(ScanError::Syntax)?;
                        if !(0xDC00..=0xDFFF).contains(&second) {
                            return Err(ScanError::Syntax);
                        }
                        *pos += 4;
                        0x10000 + (((first - 0xD800) << 10) | (second - 0xDC00))
                    } else if (0xDC00..=0xDFFF).contains(&first) {
                        return Err(ScanError::Syntax);
                    } else {
                        first
                    };
                    let ch = char::from_u32(code).ok_or(ScanError::Syntax)?;
                    push_char(buf, ch, f)?;
                }
                _ => return Err(ScanError::Syntax),
            }
            chunk_start = *pos;
        } else {
            *pos += 1;
        }
    }
    Err(ScanError::Syntax)
}

fn scan_number<'a>(s: &'a str, pos: &mut usize) -> core::result::Result<&'a str, ScanError> {
    let bytes = s.as_bytes();
    let start = *pos;
    if bytes.get(*pos) == Some(&b'-') {
        *pos += 1;
    }
    match bytes.get(*pos) {
        Some(b'0') => *pos += 1,
        Some(b'1'..=b'9') => {
            *pos += 1;
            while bytes.get(*pos).is_some_and(u8::is_ascii_digit) {
                *pos += 1;
            }
        }
        _ => return Err(ScanError::Syntax),
    }
    if bytes.get(*pos) == Some(&b'.') {
        *pos += 1;
        let frac_start = *pos;
        while bytes.get(*pos).is_some_and(u8::is_ascii_digit) {
            *pos += 1;
        }
        if *pos == frac_start {
            return Err(ScanError::Syntax);
        }
    }
    if matches!(bytes.get(*pos), Some(b'e' | b'E')) {
        *pos += 1;
        if matches!(bytes.get(*pos), Some(b'+' | b'-')) {
            *pos += 1;
        }
        let exp_start = *pos;
        while bytes.get(*pos).is_some_and(u8::is_ascii_digit) {
            *pos += 1;
        }
        if *pos == exp_start {
            return Err(ScanError::Syntax);
        }
    }
    Ok(&s[start..*pos])
}

fn classify_number(raw: &str) -> &'static str {
    if let Some((mantissa, exp)) = raw.split_once(['e', 'E']) {
        let exp_val = exp.parse::<i32>().ok();
        let neg = mantissa.starts_with('-');
        let frac_nonzero = mantissa
            .split_once('.')
            .is_some_and(|(_, frac)| frac.bytes().any(|b| b != b'0'));
        return match exp_val {
            Some(e) if e > 18 => "1e30",
            Some(e) if e < 0 => "1.5",
            None => "1e30",
            _ if frac_nonzero => "1.5",
            _ if neg => "-1",
            _ => "0",
        };
    }
    if let Some((_, frac)) = raw.split_once('.') {
        if frac.bytes().any(|b| b != b'0') {
            return "1.5";
        }
        return if raw.starts_with('-') { "-1" } else { "0" };
    }
    if raw.parse::<i64>().is_err() {
        "1e30"
    } else if raw.starts_with('-') {
        "-1"
    } else {
        "0"
    }
}

fn build_structured(
    s: &str,
    t: &mut Tree,
    inv: &mut dyn Payload,
    f: &mut Fuel,
) -> core::result::Result<(), ScanError> {
    let bytes = s.as_bytes();
    let mut pos = 0usize;
    let mut frames: BoundedVec<Frame> = BoundedVec::new();
    let mut buf = BoundedBuf::new();
    let mut need = Need::Value;

    loop {
        f.step(1)?;
        skip_ws(bytes, &mut pos);
        match need {
            Need::KeyOrEnd => {
                if bytes.get(pos) == Some(&b'}') {
                    pos += 1;
                    let Some(Frame::Object { node }) = frames.pop() else {
                        return Err(ScanError::Syntax);
                    };
                    t.end(node, f)?;
                    need = Need::AfterValue;
                } else {
                    need = Need::Key;
                }
            }
            Need::Key => {
                decode_string(bytes, &mut pos, &mut buf, f)?;
                let decoded = core::str::from_utf8(&buf).map_err(|_| Unsafe)?;
                skip_ws(bytes, &mut pos);
                if bytes.get(pos) != Some(&b':') {
                    return Err(ScanError::Syntax);
                }
                pos += 1;
                if let Some((key, _)) = lookup(PANDOC_KEYS, decoded) {
                    inv.syntax(key)?;
                    let node = t.start(Field(key), false, f)?;
                    frames.push(
                        Frame::Field {
                            node,
                            key: Some(key),
                        },
                        f,
                    )?;
                } else {
                    inv.field(decoded.as_bytes(), f)?;
                }
                need = Need::Value;
            }
            Need::Value => {
                if matches!(frames.last(), Some(Frame::Array { first: true, .. }))
                    && bytes.get(pos) == Some(&b']')
                {
                    pos += 1;
                    let Some(Frame::Array { node, .. }) = frames.pop() else {
                        return Err(ScanError::Syntax);
                    };
                    t.end(node, f)?;
                    need = Need::AfterValue;
                    continue;
                }
                let required =
                    frames.is_empty() || matches!(frames.last(), Some(Frame::Field { .. }));
                let key_ctx = match frames.last() {
                    Some(Frame::Field { key, .. }) => *key,
                    _ => None,
                };
                if !matches!(bytes.get(pos), Some(b'-' | b'0'..=b'9'))
                    && let Some(Frame::Array { version, .. }) = frames.last_mut()
                {
                    version.stop();
                }
                match bytes.get(pos).copied() {
                    Some(b'{') => {
                        pos += 1;
                        let node = t.start(Object, required, f)?;
                        frames.push(Frame::Object { node }, f)?;
                        need = Need::KeyOrEnd;
                    }
                    Some(b'[') => {
                        pos += 1;
                        let node = t.start(Array, required, f)?;
                        frames.push(
                            Frame::Array {
                                node,
                                first: true,
                                version: VersionSlot::from_key(key_ctx),
                            },
                            f,
                        )?;
                        need = Need::Value;
                    }
                    Some(b'"') => {
                        decode_string(bytes, &mut pos, &mut buf, f)?;
                        let decoded = core::str::from_utf8(&buf).map_err(|_| Unsafe)?;
                        if key_ctx == Some("t")
                            && let Some((tag, quoted)) = lookup(PANDOC_TAGS, decoded)
                        {
                            inv.syntax(tag)?;
                            t.leaf_piece(Pair(quoted, ""), required, f)?;
                        } else {
                            inv.payload(decoded.as_bytes(), f)?;
                            t.leaf_piece(Pair("\"w\"", ""), required, f)?;
                        }
                        need = Need::AfterValue;
                    }
                    Some(b't') if bytes.get(pos..pos + 4) == Some(b"true") => {
                        pos += 4;
                        inv.syntax("false")?;
                        t.leaf_piece(Pair("false", ""), required, f)?;
                        need = Need::AfterValue;
                    }
                    Some(b'f') if bytes.get(pos..pos + 5) == Some(b"false") => {
                        pos += 5;
                        inv.syntax("false")?;
                        t.leaf_piece(Pair("false", ""), required, f)?;
                        need = Need::AfterValue;
                    }
                    Some(b'n') if bytes.get(pos..pos + 4) == Some(b"null") => {
                        pos += 4;
                        inv.syntax("null")?;
                        t.leaf_piece(Pair("null", ""), required, f)?;
                        need = Need::AfterValue;
                    }
                    Some(b'-' | b'0'..=b'9') => {
                        let raw = scan_number(s, &mut pos)?;
                        let kept = match frames.last_mut() {
                            Some(Frame::Array { version, .. }) => version.take(raw),
                            _ => None,
                        };
                        if let Some(tok) = kept {
                            inv.syntax(tok)?;
                            t.leaf_piece(Pair(tok, ""), required, f)?;
                        } else {
                            inv.payload(raw.as_bytes(), f)?;
                            t.leaf_piece(Pair(classify_number(raw), ""), required, f)?;
                        }
                        need = Need::AfterValue;
                    }
                    _ => return Err(ScanError::Syntax),
                }
            }
            Need::AfterValue => {
                if let Some(Frame::Field { node, .. }) = frames.last() {
                    let node = *node;
                    let _ = frames.pop();
                    t.end(node, f)?;
                }
                match frames.last_mut() {
                    None => {
                        return if pos == bytes.len() {
                            Ok(())
                        } else {
                            Err(ScanError::Syntax)
                        };
                    }
                    Some(Frame::Object { node }) => {
                        let node = *node;
                        match bytes.get(pos) {
                            Some(b',') => {
                                pos += 1;
                                need = Need::Key;
                            }
                            Some(b'}') => {
                                pos += 1;
                                let _ = frames.pop();
                                t.end(node, f)?;
                            }
                            _ => return Err(ScanError::Syntax),
                        }
                    }
                    Some(Frame::Array { node, first, .. }) => {
                        let node = *node;
                        *first = false;
                        match bytes.get(pos) {
                            Some(b',') => {
                                pos += 1;
                                need = Need::Value;
                            }
                            Some(b']') => {
                                pos += 1;
                                let _ = frames.pop();
                                t.end(node, f)?;
                            }
                            _ => return Err(ScanError::Syntax),
                        }
                    }
                    Some(Frame::Field { .. }) => return Err(ScanError::Syntax),
                }
            }
        }
    }
}

fn fallback_string(
    bytes: &[u8],
    pos: &mut usize,
    buf: &mut BoundedBuf,
    t: &mut Tree,
    inv: &mut dyn Payload,
    f: &mut Fuel,
) -> Result<()> {
    let mut try_pos = *pos;
    match decode_string(bytes, &mut try_pos, buf, f) {
        Ok(()) => {
            let decoded = core::str::from_utf8(buf).map_err(|_| Unsafe)?;
            if let Some((key, quoted)) = lookup(PANDOC_KEYS, decoded) {
                inv.syntax(key)?;
                t.leaf(quoted, f)?;
            } else if let Some((tag, quoted)) = lookup(PANDOC_TAGS, decoded) {
                inv.syntax(tag)?;
                t.leaf(quoted, f)?;
            } else {
                inv.payload(decoded.as_bytes(), f)?;
                t.leaf("\"w\"", f)?;
            }
            *pos = try_pos;
            Ok(())
        }
        Err(ScanError::Shrink(e)) => Err(e),
        Err(ScanError::Syntax) => {
            *pos += 1;
            let start = *pos;
            let mut closed = false;
            let mut bad_escape = false;
            let mut bad_control = false;
            while *pos < bytes.len() {
                f.step(1)?;
                let c = bytes[*pos];
                if c < 0x20 {
                    bad_control = true;
                    *pos += 1;
                    continue;
                }
                if c == b'\\' {
                    *pos += 1;
                    if *pos >= bytes.len() {
                        break;
                    }
                    let esc = bytes[*pos];
                    if esc == b'u' {
                        if read_hex4(bytes, *pos + 1).is_none() {
                            bad_escape = true;
                        }
                    } else if !matches!(esc, b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't')
                    {
                        bad_escape = true;
                    }
                    *pos += 1;
                    continue;
                }
                if c == b'"' {
                    closed = true;
                    break;
                }
                *pos += 1;
            }
            let raw_inner = &bytes[start..*pos];
            if !raw_inner.is_empty() {
                inv.payload(raw_inner, f)?;
            }
            if closed {
                *pos += 1;
            }
            let leaf = if !closed {
                "\"w"
            } else if bad_control {
                "\"\x01\""
            } else if bad_escape {
                "\"\\q\""
            } else {
                "\"w\""
            };
            t.leaf(leaf, f)
        }
    }
}

fn build_structural_fallback(
    s: &str,
    t: &mut Tree,
    inv: &mut dyn Payload,
    f: &mut Fuel,
) -> Result<()> {
    let bytes = s.as_bytes();
    let mut pos = 0usize;
    let mut brace_depth = 0usize;
    let mut buf = BoundedBuf::new();

    while pos < bytes.len() {
        f.step(1)?;
        skip_ws(bytes, &mut pos);
        if pos >= bytes.len() {
            break;
        }
        let b = bytes[pos];
        match b {
            b'{' | b'[' => {
                brace_depth += 1;
                if brace_depth > 64 {
                    return Err(Limit);
                }
                t.leaf(if b == b'{' { "{" } else { "[" }, f)?;
                pos += 1;
            }
            b'}' | b']' => {
                brace_depth = brace_depth.saturating_sub(1);
                t.leaf(if b == b'}' { "}" } else { "]" }, f)?;
                pos += 1;
            }
            b':' => {
                t.leaf(":", f)?;
                pos += 1;
            }
            b',' => {
                t.leaf(",", f)?;
                pos += 1;
            }
            b'"' => fallback_string(bytes, &mut pos, &mut buf, t, inv, f)?,
            b'\'' => {
                pos += 1;
                let start = pos;
                let mut closed = false;
                while pos < bytes.len() {
                    f.step(1)?;
                    if bytes[pos] == b'\\' && pos + 1 < bytes.len() {
                        pos += 2;
                        continue;
                    }
                    if bytes[pos] == b'\'' {
                        closed = true;
                        break;
                    }
                    pos += 1;
                }
                if pos > start {
                    inv.payload(&bytes[start..pos], f)?;
                }
                if closed {
                    pos += 1;
                    t.leaf("'w'", f)?;
                } else {
                    t.leaf("'w", f)?;
                }
            }
            b'-' | b'0'..=b'9' => {
                let start = pos;
                let mut try_pos = pos;
                let valid = scan_number(s, &mut try_pos).is_ok()
                    && !bytes.get(try_pos).is_some_and(|c| {
                        c.is_ascii_alphanumeric() || matches!(c, b'.' | b'+' | b'-')
                    });
                if valid {
                    let raw = &s[start..try_pos];
                    inv.payload(raw.as_bytes(), f)?;
                    t.leaf(classify_number(raw), f)?;
                    pos = try_pos;
                } else {
                    while pos < bytes.len()
                        && (bytes[pos].is_ascii_alphanumeric()
                            || matches!(bytes[pos], b'.' | b'+' | b'-'))
                    {
                        pos += 1;
                    }
                    let raw = &s[start..pos];
                    inv.payload(raw.as_bytes(), f)?;
                    let leaf = if raw == "-" {
                        "-"
                    } else if raw.starts_with("0")
                        && raw.len() > 1
                        && raw.as_bytes()[1].is_ascii_digit()
                    {
                        "01"
                    } else if raw.ends_with('.') {
                        "1."
                    } else {
                        "1e+"
                    };
                    t.leaf(leaf, f)?;
                }
            }
            b if b.is_ascii_alphabetic() || b == b'_' => {
                let start = pos;
                while pos < bytes.len()
                    && (bytes[pos].is_ascii_alphanumeric() || matches!(bytes[pos], b'_' | b'-'))
                {
                    pos += 1;
                }
                let word = &s[start..pos];
                match word {
                    "true" | "false" => {
                        inv.syntax("false")?;
                        t.leaf("false", f)?;
                    }
                    "null" => {
                        inv.syntax("null")?;
                        t.leaf("null", f)?;
                    }
                    _ => {
                        inv.payload(word.as_bytes(), f)?;
                        t.leaf("w", f)?;
                    }
                }
            }
            _ => {
                let ch = s[pos..].chars().next().ok_or(Unsafe)?;
                inv.payload(ch.encode_utf8(&mut [0u8; 4]).as_bytes(), f)?;
                pos += ch.len_utf8();
                t.leaf(";", f)?;
            }
        }
    }
    Ok(())
}

pub(super) fn build(s: &str, t: &mut Tree, inv: &mut dyn Payload, f: &mut Fuel) -> Result<()> {
    match build_structured(s, t, inv, f) {
        Ok(()) => Ok(()),
        Err(ScanError::Shrink(e)) => Err(e),
        Err(ScanError::Syntax) => {
            t.clear(f)?;
            build_structural_fallback(s, t, inv, f)
        }
    }
}
