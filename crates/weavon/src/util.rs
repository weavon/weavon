//! Small helpers that the native engines share.

use std::io;
use weavon_ast::slicing::SliceExt as _;

use weavon_ast::{Block, Inline, MetaValue};
use weavon_core::shared::json::{Escapes, push_string};
use weavon_core::{Host, PathKind};
pub(crate) use weavon_data::push_u64;

#[cold]
#[inline(never)]
pub(crate) fn cold_row(table: usize, row: usize) -> &'static str {
    weavon_data::cold::get(table)
        .lines()
        .nth(row)
        .unwrap_or_default()
}

#[cold]
#[inline(never)]
pub(crate) fn cold_msg(table: usize, row: usize, values: &[&str]) -> String {
    let mut parts = cold_row(table, row).split('$');
    let mut out = parts.next().unwrap_or_default().to_owned();
    for (part, value) in parts.zip(values) {
        out.push_str(value);
        out.push_str(part);
    }
    out
}

#[cold]
#[inline(never)]
pub(crate) fn msg(row: usize) -> &'static str {
    cold_row(weavon_data::cold::WEAVON_MSGS, row)
}

#[cold]
#[inline(never)]
pub(crate) fn fmt_msg1(row: usize, value: &str) -> String {
    cold_msg(weavon_data::cold::WEAVON_MSGS, row, &[value])
}

#[cold]
#[inline(never)]
pub(crate) fn fmt_msg(row: usize, values: &[&str]) -> String {
    cold_msg(weavon_data::cold::WEAVON_MSGS, row, values)
}

/// Returns the plain text of inlines. A space, a soft break and a line
/// break give one space. Notes give no text.
pub(crate) fn stringify(inlines: &[Inline]) -> String {
    let mut out = String::new();
    push_inlines(&mut out, inlines);
    out
}

fn push_inlines(out: &mut String, inlines: &[Inline]) {
    for inline in inlines {
        match inline {
            Inline::Str(text) | Inline::Math(_, text) => {
                out.push_str(text);
            }
            Inline::Code(b) => {
                let (_, text) = &**b;
                out.push_str(text);
            }
            Inline::Space | Inline::SoftBreak | Inline::LineBreak => out.push(' '),
            Inline::Emph(children)
            | Inline::Underline(children)
            | Inline::Strong(children)
            | Inline::Strikeout(children)
            | Inline::Superscript(children)
            | Inline::Subscript(children)
            | Inline::SmallCaps(children) => push_inlines(out, children),
            Inline::Cite(b) => {
                let (_, children) = &**b;
                push_inlines(out, children)
            }
            Inline::Link(b) | Inline::Image(b) => {
                let (_, children, _) = &**b;
                push_inlines(out, children)
            }
            Inline::Span(b) => {
                let (_, children) = &**b;
                push_inlines(out, children)
            }
            Inline::Quoted(quote, children) => {
                let mark = match quote {
                    weavon_ast::QuoteType::SingleQuote => '\'',
                    weavon_ast::QuoteType::DoubleQuote => '"',
                };
                out.push(mark);
                push_inlines(out, children);
                out.push(mark);
            }
            Inline::RawInline(_) | Inline::Note(_) => {}
        }
    }
}

/// Returns the plain text of blocks, with one space between blocks.
pub(crate) fn stringify_blocks(blocks: &[Block]) -> String {
    let mut parts = Vec::new();
    for block in blocks {
        let text = match block {
            Block::Plain(inlines) | Block::Para(inlines) => stringify(inlines),
            Block::Header(b) => {
                let (_, _, inlines) = &**b;
                stringify(inlines)
            }
            Block::LineBlock(lines) => lines
                .iter()
                .map(|line| stringify(line))
                .collect::<Vec<_>>()
                .join(" "),
            Block::CodeBlock(b) => {
                let (_, text) = &**b;
                text.to_string()
            }
            Block::BlockQuote(children) => stringify_blocks(children),
            Block::Div(b) => {
                let (_, children) = &**b;
                stringify_blocks(children)
            }
            Block::Figure(b) => {
                let (_, _, children) = &**b;
                stringify_blocks(children)
            }
            Block::BulletList(items) => items
                .iter()
                .map(|item| stringify_blocks(item))
                .collect::<Vec<_>>()
                .join(" "),
            Block::OrderedList(b) => {
                let (_, items) = &**b;
                items
                    .iter()
                    .map(|item| stringify_blocks(item))
                    .collect::<Vec<_>>()
                    .join(" ")
            }
            Block::DefinitionList(items) => items
                .iter()
                .map(|(term, defs)| {
                    let mut text = stringify(term);
                    for def in defs {
                        text.push(' ');
                        text.push_str(&stringify_blocks(def));
                    }
                    text
                })
                .collect::<Vec<_>>()
                .join(" "),
            Block::Table(_) | Block::RawBlock(_) | Block::HorizontalRule => String::new(),
        };
        if !text.is_empty() {
            parts.push(text);
        }
    }
    parts.join(" ")
}

