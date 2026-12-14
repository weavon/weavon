//! The tool implementations of the MCP server.

use std::io;
use std::path::Path;

use weavon::ast::diff::{DiffOptions, diff_documents_with_check, render_criticmarkup_diff};
use weavon::ast::walk::query_inlines;
use weavon::ast::{Block, Inline, Pandoc};
use weavon::citations_lock::{
    CitationLockOptions, DEFAULT_LOCKFILE, ResolveCitationsMode, resolve_document_citations,
};
use weavon::fmt::{FmtOptions, format_markdown};
use weavon::lint::{LintOptions, lint_document};
use weavon::pipeline::{PipelineOptions, convert_bytes, read_bytes};
use weavon::rag::{ChunkOptions, chunk_document, chunks_to_jsonl};
use weavon::{
    CompatMode, Context, HtmlMathMethod, Output, Result as WResult, WrapOption, WriterOptions,
    formats, render_json,
};
use weavon_archive::media::base64_decode;
use weavon_core::FormatId;

use super::{Args, McpServer, Out, binary_input, too_large};
use crate::rpc::quote as q;

impl McpServer {
    fn source(&self, a: Args<'_>, cx: &mut Context) -> Result<(Vec<u8>, Option<String>), String> {
        if let Some(path) = a.str("path") {
            return self
                .read_file(path, cx)
                .map(|(bytes, full)| (bytes, Some(full)));
        }
        let Some(input) = a.str("input") else {
            return Err("missing required argument: provide `input` or `path`".to_owned());
        };
        let bytes = if binary_input(a) {
            base64_decode(input).ok_or("`input` of a binary format must be Base64")?
        } else {
            input.as_bytes().to_vec()
        };
        Ok((bytes, None))
    }

    /// Reads a file in the root through the policy host.
    fn read_file(&self, path: &str, cx: &mut Context) -> Result<(Vec<u8>, String), String> {
        let root = self
            .root
            .as_deref()
            .ok_or("file paths are off in sandbox mode; give `input`")?;
        let full = Path::new(root).join(path).to_string_lossy().into_owned();
        let limit = cx.limits.max_input_size;
        let max_input = usize::try_from(limit).unwrap_or(usize::MAX);
        let bytes = cx
            .host()
            .read_file_limited(&full, max_input)
            .map_err(|error| match error.kind() {
                io::ErrorKind::FileTooLarge => {
                    format!("{path}: {}", too_large("document", limit, limit))
                }
                _ => format!("{path}: {error}"),
            })?;
        Ok((bytes, full))
    }

    fn options(&self, a: Args<'_>, to: &str) -> PipelineOptions {
        let mut options = PipelineOptions::new(CompatMode::Native, to);
        options.clean = a.flag("clean");
        options.base_dir.clone_from(&self.root);
        options.include_root.clone_from(&self.root);
        options
    }

    /// Reads the source of a call. Returns the document, the source text
    /// and the input format.
    fn read(
        &self,
        a: Args<'_>,
        cx: &mut Context,
    ) -> Result<(Pandoc, Option<String>, String), String> {
        let (bytes, name) = self.source(a, cx)?;
        let from = input_format(a, &bytes, name.as_deref())?;
        let name = name.as_deref().unwrap_or_default();
        let read =
            read_bytes(&bytes, name, Some(&from), false, a.flag("clean"), cx).map_err(text)?;
        Ok((read.document, read.text, from))
    }

    pub(super) fn convert(&self, a: Args<'_>, cx: &mut Context) -> Result<Out, String> {
        let to = a.str("to").unwrap_or("html");
        let is_standalone = a.flag("standalone");
        let mut options = self.options(a, to);
        if is_standalone {
            standalone(&mut options.writer_options, to, cx)?;
        }
        if let Some(math) = a.str("math") {
            options.writer_options.html_math_method = math_method(math)?;
        }
        let (bytes, name) = self.source(a, cx)?;
        options.from = Some(input_format(a, &bytes, name.as_deref())?);
        if to == FormatId::Pdf {
            return pdf(&bytes, name.as_deref().unwrap_or_default(), &options, cx)
                .map(|(pdf, _)| Out::Blob(pdf, "application/pdf"))
                .map_err(text);
        }
        let result = convert_bytes(&bytes, name.as_deref(), &options, cx).map_err(text)?;
        Ok(output_with_standalone(result.output, to, is_standalone))
    }

