//! The tool `find` gives the matches of a text in a file, or in each
//! document of a folder, with the address of each match.

use std::io::ErrorKind;
use std::ops::Range;
use std::path::Path;

use weavon::ast::sort::SortCold as _;
use weavon::document_tools::{self, AddressedDocument, revision_json};
use weavon::parts::{self, is_ods_file, is_spreadsheet, sheets};
use weavon::{CompatMode, Context, Reader, formats, is_binary_input};
use weavon_core::locator::{Locator, Part};
use weavon_core::{FormatId, PathKind};

use super::document::{ITEMS_PER_DEADLINE_CHECK, comma_member, package_format, parse_bytes};
use super::handlers::io_error;
use super::lock::{RETRIES, retry_within};
use super::tools::{Out, ToolError};
use super::{Args, McpServer};
use crate::rpc::quote as q;

const DEFAULT_MATCHES: usize = 20;
const MAX_MATCH_TEXT: usize = 300;

/// How `find` searches the bytes of one file.
enum Search {
    /// Each line of the text, with the address of the block that holds it.
    Lines,
    /// The text and the address of each block, PDF block or spreadsheet row
    /// of a document in this binary format.
    Parts(&'static str),
    /// A file that is not a document, for example an image.
    Nothing,
}

/// Selects the search of the file `name`. The bytes select the format of a
/// PDF file or a ZIP package with any name, so that the search never
/// matches the syntax of a binary format.
fn search_of(name: &str, bytes: &[u8]) -> weavon::Result<Search> {
    let format = package_format(name, bytes)?
        .or_else(|| is_ods_file(name).then_some("ods"))
        .or_else(|| formats::native_extension_format(name));
    Ok(match format {
        Some(format) if is_spreadsheet(format) => Search::Parts(format),
        Some(format) => {
            let name = formats::format_spec_with_mode(format, CompatMode::Native).name;
            match formats::reader_with_mode(&name, CompatMode::Native) {
                Some(Reader::Binary(_)) => Search::Parts(format),
                _ => Search::Lines,
            }
        }
        None if is_binary_input(bytes) || std::str::from_utf8(bytes).is_err() => Search::Nothing,
        None => Search::Lines,
    })
}

/// Returns the text and the address of each part of the document `file` in
/// the binary format `format`. The addresses are the addresses of `read`.
fn part_texts(
    file: &str,
    format: &str,
    bytes: &[u8],
    cx: &mut Context,
) -> weavon::Result<Vec<(String, Option<String>)>> {
    let address = |part: Part| Some(Locator::new(file, part).ok()?.to_string());
    if is_spreadsheet(format) {
        let sheets = sheets::read(format, bytes, cx)?;
        let rows = sheets::row_texts(&sheets, usize::MAX).into_iter();
        return Ok(rows.map(|row| (row.text, address(row.part))).collect());
    }
    if FormatId::from_name(format) == Some(FormatId::Pdf) {
        let (parts, blocks, _) = parts::pdf_blocks(bytes, cx)?;
        let texts = blocks.iter().map(parts::block_text);
        return Ok(texts.zip(parts.into_iter().map(address)).collect());
    }
    let parsed = AddressedDocument::read(bytes, Some(file), Some(format), false, false, cx)?;
    let blocks = parsed.document().blocks.iter().enumerate();
    Ok(blocks
        .map(|(index, block)| (parts::block_text(block), parsed.address(index)))
        .collect())
}

#[inline(never)]
fn excerpt(text: &str, found: Range<usize>) -> &str {
    let half = MAX_MATCH_TEXT.saturating_sub(found.len()) / 2;
    let start = found
        .start
        .saturating_sub(half)
        .min(text.len().saturating_sub(MAX_MATCH_TEXT));
    let end = (start + MAX_MATCH_TEXT).min(text.len());
    let start = (start..=end).find(|&i| text.is_char_boundary(i));
    let end = (0..=end).rev().find(|&i| text.is_char_boundary(i));
    let (start, end) = (start.unwrap_or_default(), end.unwrap_or_default());
    text.get(start..end).unwrap_or_default().trim()
}

#[inline(never)]
fn match_at(text: &str, needle: &str, case_sensitive: bool) -> Option<Range<usize>> {
    if case_sensitive {
        return text.find(needle).map(|at| at..at + needle.len());
    }
    let mut folded = String::with_capacity(text.len());
    let mut starts = Vec::new();
    for (at, c) in text.char_indices() {
        starts.push((folded.len(), at));
        folded.extend(c.to_lowercase());
    }
    starts.push((folded.len(), text.len()));
    let found = folded.find(needle)?;
    let original = |folded_at: usize| {
        let index = starts.partition_point(|&(from, _)| from <= folded_at);
        starts.get(index.saturating_sub(1)).map_or(0, |&(_, at)| at)
    };
    Some(original(found)..original(found + needle.len()))
}

#[inline(never)]
fn match_json(path: &str, line: Option<usize>, text: &str, address: Option<String>) -> String {
    let line = line.map_or_else(String::new, |line| {
        weavon_ast::join_text!(r#","line":"#, line)
    });
    weavon_data::concat_slices(&[
        r#"{"path":"#,
        &q(path),
        &line,
        r#","text":"#,
        &q(text),
        &comma_member("address", address.as_deref()),
        "}",
    ])
}

/// The matches of one call, and the files that it could not search.
struct Found {
    needle: String,
    case_sensitive: bool,
    matches: Vec<String>,
    limit: usize,
    capped: bool,
    skipped: Vec<String>,
}

impl Found {
    /// Adds a match. Returns `false`, and adds nothing, when the matches are
    /// at the limit.
    #[inline(never)]
    fn push(
        &mut self,
        path: &str,
        line: Option<usize>,
        text: &str,
        address: Option<String>,
    ) -> bool {
        self.capped = self.matches.len() == self.limit;
        if !self.capped {
            let found = match_at(text, &self.needle, self.case_sensitive);
            let text = excerpt(text, found.unwrap_or_default());
            self.matches.push(match_json(path, line, text, address));
        }
        !self.capped
    }

    /// Records a file that the call could not search. The result keeps at
    /// most `limit` of their paths.
    #[inline(never)]
    fn skip(&mut self, path: &str) {
        if self.skipped.len() < self.limit {
            self.skipped.push(q(path));
        }
    }
}

fn search_path(path: &str) -> Result<&str, ToolError> {
    if Path::new(path).has_root() {
        return Err(ToolError::option(cold!(
            "argument `path` must be a path in the root, not an absolute path"
        )));
    }
    Ok(match path.trim_end_matches(std::path::is_separator) {
        "" => ".",
        path => path,
    })
}

struct Query<'a> {
    needle: &'a str,
    tokens: Vec<&'a str>,
    literal: bool,
    case_sensitive: bool,
}

fn is_word_sep(c: char) -> bool {
    !c.is_alphanumeric() && c != '_'
}

fn has_word(text: &str, word: &str) -> bool {
    text.split(is_word_sep).any(|s| s == word)
}

impl Query<'_> {
    #[inline(never)]
    fn matches(&self, text: &str) -> bool {
        let folded;
        let value = if self.case_sensitive {
            text
        } else {
            folded = text.to_lowercase();
            &folded
        };
        if self.literal {
            value.contains(self.needle)
        } else {
            self.tokens.iter().all(|word| has_word(value, word))
        }
    }

