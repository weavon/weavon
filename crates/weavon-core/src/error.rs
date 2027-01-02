//! Conversion errors and exit codes.

use crate::shared::{IntoText, text_from};
use std::fmt;
use weavon_ast::slicing::EditExt as _;

use crate::FormatId;
use weavon_ast::Text;

/// The result type of Weavon operations.
pub type Result<T> = std::result::Result<T, Error>;

/// Returns the error of Pandoc for a failed file operation.
pub fn io_error(path: &str, operation: &str, error: &std::io::Error) -> Error {
    let detail = io_detail(error);
    let mut message = String::with_capacity(path.len() + operation.len() + detail.len() + 4);
    message.push_str(path);
    message.push_str(": ");
    message.push_str(operation);
    message.push_str(": ");
    message.push_str(&detail);
    let message = message.into_text();
    if matches!(operation, "withFile" | "createDirectory") {
        Error::file(path, FileFailure::Output, error, message)
    } else {
        Error::Io(message)
    }
}

/// The cause of a failed file operation in native mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileFailure {
    /// The program could not read the input.
    Input,
    /// The program could not write the output.
    Output,
    /// The file system refused access.
    Permission,
}

/// Returns the GHC text of an I/O error: the kind and the system message.
#[cold]
#[inline(never)]
fn io_detail(error: &std::io::Error) -> String {
    use std::io::ErrorKind;
    let system = error.to_string();
    let system = system
        .rsplit_once(" (os error")
        .map_or(system.as_str(), |(text, _)| text);
    match error.kind() {
        ErrorKind::NotFound => cold!("does not exist (No such file or directory)").to_owned(),
        ErrorKind::IsADirectory => cold!("inappropriate type (is a directory)").to_owned(),
        ErrorKind::NotADirectory => say!("inappropriate type ({})", system),
        ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem => {
            say!("permission denied ({})", system)
        }
        ErrorKind::AlreadyExists => cold!("already exists (File exists)").to_owned(),
        ErrorKind::StorageFull => say!("resource exhausted ({})", system),
        ErrorKind::InvalidFilename if cfg!(windows) => {
            cold!("invalid argument (Invalid argument)").to_owned()
        }
        ErrorKind::InvalidFilename => say!("invalid argument ({})", system),
        _ => say!("failed ({})", system),
    }
}

/// A conversion error.
///
/// Each variant matches one Pandoc error type. [`Error::exit_code`] gives the
/// exit code from the "Exit codes" section of the Pandoc manual. The `Display`
/// form is the text that Pandoc prints to standard error.
///
/// The messages of `UnknownReader`, `UnknownWriter`, `UnsupportedExtension`,
/// `Parse`, `CouldNotFindDataFile`, `CouldNotFindMetadataFile` and `Filter` are
/// verified against <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->. Verify each other message
/// against the oracle when a workstream first produces it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// An input or output operation failed. The text is the full message.
    Io(Text),
    /// A warning occurred and `--fail-if-warnings` is set.
    FailOnWarning,
    /// A general application error.
    App(Text),
    /// A template did not compile or did not render.
    Template(Text),
    /// A command-line option or a defaults file is not valid.
    Option(Text),
    /// A format specification has a syntax error. The text is the full message.
    /// The Pandoc manual does not list this error. <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> exits with 20.
    Format(Text),
    /// The input format is not known.
    UnknownReader(Text),
    /// The output format is not known.
    UnknownWriter(Text),
    /// The format does not accept the extension.
    UnsupportedExtension {
        /// The extension name.
        extension: Text,
        /// The format name.
        format: Text,
    },
    /// Citation processing failed.
    Citeproc(Text),
    /// A bibliography file is not valid.
    Bibliography {
        /// The bibliography file.
        file: Text,
        /// The details.
        message: Text,
    },
    /// The EPUB subdirectory name has characters that are not permitted.
    EpubSubdirectory(Text),
    /// The PDF engine failed.
    Pdf(Text),
    /// An XML document is not valid.
    Xml {
        /// The file that holds the XML, or an empty string.
        file: Text,
        /// The details.
        message: Text,
    },
    /// The PDF engine program is not installed.
    PdfProgramNotFound(Text),
    /// A network request failed.
    Http {
        /// The URL.
        url: Text,
        /// The details.
        message: Text,
    },
    /// An internal condition that must not occur.
    ShouldNeverHappen(Text),
    /// An error with no more specific type.
    Some(Text),
    /// The input has a syntax error. The text is the full message.
    Parse(Text),
    /// PDF production failed.
    MakePdf(Text),
    /// A syntax definition for highlighting is not valid.
    SyntaxMap(Text),
    /// A filter failed.
    Filter {
        /// The filter name.
        filter: Text,
        /// The details.
        message: Text,
    },
    /// A Lua script failed.
    Lua(Text),
    /// This build has no Lua support.
    NoScriptingEngine,
    /// A macro expands to itself without end.
    MacroLoop(Text),
    /// The input is not valid UTF-8.
    Utf8Decoding {
        /// The input name.
        source: Text,
        /// The byte offset of the first bad byte.
        offset: u64,
        /// The bad byte.
        byte: u8,
    },
    /// A Jupyter notebook is not valid.
    IpynbDecoding(Text),
    /// The character set is not supported.
    UnsupportedCharset(Text),
    /// A text reader got binary input.
    InputNotText(Text),
    /// A data file is not in the data directory or in the built-in data.
    CouldNotFindDataFile(Text),
    /// A metadata file is not in the working directory or the data directory.
    CouldNotFindMetadataFile(Text),
    /// A resource is not in the resource path.
    ResourceNotFound(Text),
    /// A custom writer runs with `--standalone`, but the command line has
    /// no `--template` and the script has no `Template` function. The text
    /// is the script path.
    NoTemplate(Text),
    /// A failure that stops the whole program at once with exit code 1,
    /// also inside a Lua `pcall`: for example a program that
    /// `pandoc.system.command` cannot start (row I-LUA-15). The text is the
    /// full message. For an exception that Pandoc does not catch, it starts
    /// with the `pandoc: ` prefix of GHC ([`Error::uncaught`]).
    Fatal(Text),
    /// A [`CancelToken`](crate::CancelToken) stopped the conversion. Pandoc
    /// has no such error. The exit code is 4, as for a passed deadline.
    Cancelled,
    /// The conversion deadline passed. Pandoc has no such error. The exit
    /// code is 4.
    Timeout,
}