    pub(super) fn extract(&self, a: Args<'_>, cx: &mut Context) -> Result<Out, String> {
        for candidate in [a.str("path"), a.str("input")].into_iter().flatten() {
            if is_http_url(candidate) {
                return Err(
                    "MCP `extract` does not fetch remote URLs; provide document text in `input` or a local file path in `path`"
                        .to_owned(),
                );
            }
        }
        let format = a.str("format").unwrap_or("markdown");
        let to = match FormatId::from_name(format) {
            Some(FormatId::Markdown) => "llm-markdown",
            Some(FormatId::Json) => "json",
            _ if format == "chunks" => return self.chunk(a, cx),
            _ => {
                return Err(weavon_data::concat3(
                    "unknown extract format `",
                    format,
                    "`",
                ));
            }
        };
        let (bytes, name) = self.source(a, cx)?;
        let mut options = self.options(a, to);
        options.from = Some(input_format(a, &bytes, name.as_deref())?);
        let result = convert_bytes(&bytes, name.as_deref(), &options, cx).map_err(text)?;
        Ok(output(result.output, to))
    }

    pub(super) fn chunk(&self, a: Args<'_>, cx: &mut Context) -> Result<Out, String> {
        let (doc, ..) = self.read(a, cx)?;
        let mut options = ChunkOptions::default();
        options.max_tokens = a.num("max_tokens").unwrap_or(options.max_tokens).max(1);
        options.overlap_tokens = a.num("overlap").unwrap_or(options.overlap_tokens);
        let chunks = chunk_document(&doc, &options, cx).map_err(text)?;
        Ok(Out::Text(chunks_to_jsonl(&chunks)))
    }

    pub(super) fn lint(&self, a: Args<'_>, cx: &mut Context) -> Result<Out, String> {
        let (doc, source, _) = self.read(a, cx)?;
        let options = LintOptions {
            base_dir: self.root.clone(),
            check_local_files: self.root.is_some(),
            ..LintOptions::default()
        };
        let diagnostics = lint_document(&doc, source.as_deref(), &options, cx);
        Ok(Out::Text(render_json(&diagnostics, cx.source_map())))
    }

    pub(super) fn inspect(&self, a: Args<'_>, cx: &mut Context) -> Result<Out, String> {
        let (doc, _, format) = self.read(a, cx)?;
        let mut keys = Vec::with_capacity(doc.meta.0.len());
        for key in doc.meta.0.keys() {
            keys.push(q(key));
        }
        let mut outline = Vec::new();
        for block in &doc.blocks {
            if let Block::Header(b) = block {
                outline.push(format!(
                    r#"{{"level":{},"id":{},"text":{}}}"#,
                    b.0,
                    q(&b.1.id),
                    q(&plain(&b.2))
                ));
            }
        }
        Ok(Out::Text(format!(
            r#"{{"format":{},"blocks":{},"metadata":[{}],"outline":[{}]}}"#,
            q(&format),
            doc.blocks.len(),
            keys.join(","),
            outline.join(",")
        )))
    }

