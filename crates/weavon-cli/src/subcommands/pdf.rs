use weavon::ast::json::JsonWriter;
use weavon::shared::IntoText as _;
use weavon::{Error, Result};
use weavon_cos::Version;

#[cfg(feature = "pdf-edit")]
mod edit;
#[cfg(feature = "pdf-edit")]
mod flags;
#[cfg(feature = "pdf-edit")]
mod font;
#[cfg(feature = "pdf-edit")]
mod forms;
#[cfg(feature = "pdf-edit")]
mod redact;
#[cfg(feature = "pdf-edit")]
mod verify;

#[cfg(not(feature = "pdf-edit"))]
pub(super) const SUMMARY: &str = "Inspect PDF files";
#[cfg(not(feature = "pdf-edit"))]
pub(super) const USAGE: &str = "Usage: weavon pdf info FILE [--expect-sha256 HASH]\nBuild with the pdf-edit feature to edit PDF files.\n";

const MAX_BYTES: usize = 256 << 20;

#[cfg(feature = "pdf-edit")]
pub(super) const SUMMARY: &str = "Inspect and edit PDF files";
#[cfg(feature = "pdf-edit")]
pub(super) const USAGE: &str = "Usage: weavon pdf info FILE [--expect-sha256 HASH]
       weavon pdf rotate FILE DEGREES [--pages LIST]
       weavon pdf crop FILE LEFT BOTTOM RIGHT TOP [--pages LIST]
       weavon pdf set-info FILE KEY TEXT
       weavon pdf extract FILE LIST
       weavon pdf reorder FILE LIST
       weavon pdf merge FILE FILE...
       weavon pdf repair FILE
       weavon pdf forms FILE [--format human|json]
       weavon pdf fill FILE [--set NAME=VALUE]... [--data FILE] [--flatten]
       weavon pdf stamp FILE --text TEXT [--pages LIST] [--position PLACE]
                        [--opacity N] [--size N]
       weavon pdf optimize FILE
       weavon pdf redact FILE [--term TEXT]... [--rect PAGE:LEFT,BOTTOM,RIGHT,TOP]...
       weavon pdf verify-redaction FILE [--term TEXT]...
                        [--rect PAGE:LEFT,BOTTOM,RIGHT,TOP]...

Use page numbers and ranges such as 3,1-2. Rotation sets the clockwise angle.
KEY is Title, Author, Subject, Keywords, Creator or Producer.
PLACE is center, diagonal, header, footer or X,Y.
The --data file holds a JSON object of field names and values.
Each edit checks its result before it writes the file.
Each job accepts up to 256 MiB.

Options of each edit:
  -o, --output OUT        Write to the new file OUT. The default is
                          input.edited.pdf for input.pdf.
      --in-place          Replace the first input, and keep the undo copy
                          input.HASH.undo. --expect-sha256 is necessary.
      --expect-sha256 HASH
                          Stop when HASH is not the SHA-256 of the first input.
  -h, --help              Show this text.\n";

pub(super) fn run(args: &[String], json: crate::JsonMode) -> Result<i32> {
    let json = json == crate::JsonMode::Output;
    #[cfg(feature = "pdf-edit")]
    match args.first().map(String::as_str) {
        None | Some("info") => {}
        Some("forms") => return forms::list(&args[1..], json),
        Some("verify-redaction") => return redact::check(&args[1..]),
        Some(_) => return edit::run(args),
    }
    let [op, file, rest @ ..] = args else {
        return Err(Error::Option(USAGE.into_text()));
    };
    if op != "info" || file.starts_with('-') {
        return Err(Error::Option(USAGE.into_text()));
    }
    let expected = match rest {
        [] => None,
        [key, value] if key == "--expect-sha256" => Some(value.as_str()),
        [arg] if arg.starts_with("--expect-sha256=") => arg.strip_prefix("--expect-sha256="),
        _ => return Err(Error::Option(USAGE.into_text())),
    };
    let bytes = weavon::read_regular_nofollow_file(file.as_ref(), Some(MAX_BYTES))
        .map_err(|e| crate::native::hints::native_io_error(file, &e))?;
    let hash = weavon::shared::sha256_hex(&bytes);
    if expected.is_some_and(|value| !hash.eq_ignore_ascii_case(value)) {
        return Err(Error::App(
            "The SHA-256 digest does not match the file.".into_text(),
        ));
    }
    let version = Version::from_header(&bytes)
        .ok_or_else(|| Error::App("The file has no PDF header.".into_text()))?;
    let pages = weavon_pdf::pdf_page_count(&bytes)?;
    let len = bytes.len();
    let text = if json {
        let mut w = JsonWriter::new();
        w.object(|w| {
            w.field_usize("schema_version", 1)
                .field_str("pdf_version", &version.to_string())
                .field_usize("pages", pages)
                .field_usize("bytes", len)
                .field_str("sha256", &hash);
        });
        w.into_string() + "\n"
    } else {
        format!("PDF {version}\nPages: {pages}\nBytes: {len}\nSHA-256: {hash}\n")
    };
    crate::write_stdout(text.as_bytes())?;
    Ok(0)
}
