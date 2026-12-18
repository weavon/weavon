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
            fix: cold::lookup(cold::ERROR_FIXES, code),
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

impl Error {
    /// Returns a file error with the path and the access result from the operating system.
    #[cold]
    pub fn file(path: &str, operation: FileFailure, error: &std::io::Error, message: Text) -> Self {
        let kind = match error.kind() {
            std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::ReadOnlyFilesystem => {
                FileFailure::Permission
            }
            _ => operation,
        };
        Self::File {
            path: path.into(),
            message,
            kind,
        }
    }

    /// Returns the native code or the original [`Error::code`] for other errors.
    pub fn native_code(&self) -> &'static str {
        match self {
            Self::Option(_) => "E_USAGE",
            Self::ShouldNeverHappen(_) => "E_INTERNAL",
            Self::PdfProgramNotFound(_) => "E_TOOL_MISSING",
            Self::Filter { message, .. } if message.starts_with("Could not find executable ") => {
                "E_TOOL_MISSING"
            }
            Self::File { kind, .. } => match kind {
                FileFailure::Input => "E_INPUT",
                FileFailure::Output => "E_OUTPUT",
                FileFailure::Permission => "E_PERMISSION",
            },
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
        let mut record = ErrorRecord::new(self.native_code(), message, address);
        match self {
            Self::Address { address, nearest } => {
                record.address = Some(address);
                if let Some(near) = nearest {
                    record.fix = Some(near);
                }
            }
            Self::File { path, .. } if address.is_none() => record.address = Some(path),
            Self::PdfProgramNotFound(_) => record.fix = Some("--pdf-engine=embedded"),
            Self::Filter { .. } if record.code == "E_TOOL_MISSING" => {
                record.fix = Some("--filter PROGRAM")
            }
            Self::ToolMissing(tool) if tool == "7z" => record.fix = Some("7z x ARCHIVE"),
            Self::ToolMissing(_) => record.fix = Some("--ocr PROGRAM"),
            _ => {}
        }
        record
    }
}