    pub(super) fn citations(&self, a: Args<'_>, cx: &mut Context) -> Result<Out, String> {
        if a.str("input").is_some() && a.str("path").is_some() {
            return Err("provide either `input` or `path`, not both".to_owned());
        }
        if let Some(path) = a.str("path") {
            if is_http_url(path) {
                return Err(
                    "MCP `resolve_citations` does not fetch remote URLs; provide document text in `input` or a local file path in `path`"
                        .to_owned(),
                );
            }
            if path.is_empty() {
                return Err("argument `path` must not be empty".to_owned());
            }
        }
        let (bytes, name) = self.source(a, cx)?;
        let from = a.str("from").unwrap_or("markdown");
        let mut doc = read_bytes(
            &bytes,
            name.as_deref().unwrap_or_default(),
            Some(from),
            false,
            false,
            cx,
        )
        .map_err(text)?
        .document;
        let cited = cite_keys(&doc);
        let mut bib = a.str("bibliography").unwrap_or_default().to_owned();
        if bib.ends_with(".bib") && !bib.contains('\n') {
            let (bytes, _) = self.read_file(&bib, cx)?;
            bib = String::from_utf8_lossy(&bytes).into_owned();
        }
        let known: Vec<String> = crate::lsp::references::bib_entries(&bib)
            .into_iter()
            .map(|e| e.key)
            .collect();
        let persistent = |key: &&String| weavon::citations_lock::parse_persistent_id(key).is_some();
        let missing: Vec<&String> = cited
            .iter()
            .filter(|key| !known.contains(key) && !persistent(key))
            .collect();
        let list = |items: &mut dyn Iterator<Item = &String>| {
            items.map(|item| q(item)).collect::<Vec<_>>().join(",")
        };
        let mut stats = None;
        let mode = a.str("mode").unwrap_or("verify");
        if !matches!(mode, "verify" | "update") {
            return Err(format!(
                "invalid `mode` `{mode}`: expected `verify` or `update`"
            ));
        }
        if mode == "update" {
            let root = match (
                &self.root,
                self.config.allow_write,
                self.config.allow_network,
            ) {
                (Some(root), true, true) => root,
                _ => {
                    return Err(
                        "mode update needs --root, --allow-write and --allow-network".into(),
                    );
                }
            };
            let options = CitationLockOptions {
                mode: ResolveCitationsMode::Update,
                lockfile_path: Path::new(root)
                    .join(DEFAULT_LOCKFILE)
                    .to_string_lossy()
                    .into_owned(),
            };
            stats = Some(resolve_document_citations(&mut doc, &options, cx).map_err(text)?);
        }
        let counts = stats.map_or_else(String::new, |stats| {
            format!(
                r#","fetched":{},"locked":{},"injected":{}"#,
                stats.fetched, stats.locked, stats.injected
            )
        });
        Ok(Out::Text(format!(
            r#"{{"cited":[{}],"missing":[{}],"persistent":[{}]{counts}}}"#,
            list(&mut cited.iter()),
            list(&mut missing.iter().copied()),
            list(&mut cited.iter().filter(persistent))
        )))
    }
}

/// Returns the input format as the command line picks it: `from` first, then
/// the extension of `path`, then the content.
fn input_format(a: Args<'_>, bytes: &[u8], path: Option<&str>) -> Result<String, String> {
    if let Some(from) = a.str("from") {
        return Ok(from.to_owned());
    }
    formats::native_input_format(path.unwrap_or_default(), bytes)
        .map(str::to_owned)
        .map_err(text)
}

fn text(error: weavon::Error) -> String {
    error.to_string()
}

fn is_http_url(text: &str) -> bool {
    let trimmed = text.trim();
    (trimmed.starts_with("http://") || trimmed.starts_with("https://"))
        && !trimmed.chars().any(char::is_whitespace)
}

fn is_html_format(name: &str) -> bool {
    matches!(
        FormatId::from_name(name),
        Some(
            FormatId::Html
                | FormatId::Html4
                | FormatId::Html5
                | FormatId::Revealjs
                | FormatId::Slidy
                | FormatId::Slideous
                | FormatId::S5
                | FormatId::Dzslides
        )
    ) || name == "xhtml"
}

fn output(output: Output, to: &str) -> Out {
    output_with_standalone(output, to, false)
}

fn output_with_standalone(output: Output, to: &str, is_standalone: bool) -> Out {
    match output {
        Output::Text(text) => {
            let mut text = text.into_string();
            let name = formats::format_spec_with_mode(to, CompatMode::Native).name;
            if is_standalone
                && (matches!(
                    FormatId::from_name(name.as_str()),
                    Some(FormatId::Html | FormatId::Html4 | FormatId::Html5)
                ) || name.as_str() == "xhtml")
            {
                text = crate::convert::fill_empty_html_title(text);
            }
            if !text.is_empty() && !text.ends_with('\n') && is_html_format(&name) {
                text.push('\n');
            }
            Out::Text(text)
        }
        Output::Binary(bytes) => Out::Blob(
            bytes,
            match FormatId::from_name(to) {
                Some(FormatId::Docx) => {
                    "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
                }
                Some(FormatId::Pptx) => {
                    "application/vnd.openxmlformats-officedocument.presentationml.presentation"
                }
                Some(FormatId::Odt) => "application/vnd.oasis.opendocument.text",
                Some(FormatId::Epub | FormatId::Epub3 | FormatId::Epub2) => "application/epub+zip",
                _ => "application/octet-stream",
            },
        ),
    }
}