/// Returns the plain text of a metadata value, or `None` for a map.
pub(crate) fn meta_text(value: &MetaValue) -> Option<String> {
    match value {
        MetaValue::MetaString(text) => Some(text.to_string()),
        MetaValue::MetaBool(flag) => Some(flag.to_string()),
        MetaValue::MetaInlines(inlines) => Some(stringify(inlines)),
        MetaValue::MetaBlocks(blocks) => Some(stringify_blocks(blocks)),
        MetaValue::MetaList(items) => {
            let parts: Vec<String> = items.iter().filter_map(meta_text).collect();
            Some(parts.join("; "))
        }
        MetaValue::MetaMap(_) => None,
    }
}

/// Returns each list of blocks directly inside a block, for a change.
pub(crate) fn child_block_lists_mut(block: &mut Block) -> Vec<&mut Vec<Block>> {
    match block {
        Block::BlockQuote(children) => vec![children],
        Block::Div(b) => {
            let (_, children) = &mut **b;
            vec![children]
        }
        Block::Figure(b) => {
            let (_, caption, children) = &mut **b;
            vec![&mut caption.long, children]
        }
        Block::BulletList(items) => items.iter_mut().collect(),
        Block::OrderedList(b) => {
            let (_, items) = &mut **b;
            items.iter_mut().collect()
        }
        Block::DefinitionList(items) => items
            .iter_mut()
            .flat_map(|(_, defs)| defs.iter_mut())
            .collect(),
        Block::Table(table) => {
            let mut lists: Vec<&mut Vec<Block>> = vec![&mut table.caption.long];
            let rows = table
                .head
                .rows
                .iter_mut()
                .chain(
                    table
                        .bodies
                        .iter_mut()
                        .flat_map(|body| body.head.iter_mut().chain(body.body.iter_mut())),
                )
                .chain(table.foot.rows.iter_mut());
            for row in rows {
                for cell in &mut row.cells {
                    lists.push(&mut cell.content);
                }
            }
            lists
        }
        Block::Plain(_)
        | Block::Para(_)
        | Block::LineBlock(_)
        | Block::CodeBlock(_)
        | Block::RawBlock(_)
        | Block::Header(_)
        | Block::HorizontalRule => Vec::new(),
    }
}

/// Appends a slice of string parts without `core::fmt`.
#[inline(never)]
pub(crate) fn push_parts(out: &mut String, parts: &[&str]) {
    for part in parts {
        out.push_str(part);
    }
}

/// Concatenates string parts into a `String` without `core::fmt`.
#[inline(never)]
pub(crate) fn concat_parts(parts: &[&str]) -> String {
    let cap: usize = parts.iter().map(|p| p.len()).sum();
    let mut out = String::with_capacity(cap);
    push_parts(&mut out, parts);
    out
}

/// Appends uppercase `%XX` percent-encoding for one byte without `core::fmt`.
#[inline(never)]
pub(crate) fn push_pct_hex(out: &mut String, byte: u8) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    out.push('%');
    out.push(HEX[(byte >> 4) as usize] as char);
    out.push(HEX[(byte & 0x0f) as usize] as char);
}

/// Appends a JSON string. It escapes each control character, also U+007F to
/// U+009F, and writes a backspace and a form feed in hexadecimal.
#[inline(never)]
pub(crate) fn push_json_str(out: &mut String, text: &str) {
    push_string(out, text, Escapes::ControlsHex);
}

