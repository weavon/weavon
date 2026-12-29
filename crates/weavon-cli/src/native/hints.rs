//! "Did you mean?" hints for unknown names in native mode (ADR 34 item 4).
//!
//! Compat mode never calls these functions, so its messages stay equal to
//! <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.

use crate::lists::CollectVec as _;
use std::path::Path;
use weavon::ast::SortCold as _;
use weavon::ast::slicing::SliceExt as _;
use weavon::shared::IntoText;

use weavon::{CompatMode, Error, did_you_mean, formats, supported_extensions_for_mode};

use crate::info::{input_formats, output_formats};
use crate::opts::OPTIONS;

use super::native_options;

/// Suggests a close native subcommand name for a mistyped word.
pub fn subcommand_hint(typed: &str) -> Option<&'static str> {
    if typed.len() > 16 || !typed.is_ascii() {
        return None;
    }
    let typed = typed.to_ascii_lowercase();
    let candidates = crate::subcommands::enabled_words().filter(|name| {
        if *name == typed {
            return false;
        }
        let mut counts = [0u8; 256];
        for b in name.bytes() {
            counts[usize::from(b)] += 1;
        }
        let mut shared = 0;
        for b in typed.bytes() {
            let n = &mut counts[usize::from(b)];
            if *n != 0 {
                *n -= 1;
                shared += 1;
            }
        }
        2 * shared >= typed.len().max(name.len())
    });
    weavon::host::command_hint(&typed, candidates)
}

/// Looks in the parent directory of `path` for an existing entry whose name
/// is close to the missing file name. The hint keeps the folder as the user
/// typed it.
pub fn nearby_file_hint(path: &str) -> Option<String> {
    let p = Path::new(path);
    let target = p.file_name()?.to_str()?;
    let parent = p
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut entries: Vec<String> = std::fs::read_dir(parent)
        .ok()?
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().into_string().ok())
        .collect_vec();
    entries.sort_cold();
    let near = did_you_mean(target, entries.iter().map(String::as_str))?;
    let (folder, _) = path.rsplit_once(target)?;
    Some(weavon_data::concat2(folder, near))
}

/// Formats an I/O error for native mode (and native subcommands) cleanly
/// without Haskell `withBinaryFile` wording, adding a near-filename hint when
/// an entry with a similar name exists in the same folder.
pub fn native_io_error(path: &str, error: &std::io::Error) -> Error {
    use std::io::ErrorKind;
    let msg = match error.kind() {
        ErrorKind::NotFound => {
            let hint = nearby_file_hint(path)
                .map_or_else(String::new, |near| say!("\nhint: did you mean '{}'?", near));
            say!("error: cannot read {}: no such file{}", path, hint)
        }
        _ if Path::new(path).is_symlink() => say!(
            "error: cannot read {}: it is a symbolic link. Give the path of the file.",
            path
        ),
        ErrorKind::PermissionDenied
            if std::fs::symlink_metadata(path)
                .is_ok_and(|m| !m.is_file() && !m.is_dir() && !m.file_type().is_symlink()) =>
        {
            say!("error: cannot read {}: not a regular file", path)
        }
        ErrorKind::PermissionDenied => {
            say!("error: cannot read {}: permission denied", path)
        }
        ErrorKind::IsADirectory => {
            say!("error: cannot read {}: is a directory", path)
        }
        _ => say!("error: cannot read {}: {}", display: path, error),
    };
    Error::file(
        path,
        weavon::error::FileFailure::Input,
        error,
        msg.into_text(),
    )
}

