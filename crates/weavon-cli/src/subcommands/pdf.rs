use crate::Result;
#[cfg(feature = "pdf-edit")]
use crate::lists::CollectVec as _;
use weavon::ast::json::JsonWriter;
use weavon_cos::Version;

#[cfg(feature = "pdf-edit")]
mod claims;
#[cfg(feature = "pdf-edit")]
mod edit;
#[cfg(feature = "pdf-edit")]
mod flags;
#[cfg(feature = "pdf-edit")]
mod font;
#[cfg(feature = "pdf-edit")]
mod forms;
#[cfg(feature = "pdf-edit")]
pub(super) mod redact;
#[cfg(feature = "pdf-edit")]
mod sign;
#[cfg(feature = "pdf-edit")]
mod verify;

#[cfg(not(feature = "pdf-edit"))]
pub(super) const SUMMARY: &str = "Inspect PDF files";
#[cfg(not(feature = "pdf-edit"))]
pub(super) fn usage_text() -> &'static str {
    cold!(
        "Usage: weavon pdf info FILE [--expect-sha256 HASH]\nBuild with the pdf-edit feature to edit PDF files.\n"
    )
}

const MAX_BYTES: usize = 256 << 20;

#[cfg(feature = "pdf-edit")]
pub(super) const SUMMARY: &str = "Inspect and edit PDF files";
#[cfg(feature = "pdf-edit")]
pub(super) fn usage_text() -> &'static str {
    cold!(
        "Usage: weavon pdf info FILE [--expect-sha256 HASH]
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
       weavon pdf sign FILE --key KEY [--cert FILE] [--reason TEXT]
                        [--field NAME] [--allow-p256]

Use page numbers and ranges such as 3,1-2. Rotation sets the clockwise angle.
KEY is Title, Author, Subject, Keywords, Creator or Producer.
PLACE is center, diagonal, header, footer or X,Y.
The --data file holds a JSON object of field names and values.
A signature has the PAdES level B-B. KEY is a P-384 or Ed25519 key in a PEM
or DER file. --cert is not necessary when that file also has the certificates.
A P-256 key needs --allow-p256. `weavon check FILE --signatures` checks the
signatures of a file.
Each edit checks its result before it writes the file.
Each job accepts up to 256 MiB.

Options of each edit:
  -o, --output OUT        Write to the new file OUT. The default is
                          input.edited.pdf for input.pdf. The default of sign
                          is input.signed.pdf.
      --in-place          Except for redact, replace the first input and keep
                          the undo copy
                          input.HASH.undo. --expect-sha256 is necessary.
      --expect-sha256 HASH
                          Stop when HASH is not the SHA-256 of the first input.
  -h, --help              Show this text.\n"
    )
}

pub(super) fn run(args: &[String], json: crate::JsonMode) -> Result<i32> {
    let json = json == crate::JsonMode::Output;
    #[cfg(feature = "pdf-edit")]
    match args.first().map(String::as_str) {
        None | Some("info") => {}
        Some("forms") => return forms::list(&args[1..], json),
        Some("verify-redaction") => return redact::check(&args[1..]),
        Some("sign") => return sign::run(&args[1..]),
        Some("redact") => {
            let job = super::redact::job_id()?;
            edit::run(args).map_err(|e| super::redact::private_error(e, json))?;
            return if json {
                super::redact::receipt(&job, "written")
            } else {
                Ok(0)
            };
        }
        Some(_) => return edit::run(args),
    }
    let [op, file, rest @ ..] = args else {
        return Err(crate::opt_err(usage_text()));
    };
    if op != "info" || file.starts_with('-') {
        return Err(crate::opt_err(usage_text()));
    }
    let expected = match rest {
        [] => None,
        [key, value] if key == "--expect-sha256" => Some(value.as_str()),
        [arg] if arg.starts_with("--expect-sha256=") => arg.strip_prefix("--expect-sha256="),
        _ => return Err(crate::opt_err(usage_text())),
    };
    let bytes = weavon::read_regular_nofollow_file(file.as_ref(), Some(MAX_BYTES))
        .map_err(|e| crate::native::hints::native_io_error(file, &e))?;
    let hash = weavon::shared::sha256_hex(&bytes);
    if expected.is_some_and(|value| !hash.eq_ignore_ascii_case(value)) {
        return Err(app_err!("The SHA-256 digest does not match the file."));
    }
    let version =
        Version::from_header(&bytes).ok_or_else(|| app_err!("The file has no PDF header."))?;
    let pages = weavon_pdf::pdf_page_count(&bytes)?;
    let len = bytes.len();
    let info = info_fields(bytes);
    let text = if json {
        let mut w = JsonWriter::new();
        w.object(|w| {
            w.field_usize("schema_version", 1)
                .field_str("pdf_version", &version.to_string())
                .field_usize("pages", pages)
                .field_usize("bytes", len)
                .field_str("sha256", &hash);
            if !info.is_empty() {
                w.field("info", |w| {
                    w.object(|w| {
                        for (key, value) in &info {
                            w.field_str(key, value);
                        }
                    });
                });
            }
        });
        w.into_string() + "\n"
    } else {
        let mut text = say!(
            "PDF {}\nPages: {}\nBytes: {}\nSHA-256: {}\n",
            display: version,
            pages,
            len,
            hash
        );
        for (key, value) in &info {
            text.push_str(&format!("{key}: {value}\n"));
        }
        text
    };
    crate::write_stdout(text.as_bytes())?;
    Ok(0)
}

/// Returns the text fields of the document information dictionary.
#[cfg(feature = "pdf-edit")]
fn info_fields(bytes: Vec<u8>) -> Vec<(&'static str, String)> {
    use weavon_cos::{CosDoc, Object};
    let source = weavon::byte_source::SliceSource(bytes);
    let Ok(doc) = CosDoc::open(&source, edit::limits(false)) else {
        return Vec::new();
    };
    let Some(info) = doc.info().and_then(|info| doc.get_object(info).ok()) else {
        return Vec::new();
    };
    let Some(dict) = info.as_object().and_then(Object::as_dict) else {
        return Vec::new();
    };
    [
        "Title", "Author", "Subject", "Keywords", "Creator", "Producer",
    ]
    .into_iter()
    .filter_map(|key| {
        let value = doc.resolve(dict.get(key.as_bytes())?).ok()?;
        let Some(Object::String(text)) = value.as_object() else {
            return None;
        };
        let text: String = text
            .to_text()
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        let text = text.trim();
        (!text.is_empty()).then(|| (key, text.to_owned()))
    })
    .collect_vec()
}

#[cfg(not(feature = "pdf-edit"))]
fn info_fields(_: Vec<u8>) -> Vec<(&'static str, String)> {
    Vec::new()
}