/// Returns a relative URI reference for a file path (SARIF / audit reports).
#[inline(never)]
pub(crate) fn file_uri_ref(name: &str) -> String {
    let mut uri = String::with_capacity(name.len());
    for byte in name.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                uri.push(byte as char);
            }
            b'\\' if cfg!(windows) => uri.push('/'),
            byte => push_pct_hex(&mut uri, byte),
        }
    }
    uri
}

/// Concatenates two slices into a `String` using register arguments only.
#[inline(never)]
pub(crate) fn cat2(a: &str, b: &str) -> String {
    let mut out = String::with_capacity(a.len() + b.len());
    out.push_str(a);
    out.push_str(b);
    out
}

/// Concatenates three slices into a `String` using register arguments only.
#[inline(never)]
pub(crate) fn cat3(a: &str, b: &str, c: &str) -> String {
    let mut out = String::with_capacity(a.len() + b.len() + c.len());
    out.push_str(a);
    out.push_str(b);
    out.push_str(c);
    out
}

/// Joins a directory and a relative path with `/`, and removes `.` and
/// `..` parts where possible. An absolute `path` stays as it is.
pub(crate) fn join_path(dir: &str, path: &str) -> String {
    if is_absolute_path(path) || dir.is_empty() || dir == "." {
        return normalize_path(path);
    }
    let sep = if dir.starts_with(r"\\?\") { "\\" } else { "/" };
    normalize_path(&cat3(
        dir.trim_end_matches(std::path::is_separator),
        sep,
        path,
    ))
}

pub(crate) fn is_absolute_path(path: &str) -> bool {
    let bytes = path.as_bytes();
    path.starts_with('/')
        || (cfg!(windows)
            && (path.starts_with('\\')
                || (bytes.len() > 2
                    && bytes[0].is_ascii_alphabetic()
                    && bytes[1] == b':'
                    && matches!(bytes[2], b'/' | b'\\'))))
}

/// Returns `(prefix, remainder, separator)` when `path` starts with a Windows
/// verbatim (`\\?\C:\`, `\\?\UNC\`) or drive (`C:\`, `C:/`) root.
fn windows_prefix(path: &str) -> Option<(String, &str, char)> {
    if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
        return Some((r"\\?\UNC\".to_owned(), rest, '\\'));
    }
    if let Some(rest) = path.strip_prefix(r"\\?\") {
        let bytes = rest.as_bytes();
        if bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && matches!(bytes[2], b'\\' | b'/')
        {
            let prefix = format!(r"\\?\{}:\", char::from(bytes[0]));
            return Some((prefix, rest.at(3..), '\\'));
        }
    }
    let bytes = path.as_bytes();
    if bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/')
    {
        let prefix = weavon_ast::join_text!(char::from(bytes[0]), ":/");
        return Some((prefix, path.at(3..), '/'));
    }
    None
}

fn join_clean(raw: &mut dyn Iterator<Item = &str>, absolute: bool) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in raw {
        match part {
            "" | "." => {}
            ".." => match parts.last() {
                Some(&last) if last != ".." => {
                    parts.pop();
                }
                _ if absolute => {}
                _ => parts.push(".."),
            },
            other => parts.push(other),
        }
    }
    let joined = parts.join("/");
    match (absolute, joined.is_empty()) {
        (true, _) => cat2("/", &joined),
        (false, true) => ".".to_owned(),
        (false, false) => joined,
    }
}

/// Removes `.` parts, empty parts and each `..` that follows a normal part
/// in a URL path (splitting strictly on `/` and preserving literal `\`).
pub(crate) fn normalize_url_path(path: &str) -> String {
    join_clean(&mut path.split('/'), path.starts_with('/'))
}

/// Removes `.` parts, empty parts and each `..` that follows a normal part.
pub(crate) fn normalize_path(path: &str) -> String {
    if let Some((prefix, rest, sep)) = windows_prefix(path) {
        let mut parts: Vec<&str> = Vec::new();
        for part in rest.split(['/', '\\']) {
            match part {
                "" | "." => {}
                ".." => {
                    parts.pop();
                }
                other => parts.push(other),
            }
        }
        let sep_str = if sep == '\\' { "\\" } else { "/" };
        let joined = parts.join(sep_str);
        return cat2(&prefix, &joined);
    }
    let absolute = path.starts_with('/') || (cfg!(windows) && path.starts_with('\\'));
    let split_both = cfg!(windows);
    let mut parts = path.split(|c| c == '/' || (split_both && c == '\\'));
    join_clean(&mut parts, absolute)
}

/// Returns the directory part of a path: `a/b.md` gives `a`, `b.md` gives
/// the empty string, and `/b.md` gives `/`.
pub(crate) fn parent_dir(path: &str) -> String {
    match path.rfind(std::path::is_separator) {
        Some(0) => "/".to_owned(),
        Some(index) => {
            let bytes = path.as_bytes();
            if index == 2 && bytes.at(0).is_ascii_alphabetic() && bytes.copy_at(1) == b':' {
                path.at(..=index).to_owned()
            } else {
                path.at(..index).to_owned()
            }
        }
        None => String::new(),
    }
}

/// Writes `contents` to `path` through a new file in the same folder and a
/// rename, so a reader never sees a part of the file. A symbolic link, a
/// folder or another object that is not a regular file at `path` gives an
/// error of the kind [`io::ErrorKind::InvalidInput`].
///
/// With `confined`, every existing directory component is checked for symbolic
/// links and the temporary file is written through [`Host::write_media_file`].
/// A host that cannot tell the kind of a path or cannot rename (for example a
/// host in memory) gets a direct write.
pub(crate) fn replace_file(
    host: &mut dyn Host,
    path: &str,
    contents: &[u8],
    confined: bool,
) -> io::Result<()> {
    match host.path_kind(path, false) {
        Ok(PathKind::Missing | PathKind::File) => {}
        Ok(_) => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                cat2(path, ": the path is not a regular file"),
            ));
        }
        Err(error) if error.kind() == io::ErrorKind::Unsupported => {
            return host.write_file(path, contents);
        }
        Err(error) => return Err(error),
    }
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let dir = match parent_dir(path) {
        dir if dir.is_empty() => ".".to_owned(),
        dir => dir,
    };
    let mut suffix = String::with_capacity(16);
    for &byte in &host.random_bytes(8) {
        let hex = b"0123456789abcdef";
        suffix.push(char::from(hex[usize::from(byte >> 4)]));
        suffix.push(char::from(hex[usize::from(byte & 0x0F)]));
    }
    let temp_name = concat_parts(&[".", name, ".", &suffix, ".tmp"]);
    let (root, relative) = if confined {
        confined_write_target(host, &dir, temp_name)?
    } else {
        (dir, temp_name)
    };
    let temp = if root.ends_with(['/', '\\']) {
        cat2(&root, &relative)
    } else {
        cat3(&root, "/", &relative)
    };
    if confined {
        host.write_media_file(&root, &relative, contents)?;
    } else {
        host.write_file(&temp, contents)?;
    }
    match host.rename(&temp, path) {
        Ok(()) => Ok(()),
        Err(error) => {
            let _ = host.remove_file(&temp);
            if error.kind() == io::ErrorKind::Unsupported {
                host.write_file(path, contents)
            } else {
                Err(error)
            }
        }
    }
}

