//! The documents of the language server: the text, its line index, and what
//! the reader found in the text.

use std::ffi::OsStr;
use std::ops::Range;
use std::path::{Path, PathBuf};
use weavon_ast::slicing::SliceExt as _;

use weavon::ast::MetaValue;
use weavon::ast::json::JsonValue;
use weavon::ast::source::{ColumnUnit, LineIndex, LspPosition, NodeKind, NodeRef, for_each_node};
use weavon::pipeline::{ReadDocument, read_bytes};
use weavon::{Context, Diagnostic, FormatId, Result};
use weavon_core::shared::{stringify, stringify_meta};

use super::folder::Stamp;
use super::json_str;
use super::references::{Heading, MAX_LEVEL, outline};
use super::scan::{Mark, marks};
use super::workspace::Named;

/// A document text with its line index, which [`Doc`] builds once for
/// each text. It changes byte offsets to LSP positions and back.
pub(super) struct Lines<'a> {
    pub(super) text: &'a str,
    index: &'a LineIndex,
    unit: ColumnUnit,
}

impl Lines<'_> {
    /// Returns the line and the column of a byte offset. The column counts
    /// UTF-16 code units, or bytes with the `utf-8` position encoding.
    pub(super) fn position(&self, byte: usize) -> (usize, usize) {
        let at = self.index.lsp_position(self.text, byte, self.unit);
        (at.line as usize, at.character as usize)
    }

    /// Returns the byte offset of a line and a column. A column after the
    /// end of a line is the end of the line, before a `\r\n`.
    pub(super) fn offset(&self, line: usize, column: usize) -> usize {
        let at = LspPosition {
            line: u32::try_from(line).unwrap_or(u32::MAX),
            character: u32::try_from(column).unwrap_or(u32::MAX),
        };
        self.index.lsp_offset(self.text, at, self.unit)
    }

    pub(super) fn push_range(&self, out: &mut String, start: usize, end: usize) {
        let ((l1, c1), (l2, c2)) = (self.position(start), self.position(end));
        out.push_str(r#"{"start":{"line":"#);
        weavon_data::push_usize(out, l1);
        out.push_str(r#","character":"#);
        weavon_data::push_usize(out, c1);
        out.push_str(r#"},"end":{"line":"#);
        weavon_data::push_usize(out, l2);
        out.push_str(r#","character":"#);
        weavon_data::push_usize(out, c2);
        out.push_str("}}");
    }

    /// Returns an LSP range.
    #[inline(never)]
    pub(super) fn range(&self, start: usize, end: usize) -> String {
        let mut out = String::with_capacity(64);
        self.push_range(&mut out, start, end);
        out
    }

    /// Returns an LSP text edit.
    #[inline(never)]
    pub(super) fn edit(&self, start: usize, end: usize, new_text: &str) -> String {
        weavon_data::concat5(
            r#"{"range":"#,
            &self.range(start, end),
            r#","newText":"#,
            &json_str(new_text),
            "}",
        )
    }
}

/// Changes the byte offsets of the reader input into offsets of the document
/// text. The input has no byte order mark, and one `\n` for each `\r\n`.
pub(super) struct Offsets {
    /// The number of bytes of the byte order mark.
    mark: usize,
    /// The offset in the input of each `\n` that is a `\r\n` in the text.
    pairs: Vec<usize>,
}

impl Offsets {
    fn new(text: &str) -> Self {
        let input = text.strip_prefix('\u{feff}').unwrap_or(text);
        let pairs = input.match_indices("\r\n").enumerate();
        Offsets {
            mark: text.len() - input.len(),
            pairs: pairs.map(|(index, (at, _))| at - index).collect(),
        }
    }

    pub(super) fn in_text(&self, input: usize) -> usize {
        self.mark + input + self.pairs.partition_point(|at| *at < input)
    }
}

pub(super) fn key_char(c: char) -> bool {
    c.is_alphanumeric() || "_:.#@-+/".contains(c)
}

pub(super) fn line_start(text: &str, at: usize) -> usize {
    text.at(..at).rfind('\n').map_or(0, |at| at + 1)
}

/// Returns the byte range of the citation, label or word at a byte offset.
pub(super) fn token(text: &str, at: usize) -> (usize, usize) {
    let start = text
        .at(..at)
        .char_indices()
        .rev()
        .take_while(|&(_, c)| key_char(c))
        .last()
        .map_or(at, |(i, _)| i);
    let end = text
        .at(at..)
        .find(|c: char| !key_char(c))
        .map_or(text.len(), |i| at + i);
    let trimmed = text.at(start..end).trim_end_matches(['.', ':', ',', '-']);
    (start, start + trimmed.len())
}

/// Returns the file path of a `file:` URI.
pub(super) fn uri_path(uri: &str) -> Option<PathBuf> {
    let decoded = weavon_core::shared::percent_decode(uri.strip_prefix("file://")?);
    let path = if cfg!(windows) {
        let stripped = decoded.strip_prefix("//?/").unwrap_or(&decoded);
        let b = stripped.as_bytes();
        if b.len() >= 3 && b[0] == b'/' && b[1].is_ascii_alphabetic() && b[2] == b':' {
            &stripped[1..]
        } else {
            stripped
        }
    } else {
        &decoded
    };
    Some(PathBuf::from(path))
}

/// Returns the `file:` URI of a path.
pub(super) fn path_uri(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let normalized = if cfg!(windows) {
        let stripped = raw
            .strip_prefix(r"\\?\UNC\")
            .map(|rest| weavon_data::concat2("//", rest))
            .or_else(|| {
                raw.strip_prefix(r"\\?\")
                    .filter(|rest| {
                        let b = rest.as_bytes();
                        b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\'
                    })
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| raw.into_owned());
        stripped.replace('\\', "/")
    } else {
        raw.into_owned()
    };
    let mut out = String::from("file://");
    if !normalized.starts_with('/') {
        out.push('/');
    }
    for (idx, byte) in normalized.bytes().enumerate() {
        let is_drive_colon =
            idx == 1 && byte == b':' && normalized.as_bytes().at(0).is_ascii_alphabetic();
        if byte.is_ascii_alphanumeric() || b"/-_.~".contains(&byte) || is_drive_colon {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Returns the canonical path of a file that possibly does not exist yet.
pub(super) fn canonical(path: &Path) -> Option<PathBuf> {
    std::fs::canonicalize(path).ok().or_else(|| {
        Some(
            std::fs::canonicalize(path.parent()?)
                .ok()?
                .join(path.file_name()?),
        )
    })
}

#[derive(Debug)]
pub(super) enum ChangeError {
    Invalid,
    Desynced,
}

/// A document that a client opened, or a file of the workspace.
pub(super) struct Doc {
    pub(super) uri: String,
    /// The canonical path. An `untitled:` document has none.
    pub(super) path: Option<PathBuf>,
    pub(super) text: String,
    /// The line index of `text`.
    index: LineIndex,
    pub(super) version: Option<i32>,
    pub(super) desynced: bool,
    pub(super) from: Option<String>,
    pub(super) diagnostics: Vec<Diagnostic>,
    /// The parse of the last text, with the source spans of its nodes.
    pub(super) parsed: Parsed,
    /// The identifiers of the text and their uses, in text order.
    pub(super) marks: Vec<Mark>,
    /// The change time and the length of a file of the workspace, when they
    /// are sufficient to find the next change.
    pub(super) stamp: Option<Stamp>,
    pub(super) folder_at_open: Option<Named>,
}

fn text_index(text: &str) -> LineIndex {
    let lone = |at: usize| text.as_bytes().get(at + 1) != Some(&b'\n');
    if !text.match_indices('\r').any(|(at, _)| lone(at)) {
        return LineIndex::new(text);
    }
    let mut normalized = text.to_owned();
    for (at, _) in text.match_indices('\r').filter(|(at, _)| lone(*at)) {
        normalized.replace_range(at..at + 1, "\n");
    }
    LineIndex::new(&normalized)
}

impl Doc {
    pub(super) fn new(uri: &str, text: String, from: Option<&str>) -> Self {
        Doc {
            uri: uri.to_owned(),
            path: uri_path(uri).and_then(|path| canonical(&path)),
            index: text_index(&text),
            version: None,
            desynced: false,
            text,
            from: from.map(str::to_owned),
            diagnostics: Vec::new(),
            parsed: Parsed::default(),
            marks: Vec::new(),
            stamp: None,
            folder_at_open: None,
        }
    }

    pub(super) fn open(uri: &str, text: String, from: Option<&str>) -> Self {
        let folder = uri_path(uri).and_then(|path| Some(path.parent()?.to_path_buf()));
        Doc {
            folder_at_open: folder.map(Named::new),
            ..Doc::new(uri, text, from)
        }
    }

    /// Returns the canonical path for a comparison by bytes.
    pub(super) fn path(&self) -> Option<&OsStr> {
        self.path.as_deref().map(Path::as_os_str)
    }

    pub(super) fn format(&self) -> Option<FormatId> {
        FormatId::from_name(self.from.as_deref()?)
    }

    /// Commit a batch only after every edit has succeeded against its predecessor.
    #[inline(never)]
    pub(super) fn change(
        &mut self,
        changes: JsonValue<'_>,
        utf8: bool,
    ) -> std::result::Result<(), ChangeError> {
        const MAX_DOC_BYTES: usize = 16 << 20;
        if !changes.is_array() {
            return Err(ChangeError::Invalid);
        }
        let Some(first_change) = changes.items().next() else {
            return if self.desynced {
                Err(ChangeError::Desynced)
            } else {
                Ok(())
            };
        };
        let first_full = first_change.lookup("range").is_none_or(|r| r.is_null());
        if self.desynced && !first_full {
            return Err(ChangeError::Desynced);
        }
        let (mut text, mut index) = if first_full {
            (String::new(), LineIndex::new(""))
        } else {
            (self.text.clone(), self.index.clone())
        };
        let mut synced = !self.desynced;
        for change in changes.items() {
            let replacement = change
                .lookup("text")
                .and_then(|v| v.as_str())
                .ok_or(ChangeError::Invalid)?;
            if let Some(range) = change.lookup("range").filter(|r| !r.is_null()) {
                if !synced {
                    return Err(ChangeError::Desynced);
                }
                let position = |end| {
                    let pos = range.lookup(end)?;
                    let get = |key| usize::try_from(pos.lookup(key)?.as_u64()?).ok();
                    Some((get("line")?, get("character")?))
                };
                let (first, last) = (
                    position("start").ok_or(ChangeError::Invalid)?,
                    position("end").ok_or(ChangeError::Invalid)?,
                );
                if first > last {
                    return Err(ChangeError::Invalid);
                }
                let lines = Lines {
                    text: &text,
                    index: &index,
                    unit: if utf8 {
                        ColumnUnit::Utf8
                    } else {
                        ColumnUnit::Utf16
                    },
                };
                let place = |(line, col)| {
                    let offset = lines.offset(line, col);
                    let (actual, units) = lines.position(offset);
                    let split = actual == line && units > col;
                    (!(split && utf8)).then_some((offset, split))
                };
                let (start, left) = place(first).ok_or(ChangeError::Invalid)?;
                let (end, right) = place(last).ok_or(ChangeError::Invalid)?;
                let (edit_start, owned);
                let insert = if left || right {
                    edit_start = if left {
                        start.checked_sub(4).ok_or(ChangeError::Invalid)?
                    } else {
                        start
                    };
                    let prefix = if left {
                        text.get(edit_start..start)
                            .ok_or(ChangeError::Invalid)?
                            .encode_utf16()
                            .next()
                    } else {
                        None
                    };
                    let suffix = if right {
                        let lo = end.checked_sub(4).ok_or(ChangeError::Invalid)?;
                        text.get(lo..end)
                            .ok_or(ChangeError::Invalid)?
                            .encode_utf16()
                            .nth(1)
                    } else {
                        None
                    };
                    let units: Vec<u16> = prefix
                        .into_iter()
                        .chain(replacement.encode_utf16())
                        .chain(suffix)
                        .collect();
                    owned = String::from_utf16_lossy(&units);
                    owned.as_str()
                } else {
                    edit_start = start;
                    replacement
                };
                let next_len = text
                    .len()
                    .checked_sub(end - edit_start)
                    .and_then(|n| n.checked_add(insert.len()))
                    .ok_or(ChangeError::Desynced)?;
                if next_len > MAX_DOC_BYTES {
                    return Err(ChangeError::Desynced);
                }
                text.replace_range(edit_start..end, insert);
                index.apply_edit(&text, edit_start, end, insert.len(), true);
            } else {
                if replacement.len() > MAX_DOC_BYTES {
                    return Err(ChangeError::Desynced);
                }
                replacement.clone_into(&mut text);
                index = text_index(&text);
                synced = true;
            }
        }
        self.index = index;
        self.text = text;
        self.desynced = false;
        Ok(())
    }

    pub(super) fn lines(&self, utf8: bool) -> Lines<'_> {
        Lines {
            text: &self.text,
            index: &self.index,
            unit: if utf8 {
                ColumnUnit::Utf8
            } else {
                ColumnUnit::Utf16
            },
        }
    }

    /// Reads the text, and finds its headings, identifiers and uses.
    pub(super) fn parse(&mut self, cx: &mut Context) -> Result<(ReadDocument, Offsets)> {
        // The reader records the source span of each node, for exact
        // ranges of the diagnostics, the outline and the definitions.
        cx.set_track_source_spans(true);
        cx.span_table_mut().clear();
        let name = uri_path(&self.uri).unwrap_or_default();
        let read = read_bytes(
            self.text.as_bytes(),
            &name.to_string_lossy(),
            self.from.as_deref(),
            false,
            false,
            cx,
        );
        let format = self.format();
        let offsets = Offsets::new(&self.text);
        self.parsed = match &read {
            Ok(read) => Parsed::new(&read.document, cx, &offsets),
            Err(_) => Parsed {
                bibliography: std::mem::take(&mut self.parsed.bibliography),
                ..Parsed::default()
            },
        };
        if !self.parsed.spans {
            let ids = std::mem::take(&mut self.parsed.outline);
            self.parsed.outline = outline(&self.text, format);
            if ids.len() == self.parsed.outline.len() {
                for (heading, read) in self.parsed.outline.iter_mut().zip(ids) {
                    heading.id = read.id;
                }
            }
        }
        self.marks = marks(&self.text, format, &self.parsed);
        read.map(|read| (read, offsets))
    }
}

/// The parts of a document that the reader found, with exact source
/// ranges. `spans` is `false` when the reader of the format records no
/// spans. Then `outline` comes from a text scan, and `anchors` and `nodes`
/// are empty.
#[derive(Debug, Clone, Default)]
pub(super) struct Parsed {
    pub(super) spans: bool,
    /// The headings in document order.
    pub(super) outline: Vec<Heading>,
    /// Each element identifier with the byte range of its element.
    anchors: Vec<(String, usize, usize)>,
    /// The kind and the byte range of each node with a span, except `Str`
    /// and `Space`, in tree order. A file that is not open has none.
    pub(super) nodes: Vec<(NodeKind, Range<usize>)>,
    /// The names of the bibliography files in the metadata.
    pub(super) bibliography: Vec<String>,
}

impl Parsed {
    /// Collects the headings and the identifiers of a document. Without
    /// spans, each range is empty.
    fn new(doc: &weavon::ast::Pandoc, cx: &Context, offsets: &Offsets) -> Self {
        let table = cx.span_table();
        let names = match doc.meta.get("bibliography") {
            Some(MetaValue::MetaList(names)) => names.as_slice(),
            name => name.map_or(&[][..], std::slice::from_ref),
        };
        let mut parsed = Parsed {
            spans: !table.is_empty(),
            bibliography: names
                .iter()
                .map(|name| stringify_meta(name).to_string())
                .collect(),
            ..Parsed::default()
        };
        for_each_node(&doc.blocks, &mut |path, node| {
            let span = table
                .entry(path)
                .filter(|entry| entry.kind.matches(node.kind()))
                .map(|entry| entry.span);
            if span.is_none() && parsed.spans {
                return true;
            }
            let (start, end) = span.map_or((0, 0), |span| {
                let end = |at: u32| offsets.in_text(at as usize);
                (end(span.start), end(span.end))
            });
            if parsed.spans && !matches!(node.kind(), NodeKind::Str | NodeKind::Space) {
                parsed.nodes.push((node.kind(), start..end));
            }
            let id = match node {
                NodeRef::Block(weavon::ast::Block::Header(b)) => {
                    let (level, attr, inlines) = &**b;
                    parsed.outline.push(Heading {
                        level: usize::try_from(*level).unwrap_or(1).clamp(1, MAX_LEVEL),
                        id: attr.id.to_string(),
                        title: stringify(inlines).trim().to_owned(),
                        start,
                        end,
                    });
                    &attr.id
                }
                NodeRef::Block(weavon::ast::Block::Div(b)) => &b.0.id,
                NodeRef::Block(weavon::ast::Block::Figure(b)) => &b.0.id,
                NodeRef::Block(weavon::ast::Block::Table(t)) => &t.attr.id,
                NodeRef::Block(weavon::ast::Block::CodeBlock(b)) => &b.0.id,
                NodeRef::Inline(weavon::ast::Inline::Span(b)) => &b.0.id,
                NodeRef::Inline(weavon::ast::Inline::Image(b)) => &b.0.id,
                NodeRef::Inline(weavon::ast::Inline::Code(b)) => &b.0.id,
                _ => return true,
            };
            if parsed.spans && !id.is_empty() {
                parsed.anchors.push((id.to_string(), start, end));
            }
            true
        });
        parsed
    }

    /// Returns the byte range of the element with an identifier.
    pub(super) fn anchor(&self, id: &str) -> Option<(usize, usize)> {
        self.anchors
            .iter()
            .find(|(key, _, _)| key == id)
            .map(|(_, start, end)| (*start, *end))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn windows_paths_and_uris_name_the_same_file() {
        for (path, uri, decoded) in [
            (r"C:\a b\c.md", "file:///C:/a%20b/c.md", "C:/a b/c.md"),
            (r"C:/a b\c.md", "file:///C:/a%20b/c.md", "C:/a b/c.md"),
            (r"\\?\C:\a b\c.md", "file:///C:/a%20b/c.md", "C:/a b/c.md"),
            (
                r"c:\RUNNER~1\é.md",
                "file:///c:/RUNNER~1/%C3%A9.md",
                "c:/RUNNER~1/é.md",
            ),
            (
                r"\\server\share\a.md",
                "file:////server/share/a.md",
                "//server/share/a.md",
            ),
            (
                r"\\?\UNC\server\share\a.md",
                "file:////server/share/a.md",
                "//server/share/a.md",
            ),
        ] {
            assert_eq!(path_uri(Path::new(path)), uri, "{path}");
            assert_eq!(uri_path(uri).unwrap().to_str(), Some(decoded), "{uri}");
            assert_eq!(path_uri(Path::new(decoded)), uri, "{decoded}");
        }
        let encoded_colon = uri_path("file:///c%3A/a%20b/c.md").unwrap();
        assert_eq!(encoded_colon.to_str(), Some("c:/a b/c.md"));
    }

    #[test]
    fn lsp_capabilities_random_edits_keep_the_text_and_its_line_index() {
        const PARTS: [&str; 9] = [
            "a",
            "é",
            "漢",
            "😀",
            "👨\u{200d}👩",
            "\n",
            "\r\n",
            "\n\n",
            "",
        ];
        let mut state = 0x2545_F491_4F6C_DD1D_u64;
        let mut below = |limit: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            usize::try_from(state % limit as u64).unwrap()
        };
        for round in 0..400 {
            let utf8 = round % 2 == 0;
            let mut model = String::from("# 漢😀\r\n\nb é\n");
            let mut doc = Doc::new("untitled:a", model.clone(), None);
            for _ in 0..20 {
                let mut changes = Vec::new();
                for _ in 0..=below(5) {
                    let mut places: Vec<usize> = (0..=model.len())
                        .filter(|at| model.is_char_boundary(*at))
                        .filter(|at| !model[..*at].ends_with('\r'))
                        .collect();
                    let start = places.swap_remove(below(places.len()));
                    places.retain(|at| (start..start + 12).contains(at));
                    places.push(start);
                    let end = places[below(places.len())];
                    let text: String = (0..below(4)).map(|_| PARTS[below(PARTS.len())]).collect();
                    let position = |at: usize| {
                        let line = model[..at].rfind('\n').map_or(0, |at| at + 1);
                        let column = &model[line..at];
                        let units = column.encode_utf16().count();
                        let units = if utf8 { column.len() } else { units };
                        let line = model[..at].matches('\n').count();
                        format!(r#"{{"line":{line},"character":{units}}}"#)
                    };
                    let (from, to) = (position(start), position(end));
                    let text_json = json_str(&text);
                    changes.push(format!(
                        r#"{{"range":{{"start":{from},"end":{to}}},"text":{text_json}}}"#
                    ));
                    model.replace_range(start..end, &text);
                }
                let changes = format!("[{}]", changes.join(","));
                doc.change(crate::rpc::parse(changes.as_bytes()).unwrap().root(), utf8)
                    .unwrap();
                assert_eq!(doc.text, model, "{changes}");
                assert_eq!(doc.index, LineIndex::new(&model), "{changes}");
            }
        }
    }

    #[test]
    fn lsp_change_handles_null_range_cross_surrogate_bounds_and_incremental_index() {
        let mut doc = Doc::new("untitled:s", "# 😀😁\n".to_owned(), None);
        let null_sync = r##"[{"range":null,"text":"# 😀😁\n"}]"##;
        doc.change(
            crate::rpc::parse(null_sync.as_bytes()).unwrap().root(),
            false,
        )
        .unwrap();
        assert_eq!(doc.text, "# 😀😁\n");
        let split = r#"[{"range":{"start":{"line":0,"character":3},"end":{"line":0,"character":5}},"text":""}]"#;
        doc.change(crate::rpc::parse(split.as_bytes()).unwrap().root(), false)
            .unwrap();
        assert_eq!(doc.text, "# 😁\n");
        assert_eq!(doc.index, LineIndex::new(&doc.text));

        let line = format!("{}\n", "a".repeat(1023));
        let mut big = Doc::new("untitled:big", line.repeat(1024), None);
        let mut batch = String::from("[");
        for i in 0..4000 {
            if i > 0 {
                batch.push(',');
            }
            let row = i % 1024;
            batch.push_str(&format!(
                r#"{{"range":{{"start":{{"line":{row},"character":0}},"end":{{"line":{row},"character":1}}}},"text":"b"}}"#
            ));
        }
        batch.push(']');
        big.change(crate::rpc::parse(batch.as_bytes()).unwrap().root(), false)
            .unwrap();
        assert_eq!(big.index, LineIndex::new(&big.text));

        let large_batch = format!(
            "[{}]",
            vec![r#"{"range":{"start":{"line":0,"character":0},"end":{"line":0,"character":0}},"text":"x"}"#; 8193]
                .join(",")
        );
        let before_len = doc.text.len();
        doc.change(
            crate::rpc::parse(large_batch.as_bytes()).unwrap().root(),
            false,
        )
        .unwrap();
        assert_eq!(doc.text.len(), before_len + 8193);
        assert_eq!(doc.index, LineIndex::new(&doc.text));

        let mut huge = Doc::new("untitled:huge", "a".repeat(9 << 20), None);
        let over = format!(
            r#"[{{"range":{{"start":{{"line":0,"character":0}},"end":{{"line":0,"character":0}}}},"text":"{}"}}]"#,
            "b".repeat(8 << 20)
        );
        assert!(matches!(
            huge.change(crate::rpc::parse(over.as_bytes()).unwrap().root(), false),
            Err(ChangeError::Desynced)
        ));
        huge.desynced = true;
        let inc = r#"[{"range":{"start":{"line":0,"character":0},"end":{"line":0,"character":0}},"text":"z"}]"#;
        assert!(matches!(
            huge.change(crate::rpc::parse(inc.as_bytes()).unwrap().root(), false),
            Err(ChangeError::Desynced)
        ));
        let full = r##"[{"range":null,"text":"# ok\n"}]"##;
        huge.change(crate::rpc::parse(full.as_bytes()).unwrap().root(), false)
            .unwrap();
        assert!(!huge.desynced);
        assert_eq!(huge.text, "# ok\n");

        let mut eof = Doc::new(
            "untitled:eof",
            "Old line one  \nOld line two".to_owned(),
            None,
        );
        let past_eof = r##"[{"range":{"start":{"line":0,"character":0},"end":{"line":2,"character":0}},"text":"# New\n\nNew body  \n"}]"##;
        eof.change(
            crate::rpc::parse(past_eof.as_bytes()).unwrap().root(),
            false,
        )
        .unwrap();
        assert_eq!(eof.text, "# New\n\nNew body  \n");
        assert_eq!(eof.index, LineIndex::new(&eof.text));

        let reversed = r#"[{"range":{"start":{"line":1,"character":0},"end":{"line":0,"character":0}},"text":"x"}]"#;
        assert!(matches!(
            eof.change(
                crate::rpc::parse(reversed.as_bytes()).unwrap().root(),
                false
            ),
            Err(ChangeError::Invalid)
        ));
        let mut utf8_doc = Doc::new("untitled:u8", "# 😀\n".to_owned(), None);
        let bad_utf8 = r#"[{"range":{"start":{"line":0,"character":3},"end":{"line":0,"character":3}},"text":"x"}]"#;
        assert!(matches!(
            utf8_doc.change(crate::rpc::parse(bad_utf8.as_bytes()).unwrap().root(), true),
            Err(ChangeError::Invalid)
        ));
    }
}
