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

#[inline(never)]
pub(crate) fn run_or_escalate(args: Vec<String>) -> i32 {
    if !crate::termination::install_or_report() {
        return 62;
    }
    let code = run_shallow(&args);
    if !take_large_stack_request() || crate::termination::interrupted() {
        return crate::termination::finish_direct(code);
    }
    crate::run_on_conversion_thread_installed(true, args)
}

fn run_shallow(args: &[String]) -> i32 {
    LARGE_STACK_REQUESTED.set(false);
    MAIN_THREAD_SHALLOW.set(true);
    let _guard = ShallowMainGuard;
    crate::run(args)
}

#[inline(never)]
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

#[inline(never)]
pub(crate) fn read_text_or_fallback(
    builtin: bool,
    format: &str,
    sources: Sources,
    options: &ReaderOptions,
    context: &mut Context,
    fallback: &mut dyn FnMut(&Sources, &mut Context) -> Result<Pandoc>,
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

const FLAGS: &[&str] = &[
    "-f",
    "-r",
    "--from",
    "--read",
    "-t",
    "-w",
    "--to",
    "--write",
    "-o",
    "--output",
    "--compat",
    "--syntax-highlighting",
    "--highlight-style",
    "--wrap",
    "--columns",
    "--id-prefix",
    "--eol",
    "--no-highlight",
    "--ascii",
    "--no-config",
];

const VALUE_FLAG_COUNT: usize = 17;

#[inline(never)]
pub(crate) fn can_run_on_main_thread(program: &str, rest: &[String]) -> bool {
    if rest.is_empty() || program == "pandoc-lua" {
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
            if arg.starts_with('-') {
                let (flag, has_eq) = match arg.split_once('=') {
                    Some((k, _)) => (k, true),
                    None => (arg.as_str(), false),
                };
                match FLAGS.iter().position(|&known| known == flag) {
                    Some(idx) if idx < VALUE_FLAG_COUNT => {
                        expect_value = !has_eq;
                        continue;
                    }
                    Some(_) if !has_eq => continue,
                    _ => return false,
                }
            }
        }
        if arg == "-" || crate::convert::is_http_url(arg) || has_md_file {
            return false;
        }
        let bytes = arg.as_bytes();
        let is_md = (bytes.len() > 3 && bytes[bytes.len() - 3..].eq_ignore_ascii_case(b".md"))
            || (bytes.len() > 9 && bytes[bytes.len() - 9..].eq_ignore_ascii_case(b".markdown"));
        if is_md {
            has_md_file = true;
        } else {
            return false;
        }
    }
    has_md_file && !expect_value
}
