use crate::cold_text::MessageId;
use weavon::Error;
pub(crate) use weavon::error::BoxError;
use weavon::shared::IntoText as _;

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

macro_rules! packed_errors {
    ($($name:ident, $shown:ident => $plain:ident),* $(,)?) => {
        packed_errors!(@each ($) $($name, $shown => $plain),*);
    };
    (@each ($d:tt) $($name:ident, $shown:ident => $plain:ident),*) => {$(
        #[cold]
        #[inline(never)]
        pub(crate) fn $name(id: MessageId, values: &[&str]) -> BoxError {
            $plain(&crate::cold_text::filled_message(id, values))
        }

        #[cold]
        #[inline(never)]
        pub(crate) fn $shown(id: MessageId, values: &[&dyn std::fmt::Display]) -> BoxError {
            $plain(&crate::cold_text::shown_message(id, values))
        }

        macro_rules! $plain {
            ($d text:literal, display: $d($d value:expr),+ $d(,)?) => {
                $crate::errors::$shown(
                    const {
                        $crate::cold_text::message_id($d text, <[&str]>::len(&[$d(stringify!($d value)),+]))
                    },
                    &[$d(&$d value),+],
                )
            };
            ($d text:literal $d(, $d value:expr)* $d(,)?) => {
                $crate::errors::$name(
                    const {
                        $crate::cold_text::message_id($d text, <[&str]>::len(&[$d(stringify!($d value)),*]))
                    },
                    &[$d(&$d value),*],
                )
            };
        }
    )*};
}

packed_errors! {
    packed_opt_err, shown_opt_err => opt_err,
    packed_app_err, shown_app_err => app_err,
    packed_parse_err, shown_parse_err => parse_err,
    packed_io_err, shown_io_err => io_err,
    packed_pdf_err, shown_pdf_err => pdf_err,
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
    app_err_fmt => app_err,
    parse_err_fmt => parse_err,
    io_err_fmt => io_err,
}

/// The message of Pandoc for an input or output error of the system.
#[cold]
#[inline(never)]
pub(crate) fn io_error(name: &str, operation: &str, error: &std::io::Error) -> BoxError {
    weavon::error::io_error(&crate::display_path(name), operation, error).into()
}