/// An exception that the Haskell program of Pandoc does not catch, by the
/// place that raises it.
///
/// The call stack is the text of the <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> release binary. Its file names,
/// line numbers and package names come from the GHC and library builds of
/// that binary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Uncaught {
    /// A failed file operation.
    Io,
    /// Bytes that are not UTF-8, in a file that the library `text` decodes.
    TextDecode,
    /// The `error` of the library `scientific` for a number that it cannot
    /// convert to an `Int`.
    Scientific,
    /// The `error` of the library `parsec` for `many` with a parser that
    /// accepts an empty string.
    Parsec,
}

impl Uncaught {
    fn call_stack(self) -> &'static str {
        match self {
            Uncaught::Io => weavon_data::cold::get(weavon_data::cold::ERROR_STACK_IO),
            Uncaught::TextDecode => {
                weavon_data::cold::get(weavon_data::cold::ERROR_STACK_TEXTDECODE)
            }
            Uncaught::Scientific => {
                weavon_data::cold::get(weavon_data::cold::ERROR_STACK_SCIENTIFIC)
            }
            Uncaught::Parsec => weavon_data::cold::get(weavon_data::cold::ERROR_STACK_PARSEC),
        }
    }
}

/// Standard error message returned when a conversion deadline expires.
pub const DEADLINE_MESSAGE: &str = "The conversion deadline passed.";

impl Error {
    /// Returns the error of Pandoc for an exception that it does not catch.
    /// GHC prints `pandoc: `, the message and the call stack of the
    /// exception, and exits with code 1.
    pub fn uncaught(message: &str, origin: Uncaught) -> Error {
        Error::Fatal(
            weavon_data::concat5("pandoc: ", message, "\n", origin.call_stack(), "\n").into_text(),
        )
    }

    /// Returns the message of the error without the call stack that
    /// [`Error::uncaught`] adds for parity with Pandoc.
    pub fn message(&self) -> String {
        let mut text = self.to_string();
        let call_stack = [
            "\nHasCallStack backtrace:",
            cold!("\nCallStack (from HasCallStack):"),
        ]
        .iter()
        .filter_map(|start| text.find(start))
        .min();
        if let Some(end) = call_stack {
            text.truncate_at(end);
        }
        text
    }
}

