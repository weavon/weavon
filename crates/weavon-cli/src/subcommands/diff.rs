//! `weavon diff`: a semantic diff of two documents (ADR 34 item 7).

mod fields;
mod matrix;

use crate::Result;
use std::collections::HashMap;
use std::io::IsTerminal;
use weavon::shared::IntoText;

use weavon::ast::Text;
use weavon::ast::diff::{DiffOptions, DiffStats, diff_documents, render_criticmarkup_diff};
use weavon::ast::walk::{VisitorMut, walk_mut};
use weavon::ast::{Inline, Pandoc};
use weavon::{
    CompatMode, Context, Error, Extension, FormatId, MediaBag, Output, WriterOptions,
    default_extensions, formats,
};
use weavon_archive::media::{hashed_media_path, sha1_hex};

use super::args::{Arg, Args};
use super::document::{
    LoadOptions, is_stdin, load_bytes, note, note_diagnostics, read_input,
    refuse_output_over_input, refuse_outside_current_folder, run_context, write_regular_output,
};

/// The output forms of a diff.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DiffFormat {
    CriticMarkup,
    Html,
    Markdown,
    Docx,
    Json,
    Pdf,
}

impl DiffFormat {
    fn parse(name: &str) -> Option<Self> {
        Some(match (FormatId::from_name(name), name) {
            (_, "criticmarkup") => Self::CriticMarkup,
            (Some(FormatId::Html | FormatId::Html5), _) => Self::Html,
            (Some(FormatId::Markdown), _) | (_, "md") => Self::Markdown,
            (Some(FormatId::Docx), _) => Self::Docx,
            (Some(FormatId::Json), _) => Self::Json,
            (Some(FormatId::Pdf), _) => Self::Pdf,
            _ => return None,
        })
    }

    fn for_output(path: Option<&str>) -> Self {
        let extension = path
            .and_then(|path| path.rsplit_once('.'))
            .map(|(_, extension)| extension.to_ascii_lowercase());
        match extension.as_deref() {
            Some("docx") => Self::Docx,
            Some("html" | "htm") => Self::Html,
            Some("md" | "markdown") => Self::Markdown,
            Some("json") => Self::Json,
            Some("pdf") => Self::Pdf,
            _ => Self::CriticMarkup,
        }
    }

    fn binary_name(self) -> Option<&'static str> {
        match self {
            DiffFormat::Docx => Some("docx"),
            DiffFormat::Pdf => Some("pdf"),
            _ => None,
        }
    }
}

fn refuse_binary_terminal(format: DiffFormat, output: Option<&str>) -> Result<()> {
    match format.binary_name() {
        Some(name) if output.is_none() && std::io::stdout().is_terminal() => Err(app_err!(
            "Cannot write {} output to terminal.\nSpecify an output file using the -o option.",
            name
        )),
        _ => Ok(()),
    }
}