fn confined_write_target(
    host: &mut dyn Host,
    dir: &str,
    temp_name: String,
) -> io::Result<(String, String)> {
    use std::path::{Component, Path, PathBuf};

    let folder = Path::new(dir);
    let mut current = PathBuf::new();
    let mut deepest_existing: Option<PathBuf> = None;
    let mut missing_tail: Vec<String> = Vec::new();
    let mut missing_all_utf8 = true;
    let mut relative_segments: Vec<String> = Vec::new();
    let mut all_relative_normal = true;
    let mut after_root = false;

    for component in folder.components() {
        match component {
            Component::Prefix(prefix) => {
                current.push(prefix.as_os_str());
                all_relative_normal = false;
                deepest_existing = Some(current.clone());
            }
            Component::RootDir => {
                current.push(component.as_os_str());
                all_relative_normal = false;
                after_root = true;
                deepest_existing = Some(current.clone());
            }
            Component::CurDir => {}
            Component::ParentDir => {
                current.push(component.as_os_str());
                all_relative_normal = false;
                if missing_tail.is_empty() {
                    deepest_existing = Some(current.clone());
                }
            }
            Component::Normal(segment) => {
                let first_after_root = after_root;
                after_root = false;
                current.push(segment);
                if all_relative_normal {
                    if let Some(text) = segment.to_str() {
                        relative_segments.push(text.to_owned());
                    } else {
                        all_relative_normal = false;
                    }
                }
                if !missing_tail.is_empty() {
                    if let Some(text) = segment.to_str() {
                        missing_tail.push(text.to_owned());
                    } else {
                        missing_all_utf8 = false;
                    }
                    continue;
                }
                let Some(prefix) = current.to_str() else {
                    continue;
                };
                match host.path_kind(prefix, false) {
                    Ok(PathKind::SymbolicLink) => {
                        if first_after_root && is_macos_system_alias(host, prefix, segment.to_str())
                        {
                            deepest_existing = Some(current.clone());
                        } else {
                            return Err(io::Error::new(
                                io::ErrorKind::InvalidInput,
                                cat2(prefix, ": symbolic link in confined path"),
                            ));
                        }
                    }
                    Ok(PathKind::File) => {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidInput,
                            cat2(prefix, ": not a directory"),
                        ));
                    }
                    Ok(PathKind::Directory) => {
                        deepest_existing = Some(current.clone());
                    }
                    Ok(PathKind::Missing) => {
                        if let Some(text) = segment.to_str() {
                            missing_tail.push(text.to_owned());
                        } else {
                            missing_all_utf8 = false;
                        }
                    }
                    Err(error) if error.kind() == io::ErrorKind::Unsupported => break,
                    Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
                        deepest_existing = Some(current.clone());
                    }
                    Err(error) => return Err(error),
                }
            }
        }
    }

    if all_relative_normal
        && relative_segments
            .iter()
            .all(|seg| weavon_core::is_safe_media_segment(seg))
    {
        let relative = if relative_segments.is_empty() {
            temp_name
        } else {
            cat3(&relative_segments.join("/"), "/", &temp_name)
        };
        return Ok((".".to_owned(), relative));
    }
    if missing_all_utf8
        && !missing_tail.is_empty()
        && missing_tail
            .iter()
            .all(|seg| weavon_core::is_safe_media_segment(seg))
        && let Some(base) = deepest_existing.as_deref().and_then(Path::to_str)
    {
        return Ok((
            base.to_owned(),
            cat3(&missing_tail.join("/"), "/", &temp_name),
        ));
    }
    if let Some(leaf) = folder.file_name().and_then(|name| name.to_str())
        && weavon_core::is_safe_media_segment(leaf)
    {
        let root = folder
            .parent()
            .and_then(|p| p.to_str())
            .filter(|p| !p.is_empty())
            .unwrap_or(".");
        return Ok((root.to_owned(), cat3(leaf, "/", &temp_name)));
    }
    Ok((dir.to_owned(), temp_name))
}

