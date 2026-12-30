use super::document::parse_bytes;
use std::io;
use std::path::{Component, Path, Prefix};
use weavon_core::shared::IntoText as _;

use weavon::ast::diff::{DiffOptions, diff_documents_with_check, render_criticmarkup_diff};
use weavon::ast::walk::query_inlines;
use weavon::ast::{Inline, Pandoc};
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

use super::lock::{Busy, retry};
use super::tools::{Out, ToolError};
use super::{Args, McpServer, binary_input, too_large};
use crate::rpc::quote as q;

struct ReadInput {
    document: Pandoc,
    text: Option<String>,
}

impl McpServer {
    fn source(
        &self,
        a: Args<'_>,
        cx: &mut Context,
    ) -> Result<(Vec<u8>, Option<String>), ToolError> {
        self.source_at(a.str("path"), a, cx)
    }

    pub(super) fn source_at(
        &self,
        path: Option<&str>,
        a: Args<'_>,
        cx: &mut Context,
    ) -> Result<(Vec<u8>, Option<String>), ToolError> {
        let input = a.str("input");
        if let Some(path) = path {
            if input.is_some() {
                return Err(ToolError::option(cold!(
                    "provide either `input` or `path`, not both"
                )));
            }
            return Ok((self.read_file(path, cx)?, Some(path.to_owned())));
        }
        let Some(input) = input else {
            return Err(ToolError::option(cold!(
                "missing required argument: provide `input` or `path`"
            )));
        };
        let bytes = if binary_input(a) {
            base64_decode(input).ok_or_else(|| {
                ToolError::option(cold!("`input` of a binary format must be Base64"))
            })?
        } else {
            input.as_bytes().to_vec()
        };
        Ok((bytes, None))
    }

    pub(super) fn redact_root(&self, text: &str) -> String {
        let mut text = text.to_owned();
        let Some(root) = self
            .root
            .as_deref()
            .filter(|root| !is_file_system_root(root))
        else {
            return text;
        };
        for root in std::iter::once(root).chain(plain_root(root).as_deref()) {
            let folder = weavon_data::concat2(root, std::path::MAIN_SEPARATOR_STR);
            text = text.replace(&folder, "").replace(root, ".");
        }
        text
    }

    pub(super) fn lint_options(&self, path: Option<&str>) -> LintOptions {
        let base_dir = match (&self.root, path) {
            (Some(root), Some(path)) => Path::new(root)
                .join(path)
                .parent()
                .map(|folder| folder.to_string_lossy().into_owned()),
            (root, _) => root.clone(),
        };
        LintOptions {
            base_dir,
            check_local_files: self.root.is_some(),
            ..LintOptions::default()
        }
    }

    fn lockfile(&self) -> Result<String, ToolError> {
        match (
            &self.root,
            self.config.allow_write,
            self.config.allow_network,
        ) {
            (None, ..) => Err(ToolError::option(cold!(
                "mode update is off in sandbox mode"
            ))),
            (Some(root), true, true) => Ok(Path::new(root)
                .join(DEFAULT_LOCKFILE)
                .to_string_lossy()
                .into_owned()),
            _ => Err(ToolError::option(cold!(
                "mode update needs --allow-write and --allow-network"
            ))),
        }
    }

    pub(super) fn full_path(&self, path: &str) -> Result<String, ToolError> {
        let root = self.root.as_deref().ok_or_else(|| {
            ToolError::option(cold!("file paths are off in sandbox mode; give `input`"))
        })?;
        Ok(Path::new(root).join(path).to_string_lossy().into_owned())
    }

    pub(super) fn read_file(&self, path: &str, cx: &mut Context) -> Result<Vec<u8>, ToolError> {
        self.read_file_limit(path, cx.limits.max_input_size, cx)
    }

    pub(super) fn read_file_limit(
        &self,
        path: &str,
        limit: u64,
        cx: &mut Context,
    ) -> Result<Vec<u8>, ToolError> {
        retry(cx, |cx, busy| {
            self.try_read_file_limit(path, limit, cx, busy)
        })
    }

    pub(super) fn try_read_file(
        &self,
        path: &str,
        cx: &mut Context,
        busy: &mut Busy,
    ) -> Result<Vec<u8>, ToolError> {
        self.try_read_file_limit(path, cx.limits.max_input_size, cx, busy)
    }

