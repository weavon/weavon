use crate::Result;
use std::path::Path;

#[cfg(feature = "office-edit")]
use weavon::FormatId;
use weavon::ast::SortCold as _;
use weavon::ast::json::JsonWriter;
use weavon::locator::parse_locator;
use weavon_index::{
    BlockKind, BudgetedRead, CorpusIndex, IndexConfig, IndexError, Interrupt, OmissionKind, Query,
    QueryMode, SearchHit, UpdateStats, address, read_within,
};

use super::super::args::{Arg, Args};
use super::super::document::{native_context, note, read_bytes};
use super::corpus::{Folder, Source, current_index, index_error, store};

const DEFAULT_HITS: usize = 20;

#[inline(never)]
pub(super) fn existing_folder<'a>(command: &str, dir: Option<&'a str>) -> Result<&'a str> {
    let dir = dir.unwrap_or(".");
    if Path::new(dir).is_dir() {
        Ok(dir)
    } else {
        Err(opt_err!("weavon {}: {} is not a folder.", command, dir))
    }
}

pub(super) fn in_folder(dir: &str, path: &str) -> String {
    match dir.trim_end_matches(std::path::is_separator) {
        "." => path.to_owned(),
        _ if Path::new(dir).parent().is_none() => weavon_data::concat2(dir, path),
        dir => weavon_data::concat3(dir, "/", path),
    }
}

#[inline(never)]
pub(super) fn note_failed(command: &str, dir: &str, failed: &[(String, String)]) {
    for (path, cause) in failed {
        note(&say!(
            "weavon {}: {} gave no text. {}",
            command,
            in_folder(dir, path),
            cause
        ));
    }
}

fn json_line(write: impl FnOnce(&mut JsonWriter)) -> String {
    let mut w = JsonWriter::new();
    w.object(write);
    let mut text = w.into_string();
    text.push('\n');
    text
}

#[inline(never)]
pub(super) fn index(arguments: &[String]) -> Result<i32> {
    let mut args = Args::new("index", arguments);
    let (mut dir, mut rebuild, mut json) = (None, false, false);
    while let Some(arg) = args.next_arg() {
        match arg {
            Arg::Positional(path) if dir.is_none() => dir = Some(path),
            Arg::Positional(path) => return Err(args.extra(path)),
            Arg::Option(name) => {
                let flag = match name {
                    "--rebuild" => &mut rebuild,
                    "--json" => &mut json,
                    _ => return Err(args.unknown()),
                };
                args.flag()?;
                *flag = true;
            }
        }
    }
    let dir = existing_folder("index", dir)?;
    let root = Path::new(dir);
    let (store, config, none) = (store(root), IndexConfig::default(), Interrupt::none());
    let mut folder = Folder::new(root);
    let mut stats = if rebuild {
        store.rebuild(&mut folder, &config, &none)
    } else {
        store.update(&mut folder, &config, &none)
    };
    if let Err(error) = &stats
        && unreadable_index(error)
    {
        note(&say!(
            "weavon index: the index in {} is not valid, so weavon index builds it again. {}",
            display: in_folder(dir, ".weavon/index"),
            error
        ));
        folder = Folder::new(root);
        stats = store.rebuild(&mut folder, &config, &none);
    }
    let stats = stats.map_err(index_error)?;
    folder.failed.sort_cold();
    note_failed("index", dir, &folder.failed);
    let report = if json {
        index_json(dir, &stats, &folder.failed)
    } else {
        index_text(dir, &stats, folder.failed.len())
    };
    crate::write_output(report.as_bytes())?;
    Ok(0)
}

fn unreadable_index(error: &IndexError) -> bool {
    matches!(
        error,
        IndexError::NotAnIndex
            | IndexError::UnsupportedVersion(_)
            | IndexError::UnsupportedFlags(_)
            | IndexError::ChecksumMismatch
            | IndexError::Corrupt { .. }
            | IndexError::SegmenterMismatch { .. }
            | IndexError::TokenLimitMismatch { .. }
    )
}