#[cfg(any(feature = "office-edit", feature = "pdf-edit"))]
pub(crate) fn native_write_error(path: &Path, error: &std::io::Error) -> crate::BoxError {
    use std::io::ErrorKind;
    let path = path.to_string_lossy();
    let cause = match error.kind() {
        ErrorKind::AlreadyExists => {
            say!("{} exists. Use -o with a new file name.", path)
        }
        ErrorKind::NotFound => {
            say!("error: cannot write {}: no such folder", path)
        }
        ErrorKind::PermissionDenied => {
            say!("error: cannot write {}: permission denied", path)
        }
        _ => say!("error: cannot write {}: {}", display: path, error),
    };
    Error::file(
        &path,
        weavon::error::FileFailure::Output,
        error,
        cause.into_text(),
    )
    .into()
}

/// Formats an I/O error according to the active compatibility mode: native mode
/// emits clean `error: cannot read ...` messages, while Pandoc compat mode
/// preserves Haskell's exact `withBinaryFile: ...` wording byte for byte.
pub fn io_error_for_mode(
    mode: CompatMode,
    path: &str,
    operation: &str,
    error: &std::io::Error,
) -> Error {
    if mode.is_native() {
        native_io_error(path, error)
    } else {
        crate::io_error(path, operation, error).into()
    }
}

/// The message for the removed option `--trust-config`.
pub const TRUST_CONFIG_REMOVED: &str = "--trust-config was removed. Run 'weavon trust' to trust weavon.yaml and its scripts, or pass '--config PATH' to trust one file for one run.";

/// Returns the hint line for an unknown option as the user typed it, for
/// example `Did you mean '--embed-resources'?` for `--embed-resourcez`.
pub fn option_hint(typed: &str) -> Option<String> {
    let name = typed.strip_prefix("--")?.split('=').next()?;
    if name == "trust-config" {
        return Some(TRUST_CONFIG_REMOVED.to_owned());
    }
    let known = OPTIONS
        .iter()
        .flat_map(crate::opts::OptDef::long_names)
        .chain(native_options().iter().map(|def| def.long))
        .chain(["compat"])
        .filter(|candidate| *candidate != name);
    did_you_mean(name, known).map(|near| say!("Did you mean '--{}'?", near))
}

/// The hint for a missing PDF program, for example `pdflatex`.
pub const PDF_ENGINE_HINT: &str =
    "Use --pdf-engine=embedded to make the PDF with the built-in engine, which needs no TeX.";

/// Returns the suggested replacement token for an unknown format or extension.
pub fn error_suggestion(error: &Error, args: &[String]) -> Option<String> {
    let mode = CompatMode::Native;
    match error {
        Error::UnknownReader(name) => did_you_mean(
            name,
            input_formats().chain(formats::native_reader_names().iter().copied()),
        )
        .map(str::to_owned),
        Error::UnknownWriter(name) => did_you_mean(
            name,
            output_formats().chain(formats::native_writer_names().iter().copied()),
        )
        .map(str::to_owned),
        Error::UnsupportedExtension { extension, format } => {
            let names: Vec<&str> = supported_extensions_for_mode(format, mode)
                .iter()
                .map(weavon::Extension::name)
                .collect_vec();
            let typed = typed_extension(args, extension);
            typed
                .as_deref()
                .and_then(|typed| did_you_mean(typed, names.iter().copied()))
                .or_else(|| did_you_mean(extension, names.iter().copied()))
                .map(str::to_owned)
        }
        _ => None,
    }
}