    fn try_read_file_limit(
        &self,
        path: &str,
        limit: u64,
        cx: &mut Context,
        busy: &mut Busy,
    ) -> Result<Vec<u8>, ToolError> {
        let full = self.full_path(path)?;
        let max_input = usize::try_from(limit).unwrap_or(usize::MAX);
        let read = cx.host().read_file_limited(&full, max_input);
        read.map_err(|error| {
            busy.note_host(&error, &full, cx);
            io_error(path, error.kind(), limit)
        })
    }

    pub(super) fn options(&self, a: Args<'_>, to: &str) -> PipelineOptions {
        let mut options = PipelineOptions::new(CompatMode::Native, to);
        options.clean = a.flag("clean");
        options.base_dir.clone_from(&self.root);
        options.include_root.clone_from(&self.root);
        options
    }

    fn read(&self, a: Args<'_>, cx: &mut Context) -> Result<ReadInput, ToolError> {
        let (bytes, name) = self.source(a, cx)?;
        let format = input_format(a, &bytes, name.as_deref())?;
        let name = name.as_deref().unwrap_or_default();
        let read = read_bytes(&bytes, name, Some(&format), false, a.flag("clean"), cx)?;
        Ok(ReadInput {
            document: read.document,
            text: read.text,
        })
    }

    pub(super) fn convert(&self, a: Args<'_>, cx: &mut Context) -> Result<Out, ToolError> {
        let to = a.str("to").unwrap_or("html");
        let name = formats::format_spec_with_mode(to, CompatMode::Native).name;
        if name == FormatId::Pdf
            || matches!(
                formats::writer_with_mode(&name, CompatMode::Native),
                Some(weavon::Writer::Binary(_))
            )
        {
            return Err(ToolError::new(
                "E_BINARY",
                cold!(
                    r#"Use edit to save binary output, for example {"path":"a.md","ops":[{"op":"convert","to":"pdf"}],"output":"a.pdf"}."#
                ),
            ));
        }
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
        self.convert_source(&bytes, name.as_deref(), to, options, cx)
    }

    pub(super) fn convert_source(
        &self,
        bytes: &[u8],
        name: Option<&str>,
        to: &str,
        options: PipelineOptions,
        cx: &mut Context,
    ) -> Result<Out, ToolError> {
        if to == FormatId::Pdf {
            let (pdf, _) = pdf(bytes, name.unwrap_or_default(), &options, cx)?;
            return Ok(Out::Blob {
                bytes: pdf,
                mime_type: "application/pdf",
            });
        }
        let is_standalone = options.writer_options.template.is_some();
        let result = convert_bytes(bytes, name, &options, cx)?;
        Ok(output_with_standalone(result.output, to, is_standalone))
    }

    pub(super) fn extract(&self, a: Args<'_>, cx: &mut Context) -> Result<Out, ToolError> {
        for candidate in [a.str("path"), a.str("input")].into_iter().flatten() {
            if is_http_url(candidate) {
                return Err(ToolError::option(cold!(
                    "MCP `extract` does not fetch remote URLs; provide document text in `input` or a local file path in `path`"
                )));
            }
        }
        let format = a.str("format").unwrap_or("markdown");
        let to = match FormatId::from_name(format) {
            Some(FormatId::Markdown) => "llm-markdown",
            Some(FormatId::Json) => "json",
            _ if format == "chunks" => return self.chunk(a, cx),
            _ => {
                return Err(ToolError::option(weavon_data::concat3(
                    "unknown extract format `",
                    format,
                    "`",
                )));
            }
        };
        let (bytes, name) = self.source(a, cx)?;
        let mut options = self.options(a, to);
        options.from = Some(input_format(a, &bytes, name.as_deref())?);
        let result = convert_bytes(&bytes, name.as_deref(), &options, cx)?;
        Ok(output(result.output, to))
    }

    pub(super) fn chunk(&self, a: Args<'_>, cx: &mut Context) -> Result<Out, ToolError> {
        let doc = self.read(a, cx)?.document;
        let mut options = ChunkOptions::default();
        options.max_tokens = a.num("max_tokens").unwrap_or(options.max_tokens).max(1);
        options.overlap_tokens = a.num("overlap").unwrap_or(options.overlap_tokens);
        let chunks = chunk_document(&doc, &options, cx)?;
        Ok(Out::Lines {
            key: "chunks",
            jsonl: chunks_to_jsonl(&chunks),
        })
    }

