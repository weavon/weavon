use crate::cold_text::MessageId;
use std::fmt::Display;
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

pub(crate) struct Diagnostic(u16);

impl Diagnostic {
    const KIND_BITS: u32 = 3;

    pub(crate) const fn new(kind: Kind, message: MessageId) -> Self {
        assert!(message.0 <= u16::MAX >> Self::KIND_BITS);
        assert!((kind as u16) < (1 << Self::KIND_BITS));
        Self((message.0 << Self::KIND_BITS) | kind as u16)
    }

    fn message(&self) -> MessageId {
        MessageId(self.0 >> Self::KIND_BITS)
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn plain(self) -> BoxError {
        self.error(crate::cold_text::message(self.message()))
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn one(self, value: &str) -> BoxError {
        self.strings(&[value])
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn two(self, a: &str, b: &str) -> BoxError {
        self.strings(&[a, b])
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn strings(self, values: &[&str]) -> BoxError {
        self.error(&crate::cold_text::filled_message(self.message(), values))
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn show_one(self, a: &dyn Display) -> BoxError {
        self.shown(&[a])
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn show_two(self, a: &dyn Display, b: &dyn Display) -> BoxError {
        self.shown(&[a, b])
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn shown(self, values: &[&dyn Display]) -> BoxError {
        self.error(&crate::cold_text::shown_message(self.message(), values))
    }
}

macro_rules! diagnostic {
    ($kind:ident, $text:literal $(, $value:expr)*) => {
        const {
            $crate::errors::Diagnostic::new(
                $crate::errors::Kind::$kind,
                $crate::cold_text::message_id($text, <[&str]>::len(&[$(stringify!($value)),*])),
            )
        }
    };
}

macro_rules! packed_errors {
    ($($name:ident => $kind:ident),* $(,)?) => {
        #[derive(Clone, Copy)]
        pub(crate) enum Kind { $($kind),* }

        impl Diagnostic {
            #[cold]
            #[inline(never)]
            fn error(&self, text: &str) -> BoxError {
                const CONSTRUCTORS: &[fn(&str) -> BoxError] = &[$($name),*];
                CONSTRUCTORS[usize::from(self.0 & ((1 << Self::KIND_BITS) - 1))](text)
            }
        }

        packed_errors!(@each ($) $($name => $kind),*);
    };
    (@each ($d:tt) $($name:ident => $kind:ident),*) => {$(
        macro_rules! $name {
            ($d text:literal, display: $d a:expr $d(,)?) => {
                diagnostic!($kind, $d text, $d a).show_one(&$d a)
            };
            ($d text:literal, display: $d a:expr, $d b:expr $d(,)?) => {
                diagnostic!($kind, $d text, $d a, $d b).show_two(&$d a, &$d b)
            };
            ($d text:literal, display: $d($d value:expr),+ $d(,)?) => {
                diagnostic!($kind, $d text, $d($d value),+).shown(&[$d(&$d value),+])
            };
            ($d text:literal $d(,)?) => {
                diagnostic!($kind, $d text).plain()
            };
            ($d text:literal, $d a:expr $d(,)?) => {
                diagnostic!($kind, $d text, $d a).one(&$d a)
            };
            ($d text:literal, $d a:expr, $d b:expr $d(,)?) => {
                diagnostic!($kind, $d text, $d a, $d b).two(&$d a, &$d b)
            };
            ($d text:literal, $d($d value:expr),+ $d(,)?) => {
                diagnostic!($kind, $d text, $d($d value),+).strings(&[$d(&$d value),+])
            };
        }
    )*};
}

packed_errors! {
    opt_err => Option,
    app_err => App,
    parse_err => Parse,
    io_err => Io,
    pdf_err => Pdf,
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
