use super::{Error, FileFailure};
use weavon_ast::Text;
use weavon_ast::json::JsonWriter;
use weavon_data::cold;

/// One failure in a native command, a batch result or an MCP tool result.
#[derive(Debug)]
pub struct ErrorRecord<'a> {
    /// The stable error name.
    pub code: &'a str,
    /// The description for a person.
    pub message: &'a str,
    /// The file or part that failed.
    pub address: Option<&'a str>,
    /// The command, option or replacement address to try.
    pub fix: Option<&'a str>,
}

impl<'a> ErrorRecord<'a> {
    /// Returns a record with the standard fix for this code.
    pub fn new(code: &'a str, message: &'a str, address: Option<&'a str>) -> Self {
        Self {
            code,
            message,
            address,
            fix: match code {
                "E_CONFLICT" => Some("Read the current file and use a new request ID."),
                "E_EXISTS" => Some("Use -o with a new file name."),
                _ => cold::lookup(cold::ERROR_FIXES, code),
            },
        }
    }

    /// Writes the versioned fields into an open JSON object.
    pub fn write_fields(&self, w: &mut JsonWriter) {
        w.field_usize("schema_version", 1)
            .field_str("code", self.code)
            .field_str("message", self.message)
            .field_opt_str("address", self.address)
            .field_opt_str("fix", self.fix);
    }

    /// Returns one JSON object without a line terminator.
    pub fn json(&self) -> String {
        let mut w = JsonWriter::new();
        w.object(|w| self.write_fields(w));
        w.into_string()
    }
}

// Error is exhaustive. Store the native fields in its existing text payload.
// NUL separates command arguments without reserving any printable character.
pub(super) struct Details<'a> {
    pub(super) code: &'static str,
    pub(super) message: &'a str,
    address: Option<&'a str>,
    fix: Option<&'a str>,
}

/// An edit request or its result no longer matches the saved state.
pub fn conflict() -> Error {
    Error::App("\0conflict\0\0\0The request conflicts with a previous edit.".into())
}

/// A different file already occupies the destination.
pub fn exists(path: &str) -> Error {
    Error::App(format!("\0exists\0\0\0{path} exists. Use -o with a new file name.").into())
}

/// At least one required term did not match.
pub fn no_match() -> Error {
    Error::App("\0no-match\0\0\0A required term did not match. Nothing was written.".into())
}

/// The document or its layout changed after the selection.
pub fn stale_address() -> Error {
    Error::App("\0stale\0\0\0The selection changed. Read the document again.".into())
}

/// The address failed to resolve. No alternative is safe to apply.
pub fn unresolved(address: &str, reason: &str) -> Error {
    Error::Option(
        format!("\0address\0{address}\0\0{reason} Run weavon inspect to list nearby addresses.")
            .into(),
    )
}

/// An application error that carries a registered native error code.
pub fn coded_app(code: &str, message: &str, address: Option<&str>) -> Error {
    let tag = match code {
        "E_CONFLICT" => "conflict",
        "E_EXISTS" => "exists",
        "E_NO_MATCH" => "no-match",
        "E_ADDRESS_STALE" => "stale",
        "E_AMBIGUOUS" => "ambiguous",
        "E_AMBIGUOUS_LOCATOR" => "ambiguous-locator",
        "E_INVALID_LOCATOR" => "invalid-locator",
        "E_NOT_FOUND" => "not-found",
        "E_INVALID_VALUE" => "invalid-value",
        "E_UNSUPPORTED_EDIT" => "unsupported-edit",
        "E_UNFILLED_PLACEHOLDER" => "unfilled-placeholder",
        "E_VERIFY_FAILED" => "verify-failed",
        "E_CAPABILITY_MISSING" => "capability-missing",
        "E_LIMIT" => "limit",
        "E_PARSE" => "parse",
        "E_OCR_PACK_MISSING" => "ocr",
        "E_OCR_PACK_REFUSED" => "ocr-refused",
        "E_OCR_FAILED" => "ocr-failed",
        "E_TOOL_MISSING" => "tool",
        _ => return Error::App(message.into()),
    };
    fn clean(s: &str) -> std::borrow::Cow<'_, str> {
        if s.contains('\0') {
            std::borrow::Cow::Owned(s.replace('\0', ""))
        } else {
            std::borrow::Cow::Borrowed(s)
        }
    }
    let addr = clean(address.unwrap_or_default());
    let msg = clean(message);
    Error::App(format!("\0{tag}\0{addr}\0\0{msg}").into())
}

