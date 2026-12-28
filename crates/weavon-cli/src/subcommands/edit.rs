use crate::BoxError;
use crate::Result;
use std::fmt;
use std::path::Path;

pub(super) const SUMMARY: &str = "Edit DOCX, XLSX and PPTX files";
pub(super) fn usage_text() -> &'static str {
    cold!(
        "Usage: weavon edit OPERATION FILE [--FIELD VALUE]... [-o OUT]
       weavon edit FILE --ops SPEC [-o OUT]
       weavon edit undo FILE [--list | --prune HASH | --hash HASH]

DOCX operations:
  replace-text --find TEXT --replace TEXT [--all] [--at bN | --para-id ID | --part PATH]
               [--track-changes --author NAME [--date DATE]]
  comment --text TEXT --author NAME [--date DATE] [--find TEXT] [--at bN | --para-id ID]
  insert-paragraph --text TEXT (--at bN | --para-id ID)
  insert-table-row --table N --after-row N --cell TEXT [--cell TEXT]...
  fill --data FILE [--missing error|keep|empty]
XLSX operations:
  set-cell --at SHEET/A1 --value VALUE [--type text|number|bool|formula|empty]
  replace-text --at SHEET/A1:C9 --find TEXT --replace TEXT [--all]
  insert-row --sheet NAME --row N [--count N]
  delete-row --sheet NAME --row N [--count N]
  chart --at SHEET/A1:C9 --type bar|hbar|line|area|pie|scatter [--title TEXT]
PPTX operations:
  replace-text --find TEXT --replace TEXT (--at pN[/bM] | --slide N --shape ID) [--all]
  insert-slide --slide N --title TEXT [--body TEXT]...
  chart --slide N --spec CHART

Each FIELD is also a key of a JSON operation, for example
{\"op\": \"set-cell\", \"at\": \"Data/B2\", \"value\": 42}. A set-cell VALUE in JSON
number form, such as 42 or -1.5, is a number. Use --type text to keep it as
text. SPEC is a JSON file, or -
for standard input, with one operation or a list of operations. The edit
writes no file when one operation fails. CHART is a chart block in YAML or
JSON. The data of fill is a JSON file or, in SPEC, a JSON object.
With --track-changes, replace-text writes a tracked deletion and insertion.
A comment marks the one match of --find, or the paragraph without --find.
DATE is an ISO 8601 date and time. The default is SOURCE_DATE_EPOCH or now.
Each job accepts up to 256 MiB.

Options:
      --choose ID=CAND    Choose an anchor. Repeat for each question.
      --choices FILE      Read a JSON object mapping question IDs to candidates.
      --analysis-id ID    Require the analysis returned by read --json.
      --request-id ID     Reuse the result of this request on a retry.
      --dry-run           Check the edit without publishing it.
      --json              Print the edit receipt as JSON.
  -q, --quiet             Omit the human receipt.
      --ops SPEC          Apply the operations of SPEC.
  -o, --output OUT        Write to the new file OUT. The default is
                          input.edited.docx for input.docx.
      --in-place          Replace the input, and keep the undo copy
                          input.HASH.undo. --expect-sha256 is necessary.
      --expect-sha256 HASH
                          Stop when HASH is not the SHA-256 of the input.
  -h, --help              Show this text.
"
    )
}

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
        crate::write_stdout(w.into_string().as_bytes())?;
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

pub(super) fn run(args: &[String], mode: crate::JsonMode) -> Result<i32> {
    let json = mode == crate::JsonMode::Output;
    if let Some((command, rest)) = args.split_first()
        && command == "undo"
    {
        return super::publish::undo(&WORDING, rest, json);
    }
    let job = args::parse(args)?;
    let path = Path::new(&job.file);
    let format = ops::Format::of(&job.file)?;
    let (ops, canonical) = ops::parse(&job.spec, format).map_err(|error| crate::opt_err(&error))?;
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
    let source = read(path, MAX_BYTES)?;
    let before = sha256_hex(&source);
    let original = bound.bind(revision(&job.file, &source));
    let report =
        |status: &str, result: &weavon::revision::Revision, changes: &str| -> Result<i32> {
            if json {
                let mut w = JsonWriter::new();
                w.object(|w| {
                    w.field_str("schema", "weavon.edit")
                        .field_str("schema_version", "1.0")
                        .field_str("destination", &name)
                        .field_str("status", status)
                        .field_bool("dry_run", job.dry)
                        .field_raw("revision", &revision_json(result))
                        .field_raw("changes", changes.trim());
                });
                crate::write_stdout(w.into_string().as_bytes())?;
            } else if !job.quiet {
                super::document::note(&format!("{status} {name}"));
            }
            Ok(0)
        };
    if let Some(request) = &request
        && let Some(saved) = request.replay(&before, target, replacing)?
    {
        return report("unchanged", &bound.bind(revision(&name, &saved)), "[]");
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
        return Err(app(cold!("The SHA-256 digest does not match the file.")));
    }
    if job.analysis.is_some_and(|id| id != analysis_id(&original)) {
        return Err(error::stale_address().into());
    }
    let edited = match weavon::edit::execute(&source, &job.file, &ops, &job.answers, &intent)? {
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
        );
    }
    let changed = WORDING.publish(path, &source, edited.bytes.into(), &job.dest, &|saved| {
        package::check(&source, &saved).map_err(app)?;
        if read(path, source.len())? != source {
            return Err(app(cold!("The input file changed during the edit.")));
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
    )
}

fn app(message: impl fmt::Display) -> BoxError {
    crate::app_err(&message.to_string())
}