fn documents(stats: &UpdateStats) -> u32 {
    stats.added + stats.updated + stats.unchanged
}

#[inline(never)]
fn index_text(dir: &str, stats: &UpdateStats, failed: usize) -> String {
    let mut text = say!(
        "The index of {} has {} documents. {} added, {} changed, {} removed, {} unchanged.\n",
        display: dir,
        documents(stats),
        stats.added,
        stats.updated,
        stats.removed,
        stats.unchanged
    );
    if failed > 0 {
        text.push_str(&say!("{} files could not be read in full.\n", display: failed));
    }
    text
}

#[inline(never)]
pub(super) fn collect_failures(
    index: &CorpusIndex,
    mut failed: Vec<(String, String)>,
) -> Vec<(String, String)> {
    for doc in index.documents() {
        if doc.format().is_empty() && !failed.iter().any(|(path, _)| path == doc.path()) {
            failed.push((
                doc.path().to_owned(),
                cold!("The document could not be read in full.").to_owned(),
            ));
        }
    }
    failed.sort_cold();
    failed
}

#[inline(never)]
pub(super) fn write_failed_array(w: &mut JsonWriter, dir: &str, failed: &[(String, String)]) {
    w.field("failed", |w| {
        w.array(|w| {
            for (path, cause) in failed {
                w.item(|w| {
                    w.object(|w| {
                        w.field_str("path", &in_folder(dir, path))
                            .field_str("error", cause);
                    });
                });
            }
        });
    });
}

#[inline(never)]
fn index_json(dir: &str, stats: &UpdateStats, failed: &[(String, String)]) -> String {
    json_line(|w| {
        let complete = failed.is_empty();
        w.field_str("schema", "weavon.index")
            .field_str("schema_version", "1.0")
            .field_bool("complete", complete)
            .field_str("status", if complete { "complete" } else { "incomplete" })
            .field_str("folder", dir)
            .field_str("index", &in_folder(dir, ".weavon/index"))
            .field_u64("documents", u64::from(documents(stats)))
            .field_u64("added", u64::from(stats.added))
            .field_u64("changed", u64::from(stats.updated))
            .field_u64("removed", u64::from(stats.removed))
            .field_u64("unchanged", u64::from(stats.unchanged));
        if !complete {
            crate::report::partial(w);
        }
        write_failed_array(w, dir, failed);
    })
}

struct GrepOptions<'a> {
    query: &'a str,
    dir: Option<&'a str>,
    stored: bool,
    literal: bool,
    kind: Option<BlockKind>,
    mode: QueryMode,
    limit: usize,
    json: bool,
}

#[inline(never)]
fn grep_options(arguments: &[String]) -> Result<GrepOptions<'_>> {
    let mut args = Args::new("grep", arguments);
    let mut options = GrepOptions {
        query: "",
        dir: None,
        stored: false,
        literal: false,
        kind: None,
        mode: QueryMode::All,
        limit: DEFAULT_HITS,
        json: false,
    };
    let mut query = None;
    while let Some(arg) = args.next_arg() {
        match arg {
            Arg::Positional(words) if query.is_none() => query = Some(words),
            Arg::Positional(path) if options.dir.is_none() => options.dir = Some(path),
            Arg::Positional(path) => return Err(args.extra(path)),
            Arg::Option(name) => weavon::ast::match_name! { name,
                "--kind" => options.kind = Some(block_kind(args.text()?)?),
                "--limit" => options.limit = args.number()?,
                "--literal" => {
                    args.flag()?;
                    options.literal=true;
                },
                "--index" => {
                    args.flag()?;
                    options.stored = true;
                },
                "--any" => {
                    args.flag()?;
                    options.mode = QueryMode::Any;
                },
                "--json" => {
                    args.flag()?;
                    options.json = true;
                },
                "-i" | "--ignore-case" => args.flag()?,
                _ => return Err(args.unknown()),
            },
        }
    }
    options.query = query
        .filter(|query| !query.trim().is_empty())
        .ok_or_else(|| opt_err!("weavon grep: give the words to find."))?;
    Ok(options)
}

