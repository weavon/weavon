mod access;
mod capture;
#[cfg(test)]
mod diagnostic_tests;
#[cfg(any(unix, windows))]
mod file_source;
mod files;
mod host;
mod lent;
mod limits;
mod native;
mod native_pipe;
mod net;
mod open_folder;
#[cfg(any(unix, windows))]
mod pack_store;
mod policy;
mod recording;
mod scene_slot;
mod scoped;
mod start;
mod template;
#[cfg(test)]
mod tests;
mod translations;

use translations::TranslationOrigin;
pub use translations::{
    has_explicit_translations, metadata_language, set_language, set_language_from_meta,
};

use std::any::Any;
use std::collections::BTreeMap;
use std::fmt;
use std::io;
use std::sync::Arc;
use std::time::Instant;

use weavon_ast::Text;

use crate::compat::CompatMode;
use crate::control::{CancelToken, ProgressEvent, ProgressSink};
use crate::diagnostics::Diagnostic;
use crate::error::{Error, Result};
use crate::logging::{LogMessage, Verbosity};
use crate::spans::{NodePath, SourceMap, SpanTable};

pub use access::{
    Accounts, EntryAccess, Principal, UnixAccounts, UnixEntry, UnixGroup, WindowsAccount,
    WindowsAccounts, WindowsEntry, WindowsGrant,
};
#[cfg(any(unix, windows))]
pub use file_source::FileByteSource;
pub use files::{
    PureHost, canonicalize_real_path, is_relative_entry_name, is_safe_media_segment,
    open_regular_nofollow, read_real_file_limited, read_regular_nofollow_file,
    write_real_media_file,
};
pub use host::{
    FetchRequest, FetchResponse, Host, PathKind, PathTimes, ProcessOutput, ProcessRequest,
    StandardStream, Timestamp,
};
pub use lent::LentHost;
pub use limits::{ConversionLimits, LOCAL_SERVER_INPUT, Limits, XmlMemory};
pub use native::{
    ConfiguredNativeHost, GuardedNativeHost, NativeHost, NetworkPolicy, set_stream_writer,
};
pub use net::{
    AddressPolicy, LocalResource, NetworkGuard, effective_address_policy, follow_redirects,
    invalid_scheme_message, local_resource, resolve_redirect, resolve_resource_url,
};
pub use open_folder::OpenFolder;
#[cfg(any(unix, windows))]
pub use pack_store::FsPackStore;
pub use policy::{CapabilityPolicy, PinnedRoot, PolicyHost};
pub use recording::{DependencyLog, ReadDigest, RecordingHost};
pub use scene_slot::{ScenePayload, ScenePayloadMismatch};
pub use scoped::ScopedNativeHost;
pub use start::{StartGuard, StartRefusal, find_on_absolute_path};
pub use template::TemplateBody;

/// One file in a [`MediaBag`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaItem {
    /// The MIME type.
    pub mime_type: Text,
    /// The file contents.
    pub contents: Vec<u8>,
}

/// The binary resources of a document, for example images.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MediaBag {
    items: Vec<(Text, MediaItem)>,
}

impl MediaBag {
    /// Adds a resource and returns the resource that it replaces.
    pub fn insert(&mut self, path: impl Into<Text>, item: MediaItem) -> Option<MediaItem> {
        self.insert_inner(path.into(), item)
    }

    #[inline(never)]
    fn insert_inner(&mut self, path: Text, item: MediaItem) -> Option<MediaItem> {
        match self.items.binary_search_by(|(k, _)| k.cmp(&path)) {
            Ok(idx) => Some(std::mem::replace(&mut self.items[idx].1, item)),
            Err(idx) => {
                self.items.insert(idx, (path, item));
                None
            }
        }
    }

    /// Returns the resource with the given path.
    pub fn get(&self, path: &str) -> Option<&MediaItem> {
        self.items
            .binary_search_by(|(k, _)| k.as_str().cmp(path))
            .ok()
            .map(|idx| &self.items[idx].1)
    }

    /// Removes the resource with the given path.
    pub fn remove(&mut self, path: &str) -> Option<MediaItem> {
        self.items
            .binary_search_by(|(k, _)| k.as_str().cmp(path))
            .ok()
            .map(|idx| self.items.remove(idx).1)
    }