    #[inline(never)]
    fn has_any_token(&self, text: &str) -> bool {
        let folded;
        let value = if self.case_sensitive {
            text
        } else {
            folded = text.to_lowercase();
            &folded
        };
        self.tokens.iter().any(|word| has_word(value, word))
    }

    #[inline(never)]
    fn all_tokens_across(&self, texts: &[(String, Option<String>)]) -> bool {
        self.tokens.iter().all(|word| {
            texts.iter().any(|(t, _)| {
                if self.case_sensitive {
                    has_word(t, word)
                } else {
                    has_word(&t.to_lowercase(), word)
                }
            })
        })
    }
}

#[inline(never)]
fn search_parts(
    file: &str,
    texts: Vec<(String, Option<String>)>,
    query: &Query<'_>,
    found: &mut Found,
    cx: &Context,
) -> Result<bool, ToolError> {
    let before = found.matches.len();
    for (index, (text, address)) in texts.iter().enumerate() {
        if index % ITEMS_PER_DEADLINE_CHECK == 0 {
            cx.check_deadline()?;
        }
        if query.matches(text) && !found.push(file, None, text, address.clone()) {
            return Ok(false);
        }
    }
    if !query.literal
        && found.matches.len() == before
        && query.all_tokens_across(&texts)
        && let Some((text, address)) = texts.into_iter().find(|(t, _)| query.has_any_token(t))
        && !found.push(file, None, &text, address)
    {
        return Ok(false);
    }
    Ok(true)
}