fn block_kind(name: &str) -> Result<BlockKind> {
    weavon::ast::match_name! { name,
        "title" => Ok(BlockKind::Title),
        "heading" => Ok(BlockKind::Heading),
        "body" => Ok(BlockKind::Body),
        _ => Err(opt_err!("weavon grep: --kind takes title, heading or body, not '{}'.", name)),
    }
}

fn kind_name(kind: BlockKind) -> &'static str {
    match kind {
        BlockKind::Title => "title",
        BlockKind::Heading => "heading",
        BlockKind::Body => "body",
    }
}

#[inline(never)]
pub(super) fn grep(arguments: &[String]) -> Result<i32> {
    let options = grep_options(arguments)?;
    let dir = options.dir.unwrap_or(".");
    let root = Path::new(dir);
    let (config, none) = (IndexConfig::default(), Interrupt::none());
    if !root
        .try_exists()
        .map_err(|e| crate::io_error(dir, "readFile", &e))?
    {
        return Err(io_err!("The search input does not exist."));
    }
    let mut failed = Vec::new();
    let index = if options.stored {
        super::corpus::open_index(root, &config)
            .map_err(index_error)?
            .ok_or_else(|| {
                opt_err!(
                    "weavon grep: {} has no index. Run weavon index {} first.",
                    dir,
                    dir
                )
            })?
    } else {
        let (index, folder) = current_index(root, &config)?;
        note_failed("grep", dir, &folder.failed);
        failed = folder.failed;
        index
    };
    let failed = collect_failures(&index, failed);
    let incomplete = !failed.is_empty();
    let dir = if root.is_file() {
        root.parent()
            .and_then(Path::to_str)
            .filter(|p| !p.is_empty())
            .unwrap_or(".")
    } else {
        dir
    };
    let query = Query {
        mode: options.mode,
        limit: options.limit,
        kind: options.kind,
        ..Query::new(options.query)
    };
    let hits = if options.literal {
        if options.mode != QueryMode::All {
            return Err(opt_err!("Use --literal without --any."));
        }
        let mut hits = Vec::new();
        for doc in index.documents() {
            if hits.len() == query.limit {
                break;
            }
            let title = (BlockKind::Title, "", doc.title(), None);
            for (kind, part, text, source_span) in doc.blocks().chain([title]) {
                if query.kind.is_some_and(|k| k != kind) {
                    continue;
                }
                let Some(start) = text.find(query.text) else {
                    continue;
                };
                let left = text[..start]
                    .char_indices()
                    .rev()
                    .nth(59)
                    .map_or(0, |(at, _)| at);
                let right = text[left..]
                    .char_indices()
                    .nth(200)
                    .map_or(text.len(), |(n, _)| n + left);
                let snippet = text[left..right].to_owned();
                let highlight = start - left..(start + query.text.len()).min(right) - left;
                hits.push(SearchHit {
                    path: doc.path(),
                    score: 1.,
                    phrase: true,
                    locator: (!part.is_empty()).then_some(part),
                    kind,
                    source_span,
                    snippet,
                    highlights: std::iter::once(highlight).collect(),
                });
                break;
            }
        }
        hits
    } else {
        index.search(&query, &none).map_err(index_error)?
    };
    let report = if options.json {
        grep_json(dir, options.query, &hits, &failed)
    } else {
        grep_text(dir, &hits)
    };
    crate::write_output(report.as_bytes())?;
    use super::super::Predicate;
    Ok(if incomplete {
        Predicate::Incomplete
    } else {
        Predicate::completed(hits.is_empty())
    }
    .status())
}

fn hit_address(dir: &str, hit: &SearchHit<'_>) -> String {
    let path = in_folder(dir, hit.path);
    match hit.locator {
        Some(part) => address(&path, part),
        None => path,
    }
}