    /// Returns each path with its resource, in path order.
    pub fn iter(&self) -> impl Iterator<Item = (&Text, &MediaItem)> {
        self.items.iter().map(|(k, v)| (k, v))
    }

    /// Returns the number of resources.
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Returns `true` when there is no resource.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

/// A document label that can use a translation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Term {
    /// Label for an abstract.
    Abstract,
    /// Label for a figure.
    Figure,
    /// Label for a table.
    Table,
    /// Heading for the table of contents.
    Contents,
    /// Heading for the reference list.
    References,
    /// Label for a code listing.
    Listing,
    /// Label for an appendix.
    Appendix,
    /// Label for a proof.
    Proof,
    /// Label for a note.
    Note,
    /// Label for a warning.
    Warning,
    /// Label for a tip.
    Tip,
    /// Label for an important notice.
    Important,
    /// Label for a caution.
    Caution,
    /// Heading for a bibliography.
    Bibliography,
    /// Label for a chapter.
    Chapter,
    /// Label for a part.
    Part,
    /// Heading for the list of figures.
    ListOfFigures,
    /// Heading for the list of tables.
    ListOfTables,
    /// Heading for an index.
    Index,
    /// Heading for a preface.
    Preface,
    /// Label for a page.
    Page,
    /// Label for a cross-reference.
    See,
    /// Heading for a glossary.
    Glossary,
    /// Label for letter enclosures.
    Encl,
    /// Label for recipients of a letter copy.
    Cc,
    /// Label for the main recipients of a letter.
    To,
}

impl Term {
    /// Returns the exact key in a translation table.
    pub fn key(self) -> &'static str {
        const NAMES: &str = "AbstractFigureTableContentsReferencesListingAppendixProofNoteWarningTipImportantCautionBibliographyChapterPartListOfFiguresListOfTablesIndexPrefacePageSeeGlossaryEnclCcTo";
        const OFFSETS: [u8; 27] = [
            0, 8, 14, 19, 27, 37, 44, 52, 57, 61, 68, 71, 80, 87, 99, 106, 110, 123, 135, 140, 147,
            151, 154, 162, 166, 168, 170,
        ];
        let idx = self as usize;
        let start = usize::from(OFFSETS[idx]);
        let end = usize::from(OFFSETS[idx + 1]);
        &NAMES[start..end]
    }
}

/// One extracted HTML `<style>` entry anchored before a top-level AST block
/// index so native PDF rendering preserves document order alongside raw AST
/// `<style>` blocks.
#[doc(hidden)]
#[derive(Clone)]
pub struct HtmlStyleEntry {
    pub before_block: usize,
    pub media: Option<Text>,
    pub css: Text,
    pub bytes: usize,
    pub raw_anchor: crate::shared::css_media::HtmlRawStyleAnchor,
}

/// The settings that all steps of one conversion share.
#[derive(Debug, PartialEq, Eq)]
pub struct CommonState {
    /// The level of the messages that the user sees.
    pub verbosity: Verbosity,
    /// The directories that the program searches for resources.
    pub resource_path: Vec<Text>,
    /// The input file paths. The list is empty for standard input.
    pub input_files: Vec<Text>,
    /// The output file path. `None` means standard output.
    pub output_file: Option<Text>,
    /// The user data directory.
    pub user_data_dir: Option<Text>,
    /// Additional absolute data directories from `PANDOC_DATA_DIRS`, searched
    /// in order after `user_data_dir` and before built-in defaults.
    pub data_dirs: Vec<Text>,
    /// The translations for the document language.
    pub translations: Option<BTreeMap<Text, Text>>,
    /// The URL of the source document, for relative resource URLs.
    pub source_url: Option<Text>,
    /// The headers for each network request.
    pub request_headers: Vec<(Text, Text)>,
    /// `true` to skip certificate checks for network requests.
    pub no_check_certificate: bool,
    /// `true` to print parser trace output.
    pub trace: bool,
}

impl Clone for CommonState {
    #[inline(never)]
    fn clone(&self) -> Self {
        Self {
            verbosity: self.verbosity,
            resource_path: self.resource_path.clone(),
            input_files: self.input_files.clone(),
            output_file: self.output_file.clone(),
            user_data_dir: self.user_data_dir.clone(),
            data_dirs: self.data_dirs.clone(),
            translations: self.translations.clone(),
            source_url: self.source_url.clone(),
            request_headers: self.request_headers.clone(),
            no_check_certificate: self.no_check_certificate,
            trace: self.trace,
        }
    }
}