#[cfg(target_os = "macos")]
fn is_macos_system_alias(host: &mut dyn Host, prefix: &str, name: Option<&str>) -> bool {
    let Some(name @ ("tmp" | "var" | "etc")) = name else {
        return false;
    };
    let expected = cat2("/private/", name);
    host.canonical_path(prefix)
        .is_ok_and(|canonical| canonical.as_str() == expected)
}

#[cfg(not(target_os = "macos"))]
fn is_macos_system_alias(_host: &mut dyn Host, _prefix: &str, _name: Option<&str>) -> bool {
    false
}

/// Returns `true` when a URL starts with a scheme, for example `https:` or
/// `mailto:`. A Windows drive letter such as `C:` is not a scheme.
pub(crate) fn has_scheme(url: &str) -> bool {
    let Some(colon) = url.find(':') else {
        return false;
    };
    let scheme = url.at(..colon);
    scheme.len() > 1
        && scheme
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// Decodes `%XX` escapes. A bad escape stays as it is.
pub(crate) fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && let Some(hex) = text.get(index + 1..index + 3)
            && let Ok(value) = u8::from_str_radix(hex, 16)
        {
            out.push(value);
            index += 3;
            continue;
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_owned())
}

/// The cross-reference kinds and their identifier prefixes.
pub(crate) const CROSSREF_PREFIXES: &[&str] = &["fig", "tbl", "eq", "lst", "sec"];

/// Splits a cross-reference identifier into its lowercase prefix and its
/// full identifier with a lowercase prefix: `Fig:a` gives `("fig", "fig:a")`.
/// Returns `None` for an identifier without a known prefix.
pub(crate) fn crossref_target(id: &str) -> Option<(&'static str, String)> {
    let (prefix, rest) = id.split_once(':')?;
    let lower = prefix.to_ascii_lowercase();
    let known = CROSSREF_PREFIXES.iter().find(|&&p| p == lower)?;
    Some((known, cat3(known, ":", rest)))
}

