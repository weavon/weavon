use crate::BoxError;
use crate::Result;
use std::fmt;
use std::path::Path;

mod args;
mod ops;
mod package;

use super::publish::{Destination, Wording, read};

const WORDING: Wording = Wording {
    error: app,
    not_saved: text_id!("The edited file did not save correctly."),
    undo_not_saved: text_id!("The undo copy did not save correctly."),
    input_changed: text_id!("The input file changed before the replacement."),
    #[cfg(unix)]
    sync_error_names_folder: false,
};

const MAX_BYTES: usize = 256 << 20;

mod request;

use weavon::ast::json::JsonWriter;
use weavon::document_tools::{AnalysisInputs, analysis_id, revision, revision_json};
use weavon::edit::{Ask, Decision};
use weavon::error;
use weavon::shared::sha256_hex;

pub(super) fn default_output(path: &Path) -> std::path::PathBuf {
    let extension = path.extension().unwrap_or_default().to_string_lossy();
    path.with_extension(format!("edited.{extension}"))
}

#[inline(never)]
fn questions(asks: &[Ask], json: bool) -> Result<i32> {
    let mut w = JsonWriter::new();
    w.object(|w| {
        w.field_str("schema", "weavon.edit")
            .field_str("schema_version", "1.0")
            .field_str("status", "ask");
        w.field("questions", |w| {
            w.array(|w| {
                for ask in asks {
                    w.item(|w| {
                        w.object(|w| {
                            w.field_str("id", &ask.id)
                                .field_str("expected_revision", &ask.expected_revision.to_string());
                            w.field("candidates", |w| {
                                w.array(|w| {
                                    for (id, address) in &ask.candidates {
                                        w.item(|w| {
                                            w.object(|w| {
                                                w.field_str("id", id).field_str("address", address);
                                            });
                                        });
                                    }
                                });
                            });
                        });
                    });
                }
            });
        });
    });
    if json {
        crate::write_output(w.into_string().as_bytes())?;
    } else {
        super::document::note(&format!(
            "Choose one anchor per question with --choose ID=CAND. {}",
            w.into_string()
        ));
    }
    Ok(4)
}

#[inline(never)]
pub(super) fn analysis(target: &Path) -> AnalysisInputs {
    let fonts = weavon_pdf::embedded_font_pack_paths(&crate::default_user_data_dir())
        .into_iter()
        .filter_map(|path| {
            read(Path::new(&path), MAX_BYTES)
                .ok()
                .map(|bytes| sha256_hex(&bytes))
        })
        .collect();
    let packs = crate::pack_loader::generations();
    AnalysisInputs {
        fonts,
        packs,
        companions: vec![weavon::WEAVON_VERSION.to_owned()],
        profile: "native".into(),
        destination: target.display().to_string(),
        layout: "office".into(),
    }
}

#[inline(never)]
fn write_edit_receipt(
    flags: (bool, bool, bool),
    name: &str,
    status: &str,
    before: &str,
    result: &weavon::revision::Revision,
    changes: &str,
    calculation: Option<&str>,
) -> Result<i32> {
    let (json, quiet, dry) = flags;
    if json {
        let binary_sha256 = super::check::current_binary_sha256()?;
        let output_sha256 = result.digest.to_string();
        let mut w = JsonWriter::new();
        w.object(|w| {
            w.field_str("schema", "weavon.edit")
                .field_str("schema_version", "1.0")
                .field_str("destination", name)
                .field_str("status", status)
                .field_bool("dry_run", dry)
                .field_str("checker_version", weavon::WEAVON_VERSION)
                .field_str("binary_sha256", &binary_sha256)
                .field_str("input_sha256", before)
                .field_str("output_sha256", &output_sha256)
                .field_raw("revision", &revision_json(result))
                .field_raw("changes", changes.trim());
            if let Some(state) = calculation {
                w.field_str("calculation", state);
            }
        });
        crate::write_output(w.into_string().as_bytes())?;
    } else if !quiet {
        super::document::note(&weavon::ast::join_text!(status, " ", name));
        if calculation == Some("StaleUncomputed") {
            super::document::note(weavon::edit::calculation::STALE);
        }
    }
    Ok(0)
}

fn checkout(args: &[String]) -> Result<i32> {
    let Some((file, rest)) = args.split_first() else {
        return Err(crate::opt_err(super::Subcommand::Edit.usage()));
    };
    let mut at = None;
    let mut output = None;
    for pair in rest.chunks(2) {
        let [flag, value] = pair else {
            return Err(crate::opt_err(super::Subcommand::Edit.usage()));
        };
        match flag.as_str() {
            "--at" if at.is_none() => at = Some(value.as_str()),
            "-o" | "--output" if output.is_none() => output = Some(value.as_str()),
            _ => return Err(crate::opt_err(super::Subcommand::Edit.usage())),
        }
    }
    let path = Path::new(file);
    let source = read(path, MAX_BYTES)?;
    let view = weavon::edit::checkout(file, &source, at, args::MAX_SPEC_BYTES)?;
    if let Some(out) = output.filter(|p| *p != "-") {
        WORDING.publish(
            path,
            &source,
            view.as_bytes().into(),
            &Destination::Copy(out.into()),
            &|_| Ok(()),
        )?;
    } else {
        crate::write_output(view.as_bytes())?;
    }
    Ok(0)
}

#[inline(never)]
pub(super) fn run(args: &[String], mode: crate::JsonMode) -> Result<i32> {
    run_calculated(args, mode, Default::default())
}

