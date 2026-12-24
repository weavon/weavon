//! `weavon chunk`: JSON Lines chunks for retrieval (ADR 34 item 6).

use crate::Result;
use weavon::rag::{ChunkOptions, chunk_document, chunks_to_jsonl};

use crate::envelope::Facts;

use super::args::{Arg, Args};
use super::document::{
    LoadOptions, is_stdin, native_context, note_diagnostics, read_bytes, refuse_output_over_input,
    write_regular_output,
};
use super::extract::load_scanned;

const KNOWN: &str = "from max-tokens overlap main-content clean base-url output envelope help";

#[inline(never)]
pub(super) fn run(arguments: &[String]) -> Result<i32> {
    let mut args = Args::new("chunk", KNOWN, arguments);
    let mut load_options = LoadOptions::default();
    let mut chunk_options = ChunkOptions::default();
    let mut input = None;
    let mut output = None;
    let mut overlap_given = false;
    let mut envelope = false;
    while let Some(arg) = args.next_arg() {
        match arg {
            Arg::Option(name, value) => weavon::ast::match_name! { name,
                "-f" | "--from" => load_options.from = Some(args.value(name, value)?),
                "--max-tokens" => chunk_options.max_tokens = args.number(name, value)?,
                "--overlap" => {
                    chunk_options.overlap_tokens = args.number(name, value)?;
                    overlap_given = true;
                },
                "--main-content" => {
                    args.flag(name, value)?;
                    load_options.main_content = true;
                },
                "--clean" => {
                    args.flag(name, value)?;
                    load_options.clean = true;
                },
                "--base-url" => load_options.base_url = Some(args.value(name, value)?),
                "--envelope" => {
                    args.flag(name, value)?;
                    envelope = true;
                },
                "-o" | "--output" => output = Some(args.value(name, value)?),
                _ => return Err(args.unknown(name)),
            },
            Arg::Positional(path) if input.is_none() => input = Some(path),
            Arg::Positional(path) => return Err(args.extra(&path)),
        }
    }
    check_chunk_options("chunk", &chunk_options, overlap_given)?;
    let mut context = native_context();
    let input = input.filter(|path| !is_stdin(Some(path)));
    refuse_output_over_input(input.as_deref().unwrap_or("-"), output.as_deref())?;
    let bytes = read_bytes(input.as_deref(), &mut context)?;
    let name = input.as_deref().unwrap_or_default();
    let mut facts = envelope.then(|| Facts::of_input(&bytes, name));
    let (doc, _) = load_scanned(&bytes, name, &load_options, facts.as_mut(), &mut context)?;
    drop(bytes);
    note_diagnostics(&context);
    let chunks = chunk_document(&doc, &chunk_options, &mut context)?;
    let mut jsonl = chunks_to_jsonl(&chunks);
    if let Some(facts) = facts {
        jsonl = crate::envelope::wrap(&jsonl, &facts.into_meta(), input.as_deref(), true)?;
    }
    write_regular_output(output.as_deref(), jsonl.as_bytes(), "-o takes")?;
    Ok(0)
}

#[cold]
#[inline(never)]
pub(super) fn check_chunk_options(
    command: &str,
    options: &ChunkOptions,
    overlap_given: bool,
) -> Result<()> {
    let ChunkOptions {
        max_tokens,
        overlap_tokens,
        ..
    } = *options;
    if max_tokens == 0 {
        return Err(opt_err!(
            "weavon {}: --max-tokens must be 1 or more.",
            command
        ));
    }
    // The default overlap (64) is at most half of a smaller chunk, so only
    // an explicit --overlap must be less than --max-tokens.
    if overlap_given && overlap_tokens >= max_tokens {
        return Err(opt_err!(
            "weavon {}: --overlap ({}) must be less than --max-tokens ({}).",
            command,
            overlap_tokens,
            max_tokens
        ));
    }
    Ok(())
}