#[cfg(test)]
mod tests {

    #[cfg(unix)]
    #[test]
    fn a_backslash_or_a_drive_letter_starts_no_root_on_unix() {
        assert_eq!(join_path("/r/p\\", "weavon.yaml"), "/r/p\\/weavon.yaml");
        assert_eq!(join_path("/r", "C:/x.lua"), "/r/C:/x.lua");
        assert_eq!(join_path("/r", "\\x.lua"), "/r/\\x.lua");
        assert_eq!(parent_dir("/r/p\\"), "/r");
        assert_eq!(parent_dir("p\\a.md"), "");
    }
    use super::*;

    #[test]
    fn paths_join_and_normalize() {
        assert_eq!(join_path("docs", "a.md"), "docs/a.md");
        assert_eq!(join_path("docs/sub", "../a.md"), "docs/a.md");
        assert_eq!(join_path("", "./a.md"), "a.md");
        assert_eq!(join_path("docs", "/abs/a.md"), "/abs/a.md");
        assert_eq!(join_path("/", "a.md"), "/a.md");
        assert_eq!(normalize_path("../x/./y"), "../x/y");
        assert_eq!(parent_dir("a/b/c.md"), "a/b");
        assert_eq!(parent_dir("c.md"), "");
        assert_eq!(parent_dir("/c.md"), "/");
        assert_eq!(parent_dir("C:/c.md"), "C:/");
        assert_eq!(
            join_path(r"\\?\C:\Users\runner\proj", "items.csv"),
            r"\\?\C:\Users\runner\proj\items.csv"
        );
        assert_eq!(
            normalize_path(r"C:\Users\runner\proj\sub\..\items.csv"),
            "C:/Users/runner/proj/items.csv"
        );
        assert!(crate::include::is_within(
            r"\\?\C:\Users\runner\proj\items.csv",
            r"\\?\C:\Users\runner\proj"
        ));
        assert!(crate::include::is_within(
            r"\\?\c:\Users\runner\proj\items.csv",
            r"C:\Users\runner\proj"
        ));
        assert!(!crate::include::is_within(
            r"\\?\C:\Users\runner\proj2\items.csv",
            r"\\?\C:\Users\runner\proj"
        ));
    }

    #[test]
    fn schemes_and_escapes() {
        assert!(has_scheme("https://x"));
        assert!(has_scheme("mailto:a@b"));
        assert!(!has_scheme("C:/x"));
        assert!(!has_scheme("a/b:c"));
        assert_eq!(percent_decode("a%20b%zz"), "a b%zz");
    }

    #[test]
    fn crossref_targets_lowercase_the_prefix() {
        assert_eq!(crossref_target("Fig:a"), Some(("fig", "fig:a".into())));
        assert_eq!(crossref_target("smith2020"), None);
        assert_eq!(crossref_target("foo:bar"), None);
    }

    #[cfg(unix)]
    #[test]
    fn confined_replace_file_rejects_multi_level_symlink_ancestors() {
        let base =
            std::env::temp_dir().join(format!("weavon-util-confined-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let work = base.join("work");
        let victim = base.join("victim/sub");
        std::fs::create_dir_all(&work).unwrap();
        std::fs::create_dir_all(&victim).unwrap();
        std::os::unix::fs::symlink(base.join("victim"), work.join("cache_link")).unwrap();

        let target = work.join("cache_link/sub/a.svg");
        let mut host = weavon_core::NativeHost;
        let error = replace_file(&mut host, target.to_str().unwrap(), b"<svg/>", true).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "{error}");
        assert!(!victim.join("a.svg").exists());

        let nested = work.join("cache_link/sub/deep/b.svg");
        let error = replace_file(&mut host, nested.to_str().unwrap(), b"<svg/>", true).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "{error}");
        assert!(!victim.join("deep/b.svg").exists());

        let plain = work.join("real/sub/ok.svg");
        replace_file(&mut host, plain.to_str().unwrap(), b"<svg/>", true).unwrap();
        assert_eq!(std::fs::read(&plain).unwrap(), b"<svg/>");

        let _ = std::fs::remove_dir_all(&base);
    }
}