impl Default for CommonState {
    fn default() -> Self {
        CommonState {
            verbosity: Verbosity::default(),
            resource_path: vec![crate::shared::text_from(".")],
            input_files: Vec::new(),
            output_file: None,
            user_data_dir: None,
            data_dirs: Vec::new(),
            translations: None,
            source_url: None,
            request_headers: Vec::new(),
            no_check_certificate: false,
            trace: false,
        }
    }
}

impl CommonState {
    /// Returns all data directories in lookup order: `user_data_dir` first,
    /// followed by each directory in `data_dirs`.
    pub fn all_data_dirs(&self) -> impl Iterator<Item = &str> {
        self.user_data_dir
            .as_deref()
            .into_iter()
            .chain(self.data_dirs.iter().map(Text::as_str))
    }
}

/// A deferred load of the translation table: see [`Context::set_lazy_translations`].
///
/// The loader gets the context and sets the table with
/// [`Context::set_translations`] or [`Context::set_translation_missing`].
pub type TranslationLoader = Box<dyn FnOnce(&mut Context) + Send>;

/// The environment of one conversion.
///
/// A reader or a writer does all input, output and logging through this type.
pub struct Context {
    /// The shared settings of the conversion.
    pub state: CommonState,
    /// The binary resources of the document.
    pub media: MediaBag,
    /// The limits for hostile input.
    pub limits: Limits,
    /// Content-hashed Office package shadow captured by DOCX/PPTX readers in
    /// native mode for lossless round-trip writes (ADR 43). Always `None` in
    /// compat mode.
    office_shadow: Option<crate::OfficeShadow>,
    inner: Box<ContextPrivate>,
}

struct ContextPrivate {
    host: start::GuardedHost,
    deadline: Option<Instant>,
    log: Vec<LogMessage>,
    held: Vec<MessageHold>,
    /// `false` keeps each new message out of the display of the host.
    show_messages: bool,
    /// `false` skips recording [`Verbosity::Info`] messages when verbosity is
    /// below [`Verbosity::Info`] and no hold is active.
    record_info: bool,
    missing_translation: Option<(Text, Text)>,
    /// The loader of [`Context::set_lazy_translations`], until the first term lookup.
    pending_translations: Option<TranslationLoader>,
    translation_origin: TranslationOrigin,
    compat: CompatMode,
    source_map: SourceMap,
    span_table: SpanTable,
    /// Readers record source spans (see [`Context::set_track_source_spans`]).
    track_source_spans: bool,
    diagnostics: Vec<Diagnostic>,
    /// The node that a diagnostic is about, by the index of the diagnostic.
    diagnostic_nodes: Vec<(usize, NodePath)>,
    cancel_token: Option<CancelToken>,
    progress_sink: Option<Arc<dyn ProgressSink>>,
    /// `Some` after [`Context::set_source_date_epoch`]: the value replaces
    /// the environment variable.
    source_date_epoch: Option<Option<i64>>,
    /// Whether native DOCX/PPTX readers should capture [`Context::office_shadow`]
    /// and preserve round-trip style scaffolding. Enabled only when the
    /// conversion target is the matching Office format.
    preserve_office_shadow: bool,
    capture_scene: bool,
    /// The layout model of the source document, which a native DOCX or XLSX
    /// reader fills when [`Context::capture_scene`] is `true`. A page writer
    /// links the filtered tree to it with `weavon_align::link`.
    scene: Option<Arc<dyn Any + Send + Sync>>,
    xml_memory: XmlMemory,
    max_xml_memory: Option<u64>,
    /// Trusted PDF fallback mode set explicitly by the CLI, a trusted project
    /// configuration, or the embedding application. Document metadata never
    /// populates this field.
    trusted_pdf_fallback: Option<Text>,
    allow_missing_pdf_glyphs: bool,
    html_head_styles: Vec<HtmlStyleEntry>,
    html_head_styles_truncated: bool,
}

impl Drop for ContextPrivate {
    #[inline(never)]
    fn drop(&mut self) {}
}

#[derive(Default)]
struct MessageHold {
    messages: Vec<LogMessage>,
    reported_missing_translation: bool,
}

