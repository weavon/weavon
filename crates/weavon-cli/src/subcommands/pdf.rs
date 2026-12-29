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

const MAX_BYTES: usize = 256 << 20;

pub(super) fn run(args: &[String], json: crate::JsonMode) -> Result<i32> {
    let json = json == crate::JsonMode::Output;
    #[cfg(feature = "pdf-edit")]
    if args.first().is_some_and(|arg| arg == "fill")
        && args
            .iter()
            .any(|arg| arg == "--dry-run" || arg == "--data" || arg.starts_with("--data="))
        && !args.iter().any(|arg| {
            matches!(
                arg.split('=').next().unwrap_or_default(),
                "--set" | "--in-place" | "--expect-sha256" | "--flatten"
            )
        })
    {
        return super::fill::run(&args[1..]);
    }
    if args.first().is_some_and(|arg| arg == "remedy") {
        return super::fill::remedy(&args[1..]);
    }
    #[cfg(feature = "pdf-edit")]
    match args.first().map(String::as_str) {
        None | Some("info") => {}
        Some("forms") => return forms::list(&args[1..], json),
        Some("verify-redaction") => return redact::check(&args[1..]),
        Some("redact") => {
            let job = super::redact::job_id()?;
            edit::run(args).map_err(|e| super::redact::private_error(e, json))?;
            return if json {
                super::redact::receipt(&job, "written")
            } else {
                Ok(0)
            };
        }
        Some(action) => {
            let status = if action == "sign" {
                sign::run(&args[1..])?
            } else {
                edit::run(args)?
            };
            if json {
                let receipt = super::topic(&weavon_data::concat2("receipt pdf ", action));
                crate::write_output(receipt.as_bytes())?;
            }
            return Ok(status);
        }
    }
    let [op, file, rest @ ..] = args else {
        return Err(crate::opt_err(super::Subcommand::Pdf.usage()));
    };
    if op != "info" || file.starts_with('-') {
        return Err(crate::opt_err(super::Subcommand::Pdf.usage()));
    }
    let expected = match rest {
        [] => None,
        [key, value] if key == "--expect-sha256" => Some(value.as_str()),
        [arg] if arg.starts_with("--expect-sha256=") => arg.strip_prefix("--expect-sha256="),
        _ => return Err(crate::opt_err(super::Subcommand::Pdf.usage())),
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
    crate::write_output(text.as_bytes())?;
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
