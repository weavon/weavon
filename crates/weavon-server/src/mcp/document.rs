use std::io::ErrorKind;
use std::ops::Range;
use std::path::Path;

use weavon::ast::Pandoc;
use weavon::ast::sort::SortCold as _;
use weavon::ast::source::NodePath;
use weavon::lint::lint_document;
use weavon::pipeline::read_bytes;
use weavon::{Context, Diagnostic, SourceMap};
use weavon_core::locator::{BlockNo, Locator, Part};
use weavon_core::revision::{AnalysisId, Revision, Sha256Digest};
use weavon_core::{FormatId, PathKind};

use super::handlers::{input_format, io_error};
use super::tools::{Out, ToolError};
use super::{Args, McpServer};
use crate::rpc::quote as q;

const ANALYSIS_ID: &str = concat!("weavon-", env!("CARGO_PKG_VERSION"), "/blocks");
const DEFAULT_MATCHES: usize = 20;
const MAX_MATCH_TEXT: usize = 300;
const INPUT_SOURCE: &str = "-";
const ITEMS_PER_DEADLINE_CHECK: usize = 1024;

pub(super) struct Parsed {
    revision: Revision,
    pub(super) format: String,
    pub(super) doc: Pandoc,
    text: Option<String>,
    ranges: Vec<Option<Range<usize>>>,
    sorted_starts: Vec<(usize, usize)>,
    addressable: bool,
}

impl Parsed {
    pub(super) fn address(&self, index: usize) -> Option<String> {
        let block = BlockNo::new(u32::try_from(index + 1).ok()?)?;
        let source = self.revision.source_id.as_str();
        let locator = Locator::new(source, Part::DocBlock { block }).ok()?;
        self.addressable.then(|| locator.to_string())
    }

    fn block_at(&self, decoded_offset: usize) -> Option<usize> {
        let after = self
            .sorted_starts
            .partition_point(|&(start, _)| start <= decoded_offset);
        let (_, index) = *self.sorted_starts.get(after.checked_sub(1)?)?;
        let range = self.ranges.get(index)?.as_ref()?;
        range.contains(&decoded_offset).then_some(index)
    }

    pub(super) fn revision_json(&self) -> String {
        revision_json(&self.revision)
    }
}

fn revision(source: &str, bytes: &[u8]) -> Revision {
    Revision::new(
        source,
        Sha256Digest::of(bytes),
        AnalysisId::new(ANALYSIS_ID),
    )
}

fn revision_json(revision: &Revision) -> String {
    format!(
        r#"{{"source":{},"source_sha256":"{}","analysis_id":{}}}"#,
        q(&revision.source_id),
        revision.digest,
        q(&revision.analysis.segmentation_version)
    )
}