#[inline(never)]
fn scan_lines(
    file: &str,
    text: &str,
    parsed: Option<&AddressedDocument>,
    query: &Query<'_>,
    any_token: bool,
    found: &mut Found,
    cx: &Context,
) -> Result<bool, ToolError> {
    let mut offset = 0;
    for (number, line) in text.split_inclusive('\n').enumerate() {
        if number % ITEMS_PER_DEADLINE_CHECK == 0 {
            cx.check_deadline()?;
        }
        let start = offset;
        offset += line.len();
        let hit = if any_token {
            query.has_any_token(line)
        } else {
            query.matches(line)
        };
        if !hit {
            continue;
        }
        let address = parsed.and_then(|p| p.block_at(start).and_then(|index| p.address(index)));
        if !found.push(file, Some(number + 1), line, address) {
            return Ok(false);
        }
        if any_token {
            break;
        }
    }
    Ok(true)
}

#[inline(never)]
fn search_lines(
    file: &str,
    bytes: &[u8],
    a: Args<'_>,
    query: &Query<'_>,
    found: &mut Found,
    cx: &mut Context,
    single: bool,
) -> Result<bool, ToolError> {
    let raw = match std::str::from_utf8(bytes) {
        Ok(raw) if !raw.contains('\0') => raw,
        _ if single => {
            return Err(ToolError::new(
                "E_FORMAT",
                cold!("Unsupported binary input."),
            ));
        }
        _ => {
            found.skip(file);
            return Ok(true);
        }
    };
    if !query.matches(raw) {
        return Ok(true);
    }
    let parsed = parse_bytes(Some(file), bytes, a, cx).ok();
    let text = parsed
        .as_ref()
        .and_then(AddressedDocument::text)
        .unwrap_or(raw);
    let before = found.matches.len();
    if !scan_lines(file, text, parsed.as_ref(), query, false, found, cx)? {
        return Ok(false);
    }
    if !query.literal && found.matches.len() == before {
        return scan_lines(file, text, parsed.as_ref(), query, true, found, cx);
    }
    Ok(true)
}