#[inline(never)]
pub(super) fn run(arguments: &[String], json: crate::JsonMode) -> Result<i32> {
    let mut args = Args::new("diff", arguments);
    let (mut from, mut from_old, mut from_new) = (None, None, None);
    let mut to = None;
    let mut options = DiffOptions::default();
    let (mut stats, mut standalone, mut exit_code) = (false, false, false);
    let (mut matrix, mut sandbox) = (false, false);
    let mut output = None;
    let mut inputs = Vec::new();
    while let Some(arg) = args.next_arg() {
        match arg {
            Arg::Option(name) => weavon::ast::match_name! { name,
                "-f" | "--from" => from = Some(args.text()?),
                "--from-old" => from_old = Some(args.text()?),
                "--from-new" => from_new = Some(args.text()?),
                "-t" | "--to" => {
                    let format = args.text()?;
                    to = Some(DiffFormat::parse(format).ok_or_else(|| {
                        opt_err!("weavon diff: unknown output format '{}'. The formats are criticmarkup, html, markdown, docx, json and pdf.", format)
                    })?);
                },
                "--author" => options.author = Some(args.text()?.into_text()),
                "--date" => options.date = Some(args.text()?.into_text()),
                "--no-word-level" => {
                    args.flag()?;
                    options.word_level = false;
                },
                "--stats" => {
                    args.flag()?;
                    stats = true;
                },
                "-s" | "--standalone" => {
                    args.flag()?;
                    standalone = true;
                },
                "--exit-code" => {
                    args.flag()?;
                    exit_code = true;
                },
                "--matrix" => {
                    args.flag()?;
                    matrix = true;
                },
                "--sandbox" => {
                    args.flag()?;
                    sandbox = true;
                },
                "-o" | "--output" => output = Some(args.text()?),
                _ => return Err(args.unknown()),
            },
            Arg::Positional(path) => inputs.push(path),
        }
    }
    if matrix {
        let is_diff = options != DiffOptions::default() || stats;
        if is_diff || from_old.is_some() || from_new.is_some() || inputs.len() < 2 {
            return Err(opt_err!(
                "weavon diff: --matrix needs two or more documents, and accepts only -f, -t, -s, -o, --exit-code and --sandbox."
            ));
        }
        let format = match to {
            None if json == crate::JsonMode::Output && output.is_none() => DiffFormat::Json,
            None => match DiffFormat::for_output(output) {
                DiffFormat::CriticMarkup => DiffFormat::Markdown,
                format => format,
            },
            Some(DiffFormat::CriticMarkup) => {
                return Err(opt_err!(
                    "weavon diff: the output formats of --matrix are html, markdown, docx, json and pdf."
                ));
            }
            Some(format) => format,
        };
        refuse_binary_terminal(format, output)?;
        let differs = matrix::run(matrix::Request {
            inputs: &inputs,
            exit_code,
            from,
            format,
            standalone,
            output,
            sandbox,
        })?;
        if output.is_some() && json == crate::JsonMode::Output {
            crate::write_output(super::topic("receipt diff matrix").as_bytes())?;
        }
        return Ok(super::Predicate::completed(exit_code && differs).status());
    }
    if let Some(extra) = inputs.get(2) {
        return Err(args.extra(extra));
    }
    let [old_path, new_path] = inputs.as_slice() else {
        return Err(opt_err!(
            "weavon diff: give two inputs, OLD and NEW.\nTry weavon diff --help for more information."
        ));
    };
    for input in [old_path, new_path] {
        if sandbox && !is_stdin(Some(input)) {
            refuse_outside_current_folder(input)?;
        }
        refuse_output_over_input(input, output)?;
    }
    let format = to.unwrap_or_else(|| match output {
        None if json == crate::JsonMode::Output => DiffFormat::Json,
        path => DiffFormat::for_output(path),
    });
    refuse_binary_terminal(format, output)?;
    let json_out = format == DiffFormat::Json;
    let mut diagnostics: Vec<weavon::Diagnostic> = Vec::new();
    let mut media = MediaNames::new(format.binary_name().is_some());
    let mut read = |path: &str,
                    input_format: Option<&str>|
     -> Result<(Pandoc, Option<fields::Parts>, Option<Vec<u8>>)> {
        let options = LoadOptions {
            from: input_format,
            ..LoadOptions::default()
        };
        let bytes = read_input(path, sandbox)?;
        if exit_code && bytes.is_empty() {
            return Err(io_err!("The input is empty."));
        }
        let mut context = run_context(sandbox);
        let name = if path == "-" { "" } else { path };
        let loaded = load_bytes(&bytes, name, &options, &mut context)?;
        let parts = (loaded.format == FormatId::Docx.as_str())
            .then(|| fields::docx_parts(&bytes, &context))
            .transpose()?;
        let xlsx = (loaded.format == FormatId::Xlsx.as_str()).then_some(bytes);
        let mut doc = loaded.doc;
        if json_out {
            for diag in context.diagnostics() {
                if !diagnostics
                    .iter()
                    .any(|seen| seen.code == diag.code && seen.message == diag.message)
                {
                    diagnostics.push(diag.clone());
                }
            }
        } else {
            note_diagnostics(&context);
        }
        walk_mut(
            &mut doc,
            &mut NameMedia {
                from: &context.media,
                names: &mut media,
            },
        );
        Ok((doc, parts, xlsx))
    };
    let (mut old, old_parts, old_xlsx) = read(old_path, from_old.or(from))?;
    let (mut new, new_parts, new_xlsx) = read(new_path, from_new.or(from))?;
    let mut fields = fields::append_changes(&mut old, &mut new, old_parts, new_parts);
    let xlsx_diff = match (old_xlsx, new_xlsx) {
        (Some(old_bytes), Some(new_bytes)) => {
            let diff =
                weavon_office::diff_xlsx_workbook(&old_bytes, &new_bytes, &run_context(sandbox))?;
            fields.extend(fields::append_xlsx_changes(&mut old, &mut new, &diff));
            Some(diff)
        }
        _ => None,
    };
    let result = diff_documents(&old, &new, &options);
    if stats {
        note(&stats_line(&result.stats));
        for field in &fields {
            note(&say!("Changed {}", field));
        }
    }
    let mut context = run_context(sandbox);
    context.media = media.bag;
    let mut bytes = render(&result.document, format, standalone, context)?;
    if json_out && (xlsx_diff.is_some() || !diagnostics.is_empty()) {
        bytes = append_json_extras(bytes, xlsx_diff.as_ref(), &diagnostics);
    }
    write_regular_output(output, &bytes, "-o takes")?;
    if output.is_some() && json == crate::JsonMode::Output {
        crate::write_output(super::topic("receipt diff").as_bytes())?;
    }
    let differs = !fields.is_empty()
        || xlsx_diff
            .as_ref()
            .is_some_and(|diff| !diff.cells.is_empty() || !diff.defined_names.is_empty())
        || result.stats.blocks_added > 0
        || result.stats.blocks_removed > 0
        || result.stats.blocks_modified > 0
        || result.stats.words_added > 0
        || result.stats.words_removed > 0;
    Ok(super::Predicate::completed(exit_code && differs).status())
}