fn math_method(name: &str) -> Result<HtmlMathMethod, String> {
    let url = |default: &str| HtmlMathMethod::default_url(name).unwrap_or(default).into();
    Ok(match name {
        "mathml" => HtmlMathMethod::MathMl,
        "plain" => HtmlMathMethod::PlainMath,
        "svg" => HtmlMathMethod::MathSvg,
        "mathjax" => HtmlMathMethod::MathJax(url("")),
        "katex" => HtmlMathMethod::KaTex(url("")),
        _ => return Err(weavon_data::concat3("unknown math method `", name, "`")),
    })
}

pub(super) fn diff(a: Args<'_>, cx: &mut Context) -> Result<Out, String> {
    let from = a.str("from").unwrap_or("markdown");
    let read = |key: &str, cx: &mut Context| -> Result<Pandoc, String> {
        let source = a.need(key)?;
        Ok(
            read_bytes(source.as_bytes(), "", Some(from), false, false, cx)
                .map_err(text)?
                .document,
        )
    };
    let (old, new) = (read("old", cx)?, read("new", cx)?);
    let result = diff_documents_with_check(&old, &new, &DiffOptions::default(), &mut || {
        cx.check_deadline().is_ok()
    })
    .map_err(|error| error.to_string())?;
    match a.str("to").unwrap_or("criticmarkup") {
        "criticmarkup" => Ok(Out::Text(render_criticmarkup_diff(&result.document))),
        to => write_doc(&result.document, to, cx)
            .map(|o| output(o, to))
            .map_err(text),
    }
}

pub(super) fn fmt(a: Args<'_>, cx: &mut Context) -> Result<Out, String> {
    let width = a.num("width");
    let options = FmtOptions {
        columns: width.unwrap_or(80),
        wrap: if width.is_some() {
            WrapOption::WrapAuto
        } else {
            WrapOption::WrapPreserve
        },
        verify_ast: true,
    };
    let input = a.need("input")?;
    let result = format_markdown(input, &options, cx).map_err(text)?;
    Ok(Out::Text(result.formatted))
}

/// Converts a document to PDF with the embedded engine. The document gets
/// the steps of [`convert_bytes`] first, `x_include` too. Returns the PDF
/// and the files that `x_include` read.
pub(crate) fn pdf(
    bytes: &[u8],
    name: &str,
    options: &PipelineOptions,
    cx: &mut Context,
) -> WResult<(Vec<u8>, Vec<String>)> {
    let mut steps = options.clone();
    steps.to = "plain".to_owned();
    steps.writer_options = WriterOptions::default();
    let source = (!name.is_empty()).then_some(name);
    let result = convert_bytes(bytes, source, &steps, cx)?;
    let pdf = weavon_pdf::write_embedded_pdf_from_writer_options(
        &result.document,
        &options.writer_options,
        cx,
    )?;
    Ok((pdf, result.included_files))
}

/// Sets the default template of a format, for standalone output.
pub(crate) fn standalone(
    options: &mut WriterOptions,
    to: &str,
    cx: &mut Context,
) -> Result<(), String> {
    let name = formats::format_spec_with_mode(to, CompatMode::Native).name;
    let mut budget = crate::convert::file_budget();
    options.template =
        crate::convert::compile_native_default_template(&name, &mut budget, cx).map_err(text)?;
    if options.variables.get("pandoc-version").is_none() {
        options.variables.insert(
            "pandoc-version",
            weavon::templates::Val::text(weavon::PANDOC_VERSION),
        );
    }
    Ok(())
}

