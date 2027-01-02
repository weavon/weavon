//! The cold texts of `data/cold_slots.txt`, which the build script packs.

use std::fmt;

weavon_data::named_texts!();

#[cold]
#[inline(never)]
pub(crate) fn write_fmt(
    f: &mut fmt::Formatter<'_>,
    slot: usize,
    args: &[&dyn fmt::Display],
) -> fmt::Result {
    let mut parts = get(slot).split('\0');
    if let Some(first) = parts.next() {
        f.write_str(first)?;
    }
    for (arg, tail) in args.iter().zip(parts) {
        arg.fmt(f)?;
        f.write_str(tail)?;
    }
    Ok(())
}

pub(crate) struct Hex8(pub(crate) u32);

impl fmt::Display for Hex8 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut buf = String::with_capacity(8);
        weavon_data::push_hex(&mut buf, u64::from(self.0), 8, true);
        f.write_str(&buf)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::fs;
    use std::path::Path;

    const SOURCE_SLOTS: &str = include_str!("../data/cold_slots.txt");

    fn parse_source_slots() -> Vec<(String, String)> {
        let mut slots = Vec::new();
        for (idx, line) in SOURCE_SLOTS.lines().enumerate() {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (name, encoded) = line
                .split_once('\t')
                .unwrap_or_else(|| panic!("cold_slots.txt:{} missing tab", idx + 1));
            let mut decoded = String::with_capacity(encoded.len());
            let mut chars = encoded.chars();
            while let Some(ch) = chars.next() {
                if ch != '\\' {
                    decoded.push(ch);
                    continue;
                }
                match chars.next() {
                    Some('\\') => decoded.push('\\'),
                    Some('0') => decoded.push('\0'),
                    Some('n') => decoded.push('\n'),
                    Some('r') => decoded.push('\r'),
                    Some('t') => decoded.push('\t'),
                    other => panic!("cold_slots.txt:{} bad escape {:?}", idx + 1, other),
                }
            }
            slots.push((name.to_owned(), decoded));
        }
        slots
    }

    #[test]
    fn unpacked_slots_match_plain_text_source() {
        let slots = parse_source_slots();
        assert!(!slots.is_empty());
        assert_eq!(get(slots.len()), "");
        for (idx, (name, expected)) in slots.iter().enumerate() {
            assert_eq!(get(idx), expected.as_str(), "slot {idx} ({name})");
        }
    }

    fn collect_rs_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
        let mut entries: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        entries.sort();
        for path in entries {
            if path.is_dir() {
                collect_rs_files(&path, out);
            } else if path.extension().and_then(|ext| ext.to_str()) == Some("rs") {
                out.push(path);
            }
        }
    }

    fn skip_string(bytes: &[u8], start: usize) -> usize {
        if bytes.get(start) == Some(&b'r') {
            let mut hashes = 0usize;
            let mut i = start + 1;
            while bytes.get(i) == Some(&b'#') {
                hashes += 1;
                i += 1;
            }
            if bytes.get(i) == Some(&b'"') {
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == b'"'
                        && bytes.get(i + 1..i + 1 + hashes) == Some(&vec![b'#'; hashes][..])
                    {
                        return i + 1 + hashes;
                    }
                    i += 1;
                }
                return bytes.len();
            }
        }
        let mut i = start + 1;
        while i < bytes.len() {
            if bytes[i] == b'\\' {
                i += 2;
                continue;
            }
            if bytes[i] == b'"' {
                return i + 1;
            }
            i += 1;
        }
        bytes.len()
    }

    fn skip_char(bytes: &[u8], start: usize) -> Option<usize> {
        let next = *bytes.get(start + 1)?;
        if next == b'\\' {
            let mut i = start + 3;
            while i < bytes.len() && bytes[i] != b'\'' {
                if bytes[i] == b'\n' {
                    return None;
                }
                i += 1;
            }
            return (i < bytes.len()).then_some(i + 1);
        }
        let ch = std::str::from_utf8(bytes.get(start + 1..)?)
            .ok()?
            .chars()
            .next()?;
        let end = start + 1 + ch.len_utf8();
        (bytes.get(end) == Some(&b'\'')).then_some(end + 1)
    }

    fn split_top_level(src: &str, open_byte: u8, close_byte: u8) -> (Vec<&str>, usize) {
        let bytes = src.as_bytes();
        assert_eq!(bytes.first().copied(), Some(open_byte));
        let mut depth_paren = 0usize;
        let mut depth_bracket = 0usize;
        let mut depth_brace = 0usize;
        let mut i = 1;
        let mut part_start = 1;
        let mut parts = Vec::new();
        while i < bytes.len() {
            let b = bytes[i];
            if b == b'/' && bytes.get(i + 1) == Some(&b'/') {
                i += 2;
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
                continue;
            }
            if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
                i += 2;
                while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                    i += 1;
                }
                i = (i + 2).min(bytes.len());
                continue;
            }
            if b == b'"'
                || (b == b'r'
                    && matches!(bytes.get(i + 1), Some(b'"' | b'#'))
                    && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric() && bytes[i - 1] != b'_'))
            {
                let next = skip_string(bytes, i);
                if next > i {
                    i = next;
                    continue;
                }
            }
            if b == b'\''
                && let Some(next) = skip_char(bytes, i)
            {
                i = next;
                continue;
            }
            let at_top = depth_paren == 0 && depth_bracket == 0 && depth_brace == 0;
            if at_top && b == close_byte {
                let tail = src[part_start..i].trim();
                if !tail.is_empty() {
                    parts.push(tail);
                }
                return (parts, i + 1);
            }
            if at_top && b == b',' {
                parts.push(src[part_start..i].trim());
                part_start = i + 1;
                i += 1;
                continue;
            }
            match b {
                b'(' => depth_paren += 1,
                b')' => depth_paren = depth_paren.saturating_sub(1),
                b'[' => depth_bracket += 1,
                b']' => depth_bracket = depth_bracket.saturating_sub(1),
                b'{' => depth_brace += 1,
                b'}' => depth_brace = depth_brace.saturating_sub(1),
                _ => {}
            }
            i += 1;
        }
        panic!("unterminated delimiter in {src}");
    }

    fn decode_rust_str(lit: &str) -> String {
        let lit = lit.trim();
        if let Some(rest) = lit.strip_prefix('r') {
            let hashes = rest.bytes().take_while(|&b| b == b'#').count();
            let body = &rest[hashes..];
            let body = body.strip_prefix('"').unwrap();
            let suffix = format!("\"{}", "#".repeat(hashes));
            return body.strip_suffix(&suffix).unwrap().to_owned();
        }
        let body = lit.strip_prefix('"').unwrap().strip_suffix('"').unwrap();
        let mut out = String::with_capacity(body.len());
        let mut chars = body.chars();
        while let Some(ch) = chars.next() {
            if ch != '\\' {
                out.push(ch);
                continue;
            }
            match chars.next().unwrap() {
                '\\' => out.push('\\'),
                '"' => out.push('"'),
                '\'' => out.push('\''),
                '0' => out.push('\0'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                'u' => {
                    assert_eq!(chars.next(), Some('{'));
                    let hex: String = chars.by_ref().take_while(|&c| c != '}').collect();
                    let code = u32::from_str_radix(&hex, 16).unwrap();
                    out.push(char::from_u32(code).unwrap());
                }
                other => panic!("unexpected escape \\{other} in {lit}"),
            }
        }
        out
    }

    fn count_slice_args(expr: &str) -> usize {
        let expr = expr.trim();
        let rest = expr
            .strip_prefix('&')
            .unwrap_or_else(|| panic!("expected slice arg, got {expr}"))
            .trim();
        let (items, _) = split_top_level(rest, b'[', b']');
        items.len()
    }

    #[test]
    fn placeholder_counts_match_every_call_site() {
        let slot_map: HashMap<String, usize> = parse_source_slots()
            .into_iter()
            .enumerate()
            .map(|(idx, (name, _))| (name, idx))
            .collect();
        let mut files = Vec::new();
        collect_rs_files(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut files,
        );
        let mut checked = 0usize;
        for path in files {
            if path.ends_with("cold.rs") {
                continue;
            }
            let src = fs::read_to_string(&path).unwrap();
            let bytes = src.as_bytes();
            let mut i = 0usize;
            while i < bytes.len() {
                if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'/') {
                    while i < bytes.len() && bytes[i] != b'\n' {
                        i += 1;
                    }
                    continue;
                }
                if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
                    i += 2;
                    while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                        i += 1;
                    }
                    i = (i + 2).min(bytes.len());
                    continue;
                }
                if bytes[i] == b'"'
                    || (bytes[i] == b'r'
                        && matches!(bytes.get(i + 1), Some(b'"' | b'#'))
                        && (i == 0
                            || !bytes[i - 1].is_ascii_alphanumeric() && bytes[i - 1] != b'_'))
                {
                    let next = skip_string(bytes, i);
                    if next > i {
                        i = next;
                        continue;
                    }
                }
                if bytes[i] == b'\''
                    && let Some(next) = skip_char(bytes, i)
                {
                    i = next;
                    continue;
                }
                let kind = if src[i..].starts_with("write_fmt(")
                    && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric() && bytes[i - 1] != b'_')
                {
                    Some(("write_fmt", i + "write_fmt".len()))
                } else if src[i..].starts_with("fill_cold(")
                    && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric() && bytes[i - 1] != b'_')
                {
                    Some(("fill_cold", i + "fill_cold".len()))
                } else if src[i..].starts_with(".fill(") {
                    Some(("fill", i + ".fill".len()))
                } else {
                    None
                };
                let Some((name, open)) = kind else {
                    i += 1;
                    continue;
                };
                let before = src[..i].trim_end();
                if before.ends_with("fn") {
                    i = open;
                    continue;
                }
                let (args, _) = split_top_level(&src[open..], b'(', b')');
                let line = src[..i].bytes().filter(|&b| b == b'\n').count() + 1;
                match name {
                    "write_fmt" => {
                        assert_eq!(args.len(), 3, "{}:{line}", path.display());
                        let slot_name = args[1].rsplit("::").next().unwrap().trim();
                        let slot = slot_map[slot_name];
                        let want = get(slot).matches('\0').count();
                        let got = count_slice_args(args[2]);
                        assert_eq!(got, want, "{}:{line} {slot_name}", path.display());
                        checked += 1;
                    }
                    "fill_cold" => {
                        assert_eq!(args.len(), 2, "{}:{line}", path.display());
                        let slot_name = args[0].rsplit("::").next().unwrap().trim();
                        let slot = slot_map[slot_name];
                        let want = get(slot).matches('\0').count();
                        let got = count_slice_args(args[1]);
                        assert_eq!(got, want, "{}:{line} {slot_name}", path.display());
                        checked += 1;
                    }
                    "fill" if args.len() == 2 && !args[0].starts_with("crate::cold::get(") => {
                        let template = decode_rust_str(args[0]);
                        let want = template.matches('\0').count();
                        let got = count_slice_args(args[1]);
                        assert_eq!(got, want, "{}:{line} {:?}", path.display(), template);
                        checked += 1;
                    }
                    _ => {}
                }
                i = open;
            }
        }
        assert!(
            checked >= 90,
            "expected at least 90 template call sites, checked {checked}"
        );
    }
}