    pub(super) fn lint(&self, a: Args<'_>, cx: &mut Context) -> Result<Out, ToolError> {
        let input = self.read(a, cx)?;
        let options = self.lint_options(a.str("path"));
        let mut diagnostics = lint_document(&input.document, input.text.as_deref(), &options, cx);
        for diagnostic in &mut diagnostics {
            diagnostic.message = self.redact_root(&diagnostic.message);
        }
        Ok(Out::Array {
            key: "diagnostics",
            json: render_json(&diagnostics, cx.source_map()),
        })
    }

    pub(super) fn citations(&self, a: Args<'_>, cx: &mut Context) -> Result<Out, ToolError> {
        let lockfile = match a.str("mode").unwrap_or("verify") {
            "verify" => None,
            "update" => Some(self.lockfile()?),
            mode => {
                return Err(ToolError::option(weavon_ast::join_text!(
                    "invalid `mode` `",
                    mode,
                    "`: expected `verify` or `update`"
                )));
            }
        };
        if let Some(path) = a.str("path") {
            if is_http_url(path) {
                return Err(ToolError::option(cold!(
                    "MCP `resolve_citations` does not fetch remote URLs; provide document text in `input` or a local file path in `path`"
                )));
            }
            if path.is_empty() {
                return Err(ToolError::option(cold!(
                    "argument `path` must not be empty"
                )));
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
        )?
        .document;
        let cited = cite_keys(&doc);
        let mut bib = a.str("bibliography").unwrap_or_default().to_owned();
        if bib.ends_with(".bib") && !bib.contains('\n') {
            bib = String::from_utf8_lossy(&self.read_file(&bib, cx)?).into_owned();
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
        let stats = match lockfile {
            Some(lockfile_path) => {
                let options = CitationLockOptions {
                    mode: ResolveCitationsMode::Update,
                    lockfile_path,
                };
                Some(resolve_document_citations(&mut doc, &options, cx)?)
            }
            None => None,
        };
        let counts = stats.map_or_else(String::new, |stats| {
            say!(
                r#","fetched":{},"locked":{},"injected":{}"#,
                &stats.fetched.to_string(),
                &stats.locked.to_string(),
                &stats.injected.to_string()
            )
        });
        Ok(Out::Members(say!(
            r#""cited":[{}],"missing":[{}],"persistent":[{}]{}"#,
            &list(&mut cited.iter()),
            &list(&mut missing.iter().copied()),
            &list(&mut cited.iter().filter(persistent)),
            &counts
        )))
    }
}

pub(super) fn io_error(path: &str, kind: io::ErrorKind, limit: u64) -> ToolError {
    let reason = match kind {
        io::ErrorKind::FileTooLarge => {
            return ToolError::limit(weavon_data::concat3(
                path,
                ": ",
                &too_large("document", limit, limit),
            ));
        }
        io::ErrorKind::NotFound => "does not exist",
        io::ErrorKind::PermissionDenied if leaves_root(path) => return outside_root(path),
        io::ErrorKind::PermissionDenied => "permission denied",
        _ => "is not a readable file",
    };
    ToolError::new("E_IO", weavon_data::concat3(path, ": ", reason))
}

/// Tells whether a path that the host refused is outside the root: an
/// absolute path, or a relative path whose `..` parts climb above its start.
/// The host permits an absolute path in the root, so it refuses one only
/// outside the root or when the file permissions refuse the access.
pub(super) fn leaves_root(path: &str) -> bool {
    let mut depth = 0usize;
    for part in Path::new(path).components() {
        depth = match part {
            Component::Prefix(_) | Component::RootDir => return true,
            Component::ParentDir => match depth.checked_sub(1) {
                Some(depth) => depth,
                None => return true,
            },
            Component::Normal(_) => depth + 1,
            Component::CurDir => depth,
        };
    }
    false
}

#[cold]
#[inline(never)]
pub(super) fn outside_root(path: &str) -> ToolError {
    let mut error = ToolError::new(
        "E_IO",
        weavon_data::concat2(path, ": outside the workspace root, permission denied"),
    );
    error.nearest = Some("--root DIR".to_owned());
    error
}

fn is_file_system_root(root: &str) -> bool {
    let mut parts = Path::new(root).components();
    match (parts.next(), parts.next(), parts.next()) {
        (Some(Component::RootDir), None, _) => true,
        (Some(Component::Prefix(prefix)), Some(Component::RootDir), None) => {
            matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
        }
        _ => false,
    }
}

#[cfg(windows)]
fn plain_root(root: &str) -> Option<String> {
    root.strip_prefix(r"\\?\UNC\")
        .map(|share| weavon_data::concat2(r"\\", share))
        .or_else(|| root.strip_prefix(r"\\?\").map(str::to_owned))
}

#[cfg(not(windows))]
fn plain_root(_root: &str) -> Option<String> {
    None
}

pub(super) fn input_format(a: Args<'_>, bytes: &[u8], path: Option<&str>) -> WResult<String> {
    if let Some(from) = a.str("from") {
        return Ok(from.to_owned());
    }
    formats::native_input_format(path.unwrap_or_default(), bytes).map(str::to_owned)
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
        Output::Binary(bytes) => Out::Blob {
            bytes,
            mime_type: crate::v1::binary_mime(to),
        },
    }
}

fn math_method(name: &str) -> Result<HtmlMathMethod, ToolError> {
    let url = |default: &str| {
        HtmlMathMethod::default_url(name)
            .unwrap_or(default)
            .into_text()
    };
    Ok(weavon_ast::match_name! { name,
        "mathml" => HtmlMathMethod::MathMl,
        "plain" => HtmlMathMethod::PlainMath,
        "svg" => HtmlMathMethod::MathSvg,
        "mathjax" => HtmlMathMethod::MathJax(url("")),
        "katex" => HtmlMathMethod::KaTex(url("")),
        _ => {
            return Err(ToolError::option(weavon_data::concat3(
                "unknown math method `",
                name,
                "`",
            )));
        }
    })
}

#[inline(never)]
fn read_pdf_pages(bytes: &[u8], cx: &mut Context) -> Result<Vec<weavon_pages::Page>, ToolError> {
    let mut pages = Vec::new();
    for page in weavon_pdf::extract_pdf_pages(bytes, cx)? {
        pages.push(page?);
    }
    Ok(pages)
}

impl McpServer {
    #[inline(never)]
    fn read_budgeted(
        &self,
        name: &str,
        budget: &mut u64,
        cx: &mut Context,
    ) -> Result<Vec<u8>, ToolError> {
        let bytes = self.read_file(name, cx)?;
        *budget = budget
            .checked_sub(bytes.len() as u64)
            .ok_or_else(|| ToolError::limit(cold!("Diff inputs exceed the input limit.")))?;
        Ok(bytes)
    }

    #[inline(never)]
    pub(super) fn diff(&self, a: Args<'_>, cx: &mut Context) -> Result<Out, ToolError> {
        if let Some(paths) = a.0.and_then(|args| args.lookup("paths")) {
            let op = a.str("op").unwrap_or("content");
            if !matches!(op, "content" | "pages" | "matrix") {
                return Err(ToolError::option(cold!("Choose content, pages or matrix.")));
            }
            let mut budget = cx.limits.max_input_size;
            if op == "matrix" {
                use weavon_align::matrix::{MatrixOptions, clause_matrix};
                let mut docs = Vec::new();
                for entry in paths.items() {
                    let name = entry
                        .as_str()
                        .ok_or_else(|| ToolError::option(cold!("Give paths as strings.")))?;
                    let bytes = self.read_budgeted(name, &mut budget, cx)?;
                    docs.push((name, parse_bytes(Some(name), &bytes, a, cx)?));
                }
                if docs.len() < 2 {
                    return Err(ToolError::option(cold!("Give at least two paths.")));
                }
                let named = docs
                    .iter()
                    .map(|(path, doc)| (*path, doc.document()))
                    .collect::<Vec<_>>();
                let options = MatrixOptions {
                    limits: (&cx.limits).into(),
                };
                let matrix = clause_matrix(&named, &options, &mut || cx.check_deadline().is_ok())
                    .map_err(|e| ToolError::option(e.to_string()))?;
                return Ok(Out::Text(matrix.to_json(None)));
            }
            let mut paths = paths.items();
            let invalid = || ToolError::option(cold!("Give at least two paths."));
            let first = paths.next().and_then(|p| p.as_str()).ok_or_else(invalid)?;
            let bytes = self.read_budgeted(first, &mut budget, cx)?;
            if bytes.is_empty() {
                return Err(ToolError::new("E_INPUT", cold!("Empty input.")));
            }
            let first_pages = if op == "pages" {
                Some(read_pdf_pages(&bytes, cx)?)
            } else {
                None
            };
            let old = if op == "pages" {
                None
            } else {
                Some(parse_bytes(Some(first), &bytes, a, cx)?)
            };
            let mut out = String::new();
            for item in paths {
                let name = item.as_str().ok_or_else(invalid)?;
                let other = self.read_budgeted(name, &mut budget, cx)?;
                if other.is_empty() {
                    return Err(ToolError::new("E_INPUT", cold!("Empty input.")));
                }
                out.push_str(name);
                out.push('\n');
                if let Some(base_pages) = &first_pages {
                    let other_pages = read_pdf_pages(&other, cx)?;
                    let delta = weavon_pages::page_diff::page_diff(
                        base_pages,
                        &other_pages,
                        &Default::default(),
                    )
                    .map_err(|e| ToolError::option(e.to_string()))?;
                    for (i, pair) in delta.pages.iter().enumerate() {
                        if !pair.is_unchanged() {
                            out.push_str(&weavon_ast::join_text!("p", i + 1, "\n"));
                        }
                    }
                } else if let Some(old) = &old {
                    let new = parse_bytes(Some(name), &other, a, cx)?;
                    out.push_str(&render_criticmarkup_diff(&compare(
                        old.document(),
                        new.document(),
                        cx,
                    )?));
                }
                if out.len() as u64 > cx.limits.max_output_size {
                    return Err(ToolError::limit(cold!("Diff exceeds the output limit.")));
                }
            }
            return if out.is_empty() {
                Err(invalid())
            } else {
                Ok(Out::Text(out))
            };
        }
        let from = a.str("from").unwrap_or("markdown");
        let read = |key: &str, cx: &mut Context| -> Result<Pandoc, ToolError> {
            let source = a.need(key)?;
            Ok(read_bytes(source.as_bytes(), "", Some(from), false, false, cx)?.document)
        };
        let (old, new) = (read("old", cx)?, read("new", cx)?);
        let result = compare(&old, &new, cx)?;
        match a.str("to").unwrap_or("criticmarkup") {
            "criticmarkup" => Ok(Out::Text(render_criticmarkup_diff(&result))),
            to => Ok(output(write_doc(&result, to, cx)?, to)),
        }
    }
}

fn compare(old: &Pandoc, new: &Pandoc, cx: &Context) -> Result<Pandoc, ToolError> {
    diff_documents_with_check(old, new, &DiffOptions::default(), &mut || {
        cx.check_deadline().is_ok()
    })
    .map(|result| result.document)
    .map_err(|error| ToolError::new(weavon::Error::Timeout.code(), error.to_string()))
}

pub(super) fn fmt(a: Args<'_>, cx: &mut Context) -> Result<Out, ToolError> {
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
    let result = format_markdown(input, &options, cx)?;
    Ok(Out::Text(result.formatted))
}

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

pub(crate) fn standalone(options: &mut WriterOptions, to: &str, cx: &mut Context) -> WResult<()> {
    let name = formats::format_spec_with_mode(to, CompatMode::Native).name;
    let mut budget = crate::convert::file_budget();
    options.template = crate::convert::compile_native_default_template(&name, &mut budget, cx)?;
    if options.variables.get("pandoc-version").is_none() {
        options.variables.insert(
            "pandoc-version",
            weavon::templates::Val::text(weavon::PANDOC_VERSION),
        );
    }
    Ok(())
}

pub(super) fn write_doc(doc: &Pandoc, to: &str, cx: &mut Context) -> WResult<Output> {
    let spec = formats::format_spec_with_mode(to, CompatMode::Native);
    let writer = formats::writer_with_mode(&spec.name, CompatMode::Native)
        .ok_or_else(|| weavon::Error::UnknownWriter(to.into_text()))?;
    let mut options = WriterOptions::default();
    options.extensions = spec.extensions_with_mode(CompatMode::Native)?;
    options.native_features = true;
    writer.write(doc, &options, cx)
}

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
    use crate::mcp::{McpConfig, call, temp_root};

    #[test]
    fn a_path_outside_the_root_gets_one_attempt() {
        let dir = temp_root("read-outside");
        let root = dir.join("root");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(dir.join("outside.md"), "Terms").unwrap();
        let outside = dir.join("outside.md").to_string_lossy().into_owned();
        #[cfg(unix)]
        std::os::unix::fs::symlink("../outside.md", root.join("link.md")).unwrap();
        let link = cfg!(unix).then_some("link.md");
        let server = McpServer::new(McpConfig {
            root: Some(root),
            ..McpConfig::default()
        })
        .unwrap();
        let mut cx = server.context(None, crate::mcp::tools::find("read").unwrap());
        for path in ["../outside.md", &outside].into_iter().chain(link) {
            let mut attempts = 0;
            let refused = retry(&mut cx, |cx, busy| {
                attempts += 1;
                server.try_read_file(path, cx, busy)
            });
            let refused = format!("{refused:?}");
            assert!(refused.contains("permission denied"), "{path}: {refused}");
            assert_eq!(attempts, 1, "{path}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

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
        assert!(docx.contains("Use edit"), "{docx}");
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
        let mut cx = server.context(None, crate::mcp::tools::find("convert").unwrap());
        let bytes = server.read_file("main.md", &mut cx).unwrap();
        let mut options = server.options(Args(None), "pdf");
        options.from = Some("markdown+x_include".into());
        let (out, deps) = pdf(&bytes, "main.md", &options, &mut cx).unwrap();
        assert!(out.starts_with(b"%PDF"));
        assert!(deps.iter().any(|d| d.ends_with("part.md")), "{deps:?}");
        let reply = call(
            &server,
            "convert",
            r#"{"path":"main.md","from":"markdown+x_include","to":"pdf"}"#,
        );
        assert!(reply.contains("Use edit"), "{reply}");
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

        let ok = call(
            &server,
            "resolve_citations",
            r#"{"path":"paper.md","bibliography":"refs.bib"}"#,
        );
        assert!(ok.contains(r#""isError":false"#), "{ok}");
        assert!(ok.contains(r#"\"cited\":[\"known\",\"missing\"]"#), "{ok}");
        assert!(ok.contains(r#"\"missing\":[\"missing\"]"#), "{ok}");

        let neither = call(&server, "resolve_citations", r#"{}"#);
        assert!(
            neither.contains(r#""isError":true"#)
                && neither.contains("`input`")
                && neither.contains("`path`"),
            "{neither}"
        );

        let both = call(
            &server,
            "resolve_citations",
            r#"{"input":"See [@a].","path":"paper.md"}"#,
        );
        assert!(
            both.contains(r#""isError":true"#) && both.contains("not both"),
            "{both}"
        );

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

        let sandbox = McpServer::new(McpConfig::default()).unwrap();
        let sandbox_err = call(&sandbox, "resolve_citations", r#"{"path":"paper.md"}"#);
        assert!(
            sandbox_err.contains(r#""isError":true"#) && sandbox_err.contains("sandbox"),
            "{sandbox_err}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolve_citations_in_sandbox_mode_reads_writes_and_fetches_nothing() {
        let server = McpServer::new(McpConfig {
            allow_write: true,
            allow_network: true,
            ..McpConfig::default()
        })
        .unwrap();
        let tool = crate::mcp::tools::find("resolve_citations").unwrap();
        let mut cx = server.context(None, tool);
        let dir = std::env::temp_dir().join(format!("weavon-mcp-sandbox-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (real, unwritten) = (dir.join("paper.md"), dir.join("weavon.lock"));
        std::fs::write(&real, "See [@a].\n").unwrap();
        assert!(cx.host().read_file(&real.to_string_lossy()).is_err());
        let _ = cx.host().write_file(&unwritten.to_string_lossy(), b"x");
        assert!(!unwritten.exists());
        assert!(
            cx.host()
                .fetch_url("https://api.crossref.org/works", &[])
                .is_err()
        );
        std::fs::remove_dir_all(&dir).unwrap();
        for args in [
            r#"{"path":"paper.md"}"#,
            r#"{"path":"paper.md","mode":"update"}"#,
            r#"{"input":"See [@a].","bibliography":"refs.bib"}"#,
            r#"{"input":"See [@a].","mode":"update"}"#,
        ] {
            let reply = call(&server, "resolve_citations", args);
            assert!(
                reply.contains(r#""isError":true"#) && reply.contains("sandbox mode"),
                "{args}: {reply}"
            );
        }
        let verify = call(
            &server,
            "resolve_citations",
            r#"{"input":"See [@a; @b].","bibliography":"@book{a, title={A}}"}"#,
        );
        assert!(verify.contains(r#"\"missing\":[\"b\"]"#), "{verify}");
    }

    #[test]
    fn redact_root_keeps_a_file_system_root() {
        let roots: &[&str] = if cfg!(windows) {
            &["/", r"C:\", r"\\?\C:\"]
        } else {
            &["/"]
        };
        for root in roots {
            let server = McpServer {
                root: Some((*root).to_owned()),
                ..McpServer::new(McpConfig::default()).unwrap()
            };
            let text = r"/etc/hosts: permission denied; see a/b, C:\data\a.md";
            assert_eq!(server.redact_root(text), text, "{root}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn redact_root_hides_both_forms_of_a_windows_root() {
        for (root, plain) in [
            (r"\\?\C:\data", r"C:\data"),
            (r"\\?\UNC\host\share", r"\\host\share"),
        ] {
            let server = McpServer {
                root: Some(root.to_owned()),
                ..McpServer::new(McpConfig::default()).unwrap()
            };
            let text = format!(r"{root}\a.md, {plain}\b.md, {plain}");
            assert_eq!(server.redact_root(&text), "a.md, b.md, .", "{root}");
        }
    }

    #[test]
    fn lint_finds_a_relative_link_in_the_folder_of_the_file() {
        let root = std::env::temp_dir().join(format!("weavon-mcp-sibling-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(root.join("sub/img.png"), b"png").unwrap();
        std::fs::write(root.join("top.png"), b"png").unwrap();
        std::fs::write(root.join("sub/a.md"), "![a](img.png) ![b](top.png)\n").unwrap();
        let server = McpServer::new(McpConfig {
            root: Some(root.clone()),
            ..McpConfig::default()
        })
        .unwrap();
        let lint = crate::mcp::tool_call("lint", serde_json::json!({"path": "sub/a.md"}));
        let reply = crate::mcp::session(&server, "2025-06-18", &[lint]).remove(0);
        let diagnostics = reply["result"]["structuredContent"]["diagnostics"]
            .as_array()
            .unwrap();
        let missing: Vec<&str> = diagnostics
            .iter()
            .filter(|diagnostic| diagnostic["code"] == "W006")
            .filter_map(|diagnostic| diagnostic["message"].as_str())
            .collect();
        assert_eq!(
            missing,
            [format!(
                "the image target top.png is not a file (sub{}top.png)",
                std::path::MAIN_SEPARATOR
            )],
            "{reply}"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn no_reply_names_a_host_path() {
        let dir = std::env::temp_dir().join(format!("weavon-mcp-leak-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let root = dir.join("root");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(dir.join("outside.md"), "Secret.\n").unwrap();
        std::fs::write(root.join("ok.md"), "# Ok\n\n![a](missing.png)\n").unwrap();
        std::fs::write(root.join("inc.md"), "!include missing-part.md\n").unwrap();
        std::fs::write(root.join("up.md"), "!include ../outside.md\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::os::unix::fs::symlink("../outside.md", root.join("escape.md")).unwrap();
            std::fs::write(root.join("locked.md"), "Locked.\n").unwrap();
            std::fs::set_permissions(
                root.join("locked.md"),
                std::fs::Permissions::from_mode(0o000),
            )
            .unwrap();
        }
        let server = McpServer::new(McpConfig {
            root: Some(root.clone()),
            allow_write: true,
            ..McpConfig::default()
        })
        .unwrap();
        let canonical = std::fs::canonicalize(&root).unwrap();
        let host_paths = [
            dir.to_string_lossy().into_owned(),
            std::fs::canonicalize(&dir)
                .unwrap()
                .to_string_lossy()
                .into_owned(),
            canonical.to_string_lossy().into_owned(),
        ];
        let paths = [
            "missing.md",
            "../outside.md",
            "escape.md",
            "locked.md",
            "sub",
            "sub/../../outside.md",
        ];
        let mut replies = Vec::new();
        for (tool, more) in [
            ("convert", ""),
            ("extract", ""),
            ("chunk", ""),
            ("lint", ""),
            ("inspect", ""),
            ("resolve_citations", ""),
            ("read", ""),
            ("check", ""),
            ("find", r#","query":"Secret""#),
            ("edit", r#","old":"Secret","new":"Public""#),
            ("edit", r#","old":"Secret","new":"Public","dry_run":true"#),
        ] {
            for path in paths {
                let args = weavon_data::concat4(r#"{"path":"#, &q(path), more, "}");
                replies.push(call(&server, tool, &args));
            }
        }
        for path in paths {
            let address = weavon_data::concat2(path, "#b1");
            let read = call(
                &server,
                "read",
                &format!(r#"{{"address":{}}}"#, q(&address)),
            );
            assert!(read.contains(r#""isError":true"#), "{read}");
            replies.push(read);
        }
        for output in paths {
            let args = format!(
                r#"{{"path":"ok.md","old":"Ok","new":"No","output":{}}}"#,
                q(output)
            );
            replies.push(call(&server, "edit", &args));
        }
        for path in ["inc.md", "up.md"] {
            let args = format!(r#"{{"path":{},"from":"markdown+x_include"}}"#, q(path));
            replies.push(call(&server, "convert", &args));
        }
        replies.push(call(&server, "lint", r#"{"path":"ok.md"}"#));
        replies.push(call(
            &server,
            "resolve_citations",
            r#"{"input":"See [@a].","bibliography":"missing.bib"}"#,
        ));
        for reply in &replies {
            for host_path in &host_paths {
                assert!(!reply.contains(host_path.as_str()), "{host_path}: {reply}");
            }
        }
        let missing = call(&server, "lint", r#"{"path":"missing.md"}"#);
        assert!(missing.contains("missing.md"), "{missing}");
        #[cfg(unix)]
        {
            for (tool, args) in [
                ("lint", r#"{"path":"locked.md"}"#),
                ("find", r#"{"path":"locked.md","query":"Locked"}"#),
            ] {
                let locked = call(&server, tool, args);
                assert!(
                    locked.contains(r#""isError":true"#) && locked.contains("permission denied"),
                    "{tool}: {locked}"
                );
            }
        }
        assert_eq!(
            std::fs::read_to_string(dir.join("outside.md")).unwrap(),
            "Secret.\n"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn argument_errors_name_the_rule_that_the_call_broke() {
        use crate::mcp::structured;
        use serde_json::json;
        let root = crate::mcp::temp_root("argument-rules");
        std::fs::write(root.join("a.md"), "# A\n").unwrap();
        let server = McpServer::new(McpConfig {
            root: Some(root.clone()),
            allow_write: true,
            ..McpConfig::default()
        })
        .unwrap();
        let outside = |path: &str| {
            weavon_data::concat2(path, ": outside the workspace root, permission denied")
        };
        for (tool, args, path) in [
            ("inspect", json!({"path": "/etc/hosts"}), "/etc/hosts"),
            ("read", json!({"path": "../a.md"}), "../a.md"),
            (
                "find",
                json!({"path": "sub/../..", "query": "A"}),
                "sub/../..",
            ),
            (
                "edit",
                json!({"path": "a.md", "old": "A", "new": "B", "output": "../b.md"}),
                "../b.md",
            ),
        ] {
            let (failed, refused) = structured(&server, tool, args);
            assert!(failed, "{tool}: {refused}");
            let diagnostic = &refused["diagnostics"][0];
            assert_eq!(diagnostic["message"], outside(path), "{tool}");
            assert_eq!(diagnostic["fix"], "--root DIR", "{tool}");
        }

        for (tool, args) in [
            (
                "convert",
                json!({"path": "a.md", "input": "# B", "to": "html"}),
            ),
            ("inspect", json!({"path": "a.md", "input": "# B"})),
            ("read", json!({"path": "a.md", "input": "# B"})),
        ] {
            let (failed, refused) = structured(&server, tool, args);
            assert!(failed, "{tool}: {refused}");
            assert_eq!(
                refused["diagnostics"][0]["message"], "provide either `input` or `path`, not both",
                "{tool}"
            );
        }

        for tokens in [json!(-5), json!("abc"), json!(1.5)] {
            let reply = call(
                &server,
                "read",
                &json!({"input": "# A", "tokens": tokens}).to_string(),
            );
            assert!(
                reply.contains("argument `tokens` must be an integer of 0 or more"),
                "{reply}"
            );
        }
        let list = server
            .handle(br#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#)
            .unwrap();
        assert!(list.contains(r#""tokens":{"type":"integer"}"#), "{list}");
        let _ = std::fs::remove_dir_all(&root);
    }
}