macro_rules! error_codes {
    ($($variant:pat => ($code:literal, $status:literal),)*) => {
        /// The error codes and exit statuses of compatibility mode.
        pub const PANDOC_EXIT_CODES: &[(&str, i32)] = &[$(($code, $status),)*];

        /// Iterates over compatibility codes without a table of string pointers.
        pub fn pandoc_exit_codes() -> impl Iterator<Item = (&'static str, i32)> {
            concat!($($code, " ",)*).split_ascii_whitespace().zip([$($status,)*])
        }

        impl Error {
            /// Returns the stable diagnostic code of the error.
            /// A code keeps its text in each release.
            pub fn code(&self) -> &'static str {
                if matches!(self, Self::App(_) | Self::Option(_)) && let Some(details) = self.details() {
                    return details.code;
                }
                match self {
                    $($variant => $code,)*
                    Error::Cancelled => "E_CANCELLED",
                    Error::Timeout => "E_TIMEOUT",
                }
            }

            /// Returns the process exit status of the error.
            pub fn exit_code(&self) -> i32 {
                match self {
                    $($variant => $status,)*
                    Error::Cancelled | Error::Timeout => 4,
                }
            }
        }
    };
}

error_codes! {
    Error::Io(_) => ("E_IO", 1),
    Error::FailOnWarning => ("E_FAIL_ON_WARNING", 3),
    Error::App(_) => ("E_APP", 4),
    Error::Template(_) => ("E_TEMPLATE", 5),
    Error::Option(_) => ("E_OPTION", 6),
    Error::Format(_) => ("E_FORMAT", 20),
    Error::UnknownReader(_) => ("E_UNKNOWN_READER", 21),
    Error::UnknownWriter(_) => ("E_UNKNOWN_WRITER", 22),
    Error::UnsupportedExtension { .. } => ("E_UNSUPPORTED_EXTENSION", 23),
    Error::Citeproc(_) => ("E_CITEPROC", 24),
    Error::Bibliography { .. } => ("E_BIBLIOGRAPHY", 25),
    Error::EpubSubdirectory(_) => ("E_EPUB_SUBDIRECTORY", 31),
    Error::Pdf(_) => ("E_PDF", 43),
    Error::Xml { .. } => ("E_XML", 44),
    Error::PdfProgramNotFound(_) => ("E_PDF_PROGRAM_NOT_FOUND", 47),
    Error::Http { .. } => ("E_HTTP", 61),
    Error::ShouldNeverHappen(_) => ("E_SHOULD_NEVER_HAPPEN", 62),
    Error::Some(_) => ("E_SOME", 63),
    Error::Parse(_) => ("E_PARSE", 64),
    Error::MakePdf(_) => ("E_MAKE_PDF", 66),
    Error::SyntaxMap(_) => ("E_SYNTAX_MAP", 67),
    Error::Filter { .. } => ("E_FILTER", 83),
    Error::Lua(_) => ("E_LUA", 84),
    Error::NoScriptingEngine => ("E_NO_SCRIPTING_ENGINE", 89),
    Error::MacroLoop(_) => ("E_MACRO_LOOP", 91),
    Error::Utf8Decoding { .. } => ("E_UTF8_DECODING", 92),
    Error::IpynbDecoding(_) => ("E_IPYNB_DECODING", 93),
    Error::UnsupportedCharset(_) => ("E_UNSUPPORTED_CHARSET", 94),
    Error::InputNotText(_) => ("E_INPUT_NOT_TEXT", 95),
    Error::CouldNotFindDataFile(_) => ("E_COULD_NOT_FIND_DATA_FILE", 97),
    Error::CouldNotFindMetadataFile(_) => ("E_COULD_NOT_FIND_METADATA_FILE", 98),
    Error::ResourceNotFound(_) => ("E_RESOURCE_NOT_FOUND", 99),
    Error::NoTemplate(_) => ("E_NO_TEMPLATE", 87),
    Error::Fatal(_) => ("E_FATAL", 1),
}

mod record;
#[doc(hidden)]
pub use record::prefix_message;
pub use record::{
    ErrorRecord, ambiguous, conflict, exists, no_match, no_match_with, stale_address,
    stale_address_with, unresolved,
};

struct HexByte2(u8);

impl fmt::Display for HexByte2 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:2x}", self.0)
    }
}