#[cold]
#[inline(never)]
fn append_json_extras(
    bytes: Vec<u8>,
    xlsx_diff: Option<&weavon_office::XlsxWorkbookDiff>,
    diagnostics: &[weavon::Diagnostic],
) -> Vec<u8> {
    let Ok(text) = std::str::from_utf8(&bytes) else {
        return bytes;
    };
    let Some(open) = text.trim_end().strip_suffix('}') else {
        return bytes;
    };
    let mut extra = String::from(open);
    if let Some(diff) = xlsx_diff {
        extra.push_str(",\"xlsx_cells\":");
        extra.push_str(&fields::xlsx_cells_json(&diff.cells));
        if !diff.defined_names.is_empty() {
            extra.push_str(",\"xlsx_defined_names\":");
            extra.push_str(&fields::xlsx_defined_names_json(&diff.defined_names));
        }
    }
    extra.push_str(",\"diagnostics\":");
    extra.push_str(&weavon::render_json(diagnostics, &weavon::SourceMap::new()));
    extra.push_str("}\n");
    extra.into_bytes()
}

/// The output name of each image of the two inputs, and the media of the
/// output. Equal bytes get one name, so an image that only moved or got a new
/// name is no change. A package output names each image by its content hash.
/// A text output keeps the input path, and a path that the other input uses
/// for different bytes becomes the hash name.
pub(super) struct MediaNames {
    hashed: bool,
    by_digest: HashMap<String, String>,
    pub(super) bag: MediaBag,
}

impl MediaNames {
    pub(super) fn new(hashed: bool) -> Self {
        Self {
            hashed,
            by_digest: HashMap::new(),
            bag: MediaBag::default(),
        }
    }

    fn name(&mut self, url: &str, item: &weavon::MediaItem) -> Text {
        let digest = sha1_hex(&item.contents);
        if let Some(name) = self.by_digest.get(&digest) {
            return name.as_str().into_text();
        }
        let name: Text = if self.hashed || self.bag.get(url).is_some() {
            hashed_media_path(url, &item.contents)
        } else {
            url.into_text()
        };
        self.bag.insert(name.clone(), item.clone());
        self.by_digest.insert(digest, name.to_string());
        name
    }
}

pub(super) struct NameMedia<'a> {
    pub(super) from: &'a MediaBag,
    pub(super) names: &'a mut MediaNames,
}

impl VisitorMut for NameMedia<'_> {
    fn inline(&mut self, inline: &mut Inline) {
        let Inline::Image(image) = inline else {
            return;
        };
        let target = &mut image.2;
        if let Some(item) = self.from.get(&target.url) {
            target.url = self.names.name(&target.url, item);
        }
    }
}

