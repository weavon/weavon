use crate::Result;
use crate::lists::CollectVec as _;
use std::path::Path;
use weavon::ast::sort::SortCold as _;

use weavon::FormatId;
use weavon_index::{CitationGraph, IndexConfig, Interrupt, Schema, Vault, VaultFile, VaultOptions};

use super::super::args::{Arg, Args};
use super::super::document::{
    check_output_file, first_non_folder, native_context, note, read_bytes,
    refuse_output_over_input, write_regular_output,
};
use super::corpus::{Source, current_index, index_error};
use super::find::{collect_failures, existing_folder, in_folder, note_failed, write_failed_array};

const OWNED_FOLDERS: [&str; 2] = ["docs", "data/s"];
const VAULT_FILES: [&str; 3] = ["index.html", "vault.js", "data/meta.js"];
const NEEDS: &str = "The vault needs";

#[inline(never)]
pub(super) fn vault(arguments: &[String]) -> Result<i32> {
    let mut args = Args::new("build", arguments);
    let (mut dir, mut output, mut options) = (None, None, VaultOptions::default());
    while let Some(arg) = args.next_arg() {
        match arg {
            Arg::Positional(path) if dir.is_none() => dir = Some(path),
            Arg::Positional(path) => return Err(args.extra(path)),
            Arg::Option(name) => weavon::ast::match_name! { name,
                "-t" | "--to" => {
                    let format = args.text()?;
                    if format != "vault" {
                        return Err(opt_err!("weavon build: --to vault writes only a vault, not '{}' too.", format));
                    }
                },
                "--output-dir" => output = Some(args.text()?),
                "--title" => options.title = args.text()?.to_owned(),
                _ => return Err(args.unknown()),
            },
        }
    }
    let dir = existing_folder("build", dir)?;
    let output = output.unwrap_or("vault");
    let target = Path::new(output);
    check_vault_folder(target)?;
    if holds_other_files(target)? {
        return Err(opt_err!(
            "weavon build: {} holds files that are not a vault. Give an empty or new folder with --output-dir.",
            output
        ));
    }
    for name in VAULT_FILES {
        check_output_file(&in_folder(output, name), NEEDS)?;
    }
    let (index, failed) = current_index(Path::new(dir), &IndexConfig::default())?;
    note_failed("build", dir, &failed.failed);
    let vault = Vault::build(&index, &options, &Interrupt::none()).map_err(index_error)?;
    for file in &vault.files {
        check_output_file(&in_folder(output, &file.path), NEEDS)?;
    }
    for file in &vault.files {
        write_regular_output(Some(&in_folder(output, &file.path)), &file.bytes, NEEDS)?;
    }
    remove_old_files(target, &vault.files)?;
    note(&say!(
        "Wrote the vault of {} documents to {}. Open {} in a browser.",
        display: index.len(),
        output,
        in_folder(output, "index.html")
    ));
    Ok(0)
}

fn check_vault_folder(folder: &Path) -> Result<()> {
    if folder.as_os_str().is_empty() {
        return Err(opt_err!("weavon build: --output-dir needs a folder name."));
    }
    for owned in OWNED_FOLDERS {
        if let Some((place, metadata)) = first_non_folder(Some(&folder.join(owned)))? {
            let kind = if metadata.is_symlink() {
                "a symbolic link"
            } else {
                "not a folder"
            };
            return Err(opt_err!(
                "weavon build: --output-dir needs a folder, but {} is {}.",
                display: place.display(),
                kind
            ));
        }
    }
    Ok(())
}

fn holds_other_files(folder: &Path) -> Result<bool> {
    let empty = match std::fs::read_dir(folder) {
        Ok(mut entries) => entries.next().is_none(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => true,
        Err(error) => {
            return Err(crate::io_error(
                &folder.to_string_lossy(),
                "getDirectoryContents",
                &error,
            ));
        }
    };
    Ok(!empty && !is_vault(folder))
}

fn is_vault(folder: &Path) -> bool {
    ["vault.js", "data/meta.js"].into_iter().all(|name| {
        std::fs::symlink_metadata(folder.join(name)).is_ok_and(|metadata| metadata.is_file())
    })
}

fn remove_old_files(folder: &Path, files: &[VaultFile]) -> Result<()> {
    let mut kept = files.iter().map(|file| file.path.as_str()).collect_vec();
    kept.sort_cold();
    for owned in OWNED_FOLDERS {
        let Ok(entries) = std::fs::read_dir(folder.join(owned)) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            let path = entry.path();
            if kept
                .binary_search(&weavon::ast::join_text!(owned, "/", name).as_str())
                .is_err()
                && entry.file_type().is_ok_and(|kind| kind.is_file())
            {
                std::fs::remove_file(&path).map_err(|error| {
                    crate::io_error(&path.to_string_lossy(), "removeFile", &error)
                })?;
            }
        }
    }
    Ok(())
}