impl fmt::Display for Error {
    #[cold]
    #[inline(never)]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(message) | Error::Option(message) | Error::App(message) => {
                f.write_str(self.details().map_or(message.as_str(), |d| d.message))
            }
            Error::Format(message)
            | Error::Fatal(message)
            | Error::Some(message)
            | Error::Parse(message)
            | Error::MakePdf(message)
            | Error::SyntaxMap(message)
            | Error::Citeproc(message) => f.write_str(message),
            Error::FailOnWarning => fmt_cold!(f, "Failing because there were warnings."),
            Error::Cancelled => fmt_cold!(f, "The conversion was cancelled."),
            Error::Timeout => f.write_str(DEADLINE_MESSAGE),
            Error::Template(message) => {
                fmt_say!(f, "Error compiling template {}", message.as_str())
            }
            Error::UnknownReader(format) if format == FormatId::Pdf => fmt_cold!(
                f,
                "Unknown input format 'pdf'\nPandoc can convert to PDF, but not from PDF."
            ),
            Error::UnknownReader(format) if format == "doc" => fmt_cold!(
                f,
                "Unknown input format 'doc'\nPandoc can convert from DOCX, but not from DOC.\nTry using Word to save your DOC file as DOCX, and convert that with pandoc."
            ),
            Error::UnknownReader(format) => {
                fmt_say!(f, "Unknown input format '{}'", format.as_str())
            }
            Error::UnknownWriter(format) if format == "doc" => fmt_cold!(
                f,
                "Unknown output format 'doc'\nPandoc can convert to DOCX, but not to DOC."
            ),
            Error::UnknownWriter(format) => {
                fmt_say!(f, "Unknown output format '{}'", format.as_str())
            }
            Error::UnsupportedExtension { extension, format } => fmt_say!(
                f,
                "The extension '{}' is not supported for {}.\nUse --list-extensions={} to list supported extensions.",
                extension.as_str(),
                format.as_str(),
                format.as_str()
            ),
            Error::Bibliography { file, message } => fmt_say!(
                f,
                "Error reading bibliography file {}:\n{}",
                file.as_str(),
                message.as_str()
            ),
            Error::EpubSubdirectory(name) => fmt_say!(
                f,
                "EPUB subdirectory name '{}' contains illegal characters",
                name.as_str()
            ),
            Error::Pdf(message) => fmt_say!(f, "Error producing PDF.\n{}", message.as_str()),
            Error::Xml { file, message } if file.is_empty() => {
                fmt_say!(f, "Invalid XML:\n{}", message.as_str())
            }
            Error::Xml { file, message } => {
                fmt_say!(f, "Invalid XML in {}:\n{}", file.as_str(), message.as_str())
            }
            Error::PdfProgramNotFound(program) => fmt_say!(
                f,
                "{} not found. Please select a different --pdf-engine or install {}",
                program.as_str(),
                program.as_str()
            ),
            Error::Http { url, message } => {
                fmt_say!(f, "Could not fetch {}\n{}", url.as_str(), message.as_str())
            }
            Error::ShouldNeverHappen(message) => fmt_say!(
                f,
                "Something we thought was impossible happened!\nPlease report this to pandoc's developers: {}",
                message.as_str()
            ),
            Error::Filter { filter, message } => fmt_say!(
                f,
                "Error running filter '{}':\n{}",
                filter.as_str(),
                message.as_str()
            ),
            Error::Lua(message) => fmt_say!(f, "Error running Lua:\n{}", message.as_str()),
            Error::NoScriptingEngine => fmt_cold!(
                f,
                "This version of pandoc has been compiled without Lua support."
            ),
            Error::MacroLoop(name) => {
                fmt_say!(f, "Loop encountered in expanding macro {}", name.as_str())
            }
            Error::Utf8Decoding {
                source,
                offset,
                byte,
            } => fmt_say!(
                f,
                "UTF-8 decoding error in {} at byte offset {} ({}).\nThe input must be a UTF-8 encoded text.",
                display: source,
                offset,
                HexByte2(*byte)
            ),
            Error::IpynbDecoding(message) => {
                fmt_say!(f, "ipynb decoding error: {}", message.as_str())
            }
            Error::UnsupportedCharset(charset) => {
                fmt_say!(f, "Unsupported charset {}", charset.as_str())
            }
            Error::InputNotText(source) => fmt_say!(
                f,
                "Expected text as an input, but received binary data from {}.\nIf you intended to convert from binary format, verify that it's supported and use\nexplicit -f FORMAT.",
                source.as_str()
            ),
            Error::CouldNotFindDataFile(name) => {
                fmt_say!(f, "Could not find data file '{}'", name.as_str())
            }
            Error::CouldNotFindMetadataFile(name) => {
                fmt_say!(f, "Could not find metadata file '{}'", name.as_str())
            }
            Error::ResourceNotFound(name) => {
                fmt_say!(f, "File '{}' not found in resource path", name.as_str())
            }
            Error::NoTemplate(script) => {
                fmt_say!(f, "No template defined in '{}'", script.as_str())
            }
        }
    }
}

impl std::error::Error for Error {}

/// Returns an [`Error::App`] with the message `msg`.
#[cold]
#[inline(never)]
pub fn app_err(msg: &str) -> Error {
    Error::App(text_from(msg))
}

