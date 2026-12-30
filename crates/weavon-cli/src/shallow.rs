use std::cell::Cell;

use weavon::ast::Pandoc;
use weavon::{Context, Error, FormatId, ReaderOptions, Sources};

use crate::Result;
use crate::settings::Settings;

pub(crate) const MAX_SHALLOW_DEPTH: usize = 128;

thread_local! {
    static MAIN_THREAD_SHALLOW: Cell<bool> = const { Cell::new(false) };
    static LARGE_STACK_REQUESTED: Cell<bool> = const { Cell::new(false) };
}

pub(crate) fn in_shallow_main_thread() -> bool {
    MAIN_THREAD_SHALLOW.get()
}

pub(crate) fn request_large_stack() {
    LARGE_STACK_REQUESTED.set(true);
}

pub(crate) fn large_stack_requested() -> bool {
    LARGE_STACK_REQUESTED.get()
}

pub(crate) fn take_large_stack_request() -> bool {
    LARGE_STACK_REQUESTED.replace(false)
}

struct ShallowMainGuard;

impl Drop for ShallowMainGuard {
    fn drop(&mut self) {
        MAIN_THREAD_SHALLOW.set(false);
    }
}

pub(crate) fn run_shallow(work: impl FnOnce() -> i32) -> i32 {
    LARGE_STACK_REQUESTED.set(false);
    MAIN_THREAD_SHALLOW.set(true);
    let _guard = ShallowMainGuard;
    work()
}

pub(crate) fn check_formats(
    from_name: &str,
    to_name: &str,
    standalone: bool,
    settings: &Settings,
    builtin_reader: bool,
    inputs: &[String],
) -> Result<()> {
    if !in_shallow_main_thread() {
        return Ok(());
    }
    let ok = matches!(
        FormatId::from_name(from_name),
        Some(
            FormatId::Markdown
                | FormatId::MarkdownStrict
                | FormatId::MarkdownPhpextra
                | FormatId::MarkdownMmd
        )
    ) && matches!(
        FormatId::from_name(to_name),
        Some(FormatId::Html | FormatId::Html5 | FormatId::Html4)
    ) && !standalone
        && settings.filters.is_empty()
        && !settings.sandbox
        && settings.extract_media.is_none()
        && !settings.embed_resources
        && builtin_reader
        && inputs.len() == 1
        && inputs[0] != "-"
        && !crate::convert::is_http_url(&inputs[0]);
    if !ok {
        request_large_stack();
        return Err(Error::Cancelled.into());
    }
    Ok(())
}

pub(crate) fn read_text_or_fallback(
    builtin: bool,
    format: &str,
    sources: Sources,
    options: &ReaderOptions,
    context: &mut Context,
    fallback: impl FnOnce(&Sources, &mut Context) -> Result<Pandoc>,
) -> Result<Pandoc> {
    let fill_source_map = context.compat_mode().is_native() && context.source_map().is_empty();
    let result = if builtin
        && in_shallow_main_thread()
        && let Some(shallow) = weavon::formats::read_markdown_shallow(
            format,
            &sources,
            options,
            context,
            MAX_SHALLOW_DEPTH,
        ) {
        match shallow {
            Ok(Some(doc)) => Ok(doc),
            Ok(None) => {
                request_large_stack();
                Err(Error::Cancelled.into())
            }
            Err(err) => Err(err.into()),
        }
    } else {
        fallback(&sources, context)
    };
    if fill_source_map && !large_stack_requested() {
        *context.source_map_mut() = weavon::SourceMap::from_owned_sources(sources);
    }
    result
}

pub(crate) fn can_run_on_main_thread(program: &str, rest: &[String]) -> bool {
    if !matches!(program, "weavon" | "pandoc") || rest.is_empty() {
        return false;
    }
    let mut has_md_file = false;
    let mut expect_value = false;
    let mut after_sep = false;
    for arg in rest {
        if expect_value {
            expect_value = false;
            continue;
        }
        if !after_sep {
            if arg == "--" {
                after_sep = true;
                continue;
            }
            if arg == "-" {
                return false;
            }
            if arg.starts_with('-') {
                let flag = arg.split_once('=').map_or(arg.as_str(), |(k, _)| k);
                if matches!(
                    flag,
                    "-F" | "--filter"
                        | "-L"
                        | "--lua-filter"
                        | "--pdf-engine"
                        | "--watch"
                        | "--output-dir"
                        | "--extract-media"
                        | "--embed-resources"
                        | "--self-contained"
                        | "-s"
                        | "--standalone"
                        | "-d"
                        | "--defaults"
                        | "--template"
                        | "--sandbox"
                        | "--max-memory"
                        | "--config"
                        | "--profile"
                        | "--json"
                        | "--print-config"
                        | "--diagnostics"
                ) {
                    return false;
                }
                if !arg.contains('=')
                    && matches!(
                        flag,
                        "-f" | "-r"
                            | "--from"
                            | "--read"
                            | "-t"
                            | "-w"
                            | "--to"
                            | "--write"
                            | "-o"
                            | "--output"
                            | "--compat"
                            | "--syntax-highlighting"
                            | "--highlight-style"
                            | "--wrap"
                            | "--columns"
                            | "--id-prefix"
                            | "--data-dir"
                            | "--abbreviations"
                            | "--eol"
                            | "--log"
                            | "--tab-stop"
                            | "--shift-heading-level-by"
                    )
                {
                    expect_value = true;
                }
                continue;
            }
            if matches!(
                arg.as_str(),
                "server"
                    | "watch"
                    | "build"
                    | "check"
                    | "merge"
                    | "lua"
                    | "mcp"
                    | "companion"
                    | "index"
                    | "grep"
                    | "find"
                    | "read"
                    | "extract"
                    | "redact"
                    | "diff"
                    | "lint"
                    | "fmt"
                    | "audit"
                    | "chunk"
                    | "inspect"
                    | "verify"
                    | "help"
                    | "version"
                    | "licenses"
                    | "licences"
                    | "selftest"
                    | "convert"
            ) {
                return false;
            }
        }
        if arg == "-" || crate::convert::is_http_url(arg) {
            return false;
        }
        let lower = arg.to_ascii_lowercase();
        if !has_md_file && (lower.ends_with(".md") || lower.ends_with(".markdown")) {
            has_md_file = true;
        } else {
            return false;
        }
    }
    has_md_file
}