fn stats_line(stats: &DiffStats) -> String {
    say!(
        "Blocks: {} unchanged, {} added, {} removed, {} modified. Words: {} added, {} removed.",
        display: stats.blocks_unchanged,
        stats.blocks_added,
        stats.blocks_removed,
        stats.blocks_modified,
        stats.words_added,
        stats.words_removed
    )
}

#[cold]
#[inline(never)]
fn render(
    doc: &Pandoc,
    format: DiffFormat,
    standalone: bool,
    mut context: Context,
) -> Result<Vec<u8>> {
    let (writer, extra) = match format {
        DiffFormat::CriticMarkup => {
            let mut text = render_criticmarkup_diff(doc);
            if !text.ends_with('\n') {
                text.push('\n');
            }
            return Ok(text.into_bytes());
        }
        DiffFormat::Html => ("html", None),
        DiffFormat::Markdown => ("markdown", Some(Extension::XCriticmarkup)),
        DiffFormat::Docx => ("docx", None),
        DiffFormat::Json => ("json", None),
        // The embedded engine draws the `insertion` and `deletion` marks
        // as colored, underlined and struck-through text.
        DiffFormat::Pdf => {
            let mut options = WriterOptions::default();
            options.native_features = true;
            return Ok(weavon_pdf::write_embedded_pdf_from_writer_options(
                doc,
                &options,
                &mut context,
            )?);
        }
    };
    let mut options = WriterOptions::default();
    options.extensions = default_extensions(writer);
    options.native_features = true;
    if let Some(extension) = extra {
        options.extensions.enable(extension);
    }
    let output = write(doc, writer, &options, &mut context)?;
    Ok(match output {
        Output::Binary(bytes) => bytes,
        Output::Text(mut text) => {
            if !text.ends_with('\n') {
                text.push('\n');
            }
            if format == DiffFormat::Html && standalone {
                html_page(&text).into_bytes()
            } else {
                text.into_string().into_bytes()
            }
        }
    })
}

fn write(
    doc: &Pandoc,
    name: &str,
    options: &WriterOptions,
    context: &mut Context,
) -> Result<Output> {
    Ok(formats::writer_with_mode(name, CompatMode::Native)
        .ok_or_else(|| Error::UnknownWriter(name.into_text()))?
        .write(doc, options, context)?)
}

/// Returns a complete HTML page around a diff fragment.
fn html_page(body: &str) -> String {
    say!(
        "<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n<title>Diff</title>\n<style>\n\
         ins, .insertion { background: #e6ffec; text-decoration: none; }\n\
         del, .deletion { background: #ffebe9; text-decoration: line-through; }\n\
         div.insertion { border-left: 3px solid #2da44e; padding-left: 0.75em; }\n\
         div.deletion { border-left: 3px solid #cf222e; padding-left: 0.75em; }\n\
         </style>\n</head>\n<body>\n{}</body>\n</html>\n",
        body
    )
}

#[cfg(test)]
mod tests {
    use weavon::ast::diff::{DiffOptions, diff_documents};
    use weavon::ast::{Block, Inline, Meta, Pandoc};

    use super::{DiffFormat, render, run_context};

    fn para(text: &str) -> Block {
        Block::Para(vec![Inline::Str(text.into())])
    }

    #[test]
    fn standalone_html_diff_styles_block_insertions_and_deletions() {
        let old = Pandoc {
            meta: Meta::default(),
            blocks: vec![para("Kept."), para("Removed.")],
        };
        let new = Pandoc {
            meta: Meta::default(),
            blocks: vec![para("Kept."), para("Added."), para("Extra.")],
        };
        let diff = diff_documents(&old, &new, &DiffOptions::default());
        let rendered = render(&diff.document, DiffFormat::Html, true, run_context(true));
        let html = String::from_utf8(rendered.unwrap()).unwrap();
        assert!(html.contains("<div class=\"insertion\">"), "{html}");
        assert!(html.contains("<div class=\"deletion\">"), "{html}");
        assert!(html.contains(".insertion"), "{html}");
        assert!(html.contains(".deletion"), "{html}");
        assert!(html.contains("div.insertion"), "{html}");
        assert!(html.contains("div.deletion"), "{html}");
    }
}