impl McpServer {
    #[inline(never)]
    pub(super) fn find(&self, a: Args<'_>, cx: &mut Context) -> Result<Out, ToolError> {
        let limit = a.num("limit").unwrap_or(DEFAULT_MATCHES);
        if limit == 0 {
            return Err(ToolError::option(cold!("limit must be positive")));
        }
        let raw_query = a.need("query")?;
        if raw_query.is_empty() {
            return Err(ToolError::option(cold!(
                "argument `query` must not be empty"
            )));
        }
        let path = search_path(a.need("path")?)?;
        let case_sensitive = a.flag("case_sensitive");
        let needle = if case_sensitive {
            raw_query.to_owned()
        } else {
            raw_query.to_lowercase()
        };
        let literal =
            a.0.and_then(|v| v.lookup("literal"))
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
        let tokens: Vec<_> = needle
            .split(is_word_sep)
            .filter(|s| !s.is_empty())
            .collect();
        if !literal && tokens.is_empty() {
            return Err(ToolError::option(cold!("Give at least one word.")));
        }
        let query = Query {
            needle: &needle,
            tokens,
            literal,
            case_sensitive,
        };
        let max_input = cx.limits.max_input_size;
        let single = match cx.host().path_kind(&self.full_path(path)?, false) {
            Ok(PathKind::Directory) => false,
            Ok(PathKind::File) => true,
            kind => {
                let kind = match kind {
                    Ok(PathKind::Missing) => ErrorKind::NotFound,
                    Ok(_) => ErrorKind::InvalidInput,
                    Err(error) => error.kind(),
                };
                return Err(io_error(path, kind, max_input));
            }
        };
        let mut found = Found {
            needle: if literal {
                needle.clone()
            } else {
                query.tokens.first().copied().unwrap_or_default().to_owned()
            },
            case_sensitive,
            matches: Vec::new(),
            limit,
            capped: false,
            skipped: Vec::new(),
        };
        let mut pending = vec![path.to_owned()];
        let mut revision = String::new();
        let mut retries_left = RETRIES;
        while let Some(file) = pending.pop() {
            cx.check_deadline()?;
            if file.ends_with(".undo") {
                continue;
            }
            if !single {
                let full = self.full_path(&file)?;
                match cx.host().path_kind(&full, false) {
                    Ok(PathKind::Directory) => {
                        let Ok(mut names) = cx.host().list_directory(&full) else {
                            found.skip(&file);
                            continue;
                        };
                        names.sort_cold();
                        for name in names.iter().rev().filter(|name| !name.starts_with('.')) {
                            pending.push(if file == "." {
                                name.to_string()
                            } else {
                                weavon_data::concat3(&file, "/", name)
                            });
                        }
                        continue;
                    }
                    Ok(PathKind::File) => {}
                    _ => continue,
                }
            }
            let read = retry_within(&mut retries_left, cx, |cx, busy| {
                self.try_read_file(&file, cx, busy)
            });
            let bytes = match read {
                Ok(bytes) => bytes,
                Err(error) if single => return Err(error),
                Err(_) => {
                    found.skip(&file);
                    continue;
                }
            };
            if single {
                let source = document_tools::revision(&file, &bytes);
                revision = weavon_data::concat2(r#","revision":"#, &revision_json(&source));
            }
            cx.reset_xml_memory();
            let format = match search_of(&file, &bytes) {
                Ok(Search::Lines) => None,
                Ok(Search::Parts(format)) => Some(format),
                Ok(Search::Nothing) if !single => continue,
                Err(error) if single => return Err(error.into()),
                Ok(Search::Nothing) => {
                    return Err(ToolError::new(
                        "E_FORMAT",
                        cold!("Unsupported binary input."),
                    ));
                }
                Err(_) => {
                    found.skip(&file);
                    continue;
                }
            };
            let keep_going = if let Some(format) = format {
                let texts = match part_texts(&file, format, &bytes, cx) {
                    Ok(texts) => texts,
                    Err(error) if single => return Err(error.into()),
                    Err(_) => {
                        cx.check_deadline()?;
                        found.skip(&file);
                        continue;
                    }
                };
                search_parts(&file, texts, &query, &mut found, cx)?
            } else {
                search_lines(&file, &bytes, a, &query, &mut found, cx, single)?
            };
            if !keep_going {
                break;
            }
        }
        let skipped = if found.skipped.is_empty() {
            String::new()
        } else {
            weavon_data::concat3(r#","skipped":["#, &found.skipped.join(","), "]")
        };
        Ok(Out::Members(say!(
            r#""matches":[{}],"truncated":{}{}{}"#,
            &found.matches.join(","),
            if found.capped || !found.skipped.is_empty() {
                "true"
            } else {
                "false"
            },
            &skipped,
            &revision,
        )))
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::time::Duration;

    use serde_json::{Value, json};

    use crate::mcp::{MIB, McpConfig, McpServer, structured, temp_root};

    fn server(root: &Path) -> McpServer {
        McpServer::new(McpConfig {
            root: Some(root.to_path_buf()),
            max_input: MIB,
            timeout: Duration::from_secs(600),
            ..McpConfig::default()
        })
        .unwrap()
    }

    fn convert(server: &McpServer, markdown: &str, to: &str) -> Vec<u8> {
        crate::mcp::test_binary(server, markdown, to)
    }

    fn find(server: &McpServer, query: &str, path: &str) -> Value {
        let args = json!({"query": query, "path": path, "limit": 100});
        let (failed, found) = structured(server, "find", args);
        assert!(!failed, "{path}: {found}");
        assert_eq!(found["untrusted"], true);
        found
    }

    /// A PDF file with no compressed stream, so that its page operators are
    /// plain ASCII text.
    fn ascii_pdf(text: &str) -> Vec<u8> {
        let content = format!("BT /F1 12 Tf 72 720 Td ({text}) Tj ET");
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] \
             /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>"
                .to_owned(),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_owned(),
            format!(
                "<< /Length {} >>\nstream\n{content}\nendstream",
                content.len()
            ),
        ];
        let mut pdf = String::from("%PDF-1.4\n");
        let mut offsets = Vec::new();
        for (number, object) in (1..).zip(&objects) {
            offsets.push(pdf.len());
            pdf.push_str(&format!("{number} 0 obj\n{object}\nendobj\n"));
        }
        let xref = pdf.len();
        pdf.push_str(&format!(
            "xref\n0 {}\n0000000000 65535 f \n",
            objects.len() + 1
        ));
        for offset in offsets {
            pdf.push_str(&format!("{offset:010} 00000 n \n"));
        }
        pdf.push_str(&format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        ));
        pdf.into_bytes()
    }