/// Returns an [`Error::App`] with a formatted message.
#[cold]
#[inline(never)]
pub fn app_err_fmt(args: fmt::Arguments<'_>) -> Error {
    Error::App(crate::shared::text_owned(args.to_string()))
}

/// Returns an [`Error::Parse`] with the message `msg`.
#[doc(hidden)]
#[cold]
#[inline(never)]
pub fn parse_err(msg: &str) -> Error {
    Error::Parse(text_from(msg))
}

/// Returns an [`Error::Parse`] with a formatted message.
#[doc(hidden)]
#[cold]
#[inline(never)]
pub fn parse_err_fmt(args: fmt::Arguments<'_>) -> Error {
    Error::Parse(crate::shared::text_owned(args.to_string()))
}

/// An [`Error`] in a box, for the internal functions of a crate.
///
/// A `Result<(), BoxError>` has the size of one pointer, and a `Result<(), Error>`
/// is several times larger.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoxError(pub Box<Error>);

/// The result of an internal function of a crate.
#[doc(hidden)]
pub type CrateResult<T> = std::result::Result<T, BoxError>;

/// Takes the error of an internal function out of its box.
#[doc(hidden)]
#[inline(never)]
pub fn unboxed<T>(result: CrateResult<T>) -> Result<T> {
    result.map_err(Into::into)
}

/// Calls [`Context::check_deadline`](crate::Context::check_deadline) for an
/// internal function.
#[doc(hidden)]
#[inline(never)]
pub fn check_deadline(context: &crate::Context) -> CrateResult<()> {
    Ok(context.check_deadline()?)
}