impl fmt::Debug for Context {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Context")
            .field("state", &self.state)
            .field("media", &self.media.len())
            .field("limits", &self.limits)
            .field("log", &self.inner.log)
            .field("compat", &self.inner.compat)
            .field("diagnostics", &self.inner.diagnostics)
            .finish_non_exhaustive()
    }
}

/// Returns the fixed UTC time for formats that also use the environment
/// in Pandoc mode. An explicit override, including `None`, takes priority.
pub fn fixed_timestamp(context: &mut Context) -> Option<i64> {
    if let Some(seconds) = context.inner.source_date_epoch {
        return seconds;
    }
    let value = context
        .inner
        .host
        .environment_variable("SOURCE_DATE_EPOCH")?;
    if context.inner.compat.is_compat() {
        value
            .trim_matches(crate::shared::is_haskell_space)
            .parse()
            .ok()
    } else {
        value.trim().parse().ok()
    }
}

struct HtmlStyleGuard<'a> {
    context: &'a mut Context,
    previous_styles: Vec<HtmlStyleEntry>,
    previous_truncated: bool,
}

impl Drop for HtmlStyleGuard<'_> {
    #[inline(never)]
    fn drop(&mut self) {
        let styles = std::mem::take(&mut self.previous_styles);
        self.context
            .set_html_head_styles(styles, self.previous_truncated);
    }
}

impl Context {
    /// Sets or clears the conversion deadline.
    pub fn set_deadline(&mut self, deadline: Option<Instant>) {
        self.inner.deadline = deadline;
    }

    /// Returns the conversion deadline, if set.
    pub fn deadline(&self) -> Option<Instant> {
        self.inner.deadline
    }

    /// Returns an error if the cancel token is set or the conversion
    /// deadline passed. Cancellation gives [`Error::Cancelled`] and an
    /// expired deadline gives [`Error::Timeout`].
    pub fn check_deadline(&self) -> Result<()> {
        if self.is_cancelled() {
            return Err(Error::Cancelled);
        }
        Self::check_deadline_at(self.inner.deadline)
    }

    /// Returns a stop that ends a layout when the cancel token is cancelled
    /// or the deadline passes, or `None` when the context has no cancel
    /// token and no deadline. The stop keeps the token and the deadline
    /// that the context has at this call.
    #[doc(hidden)]
    pub fn layout_stop(&self) -> Option<weavon_layout::Stop> {
        match (self.inner.cancel_token.as_ref(), self.inner.deadline) {
            (Some(token), Some(deadline)) => Some(weavon_layout::Stop::flag_and_deadline(
                token.flag(),
                deadline,
            )),
            (Some(token), None) => Some(weavon_layout::Stop::flag(token.flag())),
            (None, Some(deadline)) => Some(weavon_layout::Stop::at(deadline)),
            (None, None) => None,
        }
    }

