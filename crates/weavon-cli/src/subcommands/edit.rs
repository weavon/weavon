use crate::BoxError;
use crate::Result;
use std::borrow::Cow;
use std::fmt;
use std::path::Path;

pub(super) const SUMMARY: &str = "Edit DOCX, XLSX and PPTX files";
pub(super) fn usage_text() -> &'static str {
    cold!(
        "Usage: weavon edit OPERATION FILE [--FIELD VALUE]... [-o OUT]
       weavon edit FILE --ops SPEC [-o OUT]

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

pub(super) fn run(args: &[String]) -> Result<i32> {
    let job = args::parse(args)?;
    let path = Path::new(job.file);
    let format = ops::Format::of(job.file)?;
    let ops = ops::parse(&job.spec, format).map_err(|error| crate::opt_err(&error))?;
    let source = read(path, MAX_BYTES)?;
    if matches!(job.dest, Destination::Replace(_))
        && std::fs::metadata(path)
            .map_err(app)?
            .permissions()
            .readonly()
    {
        return Err(app(say!(
            "{} is read-only. Make it writable to edit it in place.",
            display: path.display()
        )));
    }
    if job
        .expected
        .is_some_and(|hash| !weavon::shared::sha256_hex(&source).eq_ignore_ascii_case(hash))
    {
        return Err(app(cold!("The SHA-256 digest does not match the file.")));
    }
    let id = path.display().to_string();
    let mut bytes = Cow::Borrowed(source.as_slice());
    for (at, op) in ops.iter().enumerate() {
        let edited = ops::apply(op, &bytes, &id).map_err(|error| match ops.len() {
            1 => app(error),
            _ => app(say!("Operation {}: {}", display: at + 1, error)),
        })?;
        bytes = Cow::Owned(edited);
    }
    WORDING.publish(path, &source, bytes, &job.dest, &|saved| {
        package::check(&source, &saved).map_err(app)?;
        if read(path, source.len())? != source {
            return Err(app(cold!("The input file changed during the edit.")));
        }
        Ok(())
    })?;
    Ok(0)
}

fn app(message: impl fmt::Display) -> BoxError {
    crate::app_err(&message.to_string())
}