pub(super) fn run_calculated(
    args: &[String],
    mode: crate::JsonMode,
    mut calculation: weavon::edit::calculation::Calculation<'_>,
) -> Result<i32> {
    if let Some((command, rest)) = args.split_first()
        && command == "checkout"
    {
        return checkout(rest);
    }
    let json = mode == crate::JsonMode::Output;
    if let Some((command, rest)) = args.split_first()
        && command == "undo"
    {
        return super::publish::undo(&WORDING, rest, json);
    }
    let job = args::parse(args)?;
    let path = Path::new(&job.file);
    let format = ops::Format::of(&job.file)?;
    let mut input = None;
    let (ops, canonical) = if let Some(view) = job.checkout.as_deref() {
        let bytes = read(path, MAX_BYTES)?;
        let ops = weavon::edit::commit_ops(
            &job.file,
            &bytes,
            job.selection.as_deref(),
            view,
            args::MAX_SPEC_BYTES,
        )?;
        input = Some(bytes);
        (ops, job.spec.clone())
    } else {
        ops::parse(&job.spec, format).map_err(|error| crate::opt_err(&error))?
    };
    let target = match &job.dest {
        Destination::Copy(out) => out.as_path(),
        Destination::Replace(_) => path,
        Destination::Private(_) => return Err(error::conflict().into()),
    };
    let replacing = matches!(job.dest, Destination::Replace(_));
    let name = target.to_string_lossy();
    let bound = analysis(target);
    let layout = analysis_id(&bound.bind(revision(&job.file, &[])));
    let intent = sha256_hex(
        format!(
            "{}\0{name}\0{replacing}\0{}\0{canonical}\0{layout}\0{}",
            job.file,
            job.expected.unwrap_or_default().to_ascii_lowercase(),
            job.analysis.unwrap_or_default()
        )
        .as_bytes(),
    );
    let intent = if job.require_calculation {
        sha256_hex(format!("{intent}:recalculate").as_bytes())
    } else {
        intent
    };
    let request = job
        .request
        .filter(|_| !job.dry)
        .map(|id| {
            let mut key = JsonWriter::new();
            key.object(|w| {
                for (k, v) in &job.answers {
                    w.field_str(k, v);
                }
            });
            request::Request::new(
                id,
                sha256_hex(format!("{intent}{}", key.into_string()).as_bytes()),
            )
        })
        .transpose()?;
    let source = match input {
        Some(bytes) => bytes,
        None => read(path, MAX_BYTES)?,
    };
    let before = sha256_hex(&source);
    let original = bound.bind(revision(&job.file, &source));
    let report = |status: &str,
                  result: &weavon::revision::Revision,
                  changes: &str,
                  calculation: Option<&str>|
     -> Result<i32> {
        write_edit_receipt(
            (json, job.quiet, job.dry),
            &name,
            status,
            &before,
            result,
            changes,
            calculation,
        )
    };
    if let Some(request) = &request
        && let Some(saved) = request.replay(&before, target, replacing)?
    {
        return report(
            "unchanged",
            &bound.bind(revision(&name, &saved)),
            "[]",
            None,
        );
    }
    if replacing && path.metadata().map_err(app)?.permissions().readonly() {
        return Err(app(
            say!("{} is read-only. Make it writable to edit it in place.",display:path.display()),
        ));
    }
    if job
        .expected
        .is_some_and(|hash| !before.eq_ignore_ascii_case(hash))
    {
        return Err(error::coded_app(
            "E_ADDRESS_STALE",
            cold!("The SHA-256 digest does not match the file."),
            None,
        )
        .into());
    }
    if job.analysis.is_some_and(|id| id != analysis_id(&original)) {
        return Err(error::stale_address().into());
    }
    if ops.is_empty() && job.checkout.is_some() {
        return report("unchanged", &original, "[]", None);
    }
    calculation.required |= job.require_calculation;
    let edited = match weavon::edit::execute_calculated(
        &source,
        &job.file,
        &ops,
        &job.answers,
        &intent,
        &mut calculation,
    )? {
        Decision::Questions(asks) => return questions(&asks, json),
        Decision::Complete(edited) => edited,
    };
    let result = bound.bind(revision(&name, &edited.bytes));
    let changes = edited.receipt.changes_json();
    if job.dry {
        package::check(&source, &edited.bytes).map_err(app)?;
        return report(
            if edited.bytes == source {
                "unchanged"
            } else {
                "changed"
            },
            &result,
            &changes,
            calculation.status(),
        );
    }
    let changed = WORDING.publish(path, &source, edited.bytes.into(), &job.dest, &|saved| {
        package::check(&source, &saved).map_err(app)?;
        if read(path, source.len())? != source {
            return Err(error::coded_app(
                "E_ADDRESS_STALE",
                cold!("The input file changed during the edit."),
                None,
            )
            .into());
        }
        if analysis(target).bind(revision(&job.file, &source)).analysis != original.analysis {
            return Err(error::stale_address().into());
        }
        if let Some(request) = &request {
            request.reserve(&before, &result.digest.to_string())?;
        }
        Ok(())
    })?;
    if let Some(request) = request {
        request.commit()?;
    }
    report(
        if changed { "changed" } else { "unchanged" },
        &result,
        &changes,
        calculation.status(),
    )
}

#[inline(never)]
fn app_str(message: &str) -> BoxError {
    crate::app_err(message)
}

fn app(message: impl fmt::Display) -> BoxError {
    app_str(&message.to_string())
}
