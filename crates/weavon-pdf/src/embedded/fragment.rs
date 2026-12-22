//! Raw LaTeX that an external engine compiles as a standalone fragment.

use std::io::ErrorKind;

use weavon_core::shared::{text_from, text_owned, text_words};
use weavon_core::{Context, ProcessRequest, Text};

use super::page_import::{ImportedPage, import_first_page};

/// The most objects that the page of a fragment can use.
const MAX_FRAGMENT_OBJECTS: usize = 20_000;

/// Compiles raw LaTeX and returns the first page, or the reason of the
/// failure.
pub(super) fn compile_page(
    context: &mut Context,
    preamble: &str,
    source: &str,
) -> Result<ImportedPage, String> {
    let pdf = compile_fragment(context, preamble, source)?;
    let limit = usize::try_from(context.limits.max_resource_size).unwrap_or(usize::MAX);
    import_first_page(&pdf, MAX_FRAGMENT_OBJECTS, limit)
        .map_err(|reason| weavon_ast::join_text!("the fragment PDF does not import: ", reason))
}

/// The programs that compile a fragment, in order.
///
/// Restricted to TeX engines that enforce `openin_any=p` / `openout_any=p`
/// file isolation so untrusted document fragments cannot read outside the
/// temporary working directory.
pub const FRAGMENT_ENGINES: [&str; 3] = ["lualatex", "xelatex", "pdflatex"];

/// Compiles raw LaTeX as a standalone document with the first engine that
/// runs, and returns the PDF bytes or the reason of the failure.
fn compile_fragment(
    context: &mut Context,
    preamble: &str,
    source: &str,
) -> Result<Vec<u8>, String> {
    let host = context.host();
    if host.is_sandboxed() {
        return Err("the sandbox does not permit external programs".into());
    }
    let parent: Text = ["TMPDIR", "TEMP", "TMP"]
        .iter()
        .find_map(|name| {
            host.environment_variable(name)
                .filter(|path| !path.is_empty())
        })
        .unwrap_or_else(|| text_from("/tmp"));
    let dir = host
        .create_temporary_directory(&parent, "weavon-fragment")
        .map_err(|error| weavon_ast::join_text!("no temporary directory: ", error))?;
    let mut packages = String::new();
    if source.contains("tikz") || source.contains("pgfplots") || source.contains("\\begin{axis}") {
        packages.push_str("\\usepackage{tikz}\n");
    }
    if source.contains("pgfplots") || source.contains("\\begin{axis}") {
        packages.push_str("\\usepackage{pgfplots}\n\\pgfplotsset{compat=newest}\n");
    }
    // No object streams, so the importer reads each object directly.
    let document = format!(
        "\\ifdefined\\pdfobjcompresslevel\\pdfobjcompresslevel=0\\fi\n\\ifdefined\\pdfvariable\\pdfvariable objcompresslevel=0\\fi\n\\documentclass[preview,border=1pt]{{standalone}}\n{packages}{preamble}\n\\begin{{document}}\n{source}\n\\end{{document}}\n"
    );
    let tex_path: Text = text_owned(weavon_ast::join_text!(dir, "/fragment.tex"));
    let pdf_path: Text = text_owned(weavon_ast::join_text!(dir, "/fragment.pdf"));
    let limit = context.limits.max_resource_size;
    let host = context.host();
    let result = (|| {
        host.write_file(&tex_path, document.as_bytes())
            .map_err(|error| weavon_ast::join_text!("cannot write the fragment: ", error))?;
        let tex_arguments =
            text_words("-no-shell-escape -interaction=nonstopmode -halt-on-error fragment.tex");
        let environment: [(Text, Option<Text>); 3] = [
            (text_from("openin_any"), Some(text_from("p"))),
            (text_from("openout_any"), Some(text_from("p"))),
            (text_from("shell_escape"), Some(text_from("f"))),
        ];
        let mut reasons = Vec::new();
        for program in FRAGMENT_ENGINES {
            let request = ProcessRequest {
                program,
                arguments: &tex_arguments,
                input: &[],
                working_directory: Some(&dir),
                environment: &environment,
                max_stdout_bytes: Some(limit),
                max_stderr_bytes: Some(limit),
            };
            match host.run_process_with(&request) {
                Ok(output) if output.exit_code == 0 => {
                    return host
                        .read_file_limited(&pdf_path, usize::try_from(limit).unwrap_or(usize::MAX))
                        .map_err(|error| {
                            weavon_ast::join_text!(program, " wrote no PDF: ", error)
                        });
                }
                Ok(output) => {
                    let log = String::from_utf8_lossy(&output.stdout);
                    let err_log = String::from_utf8_lossy(&output.stderr);
                    let line = log
                        .lines()
                        .chain(err_log.lines())
                        .find(|line| line.starts_with('!') || line.starts_with("error:"))
                        .unwrap_or("the compilation failed");
                    reasons.push(weavon_ast::join_text!(program, ": ", line));
                    break;
                }
                Err(error) if error.kind() == ErrorKind::NotFound => {
                    reasons.push(weavon_ast::join_text!(program, " is not installed"));
                }
                Err(error) => {
                    let error = error.to_string();
                    reasons.push(format!("{program}: {}", error.trim_end_matches('.')));
                }
            }
        }
        Err(reasons.join("; "))
    })();
    let _ = host.remove_directory(&dir, true);
    result
}
