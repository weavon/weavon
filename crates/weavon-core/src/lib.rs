//! Shared contracts for Weavon readers and writers.
//!
//! A reader turns input into a [`weavon_ast::Pandoc`] document. A writer turns
//! a document into output. Both get their options from this crate and do all
//! input, output and logging through a [`Context`].
//!
//! The coordinator of the project owns this crate. A reader or a writer must
//! not change the types here. See `docs/ARCHITECTURE.md`.
//!
//! Weavon reserves the hidden `host` module, `inflate_text`,
//! `lzma_decompress_prefix`, the layout hooks and the scene slot of
//! `Context` for use between its crates. They can change in a patch release.

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

#[macro_use(cold, say)]
extern crate weavon_data;

#[macro_use]
mod cold_text;
mod bwt;
pub mod byte_source;
pub mod cfb;
mod compat;
mod context;
mod control;
mod diagnostics;
mod encoding;
pub mod error;
mod extensions;
#[rustfmt::skip]
mod extensions_data;
mod format;
mod format_id;
#[doc(hidden)]
pub mod gather;
mod json;
pub mod locator;
mod logging;
pub mod memory;
mod office_shadow;
mod options;
pub mod os_path;
pub mod pack;
#[doc(hidden)]
pub mod parallel;
pub mod revision;
pub mod search_path;
pub mod shared;
mod sniff;
mod spans;
pub mod spine;

/// Output helpers shared by Weavon's native hosts.
#[doc(hidden)]
pub mod host {
    use std::cell::Cell;

    pub use crate::diagnostics::{command_hint, terminal_bytes};

    thread_local! {
        static TRUNCATE_STDERR: Cell<bool> = const { Cell::new(false) };
    }

    pub struct TruncateStderrGuard(bool);

    impl Drop for TruncateStderrGuard {
        fn drop(&mut self) {
            TRUNCATE_STDERR.with(|flag| flag.set(self.0));
        }
    }

    pub fn truncate_stderr_guard() -> TruncateStderrGuard {
        let prev = TRUNCATE_STDERR.with(|flag| flag.replace(true));
        TruncateStderrGuard(prev)
    }

    pub(crate) fn is_stderr_truncated() -> bool {
        TRUNCATE_STDERR.with(Cell::get)
    }
}

pub use bwt::decompress_bwt;
pub use compat::CompatMode;
pub use context::{
    Accounts, AddressPolicy, CapabilityPolicy, CommonState, ConfiguredNativeHost, Context,
    ConversionLimits, DependencyLog, EntryAccess, FetchRequest, FetchResponse, GuardedNativeHost,
    Host, LOCAL_SERVER_INPUT, LentHost, Limits, LocalResource, MediaBag, MediaItem, NativeHost,
    NetworkGuard, NetworkPolicy, OpenFolder, PathKind, PathTimes, PinnedRoot, PolicyHost,
    Principal, ProcessOutput, ProcessRequest, PureHost, ReadDigest, RecordingHost,
    ScopedNativeHost, StandardStream, StartGuard, StartRefusal, TemplateBody, Term, Timestamp,
    TranslationLoader, UnixAccounts, UnixEntry, UnixGroup, WindowsAccount, WindowsAccounts,
    WindowsEntry, WindowsGrant, XmlMemory, canonicalize_real_path, effective_address_policy,
    find_on_absolute_path, follow_redirects, has_explicit_translations, invalid_scheme_message,
    is_relative_entry_name, is_safe_media_segment, local_resource, metadata_language,
    open_regular_nofollow, read_real_file_limited, read_regular_nofollow_file, resolve_redirect,
    resolve_resource_url, set_language, set_language_from_meta, set_stream_writer,
    write_real_media_file,
};
#[doc(hidden)]
pub use context::{ScenePayload, ScenePayloadMismatch};
pub use control::{CancelToken, ProgressEvent, ProgressSink, Stage};
pub use diagnostics::{
    Diagnostic, DiagnosticEntry, DiagnosticFix, DiagnosticFormat, FixKind, LabeledSpan, Paint,
    SARIF_SCHEMA, Severity, TerminalText, did_you_mean, render_diagnostics_envelope, render_human,
    render_json, render_sarif, render_terminal, terminal_line, terminal_text,
};
pub use encoding::{DecodeTextError, DecodedText, TextEncoding, decode_text};
pub use error::{DEADLINE_MESSAGE, Error, Result, Uncaught};
pub use extensions::{
    Extension, Extensions, FormatSpec, NATIVE_EXTENSIONS, default_extensions, format_extensions,
    supported_extensions, supported_extensions_for_mode,
};
pub use extensions_data::{ALL_EXTENSIONS, FORMAT_EXTENSIONS, FormatExtensions};
pub use format::{
    BinaryReader, BinaryReaderFn, BinaryWriter, BinaryWriterFn, Output, Reader, Source, Sources,
    TemplateWriter, TextReader, TextReaderFn, TextWriter, TextWriterFn, Writer,
};
#[doc(hidden)]
pub use format::{BinarySourceReaderFn, TaggedTextReaderFn, TaggedTextWriterFn};
pub use format_id::{FormatId, ParseFormatIdError};
pub use logging::{LogMessage, SourcePos, Verbosity};
pub use office_shadow::{
    BlockHash, OfficeFamily, OfficeShadow, SlideShadow, SourcePackage, hash_block,
};
pub use options::{
    Abbreviations, CaptionPosition, CiteMethod, HighlightMethod, HtmlMathMethod, IpynbOutput,
    LoadedFile, ObfuscationMethod, Password, ReaderOptions, ReferenceLocation, TopLevelDivision,
    TrackChanges, WrapOption, WriterOptions,
};
pub use sniff::{
    SniffConfidence, SniffedFormat, input_not_text_error, is_binary_input, sniff_format,
    sniff_zip_entries,
};
pub use spans::{
    ByteSpan, FileId, IncludeOrigin, LineCol, LineIndex, NodeKind, NodePath, RecorderMark,
    SourceMap, SourceRange, SourceSpan, SpanRecorder, SpanTable,
};
pub use weavon_ast::{SortCold, Text};
#[doc(hidden)]
pub use weavon_ast::{SortColdFn, variant_text};
#[doc(hidden)]
pub use weavon_data::{
    MessageId, MessageTable, format_template, inflate_text, lzma_decompress_prefix, message_id,
    nth_message,
};
/// Template parser, compiler and renderer.
pub use weavon_templates as templates;
pub use weavon_templates::{Doc as TemplateDoc, Parts as TemplateParts};

/// The Pandoc version that Weavon is compatible with.
pub const PANDOC_VERSION: &str = "3.15";

/// Compiles the built-in default template for `writer` using embedded template
/// data, returning `Ok(None)` when the format has no default template.
pub fn compile_default_template(
    writer: &str,
    max_depth: usize,
) -> Result<Option<weavon_templates::Template>> {
    let Some(source) = weavon_data::default_template(writer) else {
        return Ok(None);
    };
    let mut load = |path: &str| -> Result<String> {
        let name = path.rsplit('/').next().unwrap_or(path);
        weavon_data::data_file(&weavon_ast::join_text!("templates/", name))
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
            .map(str::to_owned)
            .ok_or_else(|| Error::CouldNotFindDataFile(path.into()))
    };
    let name = weavon_ast::join_text!("templates/default.", writer);
    weavon_templates::Template::compile(&name, source, max_depth, &mut load)
        .map(Some)
        .map_err(|error| match error {
            weavon_templates::CompileError::Partial(error) => error,
            other => Error::Template(other.to_string().into()),
        })
}
