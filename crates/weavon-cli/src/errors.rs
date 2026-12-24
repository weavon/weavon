//! The boxed error of the internal functions, and one constructor for each
//! kind of message.

use weavon::Error;
pub(crate) use weavon::error::BoxError;
use weavon::shared::IntoText as _;

/// The result of an internal function. A public function returns [`weavon::Result`].
pub(crate) type Result<T> = std::result::Result<T, BoxError>;

macro_rules! message_errors {
    ($($name:ident => $variant:ident),* $(,)?) => {$(
        #[cold]
        #[inline(never)]
        pub(crate) fn $name(message: &str) -> BoxError {
            Error::$variant(message.into_text()).into()
        }
    )*};
}

message_errors! {
    opt_err => Option,
    app_err => App,
    parse_err => Parse,
    io_err => Io,
    pdf_err => Pdf,
    unknown_writer_err => UnknownWriter,
    unknown_reader_err => UnknownReader,
    data_file_err => CouldNotFindDataFile,
}

macro_rules! formatted_errors {
    ($($name:ident => $plain:ident),* $(,)?) => {$(
        #[cold]
        #[inline(never)]
        pub(crate) fn $name(args: std::fmt::Arguments<'_>) -> BoxError {
            $plain(&std::fmt::format(args))
        }
    )*};
}

formatted_errors! {
    opt_err_fmt => opt_err,
    app_err_fmt => app_err,
    parse_err_fmt => parse_err,
    io_err_fmt => io_err,
    pdf_err_fmt => pdf_err,
}

/// The message of Pandoc for an input or output error of the system.
#[cold]
#[inline(never)]
pub(crate) fn io_error(name: &str, operation: &str, error: &std::io::Error) -> BoxError {
    weavon::error::io_error(name, operation, error).into()
}