    /// Checks a saved conversion deadline without borrowing the context.
    pub fn check_deadline_at(deadline: Option<Instant>) -> Result<()> {
        if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            return Err(Error::Timeout);
        }
        Ok(())
    }

    /// Makes a context that uses `host` for system access.
    #[inline(never)]
    pub fn new(host: Box<dyn Host>) -> Self {
        Context {
            state: CommonState::default(),
            media: MediaBag::default(),
            limits: Limits::default(),
            office_shadow: None,
            inner: Box::new(ContextPrivate {
                host: start::GuardedHost { host, guard: None },
                deadline: None,
                log: Vec::new(),
                held: Vec::new(),
                show_messages: true,
                record_info: true,
                missing_translation: None,
                pending_translations: None,
                translation_origin: TranslationOrigin::Metadata,
                compat: CompatMode::default(),
                source_map: SourceMap::new(),
                span_table: SpanTable::new(),
                track_source_spans: false,
                diagnostics: Vec::new(),
                diagnostic_nodes: Vec::new(),
                cancel_token: None,
                progress_sink: None,
                source_date_epoch: None,
                preserve_office_shadow: false,
                capture_scene: false,
                scene: None,
                xml_memory: XmlMemory::default(),
                max_xml_memory: None,
                trusted_pdf_fallback: None,
                allow_missing_pdf_glyphs: false,
                html_head_styles: Vec::new(),
                html_head_styles_truncated: false,
            }),
        }
    }

    /// Returns the XML memory count of this conversion. Readers add the
    /// size of each XML tree that they make to it.
    pub fn xml_memory(&self) -> XmlMemory {
        self.inner.xml_memory.clone()
    }

    /// Starts a new XML memory count for the next document. A caller that
    /// reads many documents in one context, one after the other, calls it
    /// before each document, so that each document gets all of
    /// [`ConversionLimits::max_xml_memory`].
    pub fn reset_xml_memory(&mut self) {
        self.inner.xml_memory = XmlMemory::default();
    }

    /// Returns [`Self::limits`] and the XML memory limit of this conversion.
    /// Until [`Self::set_conversion_limits`] sets an XML memory limit, it
    /// follows [`Self::limits`] as [`ConversionLimits`] describes.
    pub fn conversion_limits(&self) -> ConversionLimits {
        match self.inner.max_xml_memory {
            Some(max_xml_memory) => ConversionLimits {
                limits: self.limits,
                max_xml_memory,
            },
            None => ConversionLimits::new(self.limits),
        }
    }

    /// Sets [`Self::limits`] and the XML memory limit of this conversion.
    pub fn set_conversion_limits(&mut self, limits: ConversionLimits) {
        self.limits = limits.limits;
        self.inner.max_xml_memory = Some(limits.max_xml_memory);
    }

    /// Allows a native PDF preview with warnings and replacement characters.
    pub fn set_allow_missing_pdf_glyphs(&mut self, allow: bool) {
        self.inner.allow_missing_pdf_glyphs = allow;
    }

    /// Whether the caller permits missing glyphs in native PDF output.
    pub fn allow_missing_pdf_glyphs(&self) -> bool {
        self.inner.allow_missing_pdf_glyphs
    }

    /// Sets the trusted PDF fallback mode (`off`, `fragment`, or `document`)
    /// authorized by the CLI, trusted project config, or embedding caller.
    pub fn set_trusted_pdf_fallback(&mut self, mode: Option<Text>) {
        self.inner.trusted_pdf_fallback = mode;
    }

    /// Returns the trusted PDF fallback mode authorized by the caller, if any.
    /// Always `None` in compat mode.
    pub fn trusted_pdf_fallback(&self) -> Option<&str> {
        if self.inner.compat.is_native() {
            self.inner.trusted_pdf_fallback.as_deref()
        } else {
            None
        }
    }

    /// Replaces the extracted HTML `<style>` entries and truncation flag for
    /// native PDF rendering.
    #[doc(hidden)]
    #[inline(never)]
    pub fn set_html_head_styles(&mut self, styles: Vec<HtmlStyleEntry>, truncated: bool) {
        self.inner.html_head_styles = styles;
        self.inner.html_head_styles_truncated = truncated;
    }

    /// Clears the extracted HTML `<style>` entries and truncation flag.
    #[doc(hidden)]
    #[inline(never)]
    pub fn clear_html_head_styles(&mut self) {
        self.inner.html_head_styles.clear();
        self.inner.html_head_styles_truncated = false;
    }

    /// Takes the extracted HTML `<style>` entries and truncation flag, resetting
    /// the stored state on this context.
    #[doc(hidden)]
    #[inline(never)]
    pub fn take_html_head_styles(&mut self) -> (Vec<HtmlStyleEntry>, bool) {
        let styles = std::mem::take(&mut self.inner.html_head_styles);
        let truncated = std::mem::replace(&mut self.inner.html_head_styles_truncated, false);
        (styles, truncated)
    }

    /// Runs `f` with `styles` and `truncated` active on this context, restoring
    /// the prior HTML style state on return or unwind.
    #[doc(hidden)]
    pub fn with_html_head_styles<R>(
        &mut self,
        styles: Vec<HtmlStyleEntry>,
        truncated: bool,
        f: impl FnOnce(&mut Self) -> R,
    ) -> R {
        let (previous_styles, previous_truncated) = self.take_html_head_styles();
        self.set_html_head_styles(styles, truncated);
        let guard = HtmlStyleGuard {
            context: self,
            previous_styles,
            previous_truncated,
        };
        f(guard.context)
    }

    /// Returns the extracted HTML `<style>` entries in document order.
    /// Always empty in compat mode.
    #[doc(hidden)]
    #[inline(never)]
    pub fn html_head_styles(&self) -> &[HtmlStyleEntry] {
        if self.inner.compat.is_native() {
            &self.inner.html_head_styles
        } else {
            &[]
        }
    }

    /// Returns `true` when applicable HTML `<style>` content exceeded the
    /// collection byte limit. Always `false` in compat mode.
    #[doc(hidden)]
    pub fn html_head_styles_truncated(&self) -> bool {
        self.inner.compat.is_native() && self.inner.html_head_styles_truncated
    }

    /// Returns the context with the given conversion mode.
    #[must_use]
    pub fn with_compat(mut self, mode: CompatMode) -> Self {
        self.inner.compat = mode;
        self
    }

    /// Sets the conversion mode. The default is [`CompatMode::Pandoc`].
    pub fn set_compat_mode(&mut self, mode: CompatMode) {
        self.inner.compat = mode;
    }

    /// Returns the conversion mode.
    pub fn compat_mode(&self) -> CompatMode {
        self.inner.compat
    }

    /// Returns the files of the conversion. The map is empty in compat mode.
    pub fn source_map(&self) -> &SourceMap {
        &self.inner.source_map
    }

    /// Returns the files of the conversion, for a change.
    pub fn source_map_mut(&mut self) -> &mut SourceMap {
        &mut self.inner.source_map
    }

    /// Returns the source spans of the AST nodes of the last read. The
    /// table is empty unless [`Context::set_track_source_spans`] is on.
    pub fn span_table(&self) -> &SpanTable {
        &self.inner.span_table
    }

    /// Asks the readers to record the source span of each node in the
    /// span table. The default is off, so a reader that does not need
    /// positions does no extra work.
    pub fn set_track_source_spans(&mut self, on: bool) {
        self.inner.track_source_spans = on;
    }

    /// Returns `true` when the readers record source spans.
    pub fn track_source_spans(&self) -> bool {
        self.inner.track_source_spans
    }

    /// Returns a new recorder when the readers record source spans, else
    /// `None`. A reader calls it at the start of a read.
    pub fn span_recorder(&self) -> Option<crate::SpanRecorder> {
        self.inner.track_source_spans.then(crate::SpanRecorder::new)
    }

    /// Matches the records of a recorder to the finished blocks and puts
    /// the result in the span table. `None` does nothing. When the cancel
    /// token or the deadline stops the match, the span table is empty and
    /// the next call to [`Context::check_deadline`] returns the error.
    pub fn store_spans(
        &mut self,
        recorder: Option<crate::SpanRecorder>,
        blocks: &[weavon_ast::Block],
    ) {
        if let Some(recorder) = recorder {
            self.inner.span_table = recorder
                .finish_with_check(blocks, &mut || self.check_deadline().is_ok())
                .unwrap_or_default();
        }
    }

    /// Returns the source spans of the AST nodes, for a change.
    pub fn span_table_mut(&mut self) -> &mut SpanTable {
        &mut self.inner.span_table
    }

    /// Records a structured diagnostic. The context does not show it: the
    /// program renders the list with the form of `--diagnostics`.
    pub fn emit_diagnostic(&mut self, diagnostic: Diagnostic) {
        self.inner.diagnostics.push(diagnostic);
    }

    /// Records a structured diagnostic about one node of the document that
    /// the writer got. `node` is the path of the node in that document.
    pub fn emit_node_diagnostic(&mut self, diagnostic: Diagnostic, node: NodePath) {
        self.inner
            .diagnostic_nodes
            .push((self.inner.diagnostics.len(), node));
        self.inner.diagnostics.push(diagnostic);
    }

    /// Returns each structured diagnostic in emit order.
    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.inner.diagnostics
    }

    /// Returns the node of the diagnostic at `index` of
    /// [`Context::diagnostics`], when [`Context::emit_node_diagnostic`]
    /// recorded it.
    pub fn diagnostic_node(&self, index: usize) -> Option<&NodePath> {
        let pos = self
            .inner
            .diagnostic_nodes
            .binary_search_by_key(&index, |&(i, _)| i)
            .ok()?;
        self.inner.diagnostic_nodes.get(pos).map(|(_, node)| node)
    }

    /// Removes each structured diagnostic.
    pub fn clear_diagnostics(&mut self) {
        self.truncate_diagnostics(0);
    }

    /// Keeps the first `len` structured diagnostics with their nodes, and
    /// removes the others.
    pub fn truncate_diagnostics(&mut self, len: usize) {
        self.inner.diagnostics.truncate(len);
        self.inner
            .diagnostic_nodes
            .retain(|&(index, _)| index < len);
    }

    /// Sets or removes the cancel token that [`Context::check_deadline`]
    /// checks.
    pub fn set_cancel_token(&mut self, token: Option<CancelToken>) {
        self.inner.cancel_token = token;
    }

    /// Returns the cancel token, if set.
    pub fn cancel_token(&self) -> Option<&CancelToken> {
        self.inner.cancel_token.as_ref()
    }

    /// Returns `true` when the cancel token is set and cancelled.
    pub fn is_cancelled(&self) -> bool {
        self.inner
            .cancel_token
            .as_ref()
            .is_some_and(CancelToken::is_cancelled)
    }

    /// Sets or removes the receiver of progress events.
    pub fn set_progress_sink(&mut self, sink: Option<Arc<dyn ProgressSink>>) {
        self.inner.progress_sink = sink;
    }

    /// Returns the receiver of progress events, if set.
    pub fn progress_sink(&self) -> Option<&Arc<dyn ProgressSink>> {
        self.inner.progress_sink.as_ref()
    }

    /// Sends an event to the progress sink. Does nothing with no sink.
    pub fn report_progress(&self, event: &ProgressEvent) {
        if let Some(sink) = &self.inner.progress_sink {
            sink.on_progress(event);
        }
    }

    /// Sets the time for reproducible output, in seconds since 1970-01-01
    /// 00:00:00 UTC. The value replaces the `SOURCE_DATE_EPOCH` variable in
    /// each mode. `None` means no fixed time, also when the variable is set.
    pub fn set_source_date_epoch(&mut self, seconds: Option<i64>) {
        self.inner.source_date_epoch = Some(seconds);
    }

    /// Returns the time for reproducible archive, HTML and PDF output.
    ///
    /// The value of [`Context::set_source_date_epoch`] comes first. Else, in
    /// native mode, the host variable `SOURCE_DATE_EPOCH` gives the value
    /// when it is a whole number. Compat mode does not read the variable, so
    /// it gives `None`.
    pub fn source_date_epoch(&mut self) -> Option<i64> {
        if self.inner.compat.is_compat() {
            return self.inner.source_date_epoch.flatten();
        }
        fixed_timestamp(self)
    }

    /// Makes a context with no access to the system.
    pub fn pure() -> Self {
        Context::new(PureHost::default().boxed())
    }

    /// Makes a context with access to the real system.
    pub fn native() -> Self {
        Context::new(NativeHost.boxed())
    }

    /// Returns the host, for system access.
    pub fn host(&mut self) -> &mut dyn Host {
        &mut self.inner.host
    }

    /// Returns [`Host::is_sandboxed`] of the host.
    pub fn is_sandboxed(&self) -> bool {
        self.inner.host.is_sandboxed()
    }

    /// Puts `host` in place of the host and returns the old host. A step
    /// that Pandoc runs outside `--sandbox`, such as the citation filter,
    /// uses the host of the program for its time.
    pub fn replace_host(&mut self, host: Box<dyn Host>) -> Box<dyn Host> {
        std::mem::replace(&mut self.inner.host.host, host)
    }

    /// Puts `guard` before each start of a program, also with a host that
    /// [`Context::replace_host`] gives later.
    pub fn set_start_guard(&mut self, guard: std::sync::Arc<dyn StartGuard>) {
        self.inner.host.guard = Some(guard);
    }

    /// Runs `body` with no start guard, and then puts the guard back, also
    /// when `body` panics.
    pub fn without_start_guard<T>(&mut self, body: impl FnOnce(&mut Context) -> T) -> T {
        struct Restore<'a> {
            context: &'a mut Context,
            guard: Option<Arc<dyn StartGuard>>,
        }
        impl Drop for Restore<'_> {
            fn drop(&mut self) {
                self.context.inner.host.guard = self.guard.take();
            }
        }
        let guard = self.inner.host.guard.take();
        let restore = Restore {
            context: self,
            guard,
        };
        body(restore.context)
    }

    /// Checks the file `path` with the start guard, before an interpreter or
    /// the shell runs it as a script. The guard does not see such a start.
    ///
    /// # Errors
    ///
    /// A file that the guard refuses gives the refusal.
    pub fn check_program(&mut self, path: &str) -> io::Result<()> {
        self.inner.host.check_file(path)
    }

    /// Checks `contents`, the bytes of the file `path`, with the start
    /// guard. Use it when the caller runs the bytes itself, for example a
    /// WebAssembly module.
    ///
    /// # Errors
    ///
    /// Bytes that the guard refuses give the refusal.
    pub fn check_contents(&mut self, path: &str, contents: &[u8]) -> io::Result<()> {
        self.inner.host.check_contents(path, contents)
    }

    /// Returns the guard that [`Context::set_start_guard`] set, for a start
    /// with a host outside the context.
    pub fn start_guard(&self) -> Option<std::sync::Arc<dyn StartGuard>> {
        self.inner.host.guard.clone()
    }

    /// Starts a hold for new messages. Held messages stay out of the conversion log.
    pub fn hold_messages(&mut self) {
        self.inner.held.push(MessageHold::default());
    }

    /// Ends the innermost hold and returns its messages in report order.
    pub fn release_messages(&mut self) -> Vec<LogMessage> {
        self.inner
            .held
            .pop()
            .map_or_else(Vec::new, |hold| hold.messages)
    }

    /// Sets whether [`Context::report`] shows each new message. The log
    /// keeps the messages in both cases. A program that writes its messages
    /// in another form, such as one JSON document, turns the display off.
    pub fn set_show_messages(&mut self, show: bool) {
        self.inner.show_messages = show;
    }

    /// Returns `true` when [`Context::report`] shows the messages that the
    /// verbosity level permits.
    pub fn shows_messages(&self) -> bool {
        self.inner.show_messages
    }

    /// Sets whether [`Context::report`] records [`Verbosity::Info`] messages
    /// when [`CommonState::verbosity`] is below [`Verbosity::Info`] and no
    /// [`Context::hold_messages`] hold is active.
    pub fn set_record_info(&mut self, record: bool) {
        self.inner.record_info = record;
    }

    /// Returns `true` when [`Context::report`] records or shows
    /// [`Verbosity::Info`] messages.
    #[inline]
    pub fn records_info(&self) -> bool {
        !self.inner.held.is_empty()
            || self.inner.record_info
            || self.state.verbosity >= Verbosity::Info
    }

    /// Records a message and shows it when the verbosity level permits.
    /// During a hold, adds the message to the innermost hold only.
    pub fn report(&mut self, message: LogMessage) {
        if let Some(hold) = self.inner.held.last_mut() {
            hold.messages.push(message);
            return;
        }
        if !self.records_info() && message.level() == Verbosity::Info {
            return;
        }
        if self.inner.show_messages && message.level() <= self.state.verbosity {
            self.inner.host.show_log_message(&message);
        }
        self.inner.log.push(message);
    }

    /// Returns each message of the conversion in report order.
    pub fn log(&self) -> &[LogMessage] {
        &self.inner.log
    }

    /// Removes the messages from index `at` on from the log and returns them.
    pub fn take_log_from(&mut self, at: usize) -> Vec<LogMessage> {
        self.inner.log.split_off(at.min(self.inner.log.len()))
    }

    /// Adds messages to the end of the log without showing them.
    pub fn append_log(&mut self, mut messages: Vec<LogMessage>) {
        self.inner.log.append(&mut messages);
    }

    /// Reads a file and reports a failure as a Pandoc input and output error.
    pub fn read_file(&mut self, path: &str) -> Result<Vec<u8>> {
        self.inner.host.read_file(path).map_err(|error| {
            Error::Io(crate::shared::text_owned(weavon_ast::join_text!(
                path, ": ", error
            )))
        })
    }

    /// Reads a file of at most `max_bytes` bytes, as
    /// [`Host::read_file_limited`] does, and reports a failure as a Pandoc
    /// input and output error.
    pub fn read_file_limited(&mut self, path: &str, max_bytes: usize) -> Result<Vec<u8>> {
        self.inner
            .host
            .read_file_limited(path, max_bytes)
            .map_err(|error| {
                Error::Io(crate::shared::text_owned(weavon_ast::join_text!(
                    path, ": ", error
                )))
            })
    }
}