/// Returns the hint line for an unknown format or extension, or for a
/// missing PDF program ([`PDF_ENGINE_HINT`]).
///
/// `args` are the arguments of the command line. An extension name ends at
/// a `+` or a `-`, so `markdown+fenced-divs` gives the unknown extension
/// `fenced`. The hint also tries the text up to the next `+` in the
/// argument, `fenced-divs`, which gives `fenced_divs`.
pub fn error_hint(error: &Error, args: &[String]) -> Option<String> {
    if matches!(error, Error::PdfProgramNotFound(_)) {
        return Some(PDF_ENGINE_HINT.to_owned());
    }
    match error {
        Error::Parse(text) if text.contains("the file is encrypted and needs a password") => {
            let command = args.first().map(|word| crate::subcommands::topic(word));
            command
                .is_none_or(|usage| usage.is_empty() || usage.contains("--password-env"))
                .then(|| {
                    cold!("Use --password-env NAME to read the password from the environment variable NAME.")
                        .to_owned()
                })
        }
        Error::UnknownReader(_) => Some(match error_suggestion(error, args) {
            Some(near) => say!(
                "Did you mean '{}'? Run 'weavon --list-input-formats' to see supported formats.",
                near
            ),
            None => cold!("Run 'weavon --list-input-formats' to see supported formats.").to_owned(),
        }),
        Error::UnknownWriter(_) => Some(match error_suggestion(error, args) {
            Some(near) => say!(
                "Did you mean '{}'? Run 'weavon --list-output-formats' to see supported formats.",
                near
            ),
            None => {
                cold!("Run 'weavon --list-output-formats' to see supported formats.").to_owned()
            }
        }),
        _ => {
            let near = error_suggestion(error, args)?;
            Some(say!("Did you mean '{}'?", near))
        }
    }
}

/// Returns the text in an argument from the extension name up to the next
/// `+`, when it is longer than the name.
fn typed_extension(args: &[String], extension: &str) -> Option<String> {
    args.iter().find_map(|arg| {
        let lower = arg.to_lowercase();
        ["+", "-"].iter().find_map(|sign| {
            let start = lower.find(&weavon_data::concat2(sign, extension))? + 1;
            let tail = lower.at(start..);
            let end = tail.find('+').unwrap_or(tail.len());
            (end > extension.len()).then(|| tail.at(..end).to_owned())
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deterministic_hint_breaks_filename_ties_by_name() {
        let dir = std::env::temp_dir().join(format!("weavon-hint-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        for name in ["abcf.md", "abce.md", "abcA.md"] {
            std::fs::write(dir.join(name), []).unwrap();
        }
        let hint = super::nearby_file_hint(dir.join("abcd.md").to_str().unwrap()).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(std::path::Path::new(&hint), dir.join("abcA.md"));
    }

    #[test]
    fn options_formats_and_extensions_get_hints() {
        assert_eq!(
            option_hint("--tabel-of-contents").as_deref(),
            Some("Did you mean '--table-of-contents'?")
        );
        assert_eq!(
            option_hint("--keep-goin").as_deref(),
            Some("Did you mean '--keep-going'?")
        );
        assert_eq!(option_hint("-x"), None);
        let hint = |error: Error, args: &[&str]| {
            let args: Vec<String> = args.iter().map(|s| (*s).to_owned()).collect();
            error_hint(&error, &args)
        };
        assert_eq!(
            hint(Error::UnknownWriter("docux".into()), &[]).as_deref(),
            Some(
                "Did you mean 'docx'? Run 'weavon --list-output-formats' to see supported formats."
            )
        );
        assert_eq!(
            hint(Error::UnknownWriter("bogus".into()), &[]).as_deref(),
            Some("Run 'weavon --list-output-formats' to see supported formats.")
        );
        assert_eq!(
            hint(Error::UnknownReader("obsidain".into()), &[]).as_deref(),
            Some(
                "Did you mean 'obsidian'? Run 'weavon --list-input-formats' to see supported formats."
            )
        );
        assert_eq!(
            hint(Error::UnknownReader("bogus".into()), &[]).as_deref(),
            Some("Run 'weavon --list-input-formats' to see supported formats.")
        );
        let extension = Error::UnsupportedExtension {
            extension: "fenced".into(),
            format: "markdown".into(),
        };
        assert_eq!(
            hint(extension, &["-f", "markdown+fenced-divs"]).as_deref(),
            Some("Did you mean 'fenced_divs'?")
        );
        assert_eq!(hint(Error::App("x".into()), &[]), None);
        assert_eq!(
            hint(Error::PdfProgramNotFound("'pdflatex'".into()), &[]).as_deref(),
            Some(PDF_ENGINE_HINT)
        );
    }
}