    #[test]
    fn each_file_of_a_folder_of_300_documents_gets_all_of_the_limits() {
        let root = temp_root("find-300");
        let server = server(&root);
        let clauses: String = (1..=400)
            .map(|n| format!("Clause {n}. The Supplier delivers the goods of Schedule {n}.\n\n"))
            .collect();
        let filler = convert(&server, &clauses, "docx");
        let last = convert(
            &server,
            &format!("{clauses}Buyer: Northwind Traders.\n"),
            "docx",
        );
        std::fs::create_dir_all(root.join("contracts")).unwrap();
        for number in 0..300 {
            let bytes = if number == 299 { &last } else { &filler };
            std::fs::write(root.join(format!("contracts/c-{number:03}.docx")), bytes).unwrap();
        }
        let found = find(&server, "northwind", "contracts");
        assert_eq!(
            found["matches"],
            json!([{
                "path": "contracts/c-299.docx",
                "text": "Buyer: Northwind Traders.",
                "address": "contracts/c-299.docx#b401",
            }])
        );
        assert_eq!(found["truncated"], false);
        assert!(found.get("skipped").is_none(), "{found}");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn find_matches_the_text_of_each_binary_format_and_never_its_syntax() {
        let root = temp_root("find-formats");
        let server = server(&root);
        let markdown = "# Report\n\nThe needle999 clause.\n";
        let parity =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../weavon-c/tests/parity/addresses");
        let ascii = ascii_pdf("needle999 in a plain page");
        let files: Vec<(&str, Vec<u8>)> = vec![
            ("a.docx", convert(&server, markdown, "docx")),
            ("a.epub", convert(&server, markdown, "epub")),
            ("a.odt", convert(&server, markdown, "odt")),
            ("a.pdf", convert(&server, markdown, "pdf")),
            ("a.pptx", convert(&server, markdown, "pptx")),
            ("ascii.pdf", ascii.clone()),
            ("book.ods", std::fs::read(parity.join("book.ods")).unwrap()),
            (
                "book.xlsx",
                std::fs::read(parity.join("book.xlsx")).unwrap(),
            ),
            ("misnamed.txt", ascii),
        ];
        for (name, bytes) in &files {
            std::fs::write(root.join(name), bytes).unwrap();
        }
        std::fs::write(root.join("image.png"), b"\x89PNG\r\n\x1a\n\0needle999").unwrap();

        let found = find(&server, "needle999", ".");
        assert_eq!(found["truncated"], false, "{found}");
        assert!(found.get("skipped").is_none(), "{found}");
        let matches = found["matches"].as_array().unwrap();
        let paths: Vec<&str> = matches
            .iter()
            .map(|m| m["path"].as_str().unwrap())
            .collect();
        assert_eq!(
            paths,
            [
                "a.docx",
                "a.epub",
                "a.odt",
                "a.pdf",
                "a.pptx",
                "ascii.pdf",
                "misnamed.txt"
            ]
        );
        for found in matches {
            let path = found["path"].as_str().unwrap();
            let text = found["text"].as_str().unwrap();
            assert!(
                text.contains("needle999") && !text.contains(" Tj"),
                "{found}"
            );
            assert!(found.get("line").is_none(), "{found}");
            let address = found["address"].as_str().unwrap();
            let (failed, read) = structured(&server, "read", json!({"address": address}));
            assert!(!failed, "{address}: {read}");
            assert!(
                read["text"].as_str().unwrap().contains("needle999"),
                "{read}"
            );
            let one = find(&server, "needle999", path);
            assert_eq!(one["matches"], json!([found]), "{path}");
            assert_eq!(one["truncated"], false, "{path}");
            assert_eq!(one["revision"]["source"], path);
        }
        assert_eq!(matches[5]["text"], "needle999 in a plain page");
        assert_eq!(matches[5]["address"], "ascii.pdf#p1/b1");

        let rows = find(&server, "north", ".");
        let rows: Vec<(&str, &str)> = rows["matches"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| (m["address"].as_str().unwrap(), m["text"].as_str().unwrap()))
            .collect();
        assert_eq!(
            rows,
            [
                ("book.ods#Summary/A2:B2", "North\t10"),
                ("book.xlsx#Summary/A2:B2", "North\t10"),
            ]
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn find_searches_the_text_that_read_gives_for_each_address() {
        let root = temp_root("find-cells");
        let server = server(&root);
        let markdown = "| First | Second |\n|---|---|\n| North | West |\n\n\
                        North\n\nWest\n\nThe NorthWest Passage.\n";
        for to in ["docx", "epub", "pptx"] {
            std::fs::write(root.join(format!("a.{to}")), convert(&server, markdown, to)).unwrap();
        }
        let texts = |query: &str| -> Vec<String> {
            let found = find(&server, query, ".");
            let matches = found["matches"].as_array().unwrap().clone();
            matches
                .iter()
                .map(|found| {
                    let address = found["address"].as_str().unwrap();
                    let (failed, read) = structured(&server, "read", json!({"address": address}));
                    assert!(!failed, "{address}: {read}");
                    let shown = read["text"].as_str().unwrap();
                    assert!(query.split('\t').all(|word| shown.contains(word)), "{read}");
                    found["text"].as_str().unwrap().to_owned()
                })
                .collect()
        };
        assert_eq!(texts("NorthWest"), ["The NorthWest Passage."; 3]);
        let cells = texts("North\tWest");
        assert_eq!(cells.len(), 3, "{cells:?}");
        assert!(
            cells.iter().all(|text| text.contains("North\tWest")),
            "{cells:?}"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_text_of_a_match_in_a_long_block_holds_the_match() {
        let root = temp_root("find-excerpt");
        let server = server(&root);
        let filler: String = (1..=60).map(|n| format!("Filler sentence {n}. ")).collect();
        let markdown = format!("# Chapter\n\n{filler}The ship docks at DeltaWharf at noon.\n");
        std::fs::write(root.join("a.epub"), convert(&server, &markdown, "epub")).unwrap();
        let found = find(&server, "deltawharf", "a.epub");
        let text = found["matches"][0]["text"].as_str().unwrap();
        assert!(text.contains("DeltaWharf"), "{found}");
        assert!(text.len() <= 300, "{found}");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn find_names_each_file_that_it_could_not_search() {
        let root = temp_root("find-skipped");
        let server = server(&root);
        std::fs::write(root.join("a.md"), "needle\n").unwrap();
        std::fs::write(root.join("broken.docx"), b"PK\x03\x04\xff needle").unwrap();
        std::fs::write(root.join("broken.pdf"), b"%PDF-1.4 needle").unwrap();
        let big = "needle ".repeat(usize::try_from(MIB).unwrap() / 7 + 1);
        std::fs::write(root.join("big.md"), big).unwrap();
        std::fs::write(root.join("latin1.md"), b"needle \xe9\n").unwrap();
        std::fs::write(
            root.join("old.doc"),
            b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1needle",
        )
        .unwrap();
        let found = find(&server, "needle", ".");
        assert_eq!(
            found["matches"],
            json!([{"path": "a.md", "line": 1, "text": "needle", "address": "a.md#b1"}])
        );
        assert_eq!(found["truncated"], true);
        assert_eq!(
            found["skipped"],
            json!([
                "big.md",
                "broken.docx",
                "broken.pdf",
                "latin1.md",
                "old.doc"
            ])
        );
        let (failed, refused) =
            structured(&server, "find", json!({"query": "x", "path": "broken.pdf"}));
        assert!(failed, "{refused}");
        let one = find(&server, "needle", "a.md");
        assert_eq!(one["truncated"], false);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