impl std::ops::Deref for BoxError {
    type Target = Error;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl fmt::Display for BoxError {
    #[cold]
    #[inline(never)]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl From<Error> for BoxError {
    #[cold]
    #[inline(never)]
    fn from(err: Error) -> Self {
        Self(Box::new(err))
    }
}

impl From<BoxError> for Error {
    #[cold]
    #[inline(never)]
    fn from(err: BoxError) -> Self {
        *err.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_match_pandoc() {
        // Each expected string is the standard error output of Pandoc.
        assert_eq!(
            Error::NoTemplate("w.lua".into()).to_string(),
            "No template defined in 'w.lua'"
        );
        assert_eq!(
            Error::UnknownReader("nosuch".into()).to_string(),
            "Unknown input format 'nosuch'"
        );
        assert_eq!(
            Error::UnknownReader("pdf".into()).to_string(),
            "Unknown input format 'pdf'\nPandoc can convert to PDF, but not from PDF."
        );
        assert_eq!(
            Error::UnknownWriter("nosuch".into()).to_string(),
            "Unknown output format 'nosuch'"
        );
        assert_eq!(
            Error::CouldNotFindDataFile("nosuch.x".into()).to_string(),
            "Could not find data file 'nosuch.x'"
        );
        assert_eq!(
            Error::CouldNotFindMetadataFile("nosuch.yaml".into()).to_string(),
            "Could not find metadata file 'nosuch.yaml'"
        );
        assert_eq!(
            Error::Filter {
                filter: "nosuch.lua".into(),
                message: "cannot open nosuch.lua: No such file or directory".into()
            }
            .to_string(),
            "Error running filter 'nosuch.lua':\ncannot open nosuch.lua: No such file or directory"
        );
        assert_eq!(
            Error::UnsupportedExtension {
                extension: "smart".into(),
                format: "json".into()
            }
            .to_string(),
            "The extension 'smart' is not supported for json.\n\
             Use --list-extensions=json to list supported extensions."
        );
    }

    #[test]
    fn a_cancelled_conversion_exits_as_a_passed_deadline_does() {
        assert_eq!(Error::Cancelled.exit_code(), 4);
        assert_eq!(
            Error::Cancelled.to_string(),
            "The conversion was cancelled."
        );
        assert_eq!(Error::Timeout.exit_code(), 4);
        assert_eq!(Error::Timeout.to_string(), DEADLINE_MESSAGE);
    }

    #[cfg(unix)]
    #[test]
    fn a_file_name_that_is_too_long_keeps_the_system_text() {
        // Pandoc 3.14 on macOS and Linux, for a file name of 300 characters.
        let name = "a".repeat(300);
        let error = std::fs::File::open(std::env::temp_dir().join(&name)).unwrap_err();
        assert_eq!(
            io_error("x.md", "withBinaryFile", &error).to_string(),
            "x.md: withBinaryFile: invalid argument (File name too long)"
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_file_name_that_windows_refuses_is_an_invalid_argument() {
        // Pandoc 3.14 on Windows, for the input `http://127.0.0.1:1/a b.md`.
        let error = std::io::Error::from(std::io::ErrorKind::InvalidFilename);
        assert_eq!(
            io_error("a b.md", "withBinaryFile", &error).to_string(),
            "a b.md: withBinaryFile: invalid argument (Invalid argument)"
        );
    }

    #[test]
    fn a_utf8_error_pads_the_byte_with_a_space() {
        // Each byte text is the standard error output of Pandoc for an
        // include file with that byte after a lead byte.
        for (byte, text) in [
            (0x00, "( 0)"),
            (0x09, "( 9)"),
            (0x0f, "( f)"),
            (0x10, "(10)"),
            (0xff, "(ff)"),
        ] {
            assert_eq!(
                Error::Utf8Decoding {
                    source: "'bad.txt'".into(),
                    offset: 3,
                    byte,
                }
                .to_string(),
                format!(
                    "UTF-8 decoding error in 'bad.txt' at byte offset 3 {text}.\n\
                     The input must be a UTF-8 encoded text."
                )
            );
        }
    }

    #[test]
    fn a_message_has_no_call_stack() {
        for origin in [
            Uncaught::Io,
            Uncaught::TextDecode,
            Uncaught::Scientific,
            Uncaught::Parsec,
        ] {
            let error = Error::uncaught("bad input", origin);
            assert!(error.to_string().contains("CallStack"), "{error}");
            assert_eq!(error.message(), "pandoc: bad input");
        }
        assert_eq!(
            Error::Parse("line 1\nline 2".into()).message(),
            "line 1\nline 2"
        );
    }

    #[test]
    fn codes_are_stable() {
        assert_eq!(Error::Io("x".into()).code(), "E_IO");
        assert_eq!(Error::UnknownWriter("x".into()).code(), "E_UNKNOWN_WRITER");
        assert_eq!(Error::Timeout.code(), "E_TIMEOUT");
    }

    #[test]
    fn native_details_stay_out_of_the_message() {
        let path = "a: b\n#c";
        let error = Error::address(path, Some("a: b\n#b1"));
        let message = error.message();
        assert_eq!(message, "No part matches 'a: b\n#c'.");
        assert_eq!(error.code(), "E_ADDRESS");
        let record = error.record(&message, Some("row"));
        assert_eq!(record.address, Some(path));
        assert_eq!(record.fix, Some("a: b\n#b1"));

        let error = Error::file(
            path,
            FileFailure::Output,
            &std::io::ErrorKind::PermissionDenied.into(),
            "Access denied.".into(),
        );
        assert_eq!(error.code(), "E_IO");
        assert_eq!(error.to_string(), "Access denied.");
        assert_eq!(error.record("Access denied.", None).address, Some(path));
        assert_eq!(
            error.record("Access denied.", Some("row")).address,
            Some("row")
        );
    }

    #[test]
    fn error_codes_cover_the_native_variants() {
        for (error, name, status) in [
            (Error::Cancelled, "E_CANCELLED", 4),
            (Error::Timeout, "E_TIMEOUT", 4),
            (Error::ocr_pack_missing(), "E_OCR_PACK_MISSING", 4),
            (Error::ocr_pack_refused("x"), "E_OCR_PACK_REFUSED", 4),
            (Error::ocr_failed("x"), "E_OCR_FAILED", 4),
            (Error::tool_missing("7z"), "E_TOOL_MISSING", 4),
            (Error::address("a#b9", Some("a#b2")), "E_ADDRESS", 6),
            (
                Error::file(
                    "a",
                    FileFailure::Input,
                    &std::io::ErrorKind::NotFound.into(),
                    "Cannot read a.".into(),
                ),
                "E_INPUT",
                1,
            ),
            (
                Error::file(
                    "b",
                    FileFailure::Output,
                    &std::io::ErrorKind::NotFound.into(),
                    "Cannot write b.".into(),
                ),
                "E_OUTPUT",
                1,
            ),
            (
                Error::file(
                    "c",
                    FileFailure::Output,
                    &std::io::ErrorKind::PermissionDenied.into(),
                    "Access denied.".into(),
                ),
                "E_PERMISSION",
                1,
            ),
        ] {
            let message = error.message();
            let record = error.record(&message, None);
            assert_eq!(error.exit_code(), status);
            assert_eq!(record.code, name);
            assert!(record.fix.is_some_and(|fix| !fix.is_empty()), "{name}");
            assert!(!record.message.is_empty());
        }
    }

    #[test]
    fn exit_codes_match_the_pandoc_manual() {
        // The pairs are from the "Exit codes" section of the Pandoc 3.14 manual.
        let text = || Text::from("x");
        let cases: Vec<(Error, i32)> = vec![
            (Error::Io(text()), 1),
            (Error::FailOnWarning, 3),
            (Error::App(text()), 4),
            (Error::Template(text()), 5),
            (Error::Option(text()), 6),
            (Error::Format(text()), 20),
            (Error::UnknownReader(text()), 21),
            (Error::UnknownWriter(text()), 22),
            (
                Error::UnsupportedExtension {
                    extension: text(),
                    format: text(),
                },
                23,
            ),
            (Error::Citeproc(text()), 24),
            (
                Error::Bibliography {
                    file: text(),
                    message: text(),
                },
                25,
            ),
            (Error::EpubSubdirectory(text()), 31),
            (Error::Pdf(text()), 43),
            (
                Error::Xml {
                    file: text(),
                    message: text(),
                },
                44,
            ),
            (Error::PdfProgramNotFound(text()), 47),
            (
                Error::Http {
                    url: text(),
                    message: text(),
                },
                61,
            ),
            (Error::ShouldNeverHappen(text()), 62),
            (Error::Some(text()), 63),
            (Error::Parse(text()), 64),
            (Error::MakePdf(text()), 66),
            (Error::SyntaxMap(text()), 67),
            (
                Error::Filter {
                    filter: text(),
                    message: text(),
                },
                83,
            ),
            (Error::Lua(text()), 84),
            (Error::NoTemplate(text()), 87),
            (Error::NoScriptingEngine, 89),
            (Error::MacroLoop(text()), 91),
            (
                Error::Utf8Decoding {
                    source: text(),
                    offset: 0,
                    byte: 0,
                },
                92,
            ),
            (Error::IpynbDecoding(text()), 93),
            (Error::UnsupportedCharset(text()), 94),
            (Error::InputNotText(text()), 95),
            (Error::CouldNotFindDataFile(text()), 97),
            (Error::CouldNotFindMetadataFile(text()), 98),
            (Error::ResourceNotFound(text()), 99),
            (Error::Fatal(text()), 1),
        ];
        assert_eq!(cases.len(), PANDOC_EXIT_CODES.len());
        for (error, code) in cases {
            assert_eq!(error.exit_code(), code, "{error:?}");
            assert!(PANDOC_EXIT_CODES.contains(&(error.code(), code)));
            assert!(error.native_code().starts_with("E_"));
            assert!(error.native_code().len() > 2);
        }
    }

    #[test]
    fn fake_prefix_marker_in_io_error_is_not_decoded() {
        let raw = "\0prefix\0note: \0<stdout>: untouched";
        let error = Error::Io(raw.into());
        assert_eq!(error.native_code(), "E_IO");
        assert_eq!(error.to_string(), raw);
        assert_eq!(error.record(&error.message(), None).code, "E_IO");
    }

    #[test]
    fn prefix_message_updates_structured_and_plain_app_option_without_corrupting_other_variants() {
        let prefix = "Operation 2: ";
        let structured_and_plain = vec![
            no_match_with("doc#b2", "absent"),
            ambiguous("doc#b2", "multiple"),
            stale_address_with("doc#b2", "stale"),
            Error::address("doc#b3", Some("doc#b2")),
            Error::tool_missing("7z"),
            Error::file(
                "doc.docx",
                FileFailure::Input,
                &std::io::ErrorKind::NotFound.into(),
                "Cannot read doc.docx.".into(),
            ),
            Error::App("bad template".into()),
            Error::App("blocked in sandbox".into()),
            Error::App("exceeded 10-byte limit".into()),
            Error::Option("unknown flag".into()),
            Error::Some(
                "couldn't unpack docx container: Did not find end of central directory signature"
                    .into(),
            ),
            Error::Parse("PDF: the file is encrypted".into()),
            Error::Parse("PDF: the password does not open the encrypted file".into()),
            Error::Parse("The DOCX file is encrypted with a password.".into()),
            Error::Parse("DOCX XML nesting exceeded limit of 128 levels".into()),
            Error::Parse("The DOCX file is cut off.".into()),
            Error::Fatal(
                "Cannot decode byte '\\xff': Data.Text.Internal.Encoding: Invalid UTF-8 stream"
                    .into(),
            ),
        ];

        for error in structured_and_plain {
            let had_details = error.details().is_some();
            let before_msg = error.to_string();
            let before = error.record(&before_msg, None);
            let prefixed = prefix_message(error.clone(), prefix);
            let after_msg = prefixed.to_string();
            let after = prefixed.record(&after_msg, None);
            assert_eq!(
                std::mem::discriminant(&error),
                std::mem::discriminant(&prefixed),
                "variant changed for {before_msg}"
            );
            assert_eq!(before.code, after.code, "code changed for {before_msg}");
            assert_eq!(
                error.exit_code(),
                prefixed.exit_code(),
                "exit code changed for {before_msg}"
            );
            assert_eq!(
                before.address, after.address,
                "address changed for {before_msg}"
            );
            assert_eq!(before.fix, after.fix, "fix changed for {before_msg}");
            assert_eq!(after_msg, format!("{prefix}{before_msg}"));
            let debug = format!("{prefixed:?}");
            assert!(!debug.contains("\\0prefix\\0"), "{debug}");
            if !had_details {
                assert!(!debug.contains("\\0"), "{debug}");
                match &prefixed {
                    Error::App(text)
                    | Error::Option(text)
                    | Error::Some(text)
                    | Error::Parse(text)
                    | Error::Fatal(text) => {
                        assert!(!text.contains('\0'), "{text:?}");
                    }
                    other => panic!("unexpected variant {other:?}"),
                }
            }
        }

        let sanitized = prefix_message(Error::Some("bad docx".into()), "Operation\0 2: ");
        assert_eq!(sanitized, Error::Some("Operation 2: bad docx".into()));
        assert_eq!(sanitized.to_string(), "Operation 2: bad docx");
        assert_eq!(sanitized.native_code(), "E_SOME");
        assert_eq!(sanitized.exit_code(), 63);
        assert!(!format!("{sanitized:?}").contains("\\0"));

        let untouched = vec![
            Error::UnknownReader("pdf".into()),
            Error::UnknownWriter("xyz".into()),
            Error::Io("<stdout>: err".into()),
            Error::Template("bad".into()),
            Error::PdfProgramNotFound("x".into()),
            Error::Filter {
                filter: "bad.lua".into(),
                message: "Could not find executable bad.lua".into(),
            },
            Error::FailOnWarning,
            Error::NoScriptingEngine,
            Error::Cancelled,
            Error::Timeout,
        ];

        for error in untouched {
            let before_debug = format!("{error:?}");
            let before_msg = error.to_string();
            let before_code = error.native_code();
            let before_exit = error.exit_code();
            let prefixed = prefix_message(error.clone(), prefix);
            assert_eq!(prefixed, error);
            assert_eq!(format!("{prefixed:?}"), before_debug);
            assert_eq!(prefixed.to_string(), before_msg);
            assert_eq!(prefixed.native_code(), before_code);
            assert_eq!(prefixed.exit_code(), before_exit);
            assert!(!before_debug.contains("\\0"));
        }

        let reader = prefix_message(Error::UnknownReader("pdf".into()), prefix);
        assert!(matches!(reader, Error::UnknownReader(ref name) if name == "pdf"));
        if let Error::UnknownReader(name) = reader {
            assert!(std::ffi::CString::new(name.as_str()).is_ok());
        }
    }

    #[test]
    fn pdf_password_phrases_inside_parse_messages_stay_parse_errors() {
        for name in [
            "ordinary.docx",
            "PDF: the file is encrypted.docx",
            "PDF: the password does not open.docx",
        ] {
            let msg = format!("Could not parse reference-doc \"{name}\": not enough bytes");
            let error = Error::Parse(msg.clone().into());
            let record = error.record(&msg, None);
            assert_eq!(error.exit_code(), 64, "{name}");
            assert_eq!(record.code, "E_PARSE", "{name}");
            assert_eq!(record.fix, Some("--from FORMAT"), "{name}");
        }

        for msg in [
            "Operation : PDF: the file is encrypted",
            "Operation x: PDF: the password does not open the encrypted file",
        ] {
            let error = Error::Parse(msg.into());
            let record = error.record(msg, None);
            assert_eq!(error.exit_code(), 64, "{msg}");
            assert_eq!(record.code, "E_PARSE", "{msg}");
            assert_eq!(record.fix, Some("--from FORMAT"), "{msg}");
        }

        for msg in [
            "PDF: the file is encrypted",
            "PDF: the password does not open the encrypted file",
            "Operation 2: PDF: the file is encrypted",
            "Operation 1: PDF: the password does not open the encrypted file",
        ] {
            let error = Error::Parse(msg.into());
            let record = error.record(msg, None);
            assert_eq!(error.exit_code(), 64, "{msg}");
            assert_eq!(record.code, "E_PASSWORD", "{msg}");
            assert_eq!(record.fix, Some("--password-env NAME"), "{msg}");
        }
    }
}