impl Error {
    pub(super) fn details(&self) -> Option<Details<'_>> {
        let text = match self {
            Self::Io(text) | Self::App(text) | Self::Option(text) => text,
            _ => return None,
        };
        let (tag, rest) = text.strip_prefix('\0')?.split_once('\0')?;
        let code = match (self, tag) {
            (Self::Io(_), "input") => "E_INPUT",
            (Self::Io(_), "output") => "E_OUTPUT",
            (Self::Io(_), "permission") => "E_PERMISSION",
            (Self::Option(_), "address") => "E_ADDRESS",
            (Self::App(_), "conflict") => "E_CONFLICT",
            (Self::App(_), "exists") => "E_EXISTS",
            (Self::App(_), "no-match") => "E_NO_MATCH",
            (Self::App(_), "stale") => "E_ADDRESS_STALE",
            (Self::App(_), "ambiguous") => "E_AMBIGUOUS",
            (Self::App(_), "ambiguous-locator") => "E_AMBIGUOUS_LOCATOR",
            (Self::App(_), "invalid-locator") => "E_INVALID_LOCATOR",
            (Self::App(_), "not-found") => "E_NOT_FOUND",
            (Self::App(_), "invalid-value") => "E_INVALID_VALUE",
            (Self::App(_), "unsupported-edit") => "E_UNSUPPORTED_EDIT",
            (Self::App(_), "unfilled-placeholder") => "E_UNFILLED_PLACEHOLDER",
            (Self::App(_), "verify-failed") => "E_VERIFY_FAILED",
            (Self::App(_), "capability-missing") => "E_CAPABILITY_MISSING",
            (Self::App(_), "limit") => "E_LIMIT",
            (Self::App(_), "parse") => "E_PARSE",
            (Self::App(_), "ocr") => "E_OCR_PACK_MISSING",
            (Self::App(_), "ocr-refused") => "E_OCR_PACK_REFUSED",
            (Self::App(_), "ocr-failed") => "E_OCR_FAILED",
            (Self::App(_), "tool") => "E_TOOL_MISSING",
            _ => return None,
        };
        let (address, rest) = rest.split_once('\0')?;
        let (fix, message) = rest.split_once('\0')?;
        Some(Details {
            code,
            message,
            address: (matches!(self, Self::Io(_) | Self::Option(_)) || !address.is_empty())
                .then_some(address),
            fix: (!fix.is_empty()).then_some(fix),
        })
    }

    /// Returns a file error with the path and the access result from the operating system.
    #[cold]
    pub fn file(path: &str, operation: FileFailure, error: &std::io::Error, message: Text) -> Self {
        let kind = match error.kind() {
            std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::ReadOnlyFilesystem => {
                FileFailure::Permission
            }
            _ => operation,
        };
        let tag = match kind {
            FileFailure::Input => "input",
            FileFailure::Output => "output",
            FileFailure::Permission => "permission",
        };
        let fix = match (kind, error.kind()) {
            (FileFailure::Input, std::io::ErrorKind::NotFound) => {
                "Give the path of an existing file."
            }
            _ => "",
        };
        Self::Io(format!("\0{tag}\0{path}\0{fix}\0{message}").into())
    }

    /// The scan needs an OCR model.
    pub fn ocr_pack_missing() -> Self {
        Self::App("\0ocr\0\0\0The scan needs an OCR model.".into())
    }

    /// The installed OCR pack does not pass its checks.
    pub fn ocr_pack_refused(message: &str) -> Self {
        Self::App(format!("\0ocr-refused\0\0\0{message}").into())
    }

    /// The OCR program did not give the text of a page.
    pub fn ocr_failed(message: &str) -> Self {
        Self::App(format!("\0ocr-failed\0\0\0{message}").into())
    }

    /// The command needs an external program.
    pub fn tool_missing(name: &str) -> Self {
        let fix = if name == "7z" {
            "7z x ARCHIVE"
        } else {
            "--ocr PROGRAM"
        };
        Self::App(format!("\0tool\0\0{fix}\0Cannot find the program '{name}'.").into())
    }

    /// The locator did not match a document part.
    pub fn address(address: &str, nearest: Option<&str>) -> Self {
        let near = nearest.unwrap_or_default();
        Self::Option(format!("\0address\0{address}\0{near}\0No part matches '{address}'.").into())
    }

    /// Returns the native code or the original [`Error::code`] for other errors.
    pub fn native_code(&self) -> &'static str {
        if let Some(details) = self.details() {
            return details.code;
        }
        match self {
            Self::Option(_) => "E_USAGE",
            Self::ShouldNeverHappen(_) => "E_INTERNAL",
            Self::PdfProgramNotFound(_) => "E_TOOL_MISSING",
            Self::Filter { message, .. } if message.starts_with("Could not find executable ") => {
                "E_TOOL_MISSING"
            }
            Self::Io(text) if text.starts_with("<stdout>:") => "E_OUTPUT",
            Self::Parse(text)
                if text.starts_with("PDF: the file is encrypted")
                    || text.starts_with("PDF: the password does not open")
                    || text.contains("is encrypted with a password") =>
            {
                "E_PASSWORD"
            }
            Self::App(text) | Self::Io(text)
                if text.ends_with("in sandbox") || text.contains("sandbox mode") =>
            {
                "E_SANDBOX"
            }
            Self::Http { message, .. } if message.ends_with("in sandbox mode") => "E_SANDBOX",
            Self::App(text) | Self::Io(text) | Self::Parse(text)
                if text.contains(" limit of ")
                    || text.contains(" limit exceeded")
                    || text.contains("-byte limit")
                    || text.contains(" exceeds the limit") =>
            {
                "E_LIMIT"
            }
            _ => self.code(),
        }
    }

    /// Returns the code, message, address and fix for this error.
    pub fn record<'a>(&'a self, message: &'a str, address: Option<&'a str>) -> ErrorRecord<'a> {
        if let Some(details) = self.details() {
            let address = if matches!(self, Self::Option(_)) {
                details.address
            } else {
                address.or(details.address)
            };
            let mut record = ErrorRecord::new(details.code, message, address);
            record.fix = if details.code == "E_ADDRESS" {
                details.fix
            } else {
                details.fix.or(record.fix)
            };
            return record;
        }
        let mut record = ErrorRecord::new(self.native_code(), message, address);
        match self {
            Self::PdfProgramNotFound(_) => record.fix = Some("--pdf-engine=embedded"),
            Self::Filter { .. } if record.code == "E_TOOL_MISSING" => {
                record.fix = Some("--filter PROGRAM")
            }
            _ => {}
        }
        record
    }
}