#[inline(never)]
fn grep_text(dir: &str, hits: &[SearchHit<'_>]) -> String {
    let mut text = String::new();
    for hit in hits {
        text.push_str(&hit_address(dir, hit));
        text.push('\t');
        for (n, word) in hit.snippet.split_whitespace().enumerate() {
            if n > 0 {
                text.push(' ');
            }
            text.push_str(word);
        }
        text.push('\n');
    }
    text
}

/// Returns a score with 4 decimals, so that the JSON shows no digits of the
/// `f32` to `f64` conversion.
fn score(hit: &SearchHit<'_>) -> f64 {
    (f64::from(hit.score) * 1e4).round() / 1e4
}

#[inline(never)]
fn grep_json(
    dir: &str,
    query: &str,
    hits: &[SearchHit<'_>],
    failed: &[(String, String)],
) -> String {
    let complete = failed.is_empty();
    json_line(|w| {
        w.field_str("schema", "weavon.grep")
            .field_str("schema_version", "1.0")
            .field_bool("complete", complete)
            .field_str("status", if complete { "complete" } else { "incomplete" })
            .field_str("query", query)
            .field("hits", |w| {
                w.array(|w| {
                    for hit in hits {
                        w.item(|w| {
                            w.object(|w| {
                                w.field_str("address", &hit_address(dir, hit))
                                    .field_str("path", &in_folder(dir, hit.path));
                                if let Some(part) = hit.locator {
                                    w.field_str("part", part);
                                }
                                w.field_str("kind", kind_name(hit.kind))
                                    .field_f64("score", score(hit))
                                    .field_bool("phrase", hit.phrase)
                                    .field_str("text", &hit.snippet);
                            });
                        });
                    }
                });
            });
        if !complete {
            crate::report::partial(w);
        }
        write_failed_array(w, dir, failed);
    })
}

#[inline(never)]
pub(super) fn read(arguments: &[String]) -> Result<i32> {
    let mut args = Args::new("read", arguments);
    let mut destination = None;
    let (mut input, mut max_tokens, mut json, mut at) = (None, None, false, None);
    while let Some(arg) = args.next_arg() {
        match arg {
            Arg::Positional(path) if input.is_none() => input = Some(path),
            Arg::Positional(path) => return Err(args.extra(path)),
            Arg::Option(name) => match name {
                "--destination" if destination.is_none() => destination = Some(args.text()?),
                "--at" if at.is_none() => at = Some(args.text()?),
                "--max-tokens" => max_tokens = Some(args.number()?),
                "--json" => {
                    args.flag()?;
                    json = true;
                }
                _ => return Err(args.unknown()),
            },
        }
    }
    let input = input.ok_or_else(|| opt_err!("weavon read: give a file to read."))?;
    if max_tokens == Some(0) {
        return Err(opt_err!("weavon read: --max-tokens must be 1 or more."));
    }
    let (path, part) = parse_locator(input, at)
        .map_err(|error| weavon::error::unresolved(input, &error.to_string()))?;
    let bytes = read_bytes(Some(&path), &mut native_context())?;
    let source = Source::read(&path, &bytes)?;
    let coverage = match &part {
        Some(weavon::locator::Part::Page { page } | weavon::locator::Part::Block { page, .. }) => {
            source.coverage.for_selected_page(page.get())
        }
        _ => source.coverage.clone(),
    };
    let text = match &part {
        Some(part) => source.select(&path, part)?,
        None => {
            let mut text = source.for_reader()?;
            let first = text.blocks.first();
            if first.is_some_and(|first| first.text == text.title) {
                text.title.clear();
            }
            text
        }
    };
    let empty_source = text.blocks.is_empty() && text.title.is_empty();
    let read = read_within(
        &path,
        &text,
        max_tokens.unwrap_or(usize::MAX),
        &weavon::rag::upper_token_estimate,
        &Interrupt::none(),
    )
    .map_err(index_error)?;
    if let Some(max_tokens) = max_tokens
        && read.text.is_empty()
        && !read.is_complete()
    {
        note(&say!(
            "weavon read: {} tokens hold no part of {}. Give a larger --max-tokens.",
            display: max_tokens,
            input
        ));
    }
    let report = if json {
        let mut cx = native_context();
        let doc = weavon::document_tools::AddressedDocument::read(
            &bytes,
            Some(&path),
            None,
            false,
            false,
            &mut cx,
        )?;
        let completeness = read.completeness(
            empty_source,
            coverage.has_missing(),
            coverage.has_intentional_omission(),
        );
        let complete = completeness.is_complete();
        let editable = if complete {
            Some(
                doc.editable_text_checked(part.as_ref(), &cx)
                    .map_err(|error| match error {
                        weavon::document_tools::SelectionError::Ambiguous(reason) => {
                            weavon::error::ambiguous(input, &reason)
                        }
                        weavon::document_tools::SelectionError::Address(reason) => {
                            weavon::error::unresolved(input, &reason)
                        }
                        weavon::document_tools::SelectionError::Write(error) => error,
                        _ => {
                            weavon::error::unresolved(input, "The address did not match one part.")
                        }
                    })?,
            )
        } else {
            None
        };
        let address = part
            .as_ref()
            .and_then(|p| weavon::locator::Locator::new(&path, p.clone()).ok())
            .map(|loc| loc.to_string());
        let revision = doc.revision().clone();
        #[cfg(feature = "office-edit")]
        let revision = if matches!(
            Path::new(&path)
                .extension()
                .and_then(|s| s.to_str())
                .and_then(|s| FormatId::from_name(&s.to_ascii_lowercase())),
            Some(FormatId::Docx | FormatId::Pptx | FormatId::Xlsx)
        ) {
            let target = destination.map_or_else(
                || super::super::edit::default_output(Path::new(&path)),
                std::path::PathBuf::from,
            );
            super::super::edit::analysis(&target).bind(revision)
        } else {
            revision
        };
        read_json(
            address.as_deref().unwrap_or(input),
            max_tokens,
            &read,
            completeness,
            &coverage,
            editable.as_deref(),
            &revision,
        )
    } else if read.text.is_empty() || read.text.ends_with('\n') {
        read.text
    } else {
        read.text + "\n"
    };
    crate::write_output(report.as_bytes())?;
    Ok(0)
}

fn omission_name(kind: OmissionKind) -> &'static str {
    match kind {
        OmissionKind::Title => "title",
        OmissionKind::Blocks => "blocks",
        OmissionKind::Rest => "rest",
        OmissionKind::Rows => "rows",
    }
}

#[inline(never)]
fn read_json(
    input: &str,
    max_tokens: Option<usize>,
    read: &BudgetedRead,
    completeness: weavon_index::ReadCompleteness,
    coverage: &super::super::document::ExtractionCoverage,
    editable: Option<&str>,
    revision: &weavon::revision::Revision,
) -> String {
    json_line(|w| {
        w.field_str("schema", "weavon.read")
            .field_str("schema_version", "1.0")
            .field_str("address", input)
            .field_str("text", &read.text)
            .field_opt_str("editable_text", editable)
            .field_raw("revision", &weavon::document_tools::revision_json(revision))
            .field_usize("tokens", read.tokens);
        if let Some(max_tokens) = max_tokens {
            w.field_usize("max_tokens", max_tokens);
        }
        let complete = completeness.is_complete();
        coverage.write_json_fields(w, complete, completeness.as_str());
        w.field_str("status", if complete { "complete" } else { "incomplete" })
            .field("omitted", |w| {
                w.array(|w| {
                    for omission in &read.omissions {
                        w.item(|w| {
                            w.object(|w| {
                                w.field_str("kind", omission_name(omission.kind))
                                    .field_usize("count", omission.count)
                                    .field_str("address", &omission.retry);
                            });
                        });
                    }
                });
            });
    })
}