#[inline(never)]
pub(super) fn citations(arguments: &[String]) -> Result<i32> {
    let mut args = Args::new("inspect", arguments);
    let (mut dir, mut output, mut dot) = (None, None, false);
    while let Some(arg) = args.next_arg() {
        match arg {
            Arg::Positional(path) if dir.is_none() => dir = Some(path),
            Arg::Positional(path) => return Err(args.extra(path)),
            Arg::Option(name) => weavon::ast::match_name! { name,
                "--citations" => args.flag()?,
                "-t" | "--to" => {
                    let format = args.text()?;
                    dot = match FormatId::from_name(format) {
                        Some(FormatId::Json) => false,
                        _ if format == "dot" => true,
                        _ => {
                            return Err(opt_err!("weavon inspect: --citations writes json or dot, not '{}'.", format));
                        }
                    };
                },
                "-o" | "--output" => output = Some(args.text()?),
                _ => return Err(args.unknown()),
            },
        }
    }
    let dir = existing_folder("inspect", dir)?;
    let (index, folder) = current_index(Path::new(dir), &IndexConfig::default())?;
    note_failed("inspect", dir, &folder.failed);
    let failed = collect_failures(&index, folder.failed);
    let graph = CitationGraph::build(&index, &Interrupt::none()).map_err(index_error)?;
    let mut text = if dot {
        graph.to_dot()
    } else {
        citations_json(dir, &graph, &failed)
    };
    if !text.ends_with('\n') {
        text.push('\n');
    }
    write_regular_output(output, text.as_bytes(), "-o takes")?;
    Ok(0)
}

#[cold]
#[inline(never)]
fn citations_json(dir: &str, graph: &CitationGraph, failed: &[(String, String)]) -> String {
    let complete = failed.is_empty();
    let mut out = weavon::ast::json::JsonWriter::new();
    out.object(|w| {
        w.field_str("schema", "weavon.citations")
            .field_str("schema_version", "1.0")
            .field_bool("complete", complete)
            .field_str("status", if complete { "complete" } else { "incomplete" });
        graph.write_body_fields(w);
        if !complete {
            crate::report::partial(w);
        }
        write_failed_array(w, dir, failed);
    });
    out.into_string()
}

#[inline(never)]
pub(super) fn schema(arguments: &[String]) -> Result<i32> {
    let mut args = Args::new("extract", arguments);
    let (mut input, mut schema, mut output) = (None, None, None);
    while let Some(arg) = args.next_arg() {
        match arg {
            Arg::Positional(path) if input.is_none() => input = Some(path),
            Arg::Positional(path) => return Err(args.extra(path)),
            Arg::Option(name) => weavon::ast::match_name! { name,
                "--schema" => schema = Some(args.text()?),
                "-o" | "--output" => output = Some(args.text()?),
                _ => return Err(args.unknown()),
            },
        }
    }
    let input = input.ok_or_else(|| opt_err!("weavon extract: give a file to read."))?;
    let schema = schema.ok_or_else(|| opt_err!("weavon extract: --schema needs a file."))?;
    refuse_output_over_input(input, output)?;
    refuse_output_over_input(schema, output)?;
    let mut context = native_context();
    let schema_bytes = read_bytes(Some(schema), &mut context)?;
    let schema_text = std::str::from_utf8(&schema_bytes)
        .map_err(|_| opt_err!("weavon extract: {} is not UTF-8 text.", schema))?;
    let fields = Schema::parse(schema_text).map_err(|error| {
        opt_err!(
            "weavon extract: {} is not a schema that weavon reads. {}",
            display: schema,
            error
        )
    })?;
    let bytes = read_bytes(Some(input), &mut context)?;
    let text = Source::read(input, &bytes)?.for_reader()?;
    let found = fields
        .extract(input, &text, &Interrupt::none())
        .map_err(index_error)?;
    let mut json = found.to_json();
    json.push('\n');
    write_regular_output(output, json.as_bytes(), "-o takes")?;
    Ok(0)
}