/// Writes a document with a writer in native mode.
fn write_doc(doc: &Pandoc, to: &str, cx: &mut Context) -> WResult<Output> {
    let spec = formats::format_spec_with_mode(to, CompatMode::Native);
    let writer = formats::writer_with_mode(&spec.name, CompatMode::Native)
        .ok_or_else(|| weavon::Error::UnknownWriter(to.into()))?;
    let mut options = WriterOptions::default();
    options.extensions = spec.extensions_with_mode(CompatMode::Native)?;
    options.native_features = true;
    writer.write(doc, &options, cx)
}

/// Returns the plain text of inlines.
fn plain(inlines: &Vec<Inline>) -> String {
    let mut out = String::new();
    query_inlines(inlines, |inline| match inline {
        Inline::Str(text) => out.push_str(text),
        Inline::Code(b) => out.push_str(&b.1),
        Inline::Space | Inline::SoftBreak | Inline::LineBreak => out.push(' '),
        _ => {}
    });
    out
}

/// Returns the distinct citation keys of a document in document order.
fn cite_keys(doc: &Pandoc) -> Vec<String> {
    let mut keys: Vec<String> = Vec::new();
    query_inlines(doc, |inline| {
        if let Inline::Cite(b) = inline {
            for citation in &b.0 {
                if !keys.iter().any(|key| *key == *citation.id) {
                    keys.push(citation.id.to_string());
                }
            }
        }
    });
    keys
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::{McpConfig, call};

    #[test]
    fn runs_tools_in_sandbox_mode() {
        let server = McpServer::new(McpConfig::default()).unwrap();
        let html = call(
            &server,
            "convert",
            r##"{"input":"# Hi\n\nText.","from":"markdown","to":"html"}"##,
        );
        assert!(html.contains(r#"<h1"#) || html.contains("<h1"), "{html}");
        assert!(html.contains(r#""isError":false"#));
        let docx = call(&server, "convert", r##"{"input":"Hi","to":"docx"}"##);
        assert!(docx.contains(r#""type":"resource""#), "{docx}");
        let jail = call(&server, "lint", r#"{"path":"x.md"}"#);
        assert!(
            jail.contains(r#""isError":true"#) && jail.contains("sandbox"),
            "{jail}"
        );
        let fmt = call(&server, "fmt", r##"{"input":"Title\n=====\n"}"##);
        assert!(fmt.contains("# Title"), "{fmt}");
        let cites = call(
            &server,
            "resolve_citations",
            r#"{"input":"See [@a; @b].","bibliography":"@book{a, title={A}}"}"#,
        );
        assert!(cites.contains(r#"\"missing\":[\"b\"]"#), "{cites}");
    }

    #[test]
    fn standalone_html_names_the_generator_version() {
        let server = McpServer::new(McpConfig::default()).unwrap();
        let html = call(
            &server,
            "convert",
            r##"{"input":"# Hi","to":"html","standalone":true}"##,
        );
        let generator = format!(
            r#"<meta name=\"generator\" content=\"weavon {}\" />"#,
            weavon::WEAVON_VERSION
        );
        assert!(html.contains(&generator), "{html}");
        assert!(html.contains("<title>Hi</title>"), "{html}");
    }

    #[test]
    fn html_fragments_end_with_newline_and_extract_rejects_urls_without_network() {
        let server = McpServer::new(McpConfig::default()).unwrap();
        let html = call(
            &server,
            "convert",
            r##"{"input":"Hello *world*","to":"html"}"##,
        );
        assert!(html.contains(r#"<p>Hello <em>world</em></p>\n"#), "{html}");

        for args in [
            r#"{"input":"https://example.com"}"#,
            r#"{"path":"http://example.com/doc.html"}"#,
        ] {
            let reply = call(&server, "extract", args);
            assert!(
                reply.contains(r#""isError":true"#)
                    && !reply.contains("--allow-network")
                    && reply.contains("does not fetch remote URLs")
                    && reply.contains("`input`")
                    && reply.contains("`path`"),
                "{args}: {reply}"
            );
        }
    }

    #[test]
    fn pdf_output_expands_includes() {
        let dir = std::env::temp_dir().join(format!("weavon-mcp-pdf-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("main.md"), "# Main\n\n!include part.md\n").unwrap();
        std::fs::write(dir.join("part.md"), "Included text.\n").unwrap();
        let server = McpServer::new(McpConfig {
            root: Some(dir.clone()),
            ..McpConfig::default()
        })
        .unwrap();
        let mut cx = server.context(None);
        let (bytes, full) = server.read_file("main.md", &mut cx).unwrap();
        let mut options = server.options(Args(None), "pdf");
        options.from = Some("markdown+x_include".into());
        let (out, deps) = pdf(&bytes, &full, &options, &mut cx).unwrap();
        assert!(out.starts_with(b"%PDF"));
        assert!(deps.iter().any(|d| d.ends_with("part.md")), "{deps:?}");
        let reply = call(
            &server,
            "convert",
            r#"{"path":"main.md","from":"markdown+x_include","to":"pdf"}"#,
        );
        assert!(reply.contains(r#""mimeType":"application/pdf""#), "{reply}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn resolve_citations_accepts_validated_local_path_and_rejects_invalid_sources() {
        let dir = std::env::temp_dir().join(format!(
            "weavon-mcp-cite-path-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let root = dir.join("root");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("paper.md"), "See [@known; @missing].\n").unwrap();
        std::fs::write(root.join("refs.bib"), "@book{known, title={Known}}\n").unwrap();
        std::fs::write(dir.join("outside.md"), "See [@secret].\n").unwrap();

        let server = McpServer::new(McpConfig {
            root: Some(root.clone()),
            ..McpConfig::default()
        })
        .unwrap();

        // Schema advertises `path` alongside `input` and does not require `input` unconditionally.
        let list = server
            .handle(br#"{"jsonrpc":"2.0","id":10,"method":"tools/list"}"#)
            .unwrap();
        let rc_pos = list.find(r#""name":"resolve_citations""#).unwrap();
        let rc_schema = &list[rc_pos..];
        assert!(
            rc_schema.contains(r#""path":{"type":"string"}"#),
            "{rc_schema}"
        );
        assert!(rc_schema.contains(r#""required":[]"#), "{rc_schema}");

        // Valid local path inside root succeeds with local bibliography path.
        let ok = call(
            &server,
            "resolve_citations",
            r#"{"path":"paper.md","bibliography":"refs.bib"}"#,
        );
        assert!(ok.contains(r#""isError":false"#), "{ok}");
        assert!(ok.contains(r#"\"cited\":[\"known\",\"missing\"]"#), "{ok}");
        assert!(ok.contains(r#"\"missing\":[\"missing\"]"#), "{ok}");

        // Rejects neither `input` nor `path`.
        let neither = call(&server, "resolve_citations", r#"{}"#);
        assert!(
            neither.contains(r#""isError":true"#)
                && neither.contains("`input`")
                && neither.contains("`path`"),
            "{neither}"
        );

        // Rejects both `input` and `path` together.
        let both = call(
            &server,
            "resolve_citations",
            r#"{"input":"See [@a].","path":"paper.md"}"#,
        );
        assert!(
            both.contains(r#""isError":true"#) && both.contains("not both"),
            "{both}"
        );

        // Rejects URLs and traversal paths outside root.
        let url_err = call(
            &server,
            "resolve_citations",
            r#"{"path":"https://example.com/paper.md"}"#,
        );
        assert!(
            url_err.contains(r#""isError":true"#) && url_err.contains("does not fetch remote URLs"),
            "{url_err}"
        );
        let traversal = call(&server, "resolve_citations", r#"{"path":"../outside.md"}"#);
        assert!(traversal.contains(r#""isError":true"#), "{traversal}");

        // Sandbox mode rejects `path` cleanly.
        let sandbox = McpServer::new(McpConfig::default()).unwrap();
        let sandbox_err = call(&sandbox, "resolve_citations", r#"{"path":"paper.md"}"#);
        assert!(
            sandbox_err.contains(r#""isError":true"#) && sandbox_err.contains("sandbox"),
            "{sandbox_err}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