/// Omits a member with no value, by rule 7 of ADR 0003.
pub(super) fn comma_member(key: &str, value: Option<&str>) -> String {
    value.map_or_else(String::new, |value| format!(r#","{key}":{}"#, q(value)))
}

impl McpServer {
    pub(super) fn parse(&self, a: Args<'_>, cx: &mut Context) -> Result<Parsed, ToolError> {
        let (bytes, name) = self.source(a, cx)?;
        parse_bytes(name.as_deref(), &bytes, a, cx)
    }

    pub(super) fn find(&self, a: Args<'_>, cx: &mut Context) -> Result<Out, ToolError> {
        let query = a.need("query")?;
        if query.is_empty() {
            return Err(ToolError::option("argument `query` must not be empty"));
        }
        let path = a.need("path")?;
        if Path::new(path).has_root() {
            return Err(ToolError::option(
                "argument `path` must be a path in the root, not an absolute path",
            ));
        }
        let path = match path.trim_end_matches(std::path::is_separator) {
            "" => ".",
            path => path,
        };
        let limit = a.num("limit").unwrap_or(DEFAULT_MATCHES).max(1);
        let case_sensitive = a.flag("case_sensitive");
        let fold = |text: &str| {
            if case_sensitive {
                text.to_owned()
            } else {
                text.to_lowercase()
            }
        };
        let needle = fold(query);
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
        let mut pending = vec![path.to_owned()];
        let mut matches = Vec::new();
        let mut truncated = false;
        let mut revision = String::new();
        'files: while let Some(file) = pending.pop() {
            cx.check_deadline()?;
            if !single {
                let full = self.full_path(&file)?;
                match cx.host().path_kind(&full, false) {
                    Ok(PathKind::Directory) => {
                        let Ok(mut names) = cx.host().list_directory(&full) else {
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
            let bytes = match self.read_file(&file, cx) {
                Ok(bytes) => bytes,
                Err(error) if single => return Err(error),
                Err(_) => continue,
            };
            if single {
                let source = self::revision(&file, &bytes);
                revision = weavon_data::concat2(r#","revision":"#, &revision_json(&source));
            }
            let Ok(raw) = std::str::from_utf8(&bytes) else {
                continue;
            };
            if raw.contains('\0') || !fold(raw).contains(&needle) {
                continue;
            }
            let parsed = parse_bytes(Some(&file), &bytes, a, cx).ok();
            let text = parsed
                .as_ref()
                .and_then(|p| p.text.as_deref())
                .unwrap_or(raw);
            let mut offset = 0;
            for (number, line) in text.split_inclusive('\n').enumerate() {
                if number % ITEMS_PER_DEADLINE_CHECK == 0 {
                    cx.check_deadline()?;
                }
                let start = offset;
                offset += line.len();
                if !fold(line).contains(&needle) {
                    continue;
                }
                if matches.len() == limit {
                    truncated = true;
                    break 'files;
                }
                let address = parsed
                    .as_ref()
                    .and_then(|p| p.block_at(start).and_then(|index| p.address(index)));
                let line = line.trim();
                let end = (0..=MAX_MATCH_TEXT.min(line.len()))
                    .rev()
                    .find(|&end| line.is_char_boundary(end))
                    .unwrap_or_default();
                matches.push(format!(
                    r#"{{"path":{},"line":{},"text":{}{}}}"#,
                    q(&file),
                    number + 1,
                    q(&line[..end]),
                    comma_member("address", address.as_deref()),
                ));
            }
        }
        Ok(Out::Members(format!(
            r#""matches":[{}],"truncated":{truncated}{revision}"#,
            matches.join(",")
        )))
    }

    pub(super) fn check(&self, a: Args<'_>, cx: &mut Context) -> Result<Out, ToolError> {
        let parsed = self.parse(a, cx)?;
        let options = self.lint_options(a.str("path"));
        let diagnostics = lint_document(&parsed.doc, parsed.text.as_deref(), &options, cx);
        let findings: Vec<String> = diagnostics
            .iter()
            .map(|diagnostic| self.finding(&parsed, diagnostic, cx.source_map()))
            .collect();
        Ok(Out::Members(format!(
            r#""findings":[{}],"revision":{}"#,
            findings.join(","),
            parsed.revision_json()
        )))
    }

    fn finding(&self, parsed: &Parsed, diagnostic: &Diagnostic, sources: &SourceMap) -> String {
        let address = diagnostic
            .primary
            .and_then(|span| parsed.block_at(span.start as usize))
            .and_then(|index| parsed.address(index));
        let location = diagnostic
            .primary
            .and_then(|span| sources.lookup_range(span))
            .map(|range| {
                format!(
                    r#","location":{{"start_line":{},"start_col":{},"end_line":{},"end_col":{}}}"#,
                    range.start.line, range.start.col, range.end.line, range.end.col
                )
            });
        let fix = match (&diagnostic.help, &diagnostic.suggestion) {
            (None, None) => String::new(),
            (help, suggestion) => {
                let text = help.clone().unwrap_or_else(|| {
                    weavon_data::concat3("Use `", suggestion.as_deref().unwrap_or_default(), "`.")
                });
                let edit = match (suggestion, &location) {
                    (Some(suggestion), Some(_)) => {
                        format!(r#","kind":"edit","replace":{}"#, q(suggestion))
                    }
                    _ => String::new(),
                };
                format!(r#","fix":{{"text":{}{edit}}}"#, q(&text))
            }
        };
        format!(
            r#"{{"code":{},"severity":"{}","message":{}{}{}{fix}}}"#,
            q(&diagnostic.code),
            diagnostic.severity.as_str(),
            q(&self.redact_root(&diagnostic.message)),
            comma_member("address", address.as_deref()),
            location.unwrap_or_default(),
        )
    }
}

fn parse_bytes(
    name: Option<&str>,
    bytes: &[u8],
    a: Args<'_>,
    cx: &mut Context,
) -> Result<Parsed, ToolError> {
    let format = input_format(a, bytes, name)?;
    let family = weavon::formats::format_spec_with_mode(&format, weavon::CompatMode::Native).name;
    let addressable = !matches!(
        FormatId::from_name(&family),
        Some(FormatId::Pdf | FormatId::Pptx | FormatId::Xlsx)
    );
    cx.span_table_mut().clear();
    cx.set_track_source_spans(true);
    let read = read_bytes(
        bytes,
        name.unwrap_or_default(),
        Some(&format),
        false,
        false,
        cx,
    )?;
    let count = read.document.blocks.len();
    let mut ranges = Vec::with_capacity(count);
    let mut sorted_starts = Vec::with_capacity(count);
    for index in 0..count {
        let path = u32::try_from(index).map(|index| NodePath::from_indices([index]));
        let range = path
            .ok()
            .and_then(|path| Some(cx.span_table().get(&path)?.range()));
        if let Some(range) = &range {
            sorted_starts.push((range.start, index));
        }
        ranges.push(range);
    }
    sorted_starts.sort_unstable();
    Ok(Parsed {
        revision: revision(name.unwrap_or(INPUT_SOURCE), bytes),
        format,
        doc: read.document,
        text: read.text,
        ranges,
        sorted_starts,
        addressable,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::mcp::{MIB, McpConfig, structured, temp_root};

    fn server(root: &std::path::Path) -> McpServer {
        McpServer::new(McpConfig {
            root: Some(root.to_path_buf()),
            max_input: MIB,
            ..McpConfig::default()
        })
        .unwrap()
    }

    fn message(root: &Value) -> &str {
        root["diagnostics"][0]["message"].as_str().unwrap()
    }

    fn matches(found: &Value) -> Vec<(&str, Option<&str>, u64)> {
        found["matches"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| {
                (
                    m["path"].as_str().unwrap(),
                    m.get("address").map(|address| address.as_str().unwrap()),
                    m["line"].as_u64().unwrap(),
                )
            })
            .collect()
    }

    #[test]
    fn find_gives_each_matching_line_with_its_block_address() {
        let root = temp_root("find");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        let a = "# Pets\n\nFirst line about cats.\nSecond CATS line.\n\nDogs.\n";
        std::fs::write(root.join("a.md"), a).unwrap();
        std::fs::write(root.join("b.txt"), "cats here\n").unwrap();
        std::fs::write(root.join("crlf.md"), "# Pets\r\n\r\nSome cats.\r\n").unwrap();
        std::fs::write(root.join("sub/c.md"), "Some cats.\n").unwrap();
        std::fs::write(root.join("sub.md"), "More cats.\n").unwrap();
        std::fs::write(root.join(".hidden.md"), "cats\n").unwrap();
        std::fs::write(root.join("binary.md"), "cats\0\n").unwrap();
        std::fs::write(root.join("latin1.md"), b"cats \xe9\n").unwrap();
        let big = "cats ".repeat(usize::try_from(MIB).unwrap() / 5 + 1);
        std::fs::write(root.join("big.md"), big).unwrap();
        let server = server(&root);

        let (failed, found) = structured(&server, "find", json!({"query": "cats", "path": "."}));
        assert!(!failed, "{found}");
        assert_eq!(
            matches(&found),
            [
                ("a.md", Some("a.md#b2"), 3),
                ("a.md", Some("a.md#b2"), 4),
                ("b.txt", Some("b.txt#b1"), 1),
                ("crlf.md", Some("crlf.md#b2"), 3),
                ("sub/c.md", Some("sub/c.md#b1"), 1),
                ("sub.md", Some("sub.md#b1"), 1),
            ]
        );
        assert_eq!(found["matches"][0]["text"], "First line about cats.");
        assert_eq!(found["matches"][3]["text"], "Some cats.");
        assert_eq!(found["truncated"], false);
        assert_eq!(found["untrusted"], true);
        assert!(found.get("revision").is_none(), "{found}");

        let args = json!({"query": "CATS", "path": "a.md", "case_sensitive": true});
        let (_, one) = structured(&server, "find", args);
        assert_eq!(one["matches"].as_array().unwrap().len(), 1, "{one}");
        assert_eq!(one["matches"][0]["line"], 4);
        let digest = Sha256Digest::of(a.as_bytes()).to_string();
        assert_eq!(one["revision"]["source"], "a.md");
        assert_eq!(one["revision"]["source_sha256"], digest.as_str());

        let native = format!("sub{}", std::path::MAIN_SEPARATOR);
        for (path, limit) in [
            ("", 1),
            ("sub", 1),
            ("sub/", 1),
            (native.as_str(), 1),
            (".", 4),
        ] {
            let args = json!({"query": "cats", "path": path, "limit": limit});
            let (failed, limited) = structured(&server, "find", args);
            assert!(!failed, "{path}: {limited}");
            let found = matches(&limited);
            assert_eq!(found.len(), limit, "{path}");
            let in_sub = path.starts_with("sub");
            assert_eq!(limited["truncated"], !in_sub, "{path}");
            if in_sub {
                assert_eq!(found[0].0, "sub/c.md", "{path}");
            }
        }

        let refusals = [
            ("..", "E_IO", "permission denied"),
            ("missing", "E_IO", "does not exist"),
            ("sub/../..", "E_IO", "permission denied"),
            ("/", "E_OPTION", "not an absolute path"),
            ("///", "E_OPTION", "not an absolute path"),
            ("/etc", "E_OPTION", "not an absolute path"),
            ("big.md", "E_LIMIT", "the limit that --max-input 1 sets"),
        ];
        for (path, code, reason) in refusals {
            let (failed, refused) =
                structured(&server, "find", json!({"query": "cats", "path": path}));
            assert!(failed, "{path}: {refused}");
            assert_eq!(refused["diagnostics"][0]["code"], code, "{path}: {refused}");
            assert!(message(&refused).ends_with(reason), "{path}: {refused}");
        }
        let (failed, empty) = structured(&server, "find", json!({"query": "", "path": "."}));
        assert!(failed, "{empty}");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn find_gives_the_address_of_each_of_many_blocks() {
        let root = temp_root("many-blocks");
        let blocks = 20_000;
        std::fs::write(root.join("a.md"), "x\n\n".repeat(blocks)).unwrap();
        let server = McpServer::new(McpConfig {
            root: Some(root.clone()),
            ..McpConfig::default()
        })
        .unwrap();
        let started = std::time::Instant::now();
        let args = json!({"query": "x", "path": "a.md", "limit": blocks});
        let (failed, found) = structured(&server, "find", args);
        assert!(!failed, "{:.300}", found.to_string());
        let found = matches(&found);
        assert_eq!(found.len(), blocks);
        assert_eq!(found[blocks - 1], ("a.md", Some("a.md#b20000"), 39_999));
        if std::env::var_os("WEAVON_TIMING").is_some() {
            assert!(started.elapsed() < std::time::Duration::from_secs(10));
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_pdf_has_parts_with_no_address() {
        let server = McpServer::new(McpConfig::default()).unwrap();
        let (failed, pdf) = structured(
            &server,
            "convert",
            json!({"input": "# A\n\nText.", "to": "pdf"}),
        );
        assert!(!failed, "{pdf}");
        let pdf = pdf["base64"].as_str().unwrap();
        let (failed, inspected) =
            structured(&server, "inspect", json!({"input": pdf, "from": "pdf"}));
        assert!(!failed, "{inspected}");
        let parts = inspected["parts"].as_array().unwrap();
        assert!(!parts.is_empty(), "{inspected}");
        for part in parts {
            assert!(part.get("address").is_none(), "{part}");
        }
    }

    #[test]
    fn inspect_and_check_give_block_addresses() {
        let root = temp_root("inspect");
        std::fs::write(root.join("a.md"), "# A\n\nText [x](#nowhere).\n\n- item\n").unwrap();
        let server = server(&root);
        let (failed, inspected) = structured(&server, "inspect", json!({"path": "a.md"}));
        assert!(!failed, "{inspected}");
        assert_eq!(
            inspected["parts"],
            json!([
                {"address": "a.md#b1", "kind": "Header"},
                {"address": "a.md#b2", "kind": "Para"},
                {"address": "a.md#b3", "kind": "BulletList"}
            ])
        );
        assert_eq!(inspected["outline"][0]["address"], "a.md#b1");
        assert_eq!(inspected["revision"]["source"], "a.md");
        assert_eq!(inspected["untrusted"], true);

        let (failed, checked) = structured(&server, "check", json!({"path": "a.md"}));
        assert!(!failed, "{checked}");
        let finding = &checked["findings"][0];
        assert_eq!(finding["code"], "W005");
        assert_eq!(finding["address"], "a.md#b2");
        assert_eq!(finding["severity"], "warning");
        assert_eq!(checked["revision"]["source"], "a.md");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn check_finds_a_sibling_file_and_writes_an_edit_fix_only_with_a_location() {
        let root = temp_root("check-fix");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(root.join("sub/img.png"), b"png").unwrap();
        std::fs::write(root.join("top.png"), b"png").unwrap();
        let text =
            "---\nversion: 1.10\n---\n\n# Title\n\n[x](#titel) ![a](img.png) ![b](top.png)\n";
        std::fs::write(root.join("sub/a.md"), text).unwrap();
        let server = server(&root);
        let (failed, checked) = structured(&server, "check", json!({"path": "sub/a.md"}));
        assert!(!failed, "{checked}");
        let findings = checked["findings"].as_array().unwrap();
        let codes: Vec<&str> = findings
            .iter()
            .map(|f| f["code"].as_str().unwrap())
            .collect();
        assert_eq!(
            codes.iter().filter(|code| **code == "W006").count(),
            1,
            "{checked}"
        );
        let missing = findings.iter().find(|f| f["code"] == "W006").unwrap();
        assert_eq!(
            missing["message"],
            format!(
                "the image target top.png is not a file (sub{}top.png)",
                std::path::MAIN_SEPARATOR
            )
        );
        let link = findings.iter().find(|f| f["code"] == "W005").unwrap();
        assert_eq!(link["address"], "sub/a.md#b2");
        assert_eq!(
            link["location"],
            json!({"start_line": 7, "start_col": 5, "end_line": 7, "end_col": 11})
        );
        assert_eq!(link["fix"]["kind"], "edit");
        assert_eq!(link["fix"]["replace"], "#title");
        let float = findings.iter().find(|f| f["code"] == "W010").unwrap();
        assert!(float.get("address").is_none(), "{float}");
        assert_eq!(float["location"]["start_line"], 2);
        assert_eq!(float["fix"]["replace"], "\"1.10\"");
        for finding in findings {
            assert!(
                !finding.as_object().unwrap().values().any(Value::is_null),
                "{finding}"
            );
            if finding["fix"]["kind"] == "edit" {
                assert!(finding.get("location").is_some(), "{finding}");
            }
        }
        let (failed, linted) = structured(&server, "lint", json!({"path": "sub/a.md"}));
        assert!(!failed, "{linted}");
        let w006: Vec<&Value> = linted["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|d| d["code"] == "W006")
            .collect();
        assert_eq!(w006.len(), 1, "{linted}");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_finding_with_no_location_has_no_edit_fix() {
        let server = McpServer::new(McpConfig::default()).unwrap();
        let mut cx = Context::pure();
        let parsed = parse_bytes(None, b"Text.\n", crate::mcp::Args(None), &mut cx).unwrap();
        let diagnostic = Diagnostic::warning("W005", "no target").with_suggestion("#title");
        let finding: Value =
            serde_json::from_str(&server.finding(&parsed, &diagnostic, cx.source_map())).unwrap();
        assert_eq!(
            finding,
            json!({"code": "W005", "severity": "warning", "message": "no target", "fix": {"text": "Use `#title`."}})
        );
    }

    #[test]
    fn each_block_kind_has_its_name() {
        use weavon::ast::Block;
        use weavon::shared::block_kind_name;
        let blocks = [
            Block::Plain(Vec::new()),
            Block::Para(Vec::new()),
            Block::LineBlock(Vec::new()),
            Block::CodeBlock(Box::default()),
            Block::RawBlock(Box::default()),
            Block::BlockQuote(Vec::new()),
            Block::OrderedList(Box::default()),
            Block::BulletList(Vec::new()),
            Block::DefinitionList(Vec::new()),
            Block::Header(Box::default()),
            Block::HorizontalRule,
            Block::Table(Box::default()),
            Block::Figure(Box::default()),
            Block::Div(Box::default()),
        ];
        let names: Vec<&str> = blocks.iter().map(block_kind_name).collect();
        assert_eq!(
            names,
            [
                "Plain",
                "Para",
                "LineBlock",
                "CodeBlock",
                "RawBlock",
                "BlockQuote",
                "OrderedList",
                "BulletList",
                "DefinitionList",
                "Header",
                "HorizontalRule",
                "Table",
                "Figure",
                "Div"
            ]
        );
        for block in &blocks {
            let debug = format!("{:?}", weavon::ast::source::NodeKind::of_block(block));
            assert_eq!(block_kind_name(block), debug);
        }
    }
}
